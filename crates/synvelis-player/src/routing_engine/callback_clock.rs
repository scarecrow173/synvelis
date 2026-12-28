//! Join one completed split callback to its actual master node and terminal.
//! There is one writer (including the processors it invokes) and one latest
//! observation. Neither RT code nor the master owns a terminal boundary.

use std::ops::Range;
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering, fence},
};

use ruviform_media_core::{ClockEpochId, EngineFrame, MediaTime, TimeBase};
use synvelis_project::control::ManualReference;
use synvelis_project::{BuildMode, Project, RoutingBuildKey, StripId};

mod manual;
pub use manual::{MasterQueueError, QueuedMasterReference};

use super::{ObservedBlock, RoutingControl};

/// End of a measured device reservation and the block that produced it.
/// The graph position is the live strip clock, not a plugin scheduler
/// position. This observation alone neither establishes a device start
/// nor grants permission to write.
#[derive(Clone, Debug)]
pub struct ObservedCallback {
    /// Attach-relative master node window.
    pub block: ObservedBlock,
    /// Actual terminal reservation cursor after this call.
    pub device_end: EngineFrame,
    /// Half-open project span on the clock shared by clips and strips.
    pub graph: Range<MediaTime>,
    /// Strip clock discontinuity counter, independent of device epoch.
    pub graph_epoch: u64,
    /// Tempo map pinned when the observed master was prepared.
    pub tempo_revision: u64,
    /// Build verified against the RT-active generation.
    pub key: RoutingBuildKey,
    sequence: u64,
    nonfinite_blocks: u64,
    owner: Arc<CallbackClock>,
}

impl ObservedCallback {
    /// True until the RT owner starts another call, even one which
    /// reserves no terminal frames.
    #[must_use]
    pub fn is_latest(&self) -> bool {
        self.owner.sequence.load(Ordering::Acquire) == self.sequence
    }

    /// Identifies an unchanged build within one runtime. Numeric IDs
    /// can recur after a session is replaced.
    #[must_use]
    pub fn same_graph(&self, prior: &Self) -> bool {
        Arc::ptr_eq(&self.owner, &prior.owner)
            && self.key == prior.key
            && self.block.generation == prior.block.generation
            && self.tempo_revision == prior.tempo_revision
    }

    /// Exactly one successful callback separates the two observed device
    /// endpoints. Zero, failed, skipped or overlapping calls leave a gap.
    #[must_use]
    pub fn follows(&self, prior: &Self) -> bool {
        self.same_graph(prior)
            && prior.sequence.checked_add(2) == Some(self.sequence)
            && self.graph_epoch == prior.graph_epoch
            && self.nonfinite_blocks == prior.nonfinite_blocks
            && prior.graph.end == self.graph.start
            && self.device_end.same_epoch(prior.device_end)
            && prior
                .device_end
                .frame()
                .checked_add(u64::from(self.block.call_frames))
                == Some(self.device_end.frame())
            && prior
                .block
                .call_start_frame
                .checked_add(u64::from(prior.block.call_frames))
                == Some(self.block.call_start_frame)
    }
}

#[derive(Debug, Default)]
pub(super) struct CallbackClock {
    sequence: AtomicU64,
    generation: AtomicU64,
    node_start: AtomicU64,
    frames: AtomicU64,
    tempo_revision: AtomicU64,
    next_graph_head: AtomicU64,
    master: [manual::MasterSlot; 2],
}

impl CallbackClock {
    pub(super) fn begin(&self) -> u64 {
        // Single writer. Odd until process returns, permanently odd on
        // exhaustion. The release/acquire fences around the payload also
        // cover the SDK's relaxed terminal and status counter accesses.
        let ticket = self.sequence.load(Ordering::Relaxed).saturating_add(1) | 1;
        for slot in &self.master {
            slot.snapshot();
        }
        self.sequence.store(ticket, Ordering::Relaxed);
        fence(Ordering::Release);
        self.frames.store(0, Ordering::Relaxed);
        ticket
    }

    pub(super) fn finish(&self, ticket: u64, success: bool, frames: usize, cursor: u64) {
        if !success || self.frames.load(Ordering::Relaxed) != frames as u64 {
            self.frames.store(0, Ordering::Relaxed);
        }
        self.next_graph_head.store(cursor, Ordering::Relaxed);
        self.sequence
            .store(ticket.saturating_add(1), Ordering::Release);
    }
}

