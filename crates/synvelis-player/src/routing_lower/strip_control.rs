//! Shared prepared project-musical strip control. The Project and tempo
//! builder stay on the non-RT side.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

use ruviform_audio::typed::PreparedPlan;
use ruviform_graph::EdgeDelay;
use ruviform_media_core::{MediaTime, TempoMap, TimeBase};
use synvelis_project::{
    BeatPoint, ControlGraph, ControlOwner, ControlPosition, Error, EvalPlan, EvalScratch,
    ParamMapping, ParameterRole, Project, StripId,
    control::{ManualReference, MusicalControlTarget, has_authored_time_control},
};

use super::{SemanticLowered, SemanticNodeRole};
use crate::lowering::EngineConfig;

const UNBOUND_LATENCY: u64 = u64::MAX;

#[derive(Clone, Copy)]
struct Target {
    bound: MusicalControlTarget,
    mapping: ParamMapping,
}

#[derive(Clone)]
struct Strip {
    fader: Option<Target>,
    pan: Option<Target>,
    manual_only: bool,
    // Frozen once from the actual compiled plan before the generation
    // can process. Separate generations never share this cell.
    input_latency: Arc<AtomicU64>,
}

struct Shared {
    plan: EvalPlan,
    tempo: TempoMap,
    base: TimeBase,
    channels: u16,
}

#[derive(Clone)]
struct LiveTiming {
    epoch: Arc<AtomicU64>,
    unqualified_frames: Arc<AtomicU64>,
}

/// The prepared graph shared across every time-varying strip in one build.
/// No Project, lock or mutable graph authority reaches the processors.
pub struct StripControlGraph {
    shared: Arc<Shared>,
    strips: BTreeMap<StripId, Strip>,
    max_frames: usize,
    faults: Arc<AtomicU64>,
    live_timing: Option<LiveTiming>,
}

impl StripControlGraph {
    /// Prepares the ordinary project musical controls once for both runtime
    /// and offline factories. A purely static project returns None.
    ///
    /// # Errors
    /// Invalid time base/tempo, unsupported scope, or invalid control graph.
    pub fn prepare(
        project: &Project,
        engine: EngineConfig,
        included: impl IntoIterator<Item = StripId>,
        faults: Arc<AtomicU64>,
    ) -> Result<Option<Self>, Error> {
        Self::prepare_strips(project, engine, included, faults, false)
    }

    pub(crate) fn prepare_strips(
        project: &Project,
        engine: EngineConfig,
        included: impl IntoIterator<Item = StripId>,
        faults: Arc<AtomicU64>,
        live_master: bool,
    ) -> Result<Option<Self>, Error> {
        let included: BTreeSet<_> = included.into_iter().collect();
        let mut controlled: BTreeSet<_> = project
            .control
            .targets
            .values()
            .filter_map(|t| match t.owner {
                ControlOwner::Strip(strip)
                    if included.contains(&strip)
                        && !super::post_output_muted(project, strip)
                        && matches!(t.role, ParameterRole::Fader | ParameterRole::Pan)
                        && has_authored_time_control(project, t.id) =>
                {
                    Some(strip)
                }
                _ => None,
            })
            .collect();
        let mut manual_only = None;
        if live_master
            && let Some(master) = project.routing.buses.get(&project.routing.master)
            && included.contains(&master.strip)
            && !super::post_output_muted(project, master.strip)
            && project.control.controller_mappings.values().any(|mapping| {
                mapping.enabled
                    && project
                        .control
                        .targets
                        .get(&mapping.target)
                        .is_some_and(|t| {
                            t.owner == ControlOwner::Strip(master.strip)
                                && matches!(t.role, ParameterRole::Fader | ParameterRole::Pan)
                        })
            })
            && controlled.insert(master.strip)
        {
            manual_only = Some(master.strip);
        }
        if controlled.is_empty() {
            return Ok(None);
        }
        let plan = ControlGraph::compile(project)?;
        let mut strips = BTreeMap::new();
        for strip in controlled {
            let bind = |role| {
                project
                    .control
                    .targets
                    .values()
                    .find(|t| t.owner == ControlOwner::Strip(strip) && t.role == role)
                    .map(|t| {
                        if t.capability.is_some() {
                            return Err(Error::Validation(
                                "external strip control capability".into(),
                            ));
                        }
                        Ok(Target {
                            bound: plan.bind_project_musical(t.id)?,
                            mapping: t.mapping,
                        })
                    })
                    .transpose()
            };
            let targets = bind(ParameterRole::Fader)
                .and_then(|fader| bind(ParameterRole::Pan).map(|pan_target| (fader, pan_target)));
            // An optional controller mapping cannot invalidate an otherwise
            // static strip with unsupported controls.
            let (fader, pan_target) = match targets {
                Ok(pair) => pair,
                Err(_) if manual_only == Some(strip) => continue,
                Err(error) => return Err(error),
            };
            strips.insert(
                strip,
                Strip {
                    fader,
                    pan: pan_target,
                    manual_only: manual_only == Some(strip),
                    input_latency: Arc::new(AtomicU64::new(UNBOUND_LATENCY)),
                },
            );
        }
        if strips.is_empty() {
            return Ok(None);
        }
        let tempo = project.tempo_map.compile()?;
        let base = TimeBase::new(1, engine.sample_rate).map_err(|_| Error::Overflow)?;
        Ok(Some(Self {
            shared: Arc::new(Shared {
                plan,
                tempo,
                base,
                channels: engine.channels,
            }),
            strips,
            max_frames: engine.block_frames,
            faults,
            live_timing: None,
        }))
    }

