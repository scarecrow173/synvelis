//! Pull stopped internal references from the actual App domain session.
//! A qualified input preview can suppress only its own origin; it does
//! not grant authority to send or represent a plugin report.
use std::collections::{BTreeMap, BTreeSet};

use ruviform_audio_core::midi_output::{MidiOutputEnumerator, MidiOutputInfo};
use synvelis_project::{
    ControlOwner, ControllerCcAddress, ControllerMapping, ControllerMappingId, ControllerSourceId,
    ParameterTarget, Project, ProjectRevision, controller::ProjectBaselineIdentity,
};
use synvelis_workspace::{AutomationMode, PlaybackStatus, ProjectSession};

use super::{
    ControllerClockWitness, ControllerGrantId, FeedbackContext, FeedbackOutcome, MAX_FEEDBACK_ROWS,
    ObservedReference, OutputChoice, OutputFault, OutputOwner, ReferenceCause,
};

// A marker comes exclusively from a synchronous, accepted domain
// preview. Compare the current semantic target with its base excluded:
// an Off idle commit can persist that very preview without manufacturing
// a new independent origin.
struct InputOrigin {
    row: ControllerMapping,
    target: ParameterTarget,
    grant: ControllerGrantId,
    clock: ControllerClockWitness,
    value: f64,
}

impl InputOrigin {
    fn still_current(
        &self,
        ctx: &FeedbackContext<'_>,
        row: &ControllerMapping,
        target: &ParameterTarget,
    ) -> bool {
        let mut definition = self.target.clone();
        definition.base = target.base;
        self.clock.same_owner(ctx.clock)
            && ctx.input_grants.get(&row.source) == Some(&self.grant)
            && &self.row == row
            && &definition == target
    }
}

struct LastFeedback {
    source: ControllerSourceId,
    revision: ProjectRevision,
    generation: u64,
    result: Result<FeedbackOutcome, OutputFault>,
}

/// Owns output permission separately from the input and gesture owner.
/// Only the App's actual current cadence can construct this projection.
#[derive(Default)]
pub(in crate::controller_input) struct AppFeedback {
    owner: OutputOwner,
    origins: BTreeMap<ControllerMappingId, InputOrigin>,
    last: BTreeMap<ControllerMappingId, LastFeedback>,
}

impl AppFeedback {
    pub(in crate::controller_input) fn enumerate(
        &mut self,
        backend: &str,
        enumerator: &dyn MidiOutputEnumerator,
        baseline: ProjectBaselineIdentity,
    ) -> Result<Vec<OutputChoice>, OutputFault> {
        let choices = self.owner.enumerate(backend, enumerator, baseline);
        self.origins
            .retain(|_, origin| self.owner.grants.contains_key(&origin.row.source));
        self.last
            .retain(|_, last| self.owner.grants.contains_key(&last.source));
        choices
    }

    pub(in crate::controller_input) fn attach(
        &mut self,
        source: ControllerSourceId,
        choice: &OutputChoice,
        project: &Project,
        clock: &ControllerClockWitness,
    ) -> Result<(), OutputFault> {
        self.owner.attach(source, choice, project, clock)?;
        // A newly explicitly attached output needs its own initial sync.
        self.origins.retain(|_, origin| origin.row.source != source);
        self.last.retain(|_, last| last.source != source);
        Ok(())
    }

    pub(in crate::controller_input) fn revoke(&mut self, source: ControllerSourceId) -> bool {
        self.origins.retain(|_, origin| origin.row.source != source);
        self.last.retain(|_, last| last.source != source);
        self.owner.revoke(source)
    }

    pub(in crate::controller_input) fn clear(&mut self) {
        self.owner.clear();
        self.origins.clear();
        self.last.clear();
    }

    pub(in crate::controller_input) fn clear_origins(&mut self) {
        self.origins.clear();
    }

    pub(in crate::controller_input) fn has_grants(&self) -> bool {
        !self.owner.grants.is_empty()
    }

    pub(in crate::controller_input) fn connected_info(
        &self,
        source: ControllerSourceId,
        project: &Project,
        clock: &ControllerClockWitness,
    ) -> Option<&MidiOutputInfo> {
        let grant = self.owner.grants.get(&source)?;
        (project.control.controller_sources.contains_key(&source) && grant.still_current(clock))
            .then_some(&grant.info)
    }

    pub(in crate::controller_input) fn last(
        &self,
        mapping: ControllerMappingId,
        revision: ProjectRevision,
        generation: u64,
    ) -> Option<Result<FeedbackOutcome, OutputFault>> {
        let result = self.last.get(&mapping)?;
        (result.revision == revision && result.generation == generation)
            .then(|| result.result.clone())
    }

    fn stopped_generation(session: &ProjectSession, observed_generation: u64) -> u64 {
        let control = session.control();
        if control.playback().status == PlaybackStatus::Stopped
            && control.transport_generation().is_some()
        {
            observed_generation
        } else {
            0
        }
    }

