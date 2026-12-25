//! Compile a frozen project's bounded sample-and-hold control into the
//! ordinary offline WAV job. No caller-supplied parameter table or plan
//! can stand in for the attached instance's current write capability.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::sync::Arc;

use ruviform_audio_plugin_bridge::{NodeReport, OfflineRenderAttestation, PluginNodeControl};
use ruviform_exec::CancellationToken;
use ruviform_graph::NodeId;
use ruviform_media_core::{
    ApplyStatus, DeliveryPolicy, MediaTime, TransportCommand, TransportPlan,
};
use ruviform_plugin_core::{EventKind, ParamWriteMeans, ParameterEnumerationStatus};
use synvelis_player::{ParamDispatch, PluginBindingSession, StablePluginInstanceId};
use synvelis_project::{
    AutomationTimeScope, BeatPoint, ControlGraph, ControlOwner, EvalPlan, ParameterRole,
    ParameterTargetId, ProcessorBinding, ProcessorId, Project, SourceKind,
    port_capability_generation,
};

use super::{RunStop, failed};
use crate::error::PreflightError;
use crate::job::ExportStage;

#[derive(Clone, Copy)]
struct Grid {
    width: u64,
    rate: u32,
}

impl Grid {
    /// Invert `floor(frame * authored_rate / render_rate)`, rounding the
    /// next cell transition up to the first render sample inside that cell.
    /// After multiplying back by the render rate, the numerator is bounded
    /// by `frame * authored_rate + width * render_rate` (less than 2^97).
    fn next(self, frame: u64, rate: u32) -> Option<u64> {
        let authored_frame = u128::from(frame) * u128::from(self.rate) / u128::from(rate);
        let width = u128::from(self.width);
        let next = (authored_frame / width + 1) * width * u128::from(rate);
        u64::try_from(next.div_ceil(u128::from(self.rate))).ok()
    }
}

pub(super) struct AuthoredTargets {
    targets: BTreeMap<ProcessorId, BTreeMap<ParameterTargetId, Vec<Grid>>>,
    plan: Option<EvalPlan>,
}

impl AuthoredTargets {
    pub(super) fn discover(project: &Project) -> Result<Self, RunStop> {
        let control = &project.control;
        let enabled = || control.assignments.values().filter(|link| link.enabled);
        let influenced: BTreeSet<_> = enabled()
            .filter(|link| {
                // Internal strip controls are rendered by the ordinary
                // shared fader/pan stage, not by hosted plugin dispatch.
                if control.targets.get(&link.target).is_some_and(|target| {
                    matches!(target.owner, ControlOwner::Strip(_))
                        && matches!(target.role, ParameterRole::Fader | ParameterRole::Pan)
                }) {
                    return false;
                }
                control
                    .sources
                    .get(&link.source)
                    .is_some_and(|source| matches!(source.kind, SourceKind::RandomHoldV1 { .. }))
            })
            .map(|link| link.target)
            .collect();
        if influenced.is_empty() {
            return Ok(Self {
                targets: BTreeMap::new(),
                plan: None,
            });
        }
        if enabled().any(|link| link.depth_source.is_some_and(|id| influenced.contains(&id))) {
            return Err(invalid(
                None,
                "authored hold driving another target's depth is unsupported",
            ));
        }
        let animated: BTreeSet<_> = control
            .lanes
            .values()
            .filter(|lane| !lane.regions.is_empty())
            .map(|lane| lane.target)
            .chain(project.baked_automation.keys().copied())
            .collect();
        // Use the actual acyclic control plan both to certify which driver
        // dependencies are frozen, and later to evaluate those values. No
        // duplicate evaluator, optimistic recursion, or recompilation per processor.
        let plan = ControlGraph::compile(project)
            .map_err(|e| invalid(None, format!("authored hold graph: {e}")))?;
        let frozen = frozen_depths(project, &plan, &animated);
        let mut targets: BTreeMap<_, BTreeMap<_, Vec<_>>> = BTreeMap::new();
        for link in enabled().filter(|link| influenced.contains(&link.target)) {
            let target = control.targets.get(&link.target).ok_or_else(|| {
                invalid(
                    None,
                    format!("missing authored hold target {}", link.target),
                )
            })?;
            let ControlOwner::Processor(processor) = target.owner else {
                return Err(invalid(
                    None,
                    "authored hold requires a hosted processor parameter",
                ));
            };
            if target.time_scope != AutomationTimeScope::ProjectMusical
                || link.depth_source.is_some_and(|id| !frozen.contains(&id))
                || animated.contains(&link.target)
            {
                return Err(invalid(
                    Some(processor),
                    format!(
                        "authored hold at {} has a time-local, automation, or dynamic-depth dependency",
                        link.target
                    ),
                ));
            }
            let grids = targets
                .entry(processor)
                .or_default()
                .entry(link.target)
                .or_default();
            match control.sources.get(&link.source).map(|source| &source.kind) {
                Some(SourceKind::RandomHoldV1 {
                    hold_frames,
                    frames_per_second,
                    ..
                }) => {
                    grids.push(Grid {
                        width: hold_frames.get(),
                        rate: frames_per_second.get(),
                    });
                }
                Some(SourceKind::Macro { .. }) => {}
                _ => {
                    return Err(invalid(
                        Some(processor),
                        "authored hold mixed with a time-varying musical source",
                    ));
                }
            }
        }
        Ok(Self {
            targets,
            plan: Some(plan),
        })
    }

