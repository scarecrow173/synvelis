//! Non-RT A/B level matching over *already aligned* monitor material.
//! Ruviform performs BS.1770 measurement. This layer owns only product
//! identity, window validity and acceptance of the current audition.

use super::{AlignmentPolicy, BranchRevisionRef, CompareSide, ComparisonSession, SignalAlignment};
use crate::ProjectRevision;
use ruviform_audio_analysis::{LoudnessMeter, LoudnessState};
use ruviform_audio_core::{ChannelLayout, SampleRate};
use std::sync::Arc;

/// Exact frames and sample interpretation of a monitor render.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MonitorWindow {
    /// Absolute project frame (None when unknown).
    pub start: Option<u64>,
    /// Exact frame count; no padding or truncation.
    pub frames: usize,
    /// Rate of the presented material.
    pub rate: SampleRate,
    /// Planar channel order.
    pub layout: ChannelLayout,
}

/// A/B identity asserted at request and rechecked on completion.
#[derive(Clone, Debug, PartialEq)]
pub struct MatchKey {
    /// Blind labels and compensation stay hidden until the answer is final.
    pub blind: bool,
    /// Ordered branch pins including content digests.
    pub branches: [BranchRevisionRef; 2],
    /// Revision the branch renders were derived from.
    pub revision: ProjectRevision,
    /// The requested aligned comparison span.
    pub window: MonitorWindow,
}

impl MatchKey {
    /// Derive the actual session's two branch pins without trusting UI strings.
    ///
    /// # Errors
    /// Mapping or alignment is not exact.
    pub fn from_session(
        session: &ComparisonSession,
        window: MonitorWindow,
    ) -> Result<Self, MatchUnavailable> {
        if !session.monitor.level_match {
            return Err(MatchUnavailable::Disabled);
        }
        if session.alignment != AlignmentPolicy::Aligned {
            return Err(MatchUnavailable::Unaligned);
        }
        Ok(Self {
            blind: session.monitor.blind,
            branches: [session.left.clone(), session.right.clone()],
            revision: session.pinned_context.project_revision,
            window,
        })
    }
}

/// Material supplied by the render owner, not UI-provided loudness values.
pub struct MonitorPcm<'a> {
    /// Source identity of these samples.
    pub branch: &'a BranchRevisionRef,
    /// Originating revision.
    pub revision: ProjectRevision,
    /// Provenance of this side, checked independently.
    pub window: MonitorWindow,
    /// Read-only planar samples.
    pub channels: &'a [&'a [f64]],
}

/// Distinguish no evidence from a valid 0 dB result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MatchUnavailable {
    /// No level matching was requested for this session.
    Disabled,
    /// Changed branch, new attempt, cancellation or stopped playback.
    Stale,
    /// Time, frame count, rate or layout did not match.
    Unaligned,
    /// Out of the RF meter's sample/rate/layout/budget contract.
    Unsupported,
    /// No finite integrated measurement survived both gates.
    NoLoudness,
}

/// Immutable proof scoped to the monitor; never a project operation.
#[derive(Clone, Debug)]
pub struct MatchProof {
    /// Branches, digests, revision and measured range.
    pub key: MatchKey,
    /// Surviving integrated-loudness gates, in branch order.
    pub accepted_blocks: [usize; 2],
    /// Measured programme levels, not post-adjustment levels.
    pub lufs: [f64; 2],
    /// Attenuation *only*. This is not an output limiter.
    pub gain_db: [f64; 2],
}

impl MatchProof {
    /// Fixed measured algorithm, not a user-selectable label.
    pub const ALGORITHM: &'static str = "BS.1770-5 Annex 1 / 48 kHz";
}

/// Asynchronous work token. A new selection invalidates even an
/// identical older request; two different windows cannot exchange results.
pub struct MatchRequest {
    id: Arc<()>,
    key: MatchKey,
    side: CompareSide,
}

/// Valid measurement, not yet an active monitor.
pub struct PreparedMatch {
    request: MatchRequest,
    proof: MatchProof,
}

