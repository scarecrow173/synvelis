//! Join one completed split callback to its actual master node and terminal.
//! There is one writer (including the processors it invokes) and one latest
//! observation. Neither RT code nor the master owns a terminal boundary.

use std::ops::Range;
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU64, Ordering, fence},
};

use ruviform_media_core::{ClockEpochId, EngineFrame, MediaTime, TimeBase};
use synvelis_project::{BuildMode, Project, RoutingBuildKey, StripId, control::ManualReference};

use super::{ObservedBlock, RoutingControl, RoutingEngine, RoutingRt, TerminalNonFiniteBoundary};

/// Non-RT, read-only access to the existing device reservation counter.
/// This neither retains the engine nor infers a musical or node position.
#[derive(Debug)]
pub struct DeviceReservationClock {
    terminal: std::sync::Weak<TerminalNonFiniteBoundary>,
    epoch: ClockEpochId,
}

impl DeviceReservationClock {
    /// Capture a retirement watermark at the actual control transition.
    /// An obsolete stream cannot supply the replacement's watermark.
    #[must_use]
    pub fn observe(&self) -> Option<EngineFrame> {
        let terminal = self.terminal.upgrade()?;
        Some(EngineFrame::new(self.epoch, terminal.output_frames()))
    }
}

impl RoutingEngine {
    /// Non-RT device clock for discarding unread input on ownership changes.
    #[must_use]
    pub fn device_reservation_clock(&self) -> Option<DeviceReservationClock> {
        Some(DeviceReservationClock {
            terminal: Arc::downgrade(self.nonfinite_root.as_ref()?),
            epoch: ClockEpochId::new(self.epoch.0),
        })
    }
}

impl RoutingControl {
    /// Same stream-scoped observation as the unsplit owner.
    #[must_use]
    pub fn device_reservation_clock(&self) -> Option<DeviceReservationClock> {
        self.engine.device_reservation_clock()
    }
}

/// Session reference inputs for the current master call only.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MasterReferences {
    /// Manual fader reference, before modulation.
    pub fader: Option<ManualReference>,
    /// Manual pan reference, before modulation.
    pub pan: Option<ManualReference>,
}

// Only the exclusive callback owner writes these and the master reads
// them inline on that same thread. No queue, pointer swap or RT drop.
#[derive(Debug, Default)]
struct ReferenceCell {
    value: AtomicU64,
    weight: AtomicU64,
    kind: AtomicU64,
}

impl ReferenceCell {
    fn set(&self, reference: Option<ManualReference>) {
        let (kind, value, weight) = match reference {
            None => {
                self.kind.store(0, Ordering::Relaxed);
                return;
            }
            Some(ManualReference::Held(value)) => (1, value, 0.0),
            Some(ManualReference::Returning { from, weight }) => (2, from, weight),
        };
        self.kind.store(kind, Ordering::Relaxed);
        self.value.store(value.to_bits(), Ordering::Relaxed);
        self.weight.store(weight.to_bits(), Ordering::Relaxed);
    }

    fn get(&self) -> Option<ManualReference> {
        let value = f64::from_bits(self.value.load(Ordering::Relaxed));
        match self.kind.load(Ordering::Relaxed) {
            1 => Some(ManualReference::Held(value)),
            2 => Some(ManualReference::Returning {
                from: value,
                weight: f64::from_bits(self.weight.load(Ordering::Relaxed)),
            }),
            _ => None,
        }
    }
}

impl RoutingRt {
    /// The actual live graph cursor under exclusive callback ownership.
    /// An earlier observed span alone cannot authorize this call.
    #[must_use]
    pub fn current_master_head(&self, prior: &ObservedCallback) -> Option<MediaTime> {
        if prior.latent_node.is_some() {
            return None;
        }
        self.current_input_head(prior)
    }

    /// Live graph input cursor. A delayed output cannot use this as its
    /// own project time. Plugin callers also need the node's actual span.
    #[must_use]
    pub fn current_input_head(&self, prior: &ObservedCallback) -> Option<MediaTime> {
        let head = MediaTime::new(i64::try_from(self.cursor).ok()?, prior.graph.end.base());
        (Arc::ptr_eq(&self.callback_clock, &prior.owner)
            && prior.is_latest()
            && head == prior.graph.end)
            .then_some(head)
    }

