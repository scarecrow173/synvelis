//! Visual-only cut proposals on one approved CFR trim. No scene edit
//! or cue creation happens until a selection is explicitly accepted.
use ruviform_media_core::TimeBase;
use ruviform_video_core::{
    ColorPrimaries, ColorRange, MatrixCoefficients, TransferCharacteristics, VideoFrame,
};
use ruviform_video_proc::{LumaDelta, LumaDeltaPlan, LumaRect, RowSelection, ScanLayout};
use std::{
    collections::{BTreeMap, BTreeSet, btree_map::Entry},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};
use synvelis_project::{
    ProjectController, ProjectId, ProjectRevision, SourceFrame, SourceId, SourceRange, SourceState,
    controller::ProjectBaselineIdentity,
    cue::{CueAnchor, CueExtent, CueOrigin, CueV1},
    picture::{PictureItem, PictureOrigin, PictureRef},
    snapshot::ContentDigest,
};

mod native;
mod presentation;
pub use native::{NativeCutCancellation, NativeCutError, NativeCutRequest, NativeCutResult};
pub use presentation::{CutCandidateKey, CutCandidateRow, CutReviewPage};

fn next_review_id() -> Result<u64, CutError> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    NEXT.try_update(Ordering::Relaxed, Ordering::Relaxed, |value| {
        value.checked_add(1)
    })
    .map_err(|_| CutError::Budget)
}

/// Explicit rational Y' difference threshold.
#[derive(Debug, Clone, Copy)]
pub struct CutThreshold {
    /// Required fraction, in units of denominator.
    pub numerator: u64,
    /// Positive denominator.
    pub denominator: u64,
}
impl Default for CutThreshold {
    fn default() -> Self {
        Self {
            numerator: 3,
            denominator: 5,
        }
    }
}
/// Uncertain input never means a detected cut.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CutError {
    /// Unsupported geometry, VFR, out-of-range or missing PTS, unknown color, invalid threshold.
    Unknown,
    /// Source, edition, project or seek generation changed.
    Stale,
    /// Invalid, empty or repeated selection.
    Selection,
    /// The review budget is exhausted.
    Budget,
}
/// Contiguous frame-pair evidence, never a confirmed scene change.
#[derive(Debug, Clone, Copy)]
pub struct CutProposal {
    /// Hash of the currently reviewed picture edition.
    pub edition: ContentDigest,
    /// Pinned media bytes.
    pub digest: ContentDigest,
    /// Generation at analysis time.
    pub epoch: u64,
    /// Full-frame ROI, range, both PTS, raw and clipped SAD, denominator.
    pub delta: LumaDelta,
    /// Previous frame's exact CFR coordinate, independent of its native PTS.
    pub previous_frame: i64,
    /// Current frame's exact CFR coordinate, independent of its native PTS.
    pub current_frame: i64,
    /// First eligible sample at the second frame's presentation time.
    pub sample: i64,
    /// Exact comparison used for this candidate.
    pub threshold: CutThreshold,
    /// Version of the measurement.
    pub algorithm: &'static str,
}
/// A finite review with one preceding frame, no render/audio state.
pub struct CutReview {
    id: u64,
    source: SourceId,
    owner: ProjectId,
    baseline: ProjectBaselineIdentity,
    revision: ProjectRevision,
    edition: ContentDigest,
    clip: PictureRef,
    frame_base: TimeBase,
    origin: PictureOrigin,
    epoch: u64,
    rate: u32,
    threshold: CutThreshold,
    prev: Option<(i64, VideoFrame)>,
    cancelled: Option<Arc<AtomicBool>>,
    proposals: Vec<CutProposal>,
    by_pts: BTreeMap<i64, usize>,
}
impl CutReview {
    /// Bind a single CFR trim from the current committed edition.
    ///
    /// # Errors
    /// VFR, multiple items, gaps, absent picture, invalid settings, a stale
    /// source pin or exhaustion of the review identity allocator.
    pub fn begin(
        c: &ProjectController,
        source: SourceId,
        epoch: u64,
        rate: u32,
        threshold: CutThreshold,
    ) -> Result<Self, CutError> {
        let edit = c.live().picture.as_ref().ok_or(CutError::Unknown)?;
        let [PictureItem::Clip(clip)] = edit.items.as_slice() else {
            return Err(CutError::Unknown);
        };
        let pin = c.live().sources.get(&source).ok_or(CutError::Unknown)?;
        if pin.asset_id != clip.asset_id
            || pin.content_digest != clip.asset_digest.to_string()
            || pin.state < SourceState::Verified
        {
            return Err(CutError::Stale);
        }
        if clip.vfr.is_some()
            || threshold.denominator == 0
            || threshold.numerator == 0
            || threshold.numerator > threshold.denominator
            || rate == 0
        {
            return Err(CutError::Unknown);
        }
        let clock = clip.source_time_base;
        let frame_base = TimeBase::new(clock.num, clock.den).map_err(|_| CutError::Unknown)?;
        Ok(Self {
            id: next_review_id()?,
            source,
            owner: c.live().project_id,
            baseline: c.baseline_identity(),
            revision: c.live_revision(),
            edition: edit.identity().map_err(|_| CutError::Unknown)?,
            clip: clip.clone(),
            frame_base,
            origin: edit.origin,
            epoch,
            rate,
            threshold,
            prev: None,
            cancelled: None,
            proposals: vec![],
            by_pts: BTreeMap::new(),
        })
    }
    /// Immutable view of every selected pair.
    #[must_use]
    pub fn proposals(&self) -> &[CutProposal] {
        &self.proposals
    }

