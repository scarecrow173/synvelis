//! Per-placement gain before mix, shared by ordinary realtime and
//! offline playback. All control/tempo preparation is non-RT.

use std::{
    collections::BTreeMap,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

use ruviform_media_core::{MediaTime, TempoMap, TimeBase};
use synvelis_project::{
    BeatPoint, ClipId, ControlGraph, ControlPosition, Error, EvalPlan, EvalScratch, ParameterRole,
    Project,
    control::{ClipGainControlTarget, clip_gain},
};

use crate::lowering::{ClipWindow, EngineConfig, NodeContent, PlaybackBinding};

struct Shared {
    plan: EvalPlan,
    tempo: TempoMap,
    base: TimeBase,
}

#[derive(Clone, Copy)]
struct Binding {
    control: ClipGainControlTarget,
    window: ClipWindow,
}

/// Generation-owned gain preparation for separate clip nodes. Old clips
/// without explicit `ClipGain` use the existing unity playback path.
pub struct ClipGainGraph {
    shared: Arc<Shared>,
    bindings: BTreeMap<ClipId, Binding>,
    max_frames: usize,
    faults: Arc<AtomicU64>,
}

fn invalid(detail: &str) -> Error {
    Error::ScopeUnavailable {
        detail: detail.into(),
    }
}

impl ClipGainGraph {
    /// Prepare the finite audible clips against their actual playback
    /// windows, not the shared `SourceId` or a guessed source clock.
    ///
    /// # Errors
    /// Unsupported/unaligned clip geometry, stale bake rate, missing
    /// actual playback or invalid control graph. Muted owners are silent.
    pub fn prepare(
        project: &Project,
        engine: EngineConfig,
        playbacks: &[PlaybackBinding],
        faults: Arc<AtomicU64>,
    ) -> Result<Option<Self>, Error> {
        let targets: Vec<_> = project
            .control
            .targets
            .values()
            .filter(|t| t.role == ParameterRole::ClipGain)
            .collect();
        if targets.is_empty() {
            return Ok(None);
        }
        let plan = ControlGraph::compile(project)?;
        let mut bindings = BTreeMap::new();
        for target in targets {
            let clip = clip_gain::validate_inputs(project, target.id)?;
            let owner = &project.clips[&clip];
            if owner.muted {
                continue;
            }
            let grid = clip_gain::exact_grid(project, clip, engine.sample_rate)?;
            if project
                .baked_automation
                .get(&target.id)
                .is_some_and(|baked| baked.sample_rate().get() != engine.sample_rate)
            {
                return Err(invalid("ClipGain baked rate differs from actual playback"));
            }
            let mut candidates = playbacks
                .iter()
                .filter(|binding| binding.content == NodeContent::Clip(clip));
            let binding = candidates
                .next()
                .ok_or_else(|| invalid("ClipGain requires an actual direct playback node"))?;
            let (start, len) = (
                u64::try_from(grid.frames.start().value()).map_err(|_| Error::Overflow)?,
                u64::try_from(grid.frames.end().frames_since(grid.frames.start())?)
                    .map_err(|_| Error::Overflow)?,
            );
            if candidates.next().is_some()
                || binding.source_id != owner.source_id
                || binding.window.engine_start != start
                || binding.window.engine_len != len
                || binding.loop_window.is_some()
                || binding.fade.is_some()
            {
                return Err(invalid(
                    "ClipGain playback identity or frame window changed",
                ));
            }
            bindings.insert(
                clip,
                Binding {
                    control: plan.bind_clip_gain(project, target.id)?,
                    window: binding.window,
                },
            );
        }
        if bindings.is_empty() {
            return Ok(None);
        }
        let tempo = project.tempo_map.compile()?;
        let base = TimeBase::new(1, engine.sample_rate).map_err(|_| Error::Overflow)?;
        Ok(Some(Self {
            shared: Arc::new(Shared { plan, tempo, base }),
            bindings,
            max_frames: engine.block_frames,
            faults,
        }))
    }

    /// Independent scratch for one actual playback node.
    #[must_use]
    pub fn stage(&self, content: NodeContent) -> Option<PreparedClipGain> {
        let NodeContent::Clip(clip) = content else {
            return None;
        };
        let binding = *self.bindings.get(&clip)?;
        Some(PreparedClipGain {
            shared: Arc::clone(&self.shared),
            binding,
            scratch: self.shared.plan.scratch(),
            gains: vec![1.0; self.max_frames].into_boxed_slice(),
            faults: Arc::clone(&self.faults),
        })
    }
}

/// Fixed generation-local gain state. Evaluated once per graph block;
/// the exact same law is consumed by the realtime and offline source
/// nodes. The success path allocates nothing.
pub struct PreparedClipGain {
    shared: Arc<Shared>,
    binding: Binding,
    scratch: EvalScratch,
    gains: Box<[f32]>,
    faults: Arc<AtomicU64>,
}

impl PreparedClipGain {
    #[allow(clippy::cast_possible_truncation)] // bounded normalized amplitude -> sample gain
    fn evaluate(&mut self, first: i64, frames: usize) -> Option<()> {
        if frames > self.gains.len() {
            return None;
        }
        for index in 0..frames {
            let frame = first.checked_add(i64::try_from(index).ok()?)?;
            let within = u64::try_from(frame)
                .ok()
                .and_then(|frame| frame.checked_sub(self.binding.window.engine_start))
                .is_some_and(|local| local < self.binding.window.engine_len);
            self.gains[index] = if within {
                let time = MediaTime::new(frame, self.shared.base);
                let beat = BeatPoint::from_beat(self.shared.tempo.media_to_beat(time).ok()?);
                let value = self
                    .shared
                    .plan
                    .eval_bound_clip_gain_rt_at(
                        self.binding.control,
                        ControlPosition::at(beat, time),
                        &mut self.scratch,
                    )
                    .ok()?;
                if !value.is_finite() || !(0.0..=1.0).contains(&value) {
                    return None;
                }
                value as f32
            } else {
                // Outside the clip the existing source node emits silence.
                1.0
            };
        }
        Some(())
    }

    /// A gain for each frame of the source node, including unity at
    /// non-playing positions. Refusal is whole-block (never partially
    /// applying the original), increments the explicit fault counter.
    pub fn fill(&mut self, first: i64, frames: usize) -> Option<&[f32]> {
        if self.evaluate(first, frames).is_none() {
            self.faults.fetch_add(1, Ordering::Relaxed);
            return None;
        }
        Some(&self.gains[..frames])
    }
}