    /// Scope the reference input to at most one process call. The same
    /// runtime must own the observed clock and its actual graph cursor.
    #[must_use]
    pub fn stage_master_references<'a>(
        &mut self,
        prior: &'a ObservedCallback,
        input: MasterReferences,
    ) -> Option<MasterAdmission<'a>> {
        self.current_master_head(prior)?;
        let clock = &prior.owner;
        if (input.fader.is_some() && !clock.master_fader.load(Ordering::Relaxed))
            || (input.pan.is_some() && !clock.master_pan.load(Ordering::Relaxed))
            || clock.manual_ticket.load(Ordering::Relaxed) != 0
            || prior.sequence.checked_add(2).is_none()
            || [input.fader, input.pan]
                .into_iter()
                .flatten()
                .any(|reference| match reference {
                    ManualReference::Held(value) => !(0.0..=1.0).contains(&value),
                    ManualReference::Returning { from, weight } => {
                        !(0.0..=1.0).contains(&from) || !(0.0..=1.0).contains(&weight)
                    }
                })
        {
            return None;
        }
        clock.fader.set(input.fader);
        clock.pan.set(input.pan);
        clock.manual_ticket.store(prior.sequence, Ordering::Relaxed);
        Some(MasterAdmission(prior))
    }
}

/// Dropping the admission before processing withdraws the unconsumed input.
/// A call that already ran cannot be cancelled.
pub struct MasterAdmission<'a>(&'a ObservedCallback);

impl Drop for MasterAdmission<'_> {
    fn drop(&mut self) {
        // A guard retained past its call cannot cancel another admission.
        let _ = self.0.owner.manual_ticket.compare_exchange(
            self.0.sequence,
            0,
            Ordering::Relaxed,
            Ordering::Relaxed,
        );
    }
}

/// End of a measured device reservation and the block that produced it.
/// The graph input clock is shared by clips and the strip graph. A
/// delayed output or a plugin scheduler needs its own position evidence.
/// This observation alone supplies neither a device start nor write authority.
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
    /// The master fader can accept references on this input clock.
    pub master_fader: bool,
    /// The master pan can accept references on this input clock.
    pub master_pan: bool,
    /// References consumed by the actual master strip for this block.
    pub master_references: MasterReferences,
    pub(crate) latent_node: Option<ruviform_graph::NodeId>,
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
    manual_ticket: AtomicU64,
    master_fader: AtomicBool,
    master_pan: AtomicBool,
    fader: ReferenceCell,
    pan: ReferenceCell,
    applied_fader: ReferenceCell,
    applied_pan: ReferenceCell,
    sequence: AtomicU64,
    generation: AtomicU64,
    node_start: AtomicU64,
    frames: AtomicU64,
    tempo_revision: AtomicU64,
}

impl CallbackClock {
    pub(super) fn begin(&self) -> u64 {
        // Single writer. Odd until process returns, permanently odd on
        // exhaustion. The release/acquire fences around the payload also
        // cover the SDK's relaxed terminal and status counter accesses.
        let ticket = self.sequence.load(Ordering::Relaxed).saturating_add(1) | 1;
        self.sequence.store(ticket, Ordering::Relaxed);
        fence(Ordering::Release);
        self.frames.store(0, Ordering::Relaxed);
        ticket
    }

    pub(super) fn finish(&self, ticket: u64, success: bool, frames: usize) {
        self.manual_ticket.store(0, Ordering::Relaxed);
        if !success || self.frames.load(Ordering::Relaxed) != frames as u64 {
            self.frames.store(0, Ordering::Relaxed);
        }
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
        (fader, pan): (bool, bool),
    ) -> MasterReferences {
        self.clock.master_fader.store(fader, Ordering::Relaxed);
        self.clock.master_pan.store(pan, Ordering::Relaxed);
        let previous_generation = self.clock.generation.load(Ordering::Relaxed);
        self.clock
            .generation
            .store(self.generation, Ordering::Relaxed);
        self.clock
            .tempo_revision
            .store(self.tempo_revision, Ordering::Relaxed);
        self.clock.node_start.store(self.next, Ordering::Relaxed);
        self.clock.frames.store(frames as u64, Ordering::Relaxed);
        self.next = self.next.saturating_add(frames as u64);
        let input = if self.generation == previous_generation
            && self.clock.manual_ticket.load(Ordering::Relaxed) != 0
        {
            MasterReferences {
                fader: self.clock.fader.get(),
                pan: self.clock.pan.get(),
            }
        } else {
            MasterReferences::default()
        };
        self.clock.applied_fader.set(input.fader);
        self.clock.applied_pan.set(input.pan);
        input
    }
}

impl RoutingEngine {
    pub(super) fn completed_split_frames(&self, generation: u64) -> Option<u64> {
        self.observe_reservation(|block, _, _, _| {
            (block.generation == generation).then_some(())?;
            block
                .call_start_frame
                .checked_add(u64::from(block.call_frames))
        })
    }

