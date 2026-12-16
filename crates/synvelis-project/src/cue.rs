//! Project-owned markers. Previews never live in the project; acceptance
//! validates the source pin and revision, then commits one undo entry.
use crate::{
    Command, Error, IdGenerator, MusicalTick, Operation, Project, ProjectController,
    ProjectRevision, SourceId, SourceRange, SourceState, id::CueId, routing::is_issuable_raw,
    tempo::TickTimeMapping,
};
use serde::{Deserialize, Serialize};
use std::ops::Range;

/// A marker remains attached either to the source-independent clock or beats.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum CueAnchor {
    /// Signed timeline sample at a fixed rate.
    Absolute {
        /// Signed position; pre-roll is allowed.
        frame: i64,
        /// Sample rate of the authored position.
        rate: u32,
    },
    /// Tick on this project's current grid.
    Musical {
        /// Tick position.
        tick: i64,
        /// Grid identity. An explicit PPQN edit reprojects both endpoints.
        ppqn: u32,
    },
}

/// An authored instant or half-open interval.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum CueExtent {
    /// A marker with no duration.
    Point,
    /// The exclusive end in the same coordinates as the anchor.
    Range(CueAnchor),
}

/// Accepted provenance is historical. Later source edits do not rewrite it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum CueOrigin {
    /// Authored directly.
    Manual,
    /// Explicitly accepted suggestion from one immutable source region.
    Analysis {
        /// Source selected at analysis time.
        source_id: SourceId,
        /// Pin observed when reading the source.
        source_digest: String,
        /// Half-open range in source samples.
        span: SourceRange,
        /// Algorithm and version, e.g. silence/v1.
        algorithm: String,
        /// Project revision at analysis.
        revision: ProjectRevision,
    },
}

/// Stable identity is the key in [`Project::cues`], never a name or index.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CueV1 {
    /// Display text, never a file name.
    pub label: String,
    /// Start or point position.
    pub anchor: CueAnchor,
    /// The exclusive end if this is a range.
    pub extent: CueExtent,
    /// User action or accepted analysis pin.
    pub origin: CueOrigin,
}

/// Read-only view coordinates at the requested sample rate.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub struct ProjectedCue {
    /// Project identity of this cue.
    pub id: CueId,
    /// Timeline coordinate.
    pub start: i64,
    /// Exclusive end, absent for points.
    pub end: Option<i64>,
}

fn invalid(detail: &str) -> Error {
    Error::Validation(detail.to_owned())
}

impl CueAnchor {
    fn project(self, map: &TickTimeMapping, rate: u32) -> Result<i64, Error> {
        match self {
            Self::Absolute { frame, rate: base } if base > 0 => {
                let n = i128::from(frame) * i128::from(rate);
                i64::try_from(n.div_euclid(i128::from(base))).map_err(|_| Error::Overflow)
            }
            Self::Musical { tick, ppqn } if map.ppqn() == ppqn => {
                Ok(map.tick_to_media(MusicalTick::new(tick), 1, rate)?.value())
            }
            _ => Err(invalid(
                "cue timebase is zero or differs from the project grid",
            )),
        }
    }
}

impl CueV1 {
    fn validate(&self, map: &TickTimeMapping) -> Result<(), Error> {
        if let CueOrigin::Analysis {
            source_digest,
            span,
            algorithm,
            ..
        } = &self.origin
            && (source_digest.trim().is_empty() || algorithm.trim().is_empty() || span.is_empty())
        {
            return Err(invalid("incomplete cue analysis provenance"));
        }
        let check = |a: CueAnchor| a.project(map, 48_000);
        check(self.anchor)?;
        if let CueExtent::Range(end) = self.extent {
            check(end)?;
            let ordered = match (self.anchor, end) {
                (
                    CueAnchor::Absolute { frame: s, rate: a },
                    CueAnchor::Absolute { frame: e, rate: b },
                )
                | (
                    CueAnchor::Musical { tick: s, ppqn: a },
                    CueAnchor::Musical { tick: e, ppqn: b },
                ) => a == b && s < e,
                _ => false,
            };
            if !ordered {
                return Err(invalid("cue range must increase on one timebase"));
            }
        }
        Ok(())
    }
}

impl Project {
    pub(crate) fn validate_cues(&self, map: &TickTimeMapping) -> Result<(), Error> {
        for (id, cue) in &self.cues {
            if !is_issuable_raw(id.raw()) {
                return Err(Error::InvalidId(id.to_tagged()));
            }
            cue.validate(map)?;
        }
        Ok(())
    }