    pub(super) fn processors(&self) -> impl Iterator<Item = ProcessorId> + '_ {
        self.targets.keys().copied()
    }

    pub(super) fn contains(&self, processor: ProcessorId) -> bool {
        self.targets.contains_key(&processor)
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "one frozen export and connected instance"
    )]
    pub(super) fn install(
        &self,
        project: &Project,
        processor: ProcessorId,
        node: NodeId,
        control: PluginNodeControl,
        enumeration: ParameterEnumerationStatus,
        attestation: &OfflineRenderAttestation,
        generation: u64,
        rate: u32,
        block: u32,
        drive: Range<u64>,
        cancel: &CancellationToken,
    ) -> Result<Installed, RunStop> {
        let fail = |detail| invalid(Some(processor), detail);
        let ProcessorBinding::Resolved(plugin) = &project.routing.processors[&processor].binding
        else {
            return Err(fail("authored hold processor is not resolved".into()));
        };
        let instance = project
            .plugin_instances
            .resolve(processor, plugin)
            .ok_or_else(|| {
                fail("authored hold processor has no current instance binding".into())
            })?;
        let scope = attestation.scope();
        let base = ruviform_media_core::TimeBase::sample_rate(rate)
            .map_err(|_| fail("invalid authored hold render rate".into()))?;
        if base != control.frame_base()
            || base != scope.frame_base
            || scope.policy != DeliveryPolicy::Exact
        {
            return Err(fail(
                "authored hold requires a matching exact offline attachment clock".into(),
            ));
        }
        if !matches!(enumeration, ParameterEnumerationStatus::Current(_)) {
            return Err(fail(
                "authored hold requires current parameter enumeration".into(),
            ));
        }
        let mut session = PluginBindingSession::attach(
            &control,
            node,
            processor,
            plugin.clone(),
            generation,
            port_capability_generation(project),
            StablePluginInstanceId::new(instance.get()),
        );
        let mut dispatch = ParamDispatch::new(control, node, base)
            .map_err(|e| fail(format!("authored hold dispatcher: {e:?}")))?;
        dispatch
            .sync_parameter_status(enumeration)
            .map_err(|e| fail(format!("authored hold parameter lineage: {e:?}")))?;

        let targets = &self.targets[&processor];
        for target in targets.keys().copied() {
            session
                .bind(&mut dispatch, project, target, &[])
                .map_err(|e| fail(format!("authored hold binding {target}: {e:?}")))?;
        }
        let changes = change_frames(
            targets,
            rate,
            block,
            &drive,
            scope.budget.max_events_per_span,
            cancel,
            processor,
        )?;
        let tempo = project
            .tempo_map
            .compile()
            .map_err(|e| fail(format!("authored hold tempo: {e}")))?;
        let plan = self
            .plan
            .as_ref()
            .ok_or_else(|| fail("authored hold graph is absent".into()))?;
        let mut scratch = plan.scratch();
        let mut writes = Vec::with_capacity(changes.len());
        for (frame, target) in changes {
            if cancel.is_cancelled() {
                return Err(RunStop::Cancelled { phase: "prepare" });
            }
            let pos = position(frame, base)
                .ok_or_else(|| fail("authored hold position out of range".into()))?;
            let beat = BeatPoint::from_beat(
                tempo
                    .media_to_beat(pos)
                    .map_err(|e| fail(format!("authored hold beat: {e:?}")))?,
            );
            let event = session
                .eval_event(
                    project,
                    plan,
                    &mut scratch,
                    target,
                    beat,
                    None,
                    pos,
                    ParamWriteMeans::TimedEvent,
                )
                .map_err(|e| fail(format!("authored hold evaluation {target}: {e:?}")))?;
            writes.push((target, event));
        }
        stage_seek(&mut dispatch, drive.start, processor)?;
        // Dispatch stamps the attached capability and enqueues Play on the offline node.
        let plan = dispatch
            .dispatch(&writes)
            .map_err(|e| fail(format!("authored hold installation: {e:?}")))?;
        Ok(Installed { dispatch, plan })
    }
}

