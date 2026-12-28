//! The control side of one exact master callback. A proposed CC has no
//! recording position until the matching call actually completes.

use super::{
    AutomationMode, BindingState, ControllerCcSample, ControllerGrantId, ControllerMapping,
    ControllerPlayback, IdleBoundary, LiveAccess, Observations, PlaybackBlock, PlaybackStatus,
    ProjectSession, RollingBoundary, RollingWindow, SampleOutcome, WriterState, check_writer,
};
use crate::SessionRoutingControl;

#[derive(Clone, Copy)]
pub(super) struct RollingPoint {
    pub sample: ControllerCcSample,
    pub value: f64,
}

#[derive(Clone, Copy, Default)]
pub(super) enum RollingWrite {
    #[default]
    Idle,
    Proposed(RollingPoint),
    // None carries an existing writer through this block without
    // inventing an input event or another gesture point.
    Queued(Option<RollingPoint>),
}

impl BindingState {
    pub(super) fn rejected(&self, reason: PlaybackBlock) -> SampleOutcome {
        if self.basis.transport.status == PlaybackStatus::Playing {
            SampleOutcome::Discarded {
                mapping: self.basis.mapping.id,
                reason,
            }
        } else {
            SampleOutcome::Blocked(reason)
        }
    }

    pub(super) fn reconcile(
        &mut self,
        session: &mut ProjectSession,
        access: &LiveAccess<'_>,
        current: Option<&RollingBoundary>,
        window: Option<RollingWindow<'_>>,
    ) -> Result<Option<SampleOutcome>, PlaybackBlock> {
        check_writer(session, self.basis.target.id, self.lease.as_ref())?;
        let mapping = self.basis.mapping.id;
        let advanced = self.basis.transport.status == PlaybackStatus::Playing
            && access
                .clock
                .is_some_and(|clock| clock.now != self.basis.clock.now);
        let pickup = self.basis.transport.pickup_generation;
        if self.basis.transport.status == PlaybackStatus::Playing {
            let boundary = current.ok_or(PlaybackBlock::RollingClockUnproven)?;
            if !boundary.owns(mapping, self.basis.grant, pickup) {
                return Err(PlaybackBlock::StaleAuthority);
            }
            if advanced {
                if !window.is_some_and(|w| w.matches_owner(mapping, self.basis.grant, pickup)) {
                    return Err(PlaybackBlock::RollingClockUnproven);
                }
                self.basis.transport.position = session.control().playback().position;
            }
        }
        if !self.basis.matches(session, access) {
            return Err(PlaybackBlock::StaleAuthority);
        }
        let RollingWrite::Queued(point) = self.rolling else {
            return Ok(None);
        };
        if !advanced {
            return Ok(None);
        }
        let lease = self.lease.as_ref().ok_or(PlaybackBlock::StaleAuthority)?;
        let callback = &current.ok_or(PlaybackBlock::RollingClockUnproven)?.callback;
        let window = window.ok_or(PlaybackBlock::RollingClockUnproven)?;
        let delivered = match point {
            Some(point) => {
                let position = window
                    .resolve(self.basis.revision, mapping, point.sample)
                    .ok_or(PlaybackBlock::RollingClockUnproven)?;
                Some((position, point.value))
            }
            None => None,
        };
        let at = delivered
            .as_ref()
            .map(|(position, _)| position.beat)
            .or_else(|| window.start_beat())
            .ok_or(PlaybackBlock::RollingClockUnproven)?;
        if !session.control_with(|control, project| {
            control.confirm_controller_master(project, lease, callback, at)
        })? {
            return Err(PlaybackBlock::DeliveryUnproven);
        }
        self.rolling = RollingWrite::Idle;
        Ok(delivered.map(|(position, value)| SampleOutcome::Delivered {
            position: Box::new(position),
            value,
        }))
    }

    fn queue(
        &mut self,
        session: &mut ProjectSession,
        access: &LiveAccess<'_>,
        boundary: &RollingBoundary,
        engine: &SessionRoutingControl,
    ) -> Result<Option<SampleOutcome>, PlaybackBlock> {
        let Some(lease) = self.lease.as_ref() else {
            return Ok(None);
        };
        let point = match self.rolling {
            RollingWrite::Queued(Some(_)) => return Ok(None),
            RollingWrite::Idle | RollingWrite::Queued(None) => None,
            RollingWrite::Proposed(point) => Some(point),
        };
        let mapping = self.basis.mapping.id;
        if !self.basis.matches(session, access)
            || !boundary.owns(
                mapping,
                self.basis.grant,
                self.basis.transport.pickup_generation,
            )
        {
            return Err(PlaybackBlock::StaleAuthority);
        }
        let frame = point.map_or(boundary.callback.device_end, |p| p.sample.frame);
        session
            .control_mut()
            .queue_controller_master(lease, point.map(|p| p.value), |reference| {
                engine.queue_controller_master(
                    &boundary.callback,
                    frame,
                    self.basis.target.role,
                    reference,
                )
            })
            .map_err(PlaybackBlock::Master)?;
        self.rolling = RollingWrite::Queued(point);
        Ok(point.map(|p| SampleOutcome::Queued {
            mapping,
            stamp: p.sample.stamp,
            frame,
            value: p.value,
        }))
    }
}

impl ControllerPlayback {
    // The session clock sweeps a completed Touch return without changing
    // pickup generation. Revocation and UI takeover invalidate that marker.
    pub(in crate::controller_input) fn prune_returns(
        &mut self,
        session: &ProjectSession,
        now_ms: u64,
    ) {
        let control = session.control();
        self.bindings.retain(|_, state| {
            let target = state.basis.target.id;
            !(state.basis.transport.mode == AutomationMode::Touch
                && state.lease.is_some()
                && state.idle.boundary(now_ms) == IdleBoundary::Idle
                && control.writer_state(target) == WriterState::Idle
                && control.controller_pickup_generation(target)
                    == state.basis.transport.pickup_generation)
        });
    }

    pub(in crate::controller_input) fn writer_available(
        &self,
        session: &ProjectSession,
        mapping: &ControllerMapping,
        grant: ControllerGrantId,
    ) -> bool {
        let lease = self
            .bindings
            .get(&mapping.id)
            .filter(|state| state.basis.grant == grant)
            .and_then(|state| state.lease.as_ref());
        check_writer(session, mapping.target, lease).is_ok()
    }

    pub(in crate::controller_input) fn queue_rolling(
        &mut self,
        session: &mut ProjectSession,
        access: &LiveAccess<'_>,
        boundary: &RollingBoundary,
        engine: &SessionRoutingControl,
    ) -> Observations {
        let mut outcomes = Vec::new();
        self.bindings.retain(|&mapping, state| {
            if state.basis.transport.status != PlaybackStatus::Playing {
                return true;
            }
            match state.queue(session, access, boundary, engine) {
                Ok(Some(status)) => outcomes.push((mapping, status)),
                Ok(None) => {}
                Err(reason) => {
                    outcomes.push((mapping, state.rejected(reason)));
                    state.retire(session);
                    return false;
                }
            }
            true
        });
        outcomes
    }
}
