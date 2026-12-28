//! Opaque non-RT ownership of controller gestures and their held writers.
//! A target ID or a matching revision is correlation, not owner identity.

use std::{collections::BTreeMap, sync::Arc};

use ruviform_media_core::EngineFrame;
use synvelis_player::routing_engine::DeviceReservationClock;
use synvelis_project::{
    BeatPoint, ControlOwner, Error, ParameterTargetId, Project, ProjectRevision,
};

use super::{
    AutomationMode, ControlSession, GestureEnd, PlaybackStatus, WriterCloseReason, WriterState,
};

/// A waiting pickup has no lease. Remember intervening changes even if a
/// user restores the same mode or cancels a UI touch between input polls.
#[derive(Debug, Default)]
pub(super) struct PickupGenerations {
    latest: u64,
    clock: Option<DeviceReservationClock>,
    reset: PickupBoundary,
    targets: BTreeMap<ParameterTargetId, PickupBoundary>,
}

#[derive(Clone, Copy, Debug, Default)]
struct PickupBoundary {
    generation: u64,
    watermark: Option<EngineFrame>,
}

impl PickupGenerations {
    fn next(&mut self) -> PickupBoundary {
        self.latest = self.latest.saturating_add(1);
        PickupBoundary {
            generation: self.latest,
            watermark: self
                .clock
                .as_ref()
                .and_then(DeviceReservationClock::observe),
        }
    }

    fn current(&self, target: ParameterTargetId) -> PickupBoundary {
        self.targets.get(&target).copied().unwrap_or(self.reset)
    }

    pub(super) fn invalidate(&mut self, target: ParameterTargetId) {
        let boundary = self.next();
        self.targets.insert(target, boundary);
    }

    pub(super) fn invalidate_all(&mut self) {
        self.reset = self.next();
        self.targets.clear();
    }
}

/// An opaque lease minted by the current control session. A stale or
/// foreign lease cannot update, end or retire a replacement writer.
#[derive(Debug)]
pub struct ControllerGestureLease {
    target: ParameterTargetId,
    identity: Arc<()>,
}

impl ControllerGestureLease {
    /// The fixed semantic target; never follows UI selection.
    #[must_use]
    pub const fn target(&self) -> ParameterTargetId {
        self.target
    }
}

/// Typed refusal at the private application/controller writer boundary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ControllerGestureError {
    /// Another active gesture or controller-owned held writer owns this target.
    Busy,
    /// This owner no longer owns a gesture or held value in this session.
    Retired,
    /// The existing project/control writer rejected the operation.
    Project(Error),
}

impl From<Error> for ControllerGestureError {
    fn from(error: Error) -> Self {
        Self::Project(error)
    }
}

impl ControlSession {
    /// Bind the input stream's read-only counter when its first grant opens.
    /// Only the non-RT control owner records retirement boundaries.
    pub fn bind_controller_device_clock(&mut self, clock: DeviceReservationClock) {
        self.pickup_generations.clock = Some(clock);
        self.pickup_generations.invalidate_all();
    }

    /// A queued device event at or before the latest ownership change is
    /// ambiguous even if the playhead, mode or target has since returned to
    /// its old value. A missing observation never establishes permission.
    #[must_use]
    pub fn controller_input_after_boundary(
        &self,
        target: ParameterTargetId,
        frame: EngineFrame,
    ) -> bool {
        let boundary = self.pickup_generations.current(target);
        boundary.generation != u64::MAX
            && self.transport_generation().is_some()
            && boundary.watermark.is_some_and(|watermark| {
                frame.same_epoch(watermark) && frame.frame() > watermark.frame()
            })
    }

    /// Invalidation marker for pending input and pickup intervals on this
    /// target. Equality is meaningful only within the same loaded session.
    /// A match does not grant write access. Exhaustion disables pickup.
    #[must_use]
    pub fn controller_pickup_generation(&self, target: ParameterTargetId) -> Option<u64> {
        let current = self.pickup_generations.current(target).generation;
        (current != u64::MAX).then_some(current)
    }

    /// Whether this exact lease still owns active or held runtime state.
    /// Equal target/revision/arm/epoch alone never establish ownership.
    #[must_use]
    pub fn owns_controller_gesture(&self, lease: &ControllerGestureLease) -> bool {
        self.controller_owners
            .get(&lease.target)
            .is_some_and(|identity| Arc::ptr_eq(identity, &lease.identity))
            && self.writer_state(lease.target) != WriterState::Idle
    }

    /// Whether this target is free of an active gesture or an external
    /// held owner. This is only an ownership observation; admission still
    /// checks the current Project, mapping and clock in its caller.
    #[must_use]
    pub fn controller_gesture_available(&self, target: ParameterTargetId) -> bool {
        !self.gestures.contains_key(&target)
            && (!self.controller_owners.contains_key(&target)
                || self.writer_state(target) == WriterState::Idle)
    }

