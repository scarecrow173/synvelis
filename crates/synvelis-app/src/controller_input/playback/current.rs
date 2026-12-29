//! The queued item is raw input, never a host write. Only the owner
//! of the live callback can turn it into a gesture at the actual head.
use super::super::rolling::PluginBoundary;
use super::{
    BindingOwner, BindingState, ControllerCcSample, ControllerPlayback, LiveAccess, PlaybackBlock,
    ReadOwner, SampleOutcome, check_writer,
};
use synvelis_player::{
    routing_control::{CurrentControlReference, ScheduledPlanInstallEvidence},
    routing_engine::{MasterReferences, ObservedCallback},
};
use synvelis_project::{
    BeatPoint, ControllerMappingId, ControllerSourceId, ParameterRole, ParameterTargetId,
};
use synvelis_workspace::{AutomationMode, PlaybackStatus, ProjectSession};

pub(in crate::controller_input) struct CurrentBatch {
    pub references: MasterReferences,
    pub plugin: Vec<CurrentControlReference>,
    attempts: Vec<(ControllerMappingId, Attempt)>,
}

enum Attempt {
    Retire(SampleOutcome),
    Pickup(SampleOutcome),
    Manual(ControllerCcSample, f64),
    Continue,
}

impl BindingState {
    fn prepare(
        &mut self,
        session: &mut ProjectSession,
        access: &LiveAccess<'_>,
        head: Option<BeatPoint>,
        now_ms: u64,
        batch: &mut CurrentBatch,
        plugin: Option<&PluginBoundary>,
    ) -> Attempt {
        let mapping = self.basis.mapping.id;
        let target = self.basis.target.id;
        let Some(position) = head.filter(|_| {
            access
                .clock
                .is_some_and(|clock| clock.now == self.basis.clock.now)
                && self.basis.matches(session, access)
                && check_writer(session, target, self.lease.as_ref()).is_ok()
        }) else {
            return Attempt::Retire(SampleOutcome::Discarded { mapping });
        };
        // Only the exclusive RT cursor supplies the musical timestamp.
        self.basis.transport.position = position;
        let attempt = if let Some(cc) = self.queued.take() {
            match self.sample(session, cc.value, now_ms) {
                Ok(SampleOutcome::Previewed { value, .. }) => Attempt::Manual(cc, value),
                Ok(status) => Attempt::Pickup(status),
                Err(reason) => return Attempt::Retire(SampleOutcome::Blocked(reason)),
            }
        } else {
            Attempt::Continue
        };
        if self.lease.is_some() {
            let reference = session.control().manual_reference(target);
            match self.basis.target.role {
                ParameterRole::Fader => batch.references.fader = reference,
                ParameterRole::Pan => batch.references.pan = reference,
                ParameterRole::ProcessorParam => {
                    let Some(binding) = plugin.and_then(|p| p.bindings.get(&target)) else {
                        return Attempt::Retire(SampleOutcome::Discarded { mapping });
                    };
                    if reference.is_some() {
                        let value = match self.reference(session) {
                            Ok(value) => value,
                            Err(reason) => return Attempt::Retire(SampleOutcome::Blocked(reason)),
                        };
                        batch.plugin.push(CurrentControlReference {
                            binding: binding.clone(),
                            reference: value,
                        });
                    }
                }
                _ => return Attempt::Retire(SampleOutcome::Unsupported { mapping }),
            }
        }
        attempt
    }
}

impl ControllerPlayback {
    // A release invalidates every competing pickup, but the verified
    // binding that ended the group retains its own pickup interval.
    pub(in crate::controller_input) fn pickup_origin(
        &self,
        session: &ProjectSession,
        mapping: ControllerMappingId,
        target: ParameterTargetId,
    ) -> Option<u64> {
        let generation = session.control().controller_pickup_generation(target)?;
        if !self.can_write(session, mapping, target) {
            return None;
        }
        match self.bindings.get(&mapping) {
            None => Some(generation),
            Some(state) if state.basis.transport.pickup_generation == Some(generation) => {
                state.pickup_origin
            }
            Some(_) => None,
        }
    }

    fn can_write(
        &self,
        session: &ProjectSession,
        mapping: ControllerMappingId,
        target: ParameterTargetId,
    ) -> bool {
        let lease = self
            .bindings
            .get(&mapping)
            .and_then(|state| state.lease.as_ref());
        check_writer(session, target, lease).is_ok()
    }

