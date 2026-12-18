//! Full-length absolute arrangement clips referencing verified SMPTE originals.
//! The normal lane order is shared; source clocks and lowering stay distinct.

use std::{cell::Cell, collections::BTreeSet, num::NonZeroU32};

use serde::{Deserialize, Serialize};

use crate::{
    ClipId, Command, Error, IdGenerator, LaneId, MediaTimeValue, Operation, Project,
    ProjectController, ProjectRevision, SmpteSmfImportId, TrackId,
    routing::is_issuable_raw,
    smf::native_preview::{NativeSmfFrameSpan, NativeSmfPlacement},
};

use super::{SmpteSmfPlacementBasis, SmpteSmfPlacementError, SmpteSmfSourceError};

/// A full-length SMPTE original attached to a normal arrangement lane.
/// The clip's anchor is independent of the original's proposed origin.
/// Native extent is derived from the original division and final tick.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SmpteSmfClip {
    /// Stable clip identity, in the same space as other lane clips.
    pub id: ClipId,
    /// The owning lane. Its clip order contains `id` exactly once.
    pub lane_id: LaneId,
    /// The registered, synchronous SMPTE original; not a PPQN/media source.
    pub import_id: SmpteSmfImportId,
    /// Authored absolute project position; never a musical tick.
    pub absolute_origin: MediaTimeValue,
}

impl SmpteSmfClip {
    /// Resolve exact geometry from saved metadata, without reading the blob.
    /// A player or a writer must additionally verify the original bytes.
    ///
    /// # Errors
    /// A missing original reference or invalid native metadata.
    pub fn placement(self, project: &Project) -> Result<NativeSmfPlacement, Error> {
        let source = project
            .smpte_smf_imports
            .get(&self.import_id)
            .ok_or_else(|| Error::NotFound(format!("SMPTE SMF {}", self.import_id)))?;
        source
            .placement_at(self.absolute_origin)
            .map_err(|e| Error::Validation(format!("SMPTE clip {}: {e}", self.id)))
    }
}

/// The explicit current source, destination lane and absolute anchor to apply.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SmpteSmfClipIntent {
    /// Source observation and project revision; App binds its loaded owner too.
    pub basis: SmpteSmfPlacementBasis,
    /// Track observed by the caller for the destination.
    pub track_id: TrackId,
    /// Lane to attach the new clip to.
    pub lane_id: LaneId,
    /// Independent absolute clip anchor.
    pub absolute_origin: MediaTimeValue,
}

/// One applied arrangement edit; does not promise playback or durability.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SmpteSmfClipReceipt {
    /// The single new clip.
    pub clip: SmpteSmfClip,
    /// Committed in-memory revision (one undo step).
    pub revision: ProjectRevision,
    /// Exact geometry on the requested frame grid.
    pub frame_span: NativeSmfFrameSpan,
}

/// Verify the selected source and endpoints, then attach one full-length
/// absolute clip. The owning caller reads `read_back` from the bundle.
/// No MIDI scheduling, raw-file writes, PPQN conversion, or saving occurs.
///
/// # Errors
/// The source basis or lane changed, an identical clip is already in that
/// lane, original verification failed, or the grid/ID cannot represent it.
///
/// # Panics
/// Never for a successful command: the private operation always returns its
/// allocated clip identity before the controller advances.
pub fn place_smpte_smf_clip(
    controller: &mut ProjectController,
    intent: SmpteSmfClipIntent,
    read_back: &[u8],
    rate: NonZeroU32,
) -> Result<SmpteSmfClipReceipt, SmpteSmfPlacementError> {
    let source = intent
        .basis
        .current_source(controller)
        .map_err(SmpteSmfPlacementError::Project)?;
    let asset =
        controller
            .live()
            .assets
            .get(&source.asset_id())
            .ok_or(SmpteSmfPlacementError::Source(
                SmpteSmfSourceError::AssetMismatch,
            ))?;
    source
        .verify_asset(asset)
        .map_err(SmpteSmfPlacementError::Source)?;
    let candidate = source.with_absolute_origin(intent.absolute_origin);
    let placement = candidate
        .verified_placement(read_back)
        .map_err(SmpteSmfPlacementError::Source)?;
    let frame_span = placement
        .frame_span(rate)
        .map_err(SmpteSmfPlacementError::Frame)?;

    let allocated = Cell::new(None);
    let revision = controller
        .apply(Command {
            expected_revision: ProjectRevision(intent.basis.revision),
            op: AddSmpteSmfClip {
                intent,
                allocated: &allocated,
            },
        })
        .map_err(SmpteSmfPlacementError::Project)?;
    Ok(SmpteSmfClipReceipt {
        clip: allocated
            .into_inner()
            .expect("successful SMPTE clip insertion returns its identity"),
        revision,
        frame_span,
    })
}