    pub(in crate::controller_input) fn reservations(
        &mut self,
        session: &ProjectSession,
        clock: &ControllerClockWitness,
        observed_generation: u64,
        input_grants: &BTreeMap<ControllerSourceId, ControllerGrantId>,
        now_ms: u64,
    ) -> BTreeSet<ControllerCcAddress> {
        self.owner.reservations(&FeedbackContext {
            project: session.project(),
            revision: session.revision(),
            clock,
            generation: Self::stopped_generation(session, observed_generation),
            input_grants,
            now_ms,
        })
    }

    pub(in crate::controller_input) fn note_preview(
        &mut self,
        session: &ProjectSession,
        clock: &ControllerClockWitness,
        mapping: ControllerMappingId,
        grant: ControllerGrantId,
        value: f64,
    ) {
        let Some(row) = session.project().control.controller_mappings.get(&mapping) else {
            return;
        };
        let Some(target) = session.project().control.targets.get(&row.target) else {
            return;
        };
        // A later accepted input from a different mapping of the same
        // target supersedes the old origin. Never infer a new origin from
        // a status cache, pickup wait, matched value or idle completion.
        self.origins
            .retain(|_, origin| origin.row.target != row.target);
        if !self.owner.grants.contains_key(&row.source) {
            return;
        }
        if session.project().control.controller_mappings.len() > MAX_FEEDBACK_ROWS
            || self.origins.len() >= MAX_FEEDBACK_ROWS
        {
            // Without space for the exact origin, do not retain output
            // permission that could echo this accepted input.
            self.revoke(row.source);
            return;
        }
        self.origins.insert(
            mapping,
            InputOrigin {
                row: row.clone(),
                target: target.clone(),
                grant,
                clock: clock.clone(),
                value,
            },
        );
    }

    /// Pull actual read-only state only after current input delivery/idle.
    /// Do not retain an observation for a delayed send.
    pub(in crate::controller_input) fn publish(
        &mut self,
        session: &ProjectSession,
        clock: &ControllerClockWitness,
        observed_generation: u64,
        input_grants: &BTreeMap<ControllerSourceId, ControllerGrantId>,
        now_ms: u64,
    ) {
        let ctx = FeedbackContext {
            project: session.project(),
            revision: session.revision(),
            clock,
            generation: Self::stopped_generation(session, observed_generation),
            input_grants,
            now_ms,
        };
        self.owner.retire_stale(ctx.project, clock);
        self.last.clear();
        // Even with no output grant, retire old reservations only when
        // their original actual input grants have retired.
        let current = input_grants.values().copied().collect();
        let _ = self.owner.echo_reservations.active_addresses(&current);
        if self.owner.grants.is_empty()
            || ctx.project.control.controller_mappings.len() > MAX_FEEDBACK_ROWS
        {
            self.origins.clear();
            return;
        }
        self.origins.retain(|mapping, origin| {
            let Some(row) = ctx.project.control.controller_mappings.get(mapping) else {
                return false;
            };
            let Some(target) = ctx.project.control.targets.get(&row.target) else {
                return false;
            };
            self.owner.grants.contains_key(&row.source)
                && origin.still_current(&ctx, row, target)
                && reference(session, target)
                    .is_some_and(|value| value.to_bits() == origin.value.to_bits())
        });
        for row in ctx.project.control.controller_mappings.values() {
            let Some(grant) = self.owner.grants.get(&row.source).map(|g| g.id) else {
                continue;
            };
            let result = if !row.enabled {
                Err(OutputFault::Disabled)
            } else if row.feedback_address.is_none() {
                Err(OutputFault::NoFeedbackAddress)
            } else if ctx.generation == 0 {
                Err(OutputFault::UnprovenReference)
            } else if let Some(target) = ctx.project.control.targets.get(&row.target)
                && let Some(value) = reference(session, target)
            {
                self.owner.publish_current(
                    &ctx,
                    &ObservedReference {
                        grant,
                        clock: clock.clone(),
                        revision: ctx.revision,
                        generation: ctx.generation,
                        row: row.clone(),
                        target: target.clone(),
                        normalized: value,
                        cause: if self.origins.contains_key(&row.id) {
                            ReferenceCause::ControllerInput(row.id)
                        } else {
                            ReferenceCause::Independent
                        },
                    },
                )
            } else {
                Err(OutputFault::UnprovenReference)
            };
            self.last.insert(
                row.id,
                LastFeedback {
                    source: row.source,
                    revision: ctx.revision,
                    generation: observed_generation,
                    result,
                },
            );
        }
    }
}

fn reference(session: &ProjectSession, target: &ParameterTarget) -> Option<f64> {
    let control = session.control();
    if control.playback().status != PlaybackStatus::Stopped
        || control.transport_generation().is_none()
        || !matches!(
            control.mode(target.id),
            AutomationMode::Off | AutomationMode::Read
        )
        || target.is_readonly()
        || target.capability.is_some()
        || matches!(target.owner, ControlOwner::Processor(_))
    {
        return None;
    }
    control
        .evaluate(session.project(), target.id, control.playback().position)
        .ok()
        .map(|value| value.reference)
}