    pub(super) fn queue_current(
        &mut self,
        session: &ProjectSession,
        read: &ReadOwner<'_>,
        access: &LiveAccess<'_>,
        basis: BindingOwner,
        sample: ControllerCcSample,
    ) -> SampleOutcome {
        let id = basis.mapping.id;
        let target = &basis.target;
        let Some(window) = read.rolling.active_window() else {
            return SampleOutcome::Blocked(PlaybackBlock::RollingClockUnproven);
        };
        if !self.can_write(session, id, target.id) {
            return SampleOutcome::Blocked(PlaybackBlock::Busy);
        }
        if let Some(position) = window.resolve(read, access, id, sample) {
            return SampleOutcome::Blocked(PlaybackBlock::RollingLate(Box::new(position)));
        }
        if sample.frame == read.clock.now && !window.supports(target) {
            return SampleOutcome::Unsupported { mapping: id };
        }
        if basis.transport.mode == AutomationMode::Off || !window.at_edge(read, access, id, sample)
        {
            return SampleOutcome::Blocked(PlaybackBlock::RollingClockUnproven);
        }
        let state = self
            .bindings
            .entry(id)
            .or_insert_with(|| BindingState::new(basis));
        // Backend order is stable. Collapse a same-frame burst before
        // pickup, gesture_begin or recording sees it.
        state.queued = Some(sample);
        SampleOutcome::Queued {
            mapping: id,
            frame: sample.frame,
        }
    }

    pub(in crate::controller_input) fn prepare_current(
        &mut self,
        session: &mut ProjectSession,
        access: &LiveAccess<'_>,
        head: Option<BeatPoint>,
        now_ms: u64,
        plugin: Option<&PluginBoundary>,
    ) -> CurrentBatch {
        let mut batch = CurrentBatch {
            references: MasterReferences::default(),
            plugin: Vec::new(),
            attempts: Vec::new(),
        };
        let head = head.filter(|_| {
            self.last_ms == Some(now_ms) && self.active_generation == Some(access.active_generation)
        });
        for (&id, state) in &mut self.bindings {
            if state.basis.transport.status == PlaybackStatus::Playing {
                let attempt = state.prepare(session, access, head, now_ms, &mut batch, plugin);
                batch.attempts.push((id, attempt));
            }
        }
        batch
    }

    pub(in crate::controller_input) fn complete_current(
        &mut self,
        session: &mut ProjectSession,
        batch: CurrentBatch,
        observed: Option<&ObservedCallback>,
        plugin_install: Option<&Result<ScheduledPlanInstallEvidence, PlaybackBlock>>,
    ) -> Vec<(ControllerSourceId, SampleOutcome)> {
        let mut reports = Vec::new();
        for (mapping, attempt) in batch.attempts {
            let Some(state) = self.bindings.get_mut(&mapping) else {
                continue;
            };
            let source = state.basis.mapping.source;
            if state.basis.target.role == ParameterRole::ProcessorParam {
                let status = match (plugin_install, &attempt) {
                    (_, Attempt::Retire(reason)) => Some(reason.clone()),
                    (Some(Err(reason)), _) => Some(SampleOutcome::Blocked(reason.clone())),
                    (Some(Ok(install)), Attempt::Manual(cc, _)) => {
                        let Some(reference) = batch
                            .plugin
                            .iter()
                            .find(|r| r.binding.synvelis_target == state.basis.target.id)
                        else {
                            reports.push((source, SampleOutcome::Discarded { mapping }));
                            self.retire_mapping(session, mapping);
                            continue;
                        };
                        Some(SampleOutcome::PluginStaged(Box::new(
                            super::ControllerPluginStage {
                                mapping,
                                stamp: cc.stamp,
                                frame: cc.frame,
                                beat: state.basis.transport.position,
                                value: reference.reference,
                                binding: reference.binding.clone(),
                                install: install.clone(),
                            },
                        )))
                    }
                    (Some(Ok(_)), Attempt::Pickup(status)) => Some(status.clone()),
                    (Some(Ok(_)), Attempt::Continue) => None,
                    (None, _) => Some(SampleOutcome::Discarded { mapping }),
                };
                if let Some(status) = status {
                    reports.push((source, status));
                }
                if let Some(actual) = observed
                    && matches!(plugin_install, Some(Ok(_)))
                    && !matches!(attempt, Attempt::Retire(_))
                {
                    state.basis.clock.now = actual.device_end;
                } else {
                    self.retire_mapping(session, mapping);
                }
                continue;
            }
            let (actual, attempt) = match (observed, attempt) {
                (_, Attempt::Retire(reason)) => {
                    reports.push((source, reason));
                    self.retire_mapping(session, mapping);
                    continue;
                }
                (None, _) => {
                    reports.push((source, SampleOutcome::Discarded { mapping }));
                    self.retire_mapping(session, mapping);
                    continue;
                }
                (Some(actual), attempt) => (actual, attempt),
            };
            state.basis.clock.now = actual.device_end;
            match attempt {
                Attempt::Manual(cc, value) => reports.push((
                    source,
                    SampleOutcome::Delivered {
                        mapping,
                        stamp: cc.stamp,
                        frame: cc.frame,
                        beat: state.basis.transport.position,
                        node: actual.block,
                        value,
                    },
                )),
                Attempt::Pickup(status) => reports.push((source, status)),
                _ => {}
            }
        }
        reports
    }
}
