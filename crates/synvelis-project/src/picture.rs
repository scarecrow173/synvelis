//! A single, normalized reference picture edition. No file names or remote
//! locators are accepted and no audio from a reference enters the mixer.
//! The user-approved resolver supplies immutable stream metadata.
use crate::{
    AssetId, Command, Error, IdGenerator, Operation, Project, ProjectController, ProjectId,
    ProjectRevision, snapshot::ContentDigest,
};
use serde::{Deserialize, Serialize};

fn invalid() -> Error {
    Error::Validation("invalid picture edition or unresolved stream".into())
}

/// One rational media tick. For constant frame rate, one tick is one frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PictureClock {
    /// Seconds numerator.
    pub num: u32,
    /// Seconds denominator.
    pub den: u32,
}
impl PictureClock {
    /// Convert a signed sample into the containing tick without guessing FPS.
    ///
    /// # Errors
    /// Zero denominator, input rate or numerator; output out of range.
    pub fn tick(self, sample: i64, rate: u32) -> Result<i64, Error> {
        if self.num == 0 || self.den == 0 || rate == 0 {
            return Err(invalid());
        }
        let n = i128::from(sample) * i128::from(self.den);
        i64::try_from(n.div_euclid(i128::from(self.num) * i128::from(rate)))
            .map_err(|_| Error::Overflow)
    }
}

/// A real recorded frame interval in media ticks, not a synthesized duration.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PtsInterval {
    /// First visible presentation tick.
    pub start: i64,
    /// First tick after the frame.
    pub end: i64,
}

/// A verified source stream and its trim. The project position is derived
/// exclusively from the sequence origin and preceding items.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PictureRef {
    /// Existing, user-authorized project asset.
    pub asset_id: AssetId,
    /// Verified bytes identified by canonical SHA-256.
    pub asset_digest: ContentDigest,
    /// Actual video stream ordinal.
    pub stream_id: u32,
    /// The resolver's declared time base.
    pub source_time_base: PictureClock,
    /// Start in source ticks.
    pub source_in: i64,
    /// Half-open duration in the same grid.
    pub duration: i64,
    /// Resolved exclusive media end.
    pub source_end: i64,
    /// None for normalized CFR. A VFR reference requires real ordered PTS
    /// intervals and cannot participate in a multi-item conform.
    pub vfr: Option<Vec<PtsInterval>>,
}

impl PictureRef {
    fn validate(&self, p: &Project, clock: PictureClock, single: bool) -> Result<(), Error> {
        if self.source_time_base != clock
            || self.source_in < 0
            || self.duration <= 0
            || self
                .source_in
                .checked_add(self.duration)
                .ok_or(Error::Overflow)?
                > self.source_end
            || !p
                .assets
                .get(&self.asset_id)
                .is_some_and(|a| a.id == self.asset_id && a.digest == self.asset_digest.to_string())
        {
            return Err(invalid());
        }
        if let Some(spans) = &self.vfr {
            if !single || spans.is_empty() {
                return Err(invalid());
            }
            let mut previous = 0;
            for i in spans {
                if i.start < previous || i.end <= i.start || i.end > self.source_end {
                    return Err(invalid());
                }
                previous = i.end;
            }
        }
        Ok(())
    }
    fn frame(&self, src: i64) -> Option<PtsInterval> {
        if let Some(spans) = &self.vfr {
            let i = spans.partition_point(|s| s.end <= src);
            return spans.get(i).copied().filter(|s| s.start <= src);
        }
        Some(PtsInterval {
            start: src,
            end: src.checked_add(1)?,
        })
    }
}

/// V1 does not accept external paths, transition stacks, overlaps, retimes
/// or nested sequences. Normalize only losslessly expressible items.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub enum PictureItem {
    /// Forward-only source interval.
    Clip(PictureRef),
    /// Clear the display for this many ticks.
    Gap {
        /// Positive duration.
        duration: i64,
    },
}
impl PictureItem {
    fn duration(&self) -> i64 {
        match self {
            Self::Clip(v) => v.duration,
            Self::Gap { duration } => *duration,
        }
    }
}