    pub(crate) fn with_live_timing(
        mut self,
        epoch: Arc<AtomicU64>,
        unqualified_frames: Arc<AtomicU64>,
    ) -> Self {
        self.live_timing = Some(LiveTiming {
            epoch,
            unqualified_frames,
        });
        self
    }

    /// Binds every time-varying strip to this generation's actual
    /// compiled feedforward schedule. A strip processor contributes no
    /// own latency, so its input's timeline offset is the compiled
    /// accumulated latency. The total output delay is not a strip time.
    ///
    /// Call exactly once off RT after compile and before any processing.
    /// No partially bound state is published after a failed validation.
    ///
    /// # Errors
    /// Unsupported feedback/explicit edge delay, mismatched generation or
    /// geometry, missing/ambiguous or non-zero own latency, or reused binding.
    pub fn bind_compiled_time(
        &self,
        lowered: &SemanticLowered,
        plan: &PreparedPlan,
    ) -> Result<(), Error> {
        if plan.generation != lowered.source_map.generation
            || plan.max_frames > self.max_frames
            || !plan.feedback.reports.is_empty()
            || !plan.feedback.rings.is_empty()
            || lowered
                .spec
                .connections()
                .iter()
                .any(|edge| edge.delay() != EdgeDelay::Zero)
        {
            return Err(Error::Validation(
                "uncertified strip time plan or feedback".into(),
            ));
        }
        let mut staged = Vec::with_capacity(self.strips.len());
        for (strip, binding) in &self.strips {
            let mut roles = lowered
                .node_roles
                .iter()
                .filter_map(|(node, role)| match role {
                    SemanticNodeRole::StripFader {
                        strip: candidate, ..
                    } if candidate == strip => Some(*node),
                    _ => None,
                });
            let node = roles
                .next()
                .ok_or_else(|| Error::Validation("missing strip time node".into()))?;
            if roles.next().is_some()
                || binding.input_latency.load(Ordering::Acquire) != UNBOUND_LATENCY
            {
                return Err(Error::Validation(
                    "ambiguous or previously bound strip time".into(),
                ));
            }
            let mut scheduled = plan
                .schedule
                .iter()
                .filter(|scheduled| scheduled.node == node);
            let scheduled_node = scheduled
                .next()
                .ok_or_else(|| Error::Validation("missing compiled strip time".into()))?;
            if scheduled.next().is_some()
                || scheduled_node.own_latency != 0
                || scheduled_node.pslot.is_none()
            {
                return Err(Error::Validation("invalid compiled strip time node".into()));
            }
            staged.push((
                &binding.input_latency,
                u64::from(scheduled_node.latency_accum),
            ));
        }
        for (offset, frames) in staged {
            offset.store(frames, Ordering::Release);
        }
        Ok(())
    }

    pub(super) fn stage(&self, strip: StripId, clock: StripClock) -> Option<DynamicStrip> {
        let binding = self.strips.get(&strip)?.clone();
        Some(DynamicStrip {
            shared: Arc::clone(&self.shared),
            binding,
            scratch: self.shared.plan.scratch(),
            clock,
            values: vec![[0.0; 2]; self.max_frames].into_boxed_slice(),
            faults: Arc::clone(&self.faults),
            live_timing: self.live_timing.clone(),
            expected_head: None,
            last_epoch: None,
            qualified_at: 0,
        })
    }
}

pub(super) enum StripClock {
    Live(Arc<AtomicU64>),
    Sequential(u64),
}

