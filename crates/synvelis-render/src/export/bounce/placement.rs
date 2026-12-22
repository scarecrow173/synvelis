//! Target-bound preparation for an explicit copy, without publication or adoption.

use std::{collections::BTreeSet, path::Path};

use synvelis_project::{
    ClipExtent, ClipPlacement, LaneId, MediaDuration, MediaTimeValue, ProjectController,
    TimeAnchor, controller::ProjectBaselineIdentity,
};

use super::{BounceRequest, SealedBounceAudio, seal_bus_bounce};
use crate::{ExportJob, RenderSnapshot, export::stems::StemError};

/// Destination in absolute engine frames at the explicitly requested render rate.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BounceDestination {
    /// Explicit project lane. Never inferred from a UI selection.
    pub lane: LaneId,
    /// Timeline anchor in signed frames, independent of the rendered source range.
    pub anchor_frame: i64,
}

/// Why the non-mutating copy preparation did not produce a receipt.
#[derive(Debug)]
pub enum BounceCopyError {
    /// Another project/revision was selected or the controller baseline changed.
    StaleProject,
    /// The lane is missing, non-audio, or has no track strip.
    InvalidLane,
    /// The destination track contributes to the rendered source bus.
    SourceLane,
    /// The selected bus is missing or is the master, not a bounce source.
    InvalidBus,
    /// The requested anchor plus duration cannot be represented exactly.
    InvalidRange,
    /// Failure of the existing exact tap and WAV verification.
    Render(StemError),
}

/// One verified render paired with the destination explicitly selected before rendering.
/// This pins neither a writable bundle nor a published asset.
pub struct PreparedBounceCopy {
    baseline: ProjectBaselineIdentity,
    destination: BounceDestination,
    placement: ClipPlacement,
    audio: SealedBounceAudio,
}

impl PreparedBounceCopy {
    /// Selected destination (not an authorization to edit it).
    #[must_use]
    pub const fn destination(&self) -> BounceDestination {
        self.destination
    }

    /// Exact absolute anchor and extent, derived from the original engine rate.
    #[must_use]
    pub const fn placement(&self) -> ClipPlacement {
        self.placement
    }

    /// Verified bus output, with distinct recipe, WAV and PCM digests.
    #[must_use]
    pub const fn audio(&self) -> &SealedBounceAudio {
        &self.audio
    }

    /// Whether this is the same loaded controller, even after edits or save.
    /// Not a revision check, authority to commit, or evidence about disk contents.
    #[must_use]
    pub fn same_baseline(&self, controller: &ProjectController) -> bool {
        self.baseline.matches(controller)
    }

    /// Check the live project identity and revision before showing an actionable preview.
    /// Does not attest to current on-disk media, publish a blob or commit an edit.
    #[must_use]
    pub fn is_current(&self, controller: &ProjectController) -> bool {
        self.baseline.matches(controller)
            && controller.live_revision() == self.audio.evidence().snapshot.live_revision
            && controller.live().project_id == self.audio.evidence().project
    }
}

/// Prepare one copy from the selected project's post-fader bus, not its master.
/// Empty audio-capable lanes are supported. A lane containing MIDI, or any lane
/// whose track feeds the selected bus through an enabled route, is refused.
/// Uses only the caller's authorized read-side media root; no project mutation,
/// destination file or new history entry. Non-realtime.
///
/// # Errors
/// Returns a typed rejection for an unsuitable target, stale basis, unrepresentable
/// placement or failure of the exact sequential render and independent PCM check.
pub fn prepare_bus_bounce_copy(
    controller: &ProjectController,
    media_root: &Path,
    source: BounceRequest,
    destination: BounceDestination,
    job: &ExportJob,
) -> Result<PreparedBounceCopy, BounceCopyError> {
    prepare_copy(
        controller,
        media_root,
        source,
        destination,
        job,
        |snapshot| seal_bus_bounce(snapshot, source, job),
    )
}