/// Lives in the existing master processor. A prepared or superseded
/// processor that never ran cannot stamp the callback.
pub(crate) struct MasterCursor {
    clock: Arc<CallbackClock>,
    generation: u64,
    tempo_revision: u64,
    next: u64,
}

impl MasterCursor {
    pub(super) fn for_strip(
        clock: &Arc<CallbackClock>,
        project: &Project,
        strip: StripId,
        generation: u64,
    ) -> Option<Self> {
        let master = project.routing.buses.get(&project.routing.master)?;
        (master.strip == strip).then(|| Self {
            clock: Arc::clone(clock),
            generation,
            tempo_revision: project.tempo_map.revision,
            next: 0,
        })
    }

    pub(crate) fn observe(
        &mut self,
        frames: usize,
        supported: [bool; 2],
    ) -> [Option<ManualReference>; 2] {
        self.clock
            .generation
            .store(self.generation, Ordering::Relaxed);
        self.clock
            .tempo_revision
            .store(self.tempo_revision, Ordering::Relaxed);
        self.clock.node_start.store(self.next, Ordering::Relaxed);
        self.clock.frames.store(frames as u64, Ordering::Relaxed);
        self.next = self.next.saturating_add(frames as u64);
        let call = self.clock.sequence.load(Ordering::Relaxed);
        std::array::from_fn(|i| self.clock.master[i].take(supported[i], call, self.generation))
    }
}

impl RoutingControl {
    /// Latest complete callback of the current zero-delay realtime graph.
    /// Non-RT only. Never retries a racing read or falls back to an older
    /// block if the master, device or active build cannot be verified.
    #[must_use]
    pub fn observed_callback(&self) -> Option<ObservedCallback> {
        let engine = &self.engine;
        let clock = &engine.callback_clock;
        let sequence = clock.sequence.load(Ordering::Acquire);
        if sequence == 0 || !sequence.is_multiple_of(2) {
            return None;
        }
        let terminal = engine.nonfinite_root.as_ref()?;
        let end = terminal.output_frames();
        let geometry = terminal.geometry_stats();
        let nonfinite_blocks = terminal.stats().affected_blocks;
        let status = engine.rt_status();
        // SharedStatus mirrors snapshot losses only when the owner collects.
        let plan_losses = engine.graph.writer_retire_overflows();
        let generation = clock.generation.load(Ordering::Relaxed);
        let call_start_frame = clock.node_start.load(Ordering::Relaxed);
        let call_frames = u32::try_from(clock.frames.load(Ordering::Relaxed)).ok()?;
        let tempo_revision = clock.tempo_revision.load(Ordering::Relaxed);
        let graph_epoch = engine.strip_control_epoch.load(Ordering::Relaxed);
        let start = i64::try_from(engine.clock.load(Ordering::Relaxed)).ok()?;
        let next = i64::try_from(clock.next_graph_head.load(Ordering::Relaxed)).ok()?;
        let faults = engine.strip_control_faults();
        fence(Ordering::Acquire);
        if clock.sequence.load(Ordering::Relaxed) != sequence {
            return None;
        }
        let map = engine.source_map.as_ref()?;
        let plan = engine.graph.published_plan();
        if generation == 0
            || generation != status.active_generation
            || generation != map.generation
            || generation != plan.generation
            || map.build_key.build_mode != BuildMode::Realtime
            || plan.total_latency != 0
            || !plan.delays.is_empty()
            || !plan.feedback.reports.is_empty()
            || call_frames == 0
            || faults != 0
            || status.fault_flags != 0
            || plan_losses != 0
            || geometry.fault_blocks != 0
            || geometry.valid_output_frames != end
        {
            return None;
        }
        end.checked_sub(u64::from(call_frames))?;
        call_start_frame.checked_add(u64::from(call_frames))?;
        let graph_end = start.checked_add(i64::from(call_frames))?;
        if next != graph_end {
            return None;
        }
        let base = TimeBase::sample_rate(engine.engine.sample_rate).ok()?;
        Some(ObservedCallback {
            block: ObservedBlock {
                generation,
                call_start_frame,
                call_frames,
            },
            device_end: EngineFrame::new(ClockEpochId::new(engine.epoch.0), end),
            graph: MediaTime::new(start, base)..MediaTime::new(graph_end, base),
            graph_epoch,
            tempo_revision,
            key: map.build_key.clone(),
            sequence,
            nonfinite_blocks,
            owner: Arc::clone(clock),
        })
    }
}
