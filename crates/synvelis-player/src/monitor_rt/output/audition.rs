//! One explicit prepared PCM block on the negotiated monitor route.

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use ruviform_audio_core::ChannelLayout;
use synvelis_project::controller::ProjectRevisionLease;
use synvelis_recording::MonitorRoute;

use super::{
    MonitorAuditionPermit, MonitorOutputCallback, MonitorOutputControl, MonitorOutputError, silence,
};
use crate::monitor_rt::{
    MonitorRtControlError, MonitorRtSchedule, MonitorRtSegment, cue::CueBlock,
};

struct AuditionGuards {
    scopes: [MonitorAuditionPermit; 2],
    revision: Option<ProjectRevisionLease>,
}

impl AuditionGuards {
    fn is_live(&self) -> bool {
        self.scopes.iter().all(MonitorAuditionPermit::is_live)
            && self
                .revision
                .as_ref()
                .is_none_or(ProjectRevisionLease::is_live)
    }
}

/// A block owned off RT and borrowed by only its negotiated audio callback.
pub struct MonitorAuditionBlock {
    planes: [Box<[f32]>; 2],
    sequence: u64,
    tag: u64,
    ordinal: u64,
    live: Arc<AtomicBool>,
    guards: Option<AuditionGuards>,
    rendered: AtomicBool,
}

/// An exact block copied to the monitor plane in software, not device output.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MonitorAuditionReceipt {
    /// Monitor schedule sequence.
    pub sequence: u64,
    /// Frames copied to the independent PCM monitor buffer.
    pub frames: usize,
}

/// Failure to queue or process a dedicated audition block.
#[derive(Debug)]
pub enum MonitorAuditionError {
    /// The sink must be stereo F32 at 48 kHz.
    Format,
    /// Invalid PCM length, sample or reserved sequence.
    Block,
    /// Earlier schedule packets must be consumed before entering audition.
    Busy,
    /// This output owner's audition identities are exhausted.
    Exhausted,
    /// The existing monitor route producer refused the packet.
    Queue(MonitorRtControlError),
    /// Wrong owner, retired, or already consumed block.
    Expired,
    /// Graph returned without applying the exact valid audition route.
    RouteRejected,
    /// The prepared graph could not process or copy its output.
    Output(MonitorOutputError),
}

impl MonitorAuditionBlock {
    /// Historical receipt for this block, not the current selection.
    #[must_use]
    pub fn receipt(&self) -> Option<MonitorAuditionReceipt> {
        self.rendered
            .load(Ordering::Acquire)
            .then_some(MonitorAuditionReceipt {
                sequence: self.sequence,
                frames: self.planes[0].len(),
            })
    }
}

impl MonitorOutputControl {
    /// Queue one full Playback tile with already prepared monitor PCM.
    ///
    /// Off RT only. There must be no earlier queued route packet. Pass
    /// the returned block to the matching callback, not to ordinary audio
    /// routing: the ordinary callback consumes tagged packets as silence.
    /// Project identity, revision, transport and provenance are the caller's
    /// responsibility. This API does not select or open a device.
    ///
    /// # Errors
    /// Wrong negotiated format, malformed PCM, pending route work,
    /// exhausted identity or schedule rejection.
    pub fn queue_audition_block(
        &mut self,
        sequence: u64,
        planes: [Box<[f32]>; 2],
    ) -> Result<MonitorAuditionBlock, MonitorAuditionError> {
        self.queue_audition_inner(sequence, planes, None)
    }

    /// Queue a block under two caller-owned lifetime permits (off RT).
    ///
    /// A caller can bind distinct owners such as selection and transport
    /// lifetimes. Neither permit proves Project identity, PCM provenance,
    /// consent, a negotiated device, or which owners supplied the permits.
    ///
    /// # Errors
    /// A retired permit or any ordinary audition setup/queue refusal.
    pub fn queue_guarded_audition_block(
        &mut self,
        sequence: u64,
        planes: [Box<[f32]>; 2],
        guards: [MonitorAuditionPermit; 2],
    ) -> Result<MonitorAuditionBlock, MonitorAuditionError> {
        self.queue_audition_inner(
            sequence,
            planes,
            Some(AuditionGuards {
                scopes: guards,
                revision: None,
            }),
        )
    }

    /// Same guarded queue, additionally bound to the current project epoch.
    /// The caller still validates the origin, selected source and PCM.
    ///
    /// # Errors
    /// A retired guard/epoch or the ordinary queue refusal.
    pub fn queue_revision_guarded_audition_block(
        &mut self,
        sequence: u64,
        planes: [Box<[f32]>; 2],
        scopes: [MonitorAuditionPermit; 2],
        revision: ProjectRevisionLease,
    ) -> Result<MonitorAuditionBlock, MonitorAuditionError> {
        self.queue_audition_inner(
            sequence,
            planes,
            Some(AuditionGuards {
                scopes,
                revision: Some(revision),
            }),
        )
    }