struct AddSmpteSmfClip<'a> {
    intent: SmpteSmfClipIntent,
    allocated: &'a Cell<Option<SmpteSmfClip>>,
}

impl Operation for AddSmpteSmfClip<'_> {
    fn validate(&self, project: &Project) -> Result<(), Error> {
        let lane = project
            .lanes
            .get(&self.intent.lane_id)
            .ok_or_else(|| Error::NotFound(format!("lane {}", self.intent.lane_id)))?;
        if lane.id != self.intent.lane_id || lane.track_id != self.intent.track_id {
            return Err(Error::WrongOwner(format!(
                "SMPTE clip destination {}",
                lane.id
            )));
        }
        for id in &lane.clip_ids {
            if project.smpte_smf_clips.get(id).is_some_and(|clip| {
                clip.import_id == self.intent.basis.import_id
                    && clip.absolute_origin.eq_time(&self.intent.absolute_origin)
            }) {
                return Err(Error::Validation(
                    "identical SMPTE clip already occupies this lane".into(),
                ));
            }
        }
        Ok(())
    }

    fn apply(&self, project: &mut Project, ids: &mut dyn IdGenerator) -> Result<(), Error> {
        let raw = ids.peek();
        if !is_issuable_raw(raw) || !raw.checked_add(1).is_some_and(is_issuable_raw) {
            return Err(Error::Overflow);
        }
        let id = ClipId::new(raw);
        if project.clips.contains_key(&id) || project.smpte_smf_clips.contains_key(&id) {
            return Err(Error::Validation(format!(
                "cannot allocate SMPTE clip {id}"
            )));
        }
        let lane = project
            .lanes
            .get_mut(&self.intent.lane_id)
            .ok_or_else(|| Error::NotFound(format!("lane {}", self.intent.lane_id)))?;
        let clip = SmpteSmfClip {
            id: ClipId::new(ids.next()),
            lane_id: self.intent.lane_id,
            import_id: self.intent.basis.import_id,
            absolute_origin: self.intent.absolute_origin,
        };
        lane.clip_ids.push(clip.id);
        project.smpte_smf_clips.insert(clip.id, clip);
        self.allocated.set(Some(clip));
        Ok(())
    }
}

pub(crate) fn validate_smpte_smf_clips(project: &Project) -> Result<(), Error> {
    if project.smpte_smf_clips.is_empty() {
        return Ok(());
    }
    let mut observed = BTreeSet::new();
    for (lane_id, lane) in &project.lanes {
        for clip_id in &lane.clip_ids {
            if let Some(clip) = project.smpte_smf_clips.get(clip_id)
                && (clip.lane_id != *lane_id || lane.id != *lane_id || !observed.insert(*clip_id))
            {
                return Err(Error::WrongOwner(format!(
                    "SMPTE clip {clip_id} lane order"
                )));
            }
        }
    }
    for (id, clip) in &project.smpte_smf_clips {
        if !is_issuable_raw(id.raw()) || clip.id != *id || project.clips.contains_key(id) {
            return Err(Error::Validation(format!(
                "invalid SMPTE clip identity {id}"
            )));
        }
        if !observed.contains(id) {
            return Err(Error::WrongOwner(format!(
                "SMPTE clip {id} is absent from its lane order"
            )));
        }
        clip.placement(project)?;
    }
    Ok(())
}
