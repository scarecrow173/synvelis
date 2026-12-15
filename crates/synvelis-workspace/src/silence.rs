//! Non-RT source analysis. Never inspect a monitor/downmix or turn missing
//! input, muted output, dropouts or a cancelled read into silence.
use ruviform_audio_analysis::{SilenceDetector, SilenceRun};
use ruviform_audio_core::PlanarBufferView;
use ruviform_media_core::Fact;
use std::{collections::BTreeSet, path::Path};
use synvelis_player::resolver::open_verified;
use synvelis_project::{
    Clip, ClipId, PlaybackMapping, ProjectController, ProjectId, ProjectRevision, SourceFrame,
    SourceRange, TickTimeMapping,
    cue::{CueAnchor, CueExtent, CueOrigin, CueV1},
};

const ALGORITHM: &str = "all-channels-abs-strict/v1";
const MAX_BLOCK: usize = 4096;
const MAX_REGIONS: usize = 65536;

/// Explicit media-sample threshold, never a meter/readout setting.
#[derive(Debug, Clone, Copy)]
pub struct SilenceSettings {
    /// Every channel's absolute value must be strictly less than this value.
    pub threshold: f32,
    /// None means a quarter second, rounded up to one whole frame.
    pub minimum: Option<u64>,
    /// Read bound, independent of the playback buffer size.
    pub block: usize,
}
impl Default for SilenceSettings {
    fn default() -> Self {
        Self {
            threshold: 0.001,
            minimum: None,
            block: MAX_BLOCK,
        }
    }
}
impl SilenceSettings {
    /// Minimum length on the source clock.
    #[must_use]
    pub fn minimum_at(self, rate: u32) -> u64 {
        self.minimum.unwrap_or(u64::from(rate).div_ceil(4))
    }
}

/// No partial proposal is returned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SilenceError {
    /// Unsupported mapping, invalid parameters, bad PCM or invalid selection.
    Invalid,
    /// Cancellation, missing bytes or a truncated decode.
    Incomplete,
    /// Project, generation or selected clip no longer match.
    Stale,
    /// Too many candidates for a single review.
    Budget,
}

/// Both endpoints use the same sample rate but different origins.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SilenceRegion {
    /// Media coordinates.
    pub source: SourceRange,
    /// Signed project position, inclusive.
    pub start: i64,
    /// Signed project position, exclusive.
    pub end: i64,
}

/// Dropping this value cancels review without touching the controller.
#[derive(Debug)]
pub struct SilenceProposal {
    project: ProjectId,
    revision: ProjectRevision,
    epoch: u64,
    clip: Clip,
    digest: String,
    rate: u32,
    minimum: u64,
    threshold: f32,
    regions: Vec<SilenceRegion>,
}

impl SilenceProposal {
    /// Verified media pin, pre-fader threshold, minimum length and rate.
    #[must_use]
    pub fn inputs(&self) -> (&str, f32, u64, u32) {
        (&self.digest, self.threshold, self.minimum, self.rate)
    }
    /// Read-only review on the arrangement timeline.
    #[must_use]
    pub fn regions(&self) -> &[SilenceRegion] {
        &self.regions
    }

    /// Commit the selected visible entries in one undoable write.
    ///
    /// # Errors
    /// Invalid index set, stale owner, edit, source replacement or stale epoch.
    pub fn accept(
        &self,
        c: &mut ProjectController,
        current_epoch: u64,
        indices: &[usize],
    ) -> Result<ProjectRevision, SilenceError> {
        if self.epoch != current_epoch
            || self.project != c.live().project_id
            || self.revision != c.live_revision()
            || c.live().clips.get(&self.clip.id) != Some(&self.clip)
        {
            return Err(SilenceError::Stale);
        }
        let selected: BTreeSet<_> = indices.iter().copied().collect();
        if selected.is_empty() || selected.len() != indices.len() {
            return Err(SilenceError::Invalid);
        }
        let mut cues = Vec::with_capacity(selected.len());
        for i in selected {
            let r = self.regions.get(i).ok_or(SilenceError::Invalid)?;
            let at = |frame| CueAnchor::Absolute {
                frame,
                rate: self.rate,
            };
            cues.push(CueV1 {
                label: "Silence".into(),
                anchor: at(r.start),
                extent: CueExtent::Range(at(r.end)),
                origin: CueOrigin::Analysis {
                    source_id: self.clip.source_id,
                    source_digest: self.digest.clone(),
                    span: r.source,
                    algorithm: format!(
                        "{ALGORITHM}/threshold={:08x}/min={}",
                        self.threshold.to_bits(),
                        self.minimum
                    ),
                    revision: self.revision,
                },
            });
        }
        c.insert_cues(self.revision, &cues)
            .map_err(|_| SilenceError::Stale)
    }
}

fn map_run(
    run: SilenceRun,
    window: std::ops::Range<u64>,
    timeline: i64,
) -> Result<Option<SilenceRegion>, SilenceError> {
    let start = run.start.max(window.start);
    let end = run.end.min(window.end);
    if start >= end {
        return Ok(None);
    }
    let sf = |v| {
        i64::try_from(v)
            .ok()
            .and_then(|n| SourceFrame::new(n).ok())
            .ok_or(SilenceError::Invalid)
    };
    let project = |v: u64| {
        i64::try_from(v - window.start)
            .ok()
            .and_then(|n| timeline.checked_add(n))
            .ok_or(SilenceError::Invalid)
    };
    Ok(Some(SilenceRegion {
        source: SourceRange::try_new(sf(start)?, sf(end)?).map_err(|_| SilenceError::Invalid)?,
        start: project(start)?,
        end: project(end)?,
    }))
}