    fn queue_audition_inner(
        &mut self,
        sequence: u64,
        planes: [Box<[f32]>; 2],
        guards: Option<AuditionGuards>,
    ) -> Result<MonitorAuditionBlock, MonitorAuditionError> {
        if guards.as_ref().is_some_and(|guards| !guards.is_live()) {
            return Err(MonitorAuditionError::Expired);
        }
        if self.format.layout != ChannelLayout::Stereo || self.format.sample_rate.get() != 48_000 {
            return Err(MonitorAuditionError::Format);
        }
        let frames = planes[0].len();
        if frames == 0
            || frames > self.control.max_block_frames
            || sequence == u64::MAX
            || planes[1].len() != frames
            || !planes
                .iter()
                .flat_map(|plane| plane.iter())
                .all(|sample| sample.is_finite())
        {
            return Err(MonitorAuditionError::Block);
        }
        let frames = u32::try_from(frames).map_err(|_| MonitorAuditionError::Block)?;
        let status = self.control.status();
        if status.popped_packets.load(Ordering::Acquire) != self.control.submitted_packets {
            return Err(MonitorAuditionError::Busy);
        }
        let tag = self
            .audition_generation
            .checked_add(1)
            .ok_or(MonitorAuditionError::Exhausted)?;
        let schedule = MonitorRtSchedule::tile(
            sequence,
            frames,
            &[MonitorRtSegment::new(0, frames, MonitorRoute::Playback)],
            self.control.max_block_frames,
        )
        .map_err(|error| {
            MonitorAuditionError::Queue(MonitorRtControlError::InvalidSchedule(error))
        })?;
        self.schedule()
            .enqueue_tagged(schedule, CueBlock::default(), tag)
            .map_err(MonitorAuditionError::Queue)?;
        self.audition_generation = tag;
        self.control
            .status()
            .audition_active
            .store(tag, Ordering::Release);
        Ok(MonitorAuditionBlock {
            planes,
            sequence,
            tag,
            ordinal: self.control.submitted_packets,
            live: Arc::clone(&self.live),
            guards,
            rendered: AtomicBool::new(false),
        })
    }

    /// Retire audition for subsequent callback entry. Does not wait on an
    /// in-flight callback. A pending retired tile drains as silence on an
    /// ordinary callback without clearing or substituting other packets.
    pub fn retire_audition(&mut self) {
        self.control
            .status()
            .audition_active
            .store(0, Ordering::Release);
    }
}

impl MonitorOutputCallback {
    /// Copy one exact tagged block through the existing monitor graph.
    ///
    /// Only monitor PCM is written; borrowed PCM, master and capture are not
    /// mutated. Release owned blocks off RT. No graph-Ok-only acknowledgement
    /// and no device-presentation claim. Retirement observed at entry or
    /// after copy clears the monitor buffer and prevents a new receipt. It
    /// does not synchronize with the device or recall a completed callback.
    ///
    /// # Errors
    /// Wrong owner, retired or consumed block, invalid output shape/graph,
    /// or a missing or rejected schedule. Only monitor output is silenced.
    pub fn process_audition(
        &mut self,
        block: &MonitorAuditionBlock,
        monitor: &mut [&mut [f32]],
    ) -> Result<MonitorAuditionReceipt, MonitorAuditionError> {
        self.process_audition_at_copy(block, monitor, || {})
    }

    fn process_audition_at_copy(
        &mut self,
        block: &MonitorAuditionBlock,
        monitor: &mut [&mut [f32]],
        after_copy: impl FnOnce(),
    ) -> Result<MonitorAuditionReceipt, MonitorAuditionError> {
        let result = self.process_audition_inner(block, monitor, after_copy);
        if result.is_err() {
            silence(monitor);
        }
        result
    }

    fn live_audition(&self, block: &MonitorAuditionBlock) -> bool {
        self.live.load(Ordering::Acquire)
            && self.status.audition_active.load(Ordering::Acquire) == block.tag
            && block
                .guards
                .as_ref()
                .is_none_or(AuditionGuards::is_live)
    }

    fn process_audition_inner(
        &mut self,
        block: &MonitorAuditionBlock,
        monitor: &mut [&mut [f32]],
        after_copy: impl FnOnce(),
    ) -> Result<MonitorAuditionReceipt, MonitorAuditionError> {
        if !Arc::ptr_eq(&self.live, &block.live)
            || !self.live_audition(block)
            || self.status.popped_packets.load(Ordering::Relaxed) != block.ordinal.wrapping_sub(1)
        {
            return Err(MonitorAuditionError::Expired);
        }
        let frames = block.planes[0].len();
        let applied = self.status.applied_blocks();
        let written = self.status.output_frames();
        self.status
            .audition_expected
            .store(block.tag, Ordering::Relaxed);
        let result = self.process_inner(&[&block.planes[0], &block.planes[1]], None, monitor);
        self.status.audition_expected.store(0, Ordering::Relaxed);
        result.map_err(MonitorAuditionError::Output)?;
        after_copy();
        // A later observation can suppress output, not synchronize with the
        // OS/driver or guarantee cancellation of concurrent callbacks.
        if !self.live_audition(block) {
            return Err(MonitorAuditionError::Expired);
        }
        // Inspect the witnesses on the sole callback which drove the node.
        if self.status.applied_blocks() != applied.wrapping_add(1)
            || self.status.output_frames() != written.wrapping_add(frames as u64)
            || self.status.last_applied_sequence() != block.sequence
            || self.status.audition_applied.load(Ordering::Relaxed) != block.tag
            || self.status.popped_packets.load(Ordering::Relaxed) != block.ordinal
        {
            return Err(MonitorAuditionError::RouteRejected);
        }
        block.rendered.store(true, Ordering::Release);
        Ok(MonitorAuditionReceipt {
            sequence: block.sequence,
            frames,
        })
    }
}

#[cfg(test)]
mod tests;