fn level(
    key: &MatchKey,
    side: usize,
    input: &MonitorPcm<'_>,
    chunk: usize,
) -> Result<(f64, usize), MatchUnavailable> {
    if input.branch != &key.branches[side] || input.revision != key.revision {
        return Err(MatchUnavailable::Stale);
    }
    let window = key.window;
    if input.window != window
        || input.channels.len() != window.layout.channels() as usize
        || input.channels.iter().any(|c| c.len() != window.frames)
    {
        return Err(MatchUnavailable::Unaligned);
    }
    if chunk == 0 || input.channels.len() > 6 {
        return Err(MatchUnavailable::Unsupported);
    }
    let mut meter = LoudnessMeter::prepare(
        window.rate,
        window.layout,
        chunk,
        (window.frames / 4800).max(1),
    )
    .map_err(|_| MatchUnavailable::Unsupported)?;
    for offset in (0..window.frames).step_by(chunk) {
        let end = offset.saturating_add(chunk).min(window.frames);
        let mut blocks: [&[f64]; 6] = [&[]; 6];
        for (dst, src) in blocks.iter_mut().zip(input.channels) {
            *dst = &src[offset..end];
        }
        meter
            .push(&blocks[..input.channels.len()])
            .map_err(|_| MatchUnavailable::Unsupported)?;
    }
    let report = meter.report();
    if report.state != LoudnessState::Measured || report.relative_count == 0 {
        return Err(MatchUnavailable::NoLoudness);
    }
    let measured = report
        .integrated_lkfs
        .filter(|x| x.is_finite())
        .ok_or(MatchUnavailable::NoLoudness)?;
    Ok((measured, report.relative_count))
}
impl MatchRequest {
    /// Non-RT. Check the provider's alignment evidence independently of the session.
    ///
    /// # Errors
    /// Stale material, missing alignment, bad shape, unsupported input or silence.
    pub fn measure(
        self,
        inputs: &[MonitorPcm<'_>; 2],
        alignment: SignalAlignment,
        chunk: usize,
    ) -> Result<PreparedMatch, MatchUnavailable> {
        let key = &self.key;
        if key.branches[0].variant_set != key.branches[1].variant_set
            || key.branches[0].branch == key.branches[1].branch
        {
            return Err(MatchUnavailable::Stale);
        }
        if alignment != SignalAlignment::Aligned
            || key
                .window
                .start
                .and_then(|s| s.checked_add(u64::try_from(key.window.frames).ok()?))
                .is_none()
        {
            return Err(MatchUnavailable::Unaligned);
        }
        let (a, ca) = level(key, 0, &inputs[0], chunk)?;
        let (b, cb) = level(key, 1, &inputs[1], chunk)?;
        let reference = a.min(b);
        let proof = MatchProof {
            key: key.clone(),
            lufs: [a, b],
            accepted_blocks: [ca, cb],
            gain_db: [reference - a, reference - b],
        };
        Ok(PreparedMatch {
            request: self,
            proof,
        })
    }
}

/// Per-view publication state. A pending choice does not replace audio
/// already acknowledged. The caller owns transport and output limits.
#[derive(Default)]
pub struct AuditionMonitor {
    pending: Option<(Arc<()>, CompareSide, bool)>,
    active: Option<(CompareSide, MatchProof)>,
}

impl AuditionMonitor {
    /// Select the next branch and invalidate any earlier unacknowledged response.
    pub fn request(&mut self, key: MatchKey, side: CompareSide) -> MatchRequest {
        let id = Arc::new(());
        self.pending = Some((Arc::clone(&id), side, key.blind));
        MatchRequest { id, key, side }
    }
    /// Reject late work without touching active audio.
    pub fn cancel(&mut self) {
        self.pending = None;
    }
    /// Transport stop or loss invalidates all pending and active work.
    pub fn stop(&mut self) {
        self.cancel();
        self.active = None;
    }
    /// Requested side only, never an audio acknowledgement.
    #[must_use]
    pub fn requested(&self) -> Option<CompareSide> {
        self.pending
            .as_ref()
            .and_then(|(_, side, blind)| (!blind).then_some(*side))
    }
    /// True while a response is outstanding, without disclosing a blind choice.
    #[must_use]
    pub const fn pending(&self) -> bool {
        self.pending.is_some()
    }

    /// Publish only after the current output path accepts the matched gain.
    /// False means cancelled, stale or refused; previous audio remains active.
    pub fn apply(
        &mut self,
        prepared: PreparedMatch,
        live: &MatchKey,
        apply: impl FnOnce(CompareSide, f64) -> bool,
    ) -> bool {
        if !self
            .pending
            .as_ref()
            .is_some_and(|(id, _, _)| Arc::ptr_eq(id, &prepared.request.id))
        {
            return false;
        }
        self.cancel();
        let side = prepared.request.side;
        let gain = prepared.proof.gain_db[usize::from(side == CompareSide::Right)];
        if prepared.proof.key != *live || !apply(side, gain) {
            return false;
        }
        self.active = Some((side, prepared.proof));
        true
    }
    /// UI presentation. No viewer-visible side, pins or gains during a blind trial.
    #[must_use]
    pub fn reveal(&self, blind: bool, answer_final: bool) -> Option<(CompareSide, &MatchProof)> {
        if !answer_final
            && (blind
                || self
                    .active
                    .as_ref()
                    .is_some_and(|(_, proof)| proof.key.blind))
        {
            return None;
        }
        self.active.as_ref().map(|(side, proof)| (*side, proof))
    }
}