// A driver is constant only if every enabled incoming source is a
// project Macro, every optional depth driver was already proved constant,
// and the target itself has no external capability, local time or automation.
// A failed/unsupported ancestor cannot be hidden by a later constant input.
fn frozen_depths(
    project: &Project,
    plan: &EvalPlan,
    animated: &BTreeSet<ParameterTargetId>,
) -> BTreeSet<ParameterTargetId> {
    let control = &project.control;
    let mut incoming: BTreeMap<_, Vec<_>> = BTreeMap::new();
    for link in control.assignments.values().filter(|link| link.enabled) {
        incoming.entry(link.target).or_default().push(link);
    }
    let mut frozen = BTreeSet::new();
    for &id in &plan.order {
        let fixed = control.targets.get(&id).is_some_and(|driver| {
            driver.owner == ControlOwner::Project
                && driver.time_scope == AutomationTimeScope::ProjectMusical
                && driver.capability.is_none()
                && !animated.contains(&id)
        });
        if fixed
            && incoming.get(&id).is_none_or(|links| {
                links.iter().all(|link| {
                    control.sources.get(&link.source).is_some_and(|source| {
                        source.owner == ControlOwner::Project
                            && matches!(source.kind, SourceKind::Macro { .. })
                    }) && link
                        .depth_source
                        .is_none_or(|depth| frozen.contains(&depth))
                })
            })
        {
            frozen.insert(id);
        }
    }
    frozen
}

fn stage_seek(
    dispatch: &mut ParamDispatch,
    frame: u64,
    processor: ProcessorId,
) -> Result<(), RunStop> {
    if frame > 0 {
        let start = position(frame, dispatch.frame_base())
            .ok_or_else(|| invalid(Some(processor), "authored hold start out of range"))?;
        dispatch
            .control()
            .request(TransportCommand::Seek(start), 0)
            .map_err(|e| invalid(Some(processor), format!("authored hold seek: {e:?}")))?;
    }
    Ok(())
}

fn position(frame: u64, base: ruviform_media_core::TimeBase) -> Option<MediaTime> {
    i64::try_from(frame)
        .ok()
        .map(|frame| MediaTime::new(frame, base))
}

fn invalid(processor: Option<ProcessorId>, detail: impl Into<String>) -> RunStop {
    failed(
        ExportStage::Preflight,
        PreflightError::InvalidTransportProgram {
            processor,
            detail: detail.into(),
        },
    )
}