impl StripClock {
    fn head(&mut self, frames: usize) -> Option<u64> {
        match self {
            Self::Live(clock) => Some(clock.load(Ordering::Relaxed)),
            Self::Sequential(cursor) => {
                let head = *cursor;
                *cursor = cursor.checked_add(u64::try_from(frames).ok()?)?;
                Some(head)
            }
        }
    }
}

pub(super) struct DynamicStrip {
    shared: Arc<Shared>,
    binding: Strip,
    scratch: EvalScratch,
    clock: StripClock,
    values: Box<[[f32; 2]]>,
    faults: Arc<AtomicU64>,
    live_timing: Option<LiveTiming>,
    expected_head: Option<u64>,
    last_epoch: Option<u64>,
    qualified_at: u64,
}

impl DynamicStrip {
    pub(super) fn available(&self) -> [bool; 2] {
        [
            self.binding.fader.is_some(),
            self.shared.channels > 1 && self.binding.pan.is_some(),
        ]
    }

    pub(super) fn needs_evaluation(&self, manual: &[Option<ManualReference>; 2]) -> bool {
        !self.binding.manual_only || manual.iter().any(Option::is_some)
    }

    fn plain(
        &mut self,
        target: Option<Target>,
        pos: ControlPosition,
        fallback: f64,
        manual: Option<ManualReference>,
    ) -> Option<f64> {
        let Some(target) = target else {
            return Some(fallback);
        };
        let norm = self
            .shared
            .plan
            .eval_bound_musical_reference_rt_at(target.bound, pos, manual, &mut self.scratch)
            .ok()?;
        let value = target.mapping.denormalize(norm, 0.0, 1.0);
        value.is_finite().then_some(value.clamp(0.0, 1.0))
    }

    #[allow(clippy::cast_possible_truncation)] // bounded normalized gains to f32, same strip law
    fn gains_at(&mut self, frame: i64, manual: [Option<ManualReference>; 2]) -> Option<[f32; 2]> {
        let time = MediaTime::new(frame, self.shared.base);
        let beat = BeatPoint::from_beat(self.shared.tempo.media_to_beat(time).ok()?);
        let pos = ControlPosition::at(beat, time);
        let gain = self.plain(self.binding.fader, pos, 1.0, manual[0])? as f32;
        if self.shared.channels <= 1 || self.binding.pan.is_none() {
            return Some([gain, gain]);
        }
        let pan = self.plain(self.binding.pan, pos, 0.5, manual[1])?;
        let angle = (pan * std::f64::consts::FRAC_PI_2) as f32;
        Some([gain * angle.cos(), gain * angle.sin()])
    }

    // The existing seek path does not prove old plug-in/PDC contents
    // across discontinuities. Until this strip's own input latency has
    // elapsed, its dynamic post-fader timing is not qualified. Never
    // pretend the old samples belong to the new project coordinate.
    fn qualify_live_head(&mut self, head: u64, frames: usize, latency: u64) -> Option<()> {
        if latency == 0 || !matches!(self.clock, StripClock::Live(_)) {
            return Some(());
        }
        let epoch = self
            .live_timing
            .as_ref()
            .map(|timing| timing.epoch.load(Ordering::Acquire));
        let discontinuity = self.expected_head.map_or(
            head != 0 || epoch.is_some_and(|epoch| epoch != 0),
            |expected| expected != head,
        ) || self.last_epoch.is_some_and(|last| Some(last) != epoch);
        if discontinuity {
            self.qualified_at = head.checked_add(latency)?;
        }
        self.expected_head = head.checked_add(u64::try_from(frames).ok()?);
        self.last_epoch = epoch;
        self.expected_head.map(|_| ())
    }

    fn evaluate_block(
        &mut self,
        head: u64,
        latency: i64,
        frames: usize,
        manual: [Option<ManualReference>; 2],
    ) -> Option<u64> {
        self.qualify_live_head(head, frames, u64::try_from(latency).ok()?)?;
        let mut unqualified = 0;
        for index in 0..frames {
            let physical = head.checked_add(u64::try_from(index).ok()?)?;
            if physical < self.qualified_at {
                self.values[index] = [0.0; 2];
                unqualified += 1;
            } else {
                let frame = i64::try_from(physical).ok()?.checked_sub(latency)?;
                self.values[index] = self.gains_at(frame, manual)?;
            }
        }
        Some(unqualified)
    }