/// Restore first-party `OnePole` settings from the selected project store before
/// preparing the same non-mutating destination-bound bounce. No live instance
/// or physical device is consulted. Other processors refuse this path.
///
/// # Errors
/// Refuses mismatched or unmeasured state, an unsaved revision, and any of the
/// destination, source or render errors of [`prepare_bus_bounce_copy`].
pub fn prepare_bus_bounce_copy_with_onepole<S: synvelis_project::PluginStateStore>(
    controller: &ProjectController,
    media_root: &Path,
    source: BounceRequest,
    destination: BounceDestination,
    job: &ExportJob,
    store: S,
) -> Result<PreparedBounceCopy, BounceCopyError> {
    prepare_copy(
        controller,
        media_root,
        source,
        destination,
        job,
        |snapshot| {
            let (host, projection) = super::onepole::restore(controller, store, source)?;
            super::seal(snapshot, source, job, Some((host, projection)))
        },
    )
}

fn prepare_copy(
    controller: &ProjectController,
    media_root: &Path,
    source: BounceRequest,
    destination: BounceDestination,
    job: &ExportJob,
    seal: impl FnOnce(&RenderSnapshot) -> Result<SealedBounceAudio, StemError>,
) -> Result<PreparedBounceCopy, BounceCopyError> {
    let project = controller.live();
    if project.project_id != source.project || controller.live_revision() != source.revision {
        return Err(BounceCopyError::StaleProject);
    }
    if job.cancel.is_cancelled() {
        return Err(BounceCopyError::Render(StemError::Cancelled("preflight")));
    }
    let lane = project
        .lanes
        .get(&destination.lane)
        .ok_or(BounceCopyError::InvalidLane)?;
    let strip = project
        .routing
        .strip_of_track(lane.track_id)
        .ok_or(BounceCopyError::InvalidLane)?;
    if !project
        .tracks
        .get(&lane.track_id)
        .is_some_and(|track| track.lane_ids.contains(&lane.id))
        || !lane.clip_ids.iter().all(|id| {
            project.clips.get(id).is_some_and(|clip| {
                clip.lane_id == lane.id && project.sources.contains_key(&clip.source_id)
            })
        })
    {
        return Err(BounceCopyError::InvalidLane);
    }
    let bus = project
        .routing
        .buses
        .get(&source.bus)
        .filter(|bus| bus.kind != synvelis_project::BusKind::Master)
        .ok_or(BounceCopyError::InvalidBus)?;
    let edges = project.routing.enabled_strip_edges();
    let mut todo = vec![strip.id];
    let mut seen = BTreeSet::new();
    while let Some(current) = todo.pop() {
        if current == bus.strip {
            return Err(BounceCopyError::SourceLane);
        }
        if seen.insert(current)
            && let Some(next) = edges.get(&current)
        {
            todo.extend(next.iter().copied());
        }
    }
    let frames = source
        .range
        .end
        .checked_sub(source.range.start)
        .and_then(|v| i64::try_from(v).ok())
        .filter(|v| *v > 0)
        .ok_or(BounceCopyError::InvalidRange)?;
    destination
        .anchor_frame
        .checked_add(frames)
        .ok_or(BounceCopyError::InvalidRange)?;
    let placement = ClipPlacement {
        anchor: TimeAnchor::Absolute(
            MediaTimeValue::new(destination.anchor_frame, 1, source.sample_rate)
                .map_err(|_| BounceCopyError::InvalidRange)?,
        ),
        extent: ClipExtent::Absolute(
            MediaDuration::new(frames, 1, source.sample_rate)
                .map_err(|_| BounceCopyError::InvalidRange)?,
        ),
    };
    let snapshot = RenderSnapshot::freeze(controller, media_root);
    let audio = seal(&snapshot).map_err(BounceCopyError::Render)?;
    Ok(PreparedBounceCopy {
        baseline: controller.baseline_identity(),
        destination,
        placement,
        audio,
    })
}