    /// Begins the existing manual gesture under an exclusive external owner.
    /// The caller has already verified endpoint, mapping, pickup and clock.
    /// A regular UI gesture has priority; another controller cannot take
    /// over an active or held writer. An ordinary system/GUI held reference
    /// is still a valid start value for a new admitted manual gesture.
    ///
    /// # Errors
    /// Busy target, or the existing gesture/target validation error.
    pub fn controller_gesture_begin(
        &mut self,
        project: &Project,
        target: ParameterTargetId,
        at: BeatPoint,
        revision: ProjectRevision,
    ) -> Result<ControllerGestureLease, ControllerGestureError> {
        self.prune_controller_owners();
        if self.gestures.contains_key(&target) || self.controller_owners.contains_key(&target) {
            return Err(ControllerGestureError::Busy);
        }
        self.gesture_begin_inner(project, target, at, revision)?;
        // Retouch seeded the old held reference. After takeover only
        // the active gesture owns that manual value, not the old latch.
        self.latch_held.remove(&target);
        let identity = Arc::new(());
        self.controller_owners.insert(target, Arc::clone(&identity));
        Ok(ControllerGestureLease { target, identity })
    }

    /// Retouches a held/returning value from the same qualified owner.
    /// Never fabricates a new owner from a target ID.
    ///
    /// # Errors
    /// Retired owner, already active gesture, or target validation.
    pub fn controller_gesture_resume(
        &mut self,
        project: &Project,
        lease: &ControllerGestureLease,
        at: BeatPoint,
        revision: ProjectRevision,
    ) -> Result<(), ControllerGestureError> {
        if !self.owns_controller_gesture(lease) {
            return Err(ControllerGestureError::Retired);
        }
        if self.gestures.contains_key(&lease.target) {
            return Err(ControllerGestureError::Busy);
        }
        self.gesture_begin_inner(project, lease.target, at, revision)?;
        self.latch_held.remove(&lease.target);
        Ok(())
    }

    /// Adds one already qualified manual reference point. This is the
    /// same point-recording path as UI gestures, not a second writer.
    ///
    /// # Errors
    /// Retired lease, no active gesture, or invalid point value.
    pub fn controller_gesture_update(
        &mut self,
        lease: &ControllerGestureLease,
        at: BeatPoint,
        value: f64,
    ) -> Result<(), ControllerGestureError> {
        if !self.owns_controller_gesture(lease) {
            return Err(ControllerGestureError::Retired);
        }
        self.gesture_update_inner(lease.target, at, value)?;
        Ok(())
    }

    /// Ends without fabricating another value point. Off-mode persistence
    /// belongs to the ordinary project session gesture-commit bridge.
    ///
    /// # Errors
    /// Retired owner or existing gesture/record writer rejection.
    pub(crate) fn end_owned_controller_gesture(
        &mut self,
        project: &Project,
        lease: &ControllerGestureLease,
    ) -> Result<GestureEnd, ControllerGestureError> {
        if !self.owns_controller_gesture(lease) {
            return Err(ControllerGestureError::Retired);
        }
        // A competing mapping may have waited throughout this group
        // without a poll ever observing the writer.
        self.pickup_generations.invalidate(lease.target);
        let result = self.gesture_end_inner(project, lease.target);
        if result.is_err() {
            self.close_target_runtime(lease.target, WriterCloseReason::ControllerAuthorityChanged);
        } else {
            self.prune_controller_owners();
        }
        result.map_err(ControllerGestureError::Project)
    }

    /// Cancels/retire only this controller's exact active or held writer
    /// on authority loss. Committed recording points, project history,
    /// other targets and newer UI gestures are not touched.
    #[must_use]
    pub fn retire_controller_gesture(&mut self, lease: &ControllerGestureLease) -> bool {
        if !self.owns_controller_gesture(lease) {
            return false;
        }
        self.pickup_generations.invalidate(lease.target);
        self.close_target_runtime(lease.target, WriterCloseReason::ControllerAuthorityChanged);
        true
    }

    /// Only a successful, exact stopped internal Off base edit by this
    /// path can preserve another in-flight stopped internal Off preview.
    /// The App still has to revalidate its current mapping row and grant
    /// against the advanced revision before using the retained lease.
    pub(crate) fn note_stopped_controller_base_applied(
        &mut self,
        project: &Project,
        edited: ParameterTargetId,
    ) {
        if self.playback.status != PlaybackStatus::Stopped || self.recording.is_some() {
            self.note_project_changed(project);
            return;
        }
        let retired: Vec<_> = self
            .controller_owners
            .keys()
            .copied()
            .filter(|target| {
                *target == edited
                    || self.mode(*target) != AutomationMode::Off
                    || !self.gestures.contains_key(target)
                    || !project.control.targets.get(target).is_some_and(|row| {
                        !matches!(row.owner, ControlOwner::Processor(_)) && row.capability.is_none()
                    })
            })
            .collect();
        for target in retired {
            self.close_target_runtime(target, WriterCloseReason::ControllerAuthorityChanged);
        }
    }

    pub(super) fn require_ui_gesture_owner(&self, target: ParameterTargetId) -> Result<(), Error> {
        if self.controller_owners.contains_key(&target) && self.gestures.contains_key(&target) {
            return Err(Error::Validation(format!(
                "controller owns active gesture {target}"
            )));
        }
        Ok(())
    }

    pub(super) fn prune_controller_owners(&mut self) {
        let (gestures, manual, latch, returns) = (
            &self.gestures,
            &self.manual_overrides,
            &self.latch_held,
            &self.touch_returns,
        );
        self.controller_owners.retain(|target, _| {
            gestures.contains_key(target)
                || manual.contains_key(target)
                || latch.contains_key(target)
                || returns.contains_key(target)
        });
    }

    pub(super) fn close_controller_owners(&mut self) {
        self.pickup_generations.invalidate_all();
        while let Some(target) = self.controller_owners.keys().next().copied() {
            self.close_target_runtime(target, WriterCloseReason::ControllerAuthorityChanged);
        }
    }
}