    /// Once per graph call. Exceptional unrepresentable time silences
    /// the whole post block; unqualified post-seek history silences only
    /// the affected prefix, and both are explicitly counted.
    /// Offline publish observes the same fault counter.
    pub(super) fn fill(
        &mut self,
        frames: usize,
        manual: [Option<ManualReference>; 2],
    ) -> Option<&[[f32; 2]]> {
        if frames > self.values.len() {
            self.faults.fetch_add(1, Ordering::Relaxed);
            return None;
        }
        let latency = i64::try_from(self.binding.input_latency.load(Ordering::Acquire)).ok();
        let result = self
            .clock
            .head(frames)
            .zip(latency)
            .and_then(|(head, latency)| self.evaluate_block(head, latency, frames, manual));
        match result {
            Some(0) => {}
            Some(unqualified) => {
                self.faults.fetch_add(1, Ordering::Relaxed);
                if let Some(timing) = &self.live_timing {
                    timing
                        .unqualified_frames
                        .fetch_add(unqualified, Ordering::Relaxed);
                }
            }
            None => {
                self.values[..frames].fill([0.0; 2]);
                self.faults.fetch_add(1, Ordering::Relaxed);
            }
        }
        Some(&self.values[..frames])
    }
}

#[cfg(test)]
mod tests {
    use synvelis_project::{
        AutomationTimeScope, Command, CounterIdGenerator, MASTER_FADER_RAW, ParameterTargetId,
        Polarity, ProjectController, ProjectId, ProjectOp, SourceKind, Transform, ValueKind,
    };

    use super::*;

    fn apply(c: &mut ProjectController, op: ProjectOp) {
        c.apply(Command {
            expected_revision: c.live_revision(),
            op,
        })
        .unwrap();
    }

    fn macro_assignment(c: &mut ProjectController, target: ParameterTargetId, depth: f64) {
        apply(
            c,
            ProjectOp::AddModulationSource {
                owner: ControlOwner::Project,
                kind: SourceKind::Macro { value: 1.0 },
            },
        );
        let source = *c.live().control.sources.keys().next_back().unwrap();
        apply(
            c,
            ProjectOp::AddModulationAssignment {
                source,
                target,
                depth,
                depth_source: None,
                polarity: Polarity::Bipolar,
                transform: Transform::Identity,
                enabled: true,
            },
        );
    }

    fn fixture() -> (ProjectController, StripId) {
        let mut c = ProjectController::new(
            Project::new(ProjectId::new(1539), "strip"),
            Box::new(CounterIdGenerator::new(1)),
        );
        let master = c.live().routing.buses[&c.live().routing.master].strip;
        let fader = ParameterTargetId::new(MASTER_FADER_RAW);
        apply(
            &mut c,
            ProjectOp::SetParameterBase {
                target: fader,
                value: 0.5,
            },
        );
        macro_assignment(&mut c, fader, 0.25);
        (c, master)
    }