fn change_frames(
    targets: &BTreeMap<ParameterTargetId, Vec<Grid>>,
    rate: u32,
    block: u32,
    drive: &Range<u64>,
    max_per_span: u32,
    cancel: &CancellationToken,
    processor: ProcessorId,
) -> Result<Vec<(u64, ParameterTargetId)>, RunStop> {
    // Off-callback memory bound; never sample the full render per frame,
    // and reject rather than silently dropping an event at either bound.
    const MAX_EVENTS: usize = 1 << 16;
    let mut changes = Vec::new();
    for (&target, grids) in targets {
        let mut frame = drive.start;
        while frame < drive.end {
            if cancel.is_cancelled() {
                return Err(RunStop::Cancelled { phase: "prepare" });
            }
            if changes.len() == MAX_EVENTS {
                return Err(invalid(
                    Some(processor),
                    "authored hold exceeds offline plan event budget",
                ));
            }
            changes.push((frame, target));
            // Include the held value at the exact first driven frame
            // (including preroll), then the union of source changes.
            let Some(next) = grids.iter().filter_map(|grid| grid.next(frame, rate)).min() else {
                break;
            };
            debug_assert!(next > frame);
            frame = next;
        }
    }
    changes.sort_unstable();
    let mut first_in_window = 0;
    for (index, &(frame, _)) in changes.iter().enumerate() {
        while frame - changes[first_in_window].0 >= u64::from(block) {
            first_in_window += 1;
        }
        if index + 1 - first_in_window > max_per_span as usize {
            return Err(invalid(
                Some(processor),
                "authored hold density exceeds the attached offline span budget",
            ));
        }
    }
    Ok(changes)
}

pub(super) struct Installed {
    pub(super) dispatch: ParamDispatch,
    pub(super) plan: Arc<TransportPlan<EventKind>>,
}

impl Installed {
    pub(super) fn verify(&mut self) -> Result<(), String> {
        let control = self.dispatch.control();
        let status = control.status().snapshot();
        let reports = control.drain_reports_with_loss();
        if reports.report_overflows_before != 0
            || reports.report_overflows_after != 0
            || status.physical_calls == 0
            || status.event_merge_truncated != 0
        {
            return Err("authored hold report loss, absent processing or truncated events".into());
        }
        let mut applied = false;
        for report in reports.reports {
            let NodeReport::Receipt(receipt) = report else {
                return Err(format!("authored hold node reported {report:?}"));
            };
            if receipt.status == ApplyStatus::Rejected || receipt.degradation.is_some() {
                return Err(format!(
                    "authored hold transport was rejected or degraded: {receipt:?}"
                ));
            }
            if receipt.status == ApplyStatus::Applied
                && receipt.plan_generation == self.plan.generation
            {
                applied = true;
            }
        }
        if !applied {
            return Err("authored hold plan has no applied receipt".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn next_hold_cell_uses_first_render_frame_inside_new_cell() {
        // Width 2 at 3 Hz, rendered at 5 Hz: changes at ceil(10/3),
        // ceil(20/3), ceil(30/3), not at evenly rounded frame distances.
        let grid = Grid { width: 2, rate: 3 };
        assert_eq!(
            (0..11)
                .map(|f| grid.next(f, 5).unwrap())
                .collect::<Vec<_>>(),
            [4, 4, 4, 4, 7, 7, 7, 10, 10, 10, 14]
        );
        assert_eq!(Grid { width: 1, rate: 3 }.next(10, 1), Some(11));
        assert_eq!(
            Grid {
                width: u64::MAX,
                rate: 1
            }
            .next(i64::MAX.cast_unsigned(), u32::MAX),
            None
        );
    }

    #[test]
    fn bounded_program_refuses_density_without_dropping_writes() {
        let one = ParameterTargetId::new(1);
        let targets = BTreeMap::from([(one, vec![Grid { width: 2, rate: 3 }])]);
        let token = CancellationToken::new();
        let processor = ProcessorId::new(1);
        let drive = 2..11;
        assert!(change_frames(&targets, 5, 5, &drive, 1, &token, processor).is_err());
        assert_eq!(
            change_frames(&targets, 5, 5, &drive, 2, &token, processor).unwrap(),
            [(2, one), (4, one), (7, one), (10, one)]
        );
        token.cancel();
        assert!(matches!(
            change_frames(&targets, 5, 5, &drive, 2, &token, processor),
            Err(RunStop::Cancelled { phase: "prepare" })
        ));
    }
}