/// Scan the verified source once. The minimum applies to a media run;
/// only its intersection with the natural clip is proposed. Check the
/// caller-owned cancellation/generation predicate between all reads.
///
/// # Errors
/// A failed decode, inconsistent source, unsupported clip, cancellation or
/// result-budget overflow never yields an adoptable partial result.
pub fn propose_silence(
    c: &ProjectController,
    clip_id: ClipId,
    root: &Path,
    settings: SilenceSettings,
    epoch: u64,
    cancelled: &dyn Fn() -> bool,
) -> Result<SilenceProposal, SilenceError> {
    if cancelled() {
        return Err(SilenceError::Incomplete);
    }
    if !(1..=MAX_BLOCK).contains(&settings.block) {
        return Err(SilenceError::Invalid);
    }
    let project = c.live();
    let clip = project.clips.get(&clip_id).ok_or(SilenceError::Invalid)?;
    if clip.playback.mapping != PlaybackMapping::Natural {
        return Err(SilenceError::Invalid);
    }
    let (mut reader, fmt, declared, digest) =
        open_verified(project, clip.source_id, root).map_err(|_| SilenceError::Incomplete)?;
    let rate = fmt.sample_rate.get();
    let channels = fmt.layout.channels() as usize;
    if !(1..=2).contains(&channels) {
        return Err(SilenceError::Invalid);
    }
    let map = TickTimeMapping::new(&project.tempo_map).map_err(|_| SilenceError::Invalid)?;
    let resolved = clip
        .placement
        .resolve(&clip.playback, Some(&map), rate)
        .map_err(|_| SilenceError::Invalid)?;
    let start = u64::try_from(resolved.source_start.value()).map_err(|_| SilenceError::Invalid)?;
    let end = start
        .checked_add(resolved.source_len)
        .ok_or(SilenceError::Invalid)?;
    let minimum = settings.minimum_at(rate);
    let mut detector =
        SilenceDetector::prepare(channels, settings.block, minimum, settings.threshold, 0)
            .map_err(|_| SilenceError::Invalid)?;
    let mut planes = vec![vec![0.; settings.block]; channels];
    let mut runs = vec![SilenceRun::default(); settings.block];
    let mut at = 0;
    let mut regions = Vec::new();
    let mut collect = |observed: &[SilenceRun]| -> Result<(), SilenceError> {
        for run in observed {
            if let Some(region) = map_run(*run, start..end, resolved.media_span.start().value())? {
                if regions.len() >= MAX_REGIONS {
                    return Err(SilenceError::Budget);
                }
                regions.push(region);
            }
        }
        Ok(())
    };
    loop {
        if cancelled() || reader.position().0 != at {
            return Err(SilenceError::Incomplete);
        }
        let mut dst: Vec<_> = planes.iter_mut().map(Vec::as_mut_slice).collect();
        let result = reader
            .read_planar(&mut dst, settings.block)
            .map_err(|_| SilenceError::Incomplete)?;
        if result.frames > 0 {
            let src: Vec<_> = planes.iter().map(|p| &p[..result.frames]).collect();
            let n = feed(&mut detector, at, &src, &mut runs)?;
            collect(&runs[..n])?;
            at = at
                .checked_add(result.frames as u64)
                .ok_or(SilenceError::Invalid)?;
        }
        if result.eof {
            break;
        }
        if result.frames == 0 {
            return Err(SilenceError::Incomplete);
        }
    }
    if cancelled()
        || at < end
        || reader.position().0 != at
        || matches!(declared,Fact::Known(total) if total!=at)
    {
        return Err(SilenceError::Incomplete);
    }
    let n = detector
        .finish(&mut runs)
        .map_err(|_| SilenceError::Invalid)?;
    collect(&runs[..n])?;
    Ok(SilenceProposal {
        project: project.project_id,
        revision: c.live_revision(),
        clip: clip.clone(),
        digest,
        epoch,
        rate,
        minimum,
        threshold: settings.threshold,
        regions,
    })
}

fn feed(
    detector: &mut SilenceDetector,
    at: u64,
    planes: &[&[f32]],
    runs: &mut [SilenceRun],
) -> Result<usize, SilenceError> {
    let view = PlanarBufferView::new(planes).map_err(|_| SilenceError::Invalid)?;
    detector
        .process(at, &view, runs)
        .map_err(|_| SilenceError::Invalid)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn malformed_blocks_cannot_complete_a_run() {
        let mut detector = SilenceDetector::prepare(2, 3, 1, 0.125, 0).unwrap();
        let mut dst = [SilenceRun::default(); 3];
        assert_eq!(
            feed(&mut detector, 0, &[&[0.0]], &mut dst),
            Err(SilenceError::Invalid)
        );
        assert_eq!(
            feed(&mut detector, 0, &[&[0.0], &[f32::NAN]], &mut dst),
            Err(SilenceError::Invalid)
        );
        assert_eq!(
            feed(&mut detector, 1, &[&[0.0], &[0.0]], &mut dst),
            Err(SilenceError::Invalid)
        );
        assert_eq!(detector.finish(&mut dst).unwrap(), 0);
    }
}