    fn valid(&self, frame: &VideoFrame, index: i64) -> bool {
        let t = frame.pts();
        let color = frame.color();
        t.convert_exact(self.frame_base)
            .is_some_and(|pts| pts.value() == index)
            && (self.clip.source_in..self.clip.source_in + self.clip.duration).contains(&index)
            && matches!(color.range, ColorRange::Full | ColorRange::Limited)
            && color.matrix != MatrixCoefficients::Unspecified
            && color.primaries != ColorPrimaries::Unspecified
            && color.transfer != TransferCharacteristics::Unspecified
            && color.hdr.is_none()
    }
    /// Feed one progressive, 8-bit Y' frame, or None on an uncovered PTS.
    /// The frame must use the same rational tick duration as the reviewed
    /// CFR grid, even when the stored ratio is not in lowest terms.
    /// Returns the measured delta even when below the threshold. A seek
    /// requires a new review. Errors reset adjacency; discontinuities seed
    /// a new history but never become candidate pairs.
    ///
    /// # Errors
    /// Stale generation, unknown metadata, incomplete observation or budget.
    pub fn push(
        &mut self,
        digest: ContentDigest,
        epoch: u64,
        frame: Option<VideoFrame>,
    ) -> Result<Option<LumaDelta>, CutError> {
        if self.cancelled.is_some() {
            return Err(CutError::Stale);
        }
        let index = frame
            .as_ref()
            .filter(|f| f.pts().base() == self.frame_base)
            .map(|f| f.pts().value());
        self.push_exact(digest, epoch, frame.zip(index))
    }

