//! Shared prepared project-musical strip control. The Project and tempo
//! builder stay on the non-RT side.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

use ruviform_media_core::{MediaTime, TempoMap, TimeBase};
use synvelis_project::{
    BeatPoint, ControlGraph, ControlOwner, ControlPosition, Error, EvalPlan, EvalScratch,
    ParamMapping, ParameterRole, Project, StripId,
    control::{MusicalControlTarget, has_authored_time_control},
};

use crate::lowering::EngineConfig;

#[derive(Clone, Copy)]
struct Target {
    bound: MusicalControlTarget,
    mapping: ParamMapping,
}

#[derive(Clone, Copy)]
struct Strip {
    fader: Option<Target>,
    pan: Option<Target>,
}

struct Shared {
    plan: EvalPlan,
    tempo: TempoMap,
    base: TimeBase,
    channels: u16,
}

/// The prepared graph shared across every time-varying strip in one build.
/// No Project, lock or mutable graph authority reaches the processors.
pub struct StripControlGraph {
    shared: Arc<Shared>,
    strips: BTreeMap<StripId, Strip>,
    max_frames: usize,
    faults: Arc<AtomicU64>,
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
        let included: BTreeSet<_> = included.into_iter().collect();
        let controlled: Vec<_> = project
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
        if controlled.is_empty() {
            return Ok(None);
        }
        let plan = ControlGraph::compile(project)?;
        let mut strips = BTreeMap::new();
        for strip in controlled {
            if strips.contains_key(&strip) {
                continue;
            }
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
            strips.insert(
                strip,
                Strip {
                    fader: bind(ParameterRole::Fader)?,
                    pan: bind(ParameterRole::Pan)?,
                },
            );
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
        }))
    }

    pub(super) fn stage(&self, strip: StripId, clock: StripClock) -> Option<DynamicStrip> {
        let binding = *self.strips.get(&strip)?;
        Some(DynamicStrip {
            shared: Arc::clone(&self.shared),
            binding,
            scratch: self.shared.plan.scratch(),
            clock,
            values: vec![[0.0; 2]; self.max_frames].into_boxed_slice(),
            faults: Arc::clone(&self.faults),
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
}

impl DynamicStrip {
    fn plain(
        &mut self,
        target: Option<Target>,
        pos: ControlPosition,
        fallback: f64,
    ) -> Option<f64> {
        let Some(target) = target else {
            return Some(fallback);
        };
        let norm = self
            .shared
            .plan
            .eval_bound_musical_rt_at(target.bound, pos, &mut self.scratch)
            .ok()?;
        let value = target.mapping.denormalize(norm, 0.0, 1.0);
        value.is_finite().then_some(value.clamp(0.0, 1.0))
    }

    #[allow(clippy::cast_possible_truncation)] // bounded normalized gains to f32, same strip law
    fn gains_at(&mut self, frame: u64) -> Option<[f32; 2]> {
        let time = MediaTime::new(i64::try_from(frame).ok()?, self.shared.base);
        let beat = BeatPoint::from_beat(self.shared.tempo.media_to_beat(time).ok()?);
        let pos = ControlPosition::at(beat, time);
        let gain = self.plain(self.binding.fader, pos, 1.0)? as f32;
        if self.shared.channels <= 1 || self.binding.pan.is_none() {
            return Some([gain, gain]);
        }
        let pan = self.plain(self.binding.pan, pos, 0.5)?;
        let angle = (pan * std::f64::consts::FRAC_PI_2) as f32;
        Some([gain * angle.cos(), gain * angle.sin()])
    }

    /// Once per graph call. On exceptional unrepresentable time/geometry,
    /// fail closed for the whole post-fader block and increment an explicit
    /// diagnostic. Offline publish observes the same counter.
    pub(super) fn fill(&mut self, frames: usize) -> Option<&[[f32; 2]]> {
        if frames > self.values.len() {
            self.faults.fetch_add(1, Ordering::Relaxed);
            return None;
        }
        let valid = self.clock.head(frames).is_some_and(|head| {
            (0..frames).all(|index| {
                let Some(frame) = u64::try_from(index)
                    .ok()
                    .and_then(|offset| head.checked_add(offset))
                else {
                    return false;
                };
                let Some(gains) = self.gains_at(frame) else {
                    return false;
                };
                self.values[index] = gains;
                true
            })
        });
        if !valid {
            self.values[..frames].fill([0.0; 2]);
            self.faults.fetch_add(1, Ordering::Relaxed);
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
        let mut stage = graph.stage(strip, StripClock::Sequential(31)).unwrap();
        assert_eq!(stage.fill(4).unwrap(), &[[0.75; 2]; 4]);
        assert_eq!(faults.load(Ordering::Relaxed), 0);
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
        let mut stage = graph.stage(strip, StripClock::Sequential(100)).unwrap();
        assert_eq!(stage.fill(2).unwrap(), &[[0.0; 2]; 2]);
        assert_eq!(faults.load(Ordering::Relaxed), 1);
    }
}
