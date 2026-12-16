//! SMPTE day-label spotting of an existing media clip. Parsing and label
//! generation belong to Ruviform, ownership and acceptance to the project.
use crate::{
    Clip, ClipId, Command, Error, MediaTimeValue, Operation, ProjectController, ProjectId,
    ProjectOp, ProjectRevision, Source, SourceId, TimeAnchor,
};
use ruviform_media_core::{DayTimecode, FrameRate, MediaTime, Timecode};

/// Handling of a tested, explicit frame-to-sample remainder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpotQuantize {
    /// Reject nonintegral sample positions.
    Exact,
    /// Round toward negative infinity including in pre-roll.
    Floor,
}

/// Explicit input. No midnight inference or musical grid snapping.
#[derive(Debug, Clone, Copy)]
pub struct SpotIntent<'a> {
    /// Live revision used to resolve this clip.
    pub revision: ProjectRevision,
    /// Existing clip to move.
    pub clip: ClipId,
    /// Expected current media source.
    pub source: SourceId,
    /// HH:MM:SS:FF or HH:MM:SS;FF at the selected rate.
    pub tc: &'a str,
    /// Exactly 24/25/30 NDF or 30000/1001 DF.
    pub rate: FrameRate,
    /// Label mode, independent of audio sample rate.
    pub drop: bool,
    /// Signed number of label cycles relative to the origin day.
    pub day_delta: i64,
    /// Timecode corresponding to timeline zero.
    pub origin_tc: &'a str,
    /// Signed nudge on the video frame grid, applied before sample conversion.
    pub nudge_frames: i64,
    /// Timeline sample rate for the new absolute anchor.
    pub engine_rate: u32,
    /// Explicit sample-grid acceptance policy.
    pub quantize: SpotQuantize,
}

/// Exact projection before the explicit adoption step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpotPosition {
    /// Signed sample number.
    pub sample: i64,
    /// Remainder in units of 1 / denominator samples.
    pub remainder: u32,
    /// Frame rate numerator.
    pub denominator: u32,
    /// Signed label day after nudging.
    pub day_delta: i64,
    /// Reverse-projected timecode of the exact frame (not the floored sample).
    pub label: Timecode,
    /// Number of numbered media frames per label day.
    pub frames_per_day: u32,
}

/// An immutable review tied to the project and media pin at preview time.
#[derive(Debug, Clone)]
pub struct SpotPreview {
    project: ProjectId,
    revision: ProjectRevision,
    clip: Clip,
    source: Source,
    position: SpotPosition,
    anchor: TimeAnchor,
}

fn invalid() -> Error {
    Error::Validation("invalid SMPTE spot or stale media pin".into())
}
impl SpotIntent<'_> {
    /// Compute a signed exact offset and the inverse label, without editing.
    ///
    /// # Errors
    /// Unsupported grid, invalid or missing label, nonintegral Exact target or overflow.
    pub fn position(&self) -> Result<SpotPosition, Error> {
        let n = self.rate.numerator();
        let d = self.rate.denominator();
        if self.engine_rate == 0
            || !matches!(
                (n, d, self.drop),
                (24 | 25 | 30, 1, false) | (30_000, 1001, true)
            )
        {
            return Err(invalid());
        }
        let parse = |s| DayTimecode::parse(s, self.rate, self.drop).map_err(|_| invalid());
        let target = parse(self.tc)?;
        let origin = parse(self.origin_tc)?;
        let day = i128::from(target.frames_in_day());
        // i64 * <= 2592000 (22 bits), * <=1001 (10) * u32 (32).
        // Use checked arithmetic through sample conversion even for extremes.
        let abs = i128::from(self.day_delta) * day
            + i128::from(target.frame_of_day())
            + i128::from(self.nudge_frames);
        let rel = abs - i128::from(origin.frame_of_day());
        let num = rel
            .checked_mul(i128::from(d))
            .and_then(|v| v.checked_mul(i128::from(self.engine_rate)))
            .ok_or(Error::Overflow)?;
        let rem = num.rem_euclid(i128::from(n));
        if self.quantize == SpotQuantize::Exact && rem != 0 {
            return Err(invalid());
        }
        let frame = i64::try_from(abs.rem_euclid(day)).map_err(|_| Error::Overflow)?;
        let t = MediaTime::new(frame, self.rate.frame_duration());
        let label = if self.drop {
            Timecode::from_media_time_drop(t, self.rate)
        } else {
            Timecode::from_media_time(t, self.rate)
        }
        .map_err(|_| invalid())?;
        Ok(SpotPosition {
            sample: i64::try_from(num.div_euclid(i128::from(n))).map_err(|_| Error::Overflow)?,
            remainder: u32::try_from(rem).map_err(|_| Error::Overflow)?,
            denominator: n,
            day_delta: i64::try_from(abs.div_euclid(day)).map_err(|_| Error::Overflow)?,
            label,
            frames_per_day: target.frames_in_day(),
        })
    }
    /// Validate a proposed movement against the current clip and source.
    ///
    /// # Errors
    /// As in [`Self::position`], or stale/missing project input.
    pub fn preview(&self, c: &ProjectController) -> Result<SpotPreview, Error> {
        let project = c.live();
        let clip = project.clips.get(&self.clip).ok_or_else(invalid)?;
        let source = project.sources.get(&self.source).ok_or_else(invalid)?;
        if clip.source_id != self.source || c.live_revision() != self.revision {
            return Err(invalid());
        }
        let position = self.position()?;
        let anchor =
            TimeAnchor::Absolute(MediaTimeValue::new(position.sample, 1, self.engine_rate)?);
        ProjectOp::MoveClip {
            clip_id: self.clip,
            anchor,
        }
        .validate(project)?;
        Ok(SpotPreview {
            project: project.project_id,
            revision: self.revision,
            clip: clip.clone(),
            source: source.clone(),
            position,
            anchor,
        })
    }
}

impl SpotPreview {
    /// Read the exact reviewed projection.
    #[must_use]
    pub const fn position(&self) -> SpotPosition {
        self.position
    }
    /// Move only this clip, preserving extent, source window and tempo map.
    ///
    /// # Errors
    /// The project, revision or input changed; no partial edit.
    pub fn accept(&self, c: &mut ProjectController) -> Result<ProjectRevision, Error> {
        let p = c.live();
        if p.project_id != self.project
            || p.clips.get(&self.clip.id) != Some(&self.clip)
            || p.sources.get(&self.source.id) != Some(&self.source)
        {
            return Err(invalid());
        }
        c.apply(Command {
            expected_revision: self.revision,
            op: ProjectOp::MoveClip {
                clip_id: self.clip.id,
                anchor: self.anchor,
            },
        })
    }
}