/// Exact project placement. A sample origin need not land on a video tick.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub enum PictureOrigin {
    /// Origin on the sequence clock.
    Tick(i64),
    /// Origin at an absolute audio-grid sample and rate.
    Sample {
        /// Signed sample position.
        frame: i64,
        /// Positive sample rate.
        rate: u32,
    },
}

impl PictureOrigin {
    fn relative(self, clock: PictureClock, sample: i64, rate: u32) -> Result<i64, Error> {
        let n = match self {
            Self::Tick(t) => {
                return clock
                    .tick(sample, rate)?
                    .checked_sub(t)
                    .ok_or(Error::Overflow);
            }
            Self::Sample { frame, rate: base } => {
                if base == 0 || rate == 0 || clock.num == 0 || clock.den == 0 {
                    return Err(invalid());
                }
                let diff =
                    i128::from(sample) * i128::from(base) - i128::from(frame) * i128::from(rate);
                let num = diff
                    .checked_mul(i128::from(clock.den))
                    .ok_or(Error::Overflow)?;
                num.div_euclid(i128::from(base) * i128::from(rate) * i128::from(clock.num))
            }
        };
        i64::try_from(n).map_err(|_| Error::Overflow)
    }
    /// First sample whose presentation time has reached a relative tick.
    ///
    /// # Errors
    /// Invalid clock or unrepresentable time.
    pub fn first_sample(self, clock: PictureClock, tick: i64, rate: u32) -> Result<i64, Error> {
        if rate == 0 || clock.num == 0 || clock.den == 0 {
            return Err(invalid());
        }
        let (n, d) = match self {
            Self::Tick(t) => (
                (i128::from(t) + i128::from(tick)) * i128::from(clock.num),
                i128::from(clock.den),
            ),
            Self::Sample { frame, rate: base } => {
                if base == 0 {
                    return Err(invalid());
                }
                let a = i128::from(frame) * i128::from(clock.den);
                let b = i128::from(tick) * i128::from(clock.num) * i128::from(base);
                (
                    a.checked_add(b).ok_or(Error::Overflow)?,
                    i128::from(base) * i128::from(clock.den),
                )
            }
        };
        let num = n.checked_mul(i128::from(rate)).ok_or(Error::Overflow)?;
        let ceil = num.div_euclid(d) + i128::from(num.rem_euclid(d) != 0);
        i64::try_from(ceil).map_err(|_| Error::Overflow)
    }
}

/// The only project-owned picture lane; music placements do not follow it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PictureEditV1 {
    /// CFR frame duration or the timebase of a single VFR stream.
    pub sequence_clock: PictureClock,
    /// Signed position of the first item on the project grid.
    pub origin: PictureOrigin,
    /// Playback order, preserving repeated cuts of the same digest.
    pub items: Vec<PictureItem>,
}

/// The required frame and its exact owning cut.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PictureTarget {
    /// Never merge two cuts solely because their source digest matches.
    pub item: usize,
    /// Verified source pin.
    pub digest: ContentDigest,
    /// Video stream ordinal.
    pub stream_id: u32,
    /// Tick size.
    pub clock: PictureClock,
    /// Current media tick derived from the audio master.
    pub source_tick: i64,
    /// Required interval in source ticks.
    pub interval: PtsInterval,
}