    #[test]
    fn mono_dynamic_strip_preserves_pan_bypass_and_fader_gain() {
        let (mut c, strip) = fixture();
        apply(
            &mut c,
            ProjectOp::AddParameterTarget {
                name: "pan".into(),
                owner: ControlOwner::Strip(strip),
                role: ParameterRole::Pan,
                time_scope: AutomationTimeScope::ProjectMusical,
                kind: ValueKind::Continuous,
                mapping: ParamMapping::Linear,
                capability: None,
                base: 0.25,
            },
        );
        let pan = c
            .live()
            .control
            .targets
            .values()
            .find(|t| t.owner == ControlOwner::Strip(strip) && t.role == ParameterRole::Pan)
            .unwrap()
            .id;
        macro_assignment(&mut c, pan, 0.25);
        let faults = Arc::new(AtomicU64::new(0));
        let graph = StripControlGraph::prepare(
            c.live(),
            EngineConfig {
                sample_rate: 48_000,
                channels: 1,
                block_frames: 4,
            },
            [strip],
            Arc::clone(&faults),
        )
        .unwrap()
        .unwrap();
        graph.strips[&strip]
            .input_latency
            .store(0, Ordering::Release);
        let mut stage = graph.stage(strip, StripClock::Sequential(31)).unwrap();
        assert_eq!(stage.fill(4, [None; 2]).unwrap(), &[[0.75; 2]; 4]);
        assert_eq!(faults.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn unbound_time_refuses_and_live_discontinuity_has_an_exact_unqualified_prefix() {
        let (c, strip) = fixture();
        let faults = Arc::new(AtomicU64::new(0));
        let unqualified = Arc::new(AtomicU64::new(0));
        let epoch = Arc::new(AtomicU64::new(0));
        let graph = StripControlGraph::prepare(
            c.live(),
            EngineConfig {
                sample_rate: 48_000,
                channels: 2,
                block_frames: 4,
            },
            [strip],
            Arc::clone(&faults),
        )
        .unwrap()
        .unwrap()
        .with_live_timing(Arc::clone(&epoch), Arc::clone(&unqualified));
        let mut unbound = graph.stage(strip, StripClock::Sequential(0)).unwrap();
        assert_eq!(unbound.fill(4, [None; 2]).unwrap(), &[[0.0; 2]; 4]);
        assert_eq!(faults.load(Ordering::Relaxed), 1);

        // Unit fixture certifies a 3-frame input offset; integration
        // fixtures bind the real compiled graph's latency metadata.
        graph.strips[&strip]
            .input_latency
            .store(3, Ordering::Release);
        let clock = Arc::new(AtomicU64::new(0));
        let mut stage = graph
            .stage(strip, StripClock::Live(Arc::clone(&clock)))
            .unwrap();
        assert_eq!(stage.fill(4, [None; 2]).unwrap(), &[[0.75; 2]; 4]);
        assert_eq!(unqualified.load(Ordering::Relaxed), 0);
        epoch.fetch_add(1, Ordering::Release);
        clock.store(11, Ordering::Relaxed);
        assert_eq!(
            stage.fill(4, [None; 2]).unwrap(),
            &[[0.0; 2], [0.0; 2], [0.0; 2], [0.75; 2]]
        );
        assert_eq!(unqualified.load(Ordering::Relaxed), 3);
        assert_eq!(faults.load(Ordering::Relaxed), 2);
        clock.store(15, Ordering::Relaxed);
        assert_eq!(stage.fill(4, [None; 2]).unwrap(), &[[0.75; 2]; 4]);

        // A newly activated generation at non-zero time must also not
        // falsely certify potentially retained upstream delay history.
        let mut new_stage = graph
            .stage(strip, StripClock::Live(Arc::clone(&clock)))
            .unwrap();
        assert_eq!(
            new_stage.fill(4, [None; 2]).unwrap(),
            &[[0.0; 2], [0.0; 2], [0.0; 2], [0.75; 2]]
        );
        assert_eq!(unqualified.load(Ordering::Relaxed), 6);
        assert_eq!(faults.load(Ordering::Relaxed), 3);
        // A prior discontinuity back to frame zero is not a cold start.
        clock.store(0, Ordering::Relaxed);
        let mut reanchored = graph
            .stage(strip, StripClock::Live(Arc::clone(&clock)))
            .unwrap();
        assert_eq!(
            reanchored.fill(4, [None; 2]).unwrap(),
            &[[0.0; 2], [0.0; 2], [0.0; 2], [0.75; 2]]
        );
        assert_eq!(unqualified.load(Ordering::Relaxed), 9);
        assert_eq!(faults.load(Ordering::Relaxed), 4);
    }

    #[test]
    fn unrepresentable_frame_is_counted_and_entire_post_block_fails_closed() {
        let (mut c, strip) = fixture();
        // 120 BPM until beat 1/960 (frame 100 at 192k), then an
        // intentionally awkward legal integer milli-BPM. Frame 101's
        // exact beat denominator exceeds u32, not recoverable by rounding.
        apply(
            &mut c,
            ProjectOp::AddTempoEvent {
                tick: 1,
                bpm_milli: 999_999_937,
            },
        );
        let rate = 192_000;
        let tempo = c.live().tempo_map.compile().unwrap();
        let base = TimeBase::new(1, rate).unwrap();
        assert!(tempo.media_to_beat(MediaTime::new(100, base)).is_ok());
        assert!(tempo.media_to_beat(MediaTime::new(101, base)).is_err());
        let faults = Arc::new(AtomicU64::new(0));
        let graph = StripControlGraph::prepare(
            c.live(),
            EngineConfig {
                sample_rate: rate,
                channels: 2,
                block_frames: 2,
            },
            [strip],
            Arc::clone(&faults),
        )
        .unwrap()
        .unwrap();
        graph.strips[&strip]
            .input_latency
            .store(0, Ordering::Release);
        let mut stage = graph.stage(strip, StripClock::Sequential(100)).unwrap();
        assert_eq!(stage.fill(2, [None; 2]).unwrap(), &[[0.0; 2]; 2]);
        assert_eq!(faults.load(Ordering::Relaxed), 1);
    }
}