    // A complete device reservation establishes its graph generation.
    // Only observed_callback below can additionally certify graph time,
    // continuity and the references actually consumed by the master.
    fn observe_reservation<T>(
        &self,
        inspect: impl FnOnce(ObservedBlock, EngineFrame, u64, &super::SharedStatusSnapshot) -> Option<T>,
    ) -> Option<T> {
        let clock = &self.callback_clock;
        let sequence = clock.sequence.load(Ordering::Acquire);
        if sequence == 0 || !sequence.is_multiple_of(2) {
            return None;
        }
        let terminal = self.nonfinite_root.as_ref()?;
        let end = terminal.output_frames();
        let geometry = terminal.geometry_stats();
        let status = self.rt_status();
        let generation = clock.generation.load(Ordering::Relaxed);
        let call_start_frame = clock.node_start.load(Ordering::Relaxed);
        let call_frames = u32::try_from(clock.frames.load(Ordering::Relaxed)).ok()?;
        if generation == 0
            || generation != status.active_generation
            || generation != self.source_map.as_ref()?.generation
            || generation != self.graph.published_plan().generation
            || call_frames == 0
            || geometry.fault_blocks != 0
            || geometry.valid_output_frames != end
        {
            return None;
        }
        end.checked_sub(u64::from(call_frames))?;
        call_start_frame.checked_add(u64::from(call_frames))?;
        let observed = inspect(
            ObservedBlock {
                generation,
                call_start_frame,
                call_frames,
            },
            EngineFrame::new(ClockEpochId::new(self.epoch.0), end),
            sequence,
            &status,
        )?;
        fence(Ordering::Acquire);
        (clock.sequence.load(Ordering::Relaxed) == sequence).then_some(observed)
    }
}

impl RoutingControl {
    /// Non-RT device coverage only, for rejecting unread input across an
    /// activation. No musical position, rolling or delivery authority.
    #[must_use]
    pub fn device_reservation_frames(&self, generation: u64, end: EngineFrame) -> Option<u32> {
        self.engine.observe_reservation(|block, actual_end, _, _| {
            (block.generation == generation && actual_end == end).then_some(block.call_frames)
        })
    }

    /// Latest complete callback of the current zero-delay realtime graph.
    /// Non-RT only. Never retries a racing read or falls back to an older
    /// block if the master, device or active build cannot be verified.
    #[must_use]
    pub fn observed_callback(&self) -> Option<ObservedCallback> {
        self.observed_input_callback()
            .filter(|c| c.latent_node.is_none())
    }

    /// The graph input span can also be verified for a single latency
    /// source with no upstream delay. Its downstream master has a
    /// different media position and cannot authorize manual references.
    #[must_use]
    pub fn observed_input_callback(&self) -> Option<ObservedCallback> {
        let engine = &self.engine;
        engine.observe_reservation(|block, device_end, sequence, status| {
            let clock = &engine.callback_clock;
            let nonfinite_blocks = engine.nonfinite_root.as_ref()?.stats().affected_blocks;
            // SharedStatus mirrors snapshot losses only when the owner collects.
            let plan_losses = engine.graph.writer_retire_overflows();
            let tempo_revision = clock.tempo_revision.load(Ordering::Relaxed);
            let graph_epoch = engine.strip_control_epoch.load(Ordering::Relaxed);
            let start = i64::try_from(engine.clock.load(Ordering::Relaxed)).ok()?;
            let faults = engine.strip_control_faults();
            let master_fader = clock.master_fader.load(Ordering::Relaxed);
            let master_pan = clock.master_pan.load(Ordering::Relaxed);
            let master_references = MasterReferences {
                fader: clock.applied_fader.get(),
                pan: clock.applied_pan.get(),
            };
            let map = engine.source_map.as_ref()?;
            let plan = engine.graph.published_plan();
            if map.build_key.build_mode != BuildMode::Realtime
                || !plan.delays.is_empty()
                || !plan.feedback.reports.is_empty()
                || faults != 0
                || status.fault_flags != 0
                || plan_losses != 0
            {
                return None;
            }
            let latent_node = if plan.total_latency == 0 {
                None
            } else {
                let mut sources = plan.schedule.iter().filter(|n| n.own_latency != 0);
                let source = sources.next()?;
                if sources.next().is_some()
                    || source.own_latency != source.latency_accum
                    || source.own_latency != plan.total_latency
                    || source.pslot.is_none()
                {
                    return None;
                }
                Some(source.node)
            };
            let graph_end = start.checked_add(i64::from(block.call_frames))?;
            let base = TimeBase::sample_rate(engine.engine.sample_rate).ok()?;
            Some(ObservedCallback {
                block,
                device_end,
                graph: MediaTime::new(start, base)..MediaTime::new(graph_end, base),
                graph_epoch,
                tempo_revision,
                key: map.build_key.clone(),
                sequence,
                latent_node,
                master_fader: latent_node.is_none() && master_fader,
                master_pan: latent_node.is_none() && master_pan,
                master_references,
                nonfinite_blocks,
                owner: Arc::clone(clock),
            })
        })
    }
}