    /// Project visible points and intersecting ranges, preserving the full
    /// authored range rather than clipping it to the viewport.
    ///
    /// # Errors
    /// Invalid view, invalid cue, or coordinate overflow.
    pub fn project_cues(&self, rate: u32, visible: Range<i64>) -> Result<Vec<ProjectedCue>, Error> {
        if rate == 0 || visible.is_empty() {
            return Err(invalid("invalid cue viewport"));
        }
        let map = TickTimeMapping::new(&self.tempo_map)?;
        let mut out = Vec::new();
        for (&id, cue) in &self.cues {
            cue.validate(&map)?;
            let start = cue.anchor.project(&map, rate)?;
            let end = match cue.extent {
                CueExtent::Point => None,
                CueExtent::Range(at) => {
                    let n = at.project(&map, rate)?;
                    if n <= start {
                        return Err(invalid("cue collapses at selected rate"));
                    }
                    Some(n)
                }
            };
            if start < visible.end && end.map_or(start >= visible.start, |n| n > visible.start) {
                out.push(ProjectedCue { id, start, end });
            }
        }
        out.sort_unstable_by_key(|p| (p.start, p.id));
        Ok(out)
    }
}

struct InsertCues<'a>(&'a [CueV1]);
impl Operation for InsertCues<'_> {
    fn validate(&self, project: &Project) -> Result<(), Error> {
        if self.0.is_empty() {
            return Err(invalid("no cues selected"));
        }
        let map = TickTimeMapping::new(&project.tempo_map)?;
        for cue in self.0 {
            cue.validate(&map)?;
            if let CueOrigin::Analysis {
                source_id,
                source_digest,
                ..
            } = &cue.origin
                && !project.sources.get(source_id).is_some_and(|s| {
                    s.content_digest == *source_digest
                        && s.state >= SourceState::Verified
                        && project
                            .assets
                            .get(&s.asset_id)
                            .is_some_and(|a| a.digest == *source_digest)
                })
            {
                return Err(invalid("analysis source changed; recompute cues"));
            }
        }
        Ok(())
    }
    fn apply(&self, p: &mut Project, ids: &mut dyn IdGenerator) -> Result<(), Error> {
        for cue in self.0 {
            let id = CueId::new(ids.next());
            if p.cues.insert(id, cue.clone()).is_some() {
                return Err(Error::InvalidId(id.to_tagged()));
            }
        }
        Ok(())
    }
}

impl ProjectController {
    /// Accept one selection as a single revision. Replaying the same command
    /// (for example, a double click) cannot duplicate the selection.
    ///
    /// # Errors
    /// Stale project, input pin drift, invalid coordinates or malformed cue.
    pub fn insert_cues(
        &mut self,
        expected: ProjectRevision,
        selection: &[CueV1],
    ) -> Result<ProjectRevision, Error> {
        for cue in selection {
            if let CueOrigin::Analysis { revision, .. } = &cue.origin
                && *revision != expected
            {
                return Err(Error::StaleRevision {
                    expected: revision.0,
                    actual: expected.0,
                });
            }
        }
        self.apply(Command {
            expected_revision: expected,
            op: InsertCues(selection),
        })
    }
}

/// Edit or remove one existing cue. Editing creates manually authored
/// content; analysis provenance cannot be introduced through this path.
#[derive(Debug, Clone)]
pub struct EditCue {
    /// Stable selection, not an index in the visible list.
    pub id: CueId,
    /// None removes the cue.
    pub replacement: Option<CueV1>,
}
impl Operation for EditCue {
    fn validate(&self, p: &Project) -> Result<(), Error> {
        if !p.cues.contains_key(&self.id) {
            return Err(Error::NotFound(self.id.to_tagged()));
        }
        if let Some(cue) = &self.replacement {
            if cue.origin != CueOrigin::Manual {
                return Err(invalid("use insert_cues to adopt an analysis"));
            }
            cue.validate(&TickTimeMapping::new(&p.tempo_map)?)?;
        }
        Ok(())
    }
    fn apply(&self, p: &mut Project, _: &mut dyn IdGenerator) -> Result<(), Error> {
        match &self.replacement {
            Some(cue) => {
                p.cues.insert(self.id, cue.clone());
            }
            None => {
                p.cues.remove(&self.id);
            }
        }
        Ok(())
    }
}