impl PictureEditV1 {
    /// Stable edition identity for decode and analysis jobs.
    ///
    /// # Errors
    /// The edition could not be serialized.
    pub fn identity(&self) -> Result<ContentDigest, Error> {
        let bytes = serde_json::to_vec(&("picture/v1", self)).map_err(|_| invalid())?;
        Ok(ContentDigest::sha256(&bytes))
    }
    pub(crate) fn validate(&self, p: &Project) -> Result<(), Error> {
        self.sequence_clock.tick(0, 1)?;
        if self.items.is_empty() {
            return Err(invalid());
        }
        let mut at = 0_i64;
        for item in &self.items {
            if item.duration() <= 0 {
                return Err(invalid());
            }
            if let PictureItem::Clip(r) = item {
                r.validate(p, self.sequence_clock, self.items.len() == 1)?;
            }
            at = at.checked_add(item.duration()).ok_or(Error::Overflow)?;
        }
        match self.origin {
            PictureOrigin::Tick(t) => {
                t.checked_add(at).ok_or(Error::Overflow)?;
            }
            PictureOrigin::Sample { rate, .. } => {
                self.origin.first_sample(self.sequence_clock, at, rate)?;
            }
        }
        Ok(())
    }
    /// Resolve a sample against the authored edition. None means clear the
    /// display, including gaps, uncovered VFR time and the exact final end.
    ///
    /// # Errors
    /// Invalid timebase or overflow.
    pub fn target(&self, sample: i64, rate: u32) -> Result<Option<PictureTarget>, Error> {
        let tick = self.origin.relative(self.sequence_clock, sample, rate)?;
        let mut cursor = 0_i64;
        for (item, entry) in self.items.iter().enumerate() {
            let end = cursor
                .checked_add(entry.duration())
                .ok_or(Error::Overflow)?;
            if (cursor..end).contains(&tick) {
                let PictureItem::Clip(r) = entry else {
                    return Ok(None);
                };
                let src = r
                    .source_in
                    .checked_add(tick - cursor)
                    .ok_or(Error::Overflow)?;
                return Ok(r.frame(src).map(|interval| PictureTarget {
                    item,
                    digest: r.asset_digest,
                    stream_id: r.stream_id,
                    clock: self.sequence_clock,
                    source_tick: src,
                    interval,
                }));
            }
            cursor = end;
        }
        Ok(None)
    }
}

/// A read-only comparison at a specific revision. Dropping it cancels.
#[derive(Debug, Clone)]
pub struct PictureReview {
    project: ProjectId,
    revision: ProjectRevision,
    old: Option<PictureEditV1>,
    next: Option<PictureEditV1>,
}
impl PictureReview {
    /// Validate an edition, or preview clearing the picture lane.
    ///
    /// # Errors
    /// Missing approved media, inconsistent metadata or unchanged edition.
    pub fn prepare(c: &ProjectController, next: Option<PictureEditV1>) -> Result<Self, Error> {
        let p = c.live();
        let this = Self {
            project: p.project_id,
            revision: c.live_revision(),
            old: p.picture.clone(),
            next,
        };
        this.validate(p)?;
        Ok(this)
    }
    /// Full before and after values, without side effects.
    #[must_use]
    pub fn editions(&self) -> (Option<&PictureEditV1>, Option<&PictureEditV1>) {
        (self.old.as_ref(), self.next.as_ref())
    }
    /// One accepted revision and one undo; no movement of music clips.
    ///
    /// # Errors
    /// Project, media, prior edition or revision drifted.
    pub fn accept(&self, c: &mut ProjectController) -> Result<ProjectRevision, Error> {
        c.apply(Command {
            expected_revision: self.revision,
            op: ApplyReview(self),
        })
    }
    fn validate(&self, p: &Project) -> Result<(), Error> {
        if self.project != p.project_id || p.picture != self.old || self.next == self.old {
            return Err(invalid());
        }
        if let Some(v) = &self.next {
            v.validate(p)?;
        }
        Ok(())
    }
}
struct ApplyReview<'a>(&'a PictureReview);
impl Operation for ApplyReview<'_> {
    fn validate(&self, project: &Project) -> Result<(), Error> {
        self.0.validate(project)
    }
    fn apply(&self, p: &mut Project, _: &mut dyn IdGenerator) -> Result<(), Error> {
        p.picture.clone_from(&self.0.next);
        Ok(())
    }
}