    fn push_exact(
        &mut self,
        digest: ContentDigest,
        epoch: u64,
        frame: Option<(VideoFrame, i64)>,
    ) -> Result<Option<LumaDelta>, CutError> {
        let previous = self.prev.take();
        if epoch != self.epoch || digest != self.clip.asset_digest {
            return Err(CutError::Stale);
        }
        let (frame, index) = frame
            .filter(|(f, index)| self.valid(f, *index))
            .ok_or(CutError::Unknown)?;
        let Some((previous_index, prev)) = previous else {
            self.prev = Some((index, frame));
            return Ok(None);
        };
        if previous_index.checked_add(1) != Some(index)
            || prev.width() != frame.width()
            || prev.height() != frame.height()
            || prev.format() != frame.format()
            || prev.color() != frame.color()
        {
            self.prev = Some((index, frame));
            return Ok(None);
        }
        let roi = LumaRect {
            x: 0,
            y: 0,
            width: frame.width(),
            height: frame.height(),
        };
        let plan = LumaDeltaPlan::prepare(
            frame.format(),
            frame.width(),
            frame.height(),
            roi,
            RowSelection::All,
            33_554_432,
        )
        .map_err(|_| CutError::Unknown)?;
        let delta = plan
            .measure(&prev, &frame, ScanLayout::Progressive)
            .map_err(|_| CutError::Unknown)?;
        let p = self.threshold;
        if u128::from(delta.clipped_sad) * u128::from(p.denominator)
            >= u128::from(delta.denominator) * u128::from(p.numerator)
            && let Entry::Vacant(entry) = self.by_pts.entry(index)
        {
            if self.proposals.len() >= 65_536 {
                return Err(CutError::Budget);
            }
            let local = index - self.clip.source_in;
            let sample = self
                .origin
                .first_sample(self.clip.source_time_base, local, self.rate)
                .map_err(|_| CutError::Unknown)?;
            let proposal_index = self.proposals.len();
            self.proposals.push(CutProposal {
                edition: self.edition,
                digest,
                epoch,
                delta,
                previous_frame: previous_index,
                current_frame: index,
                sample,
                threshold: p,
                algorithm: "RF/LumaDeltaPlan/8bit-progressive/v1",
            });
            entry.insert(proposal_index);
        }
        self.prev = Some((index, frame));
        Ok(Some(delta))
    }

    /// Whether this review still belongs to the installed project baseline and analysis epoch.
    #[must_use]
    pub fn is_current(&self, c: &ProjectController, epoch: u64) -> bool {
        self.check_current(c, epoch).is_ok()
    }

    fn check_current(&self, c: &ProjectController, epoch: u64) -> Result<(), CutError> {
        if self
            .cancelled
            .as_ref()
            .is_some_and(|cancel| cancel.load(Ordering::Acquire))
            || self.epoch != epoch
            || !self.baseline.matches(c)
            || self.owner != c.live().project_id
            || self.revision != c.live_revision()
            || c.live().picture.as_ref().and_then(|p| p.identity().ok()) != Some(self.edition)
        {
            return Err(CutError::Stale);
        }
        Ok(())
    }

    /// Materialize only the approved positions in one cue command.
    ///
    /// # Errors
    /// A stale revision, wrong owner, stale epoch or duplicate/out-of-bounds selection.
    pub fn accept(
        &self,
        c: &mut ProjectController,
        epoch: u64,
        indices: &[usize],
    ) -> Result<ProjectRevision, CutError> {
        self.check_current(c, epoch)?;
        let mut unique = BTreeSet::new();
        let mut cues = Vec::new();
        for &i in indices {
            let p = self.proposals.get(i).ok_or(CutError::Selection)?;
            if !unique.insert(p.current_frame) {
                return Err(CutError::Selection);
            }
            cues.push(CueV1 {
                label: "Picture cut".into(),
                anchor: CueAnchor::Absolute {
                    frame: p.sample,
                    rate: self.rate,
                },
                extent: CueExtent::Point,
                origin: CueOrigin::Analysis {
                    source_id: self.source,
                    source_digest: p.digest.to_string(),
                    revision: self.revision,
                    span: SourceRange::try_new(
                        SourceFrame::new(p.previous_frame).map_err(|_| CutError::Unknown)?,
                        SourceFrame::new(p.current_frame.checked_add(1).ok_or(CutError::Unknown)?)
                            .map_err(|_| CutError::Unknown)?,
                    )
                    .map_err(|_| CutError::Unknown)?,
                    algorithm: format!(
                        "{}/edition={}/stream={}/threshold={}:{}",
                        p.algorithm,
                        p.edition,
                        self.clip.stream_id,
                        p.threshold.numerator,
                        p.threshold.denominator
                    ),
                },
            });
        }
        if cues.is_empty() {
            return Err(CutError::Selection);
        }
        c.insert_cues(self.revision, &cues)
            .map_err(|_| CutError::Stale)
    }
}
