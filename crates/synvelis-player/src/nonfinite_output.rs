//! Terminal device-output policy for NaN and signed infinities.
//!
//! Synvelis owns the product meaning of the Ruviform non-finite policy
//! seam at the playback graph's device-output boundary. The boundary is
//! a terminal processor inserted between the master output chain and the
//! device sink. Its policy is fixed when the routing engine is prepared;
//! changing it means constructing a differently configured engine, never
//! mutating RT callback state.
//!
//! The RT path is bounded by `frames × channels`: it copies the block
//! through prepare-time scratch, applies Ruviform's bounded scan/apply
//! mechanism, writes the boundary output, updates atomics, and performs
//! one non-blocking fixed-size ring push. It does not allocate, block,
//! perform I/O, or format strings.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use ruviform_audio::typed::{GraphProcessor, NodeIo};
use ruviform_audio_core::{NonFiniteBlockReport, NonFiniteOutcome, NonFinitePolicy};
use ruviform_rt::{Producer, RtContext};

/// Default capacity of each generation's bounded RT → non-RT event ring.
pub const DEFAULT_NONFINITE_NOTIFICATION_CAPACITY: usize = 64;

/// Preparation-time terminal output policy configuration.
///
/// The product default is [`NonFinitePolicy::Replace`] with positive
/// zero. `replacement` must be finite even for policies that do not use
/// it, and `notification_capacity` must be non-zero. The values are
/// immutable for the life of the routing engine.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct NonFiniteOutputConfig {
    /// Policy applied to non-finite samples observed at the device-output
    /// boundary.
    pub policy: NonFinitePolicy,
    /// Finite substitute used by [`NonFinitePolicy::Replace`]. Positive
    /// zero is the product default.
    pub replacement: f32,
    /// Fixed capacity of each generation's RT → non-RT event ring.
    pub notification_capacity: usize,
}

impl Default for NonFiniteOutputConfig {
    fn default() -> Self {
        Self {
            policy: NonFinitePolicy::Replace,
            replacement: 0.0,
            notification_capacity: DEFAULT_NONFINITE_NOTIFICATION_CAPACITY,
        }
    }
}

impl NonFiniteOutputConfig {
    /// Validates the preparation-time configuration.
    ///
    /// # Errors
    /// [`NonFiniteOutputConfigError`] when the replacement is non-finite,
    /// the event capacity is zero, or the policy is unknown to this build.
    pub fn validate(&self) -> Result<(), NonFiniteOutputConfigError> {
        if !self.replacement.is_finite() {
            return Err(NonFiniteOutputConfigError::InvalidReplacement);
        }
        if self.notification_capacity == 0 {
            return Err(NonFiniteOutputConfigError::InvalidNotificationCapacity);
        }
        match self.policy {
            NonFinitePolicy::Propagate | NonFinitePolicy::Reject | NonFinitePolicy::Replace => {
                Ok(())
            }
            _ => Err(NonFiniteOutputConfigError::UnsupportedPolicy),
        }
    }
}

/// Invalid terminal non-finite output configuration.
#[non_exhaustive]
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum NonFiniteOutputConfigError {
    /// The configured replacement value was NaN or infinite.
    InvalidReplacement,
    /// The notification ring capacity was zero.
    InvalidNotificationCapacity,
    /// The policy variant is not implemented by this version.
    UnsupportedPolicy,
    /// The engine geometry cannot prepare the boundary scratch.
    InvalidGeometry,
}

impl core::fmt::Display for NonFiniteOutputConfigError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::InvalidReplacement => f.write_str("non-finite replacement must be finite"),
            Self::InvalidNotificationCapacity => {
                f.write_str("non-finite notification capacity must be non-zero")
            }
            Self::UnsupportedPolicy => f.write_str("unsupported non-finite output policy"),
            Self::InvalidGeometry => f.write_str("invalid non-finite output geometry"),
        }
    }
}

impl std::error::Error for NonFiniteOutputConfigError {}

/// Point-in-time terminal output counters.
///
/// Counts are cumulative for the lifetime of the routing engine, across
/// graph generations. Event records can be dropped when a bounded ring is
/// full or when a generation that still has undrained records retires;
/// `dropped_notifications` makes that loss observable.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct NonFiniteOutputStats {
    /// Number of output blocks containing at least one non-finite sample.
    pub affected_blocks: u64,
    /// Total number of non-finite samples observed before policy application.
    pub affected_samples: u64,
    /// Number of non-finite samples replaced with the finite substitute.
    pub substituted_samples: u64,
    /// Number of output blocks rejected into positive-zero silence.
    pub rejected_blocks: u64,
    /// Number of fixed-size event records dropped without being drained.
    pub dropped_notifications: u64,
}

#[derive(Debug, Default)]
pub(crate) struct SharedNonFiniteTelemetry {
    affected_blocks: AtomicU64,
    affected_samples: AtomicU64,
    substituted_samples: AtomicU64,
    rejected_blocks: AtomicU64,
    dropped_notifications: AtomicU64,
}

impl SharedNonFiniteTelemetry {
    pub(crate) fn snapshot(&self) -> NonFiniteOutputStats {
        NonFiniteOutputStats {
            affected_blocks: self.affected_blocks.load(Ordering::Relaxed),
            affected_samples: self.affected_samples.load(Ordering::Relaxed),
            substituted_samples: self.substituted_samples.load(Ordering::Relaxed),
            rejected_blocks: self.rejected_blocks.load(Ordering::Relaxed),
            dropped_notifications: self.dropped_notifications.load(Ordering::Relaxed),
        }
    }

    pub(crate) fn record_dropped(&self, count: u64) {
        if count > 0 {
            self.dropped_notifications
                .fetch_add(count, Ordering::Relaxed);
        }
    }
}

/// Terminal boundary processor. One instance is prepared per graph
/// generation; telemetry and output-position accounting are shared so the
/// product counters describe the engine's continuous output stream rather
/// than one immutable plan.
pub(crate) struct NonFiniteOutputProcessor {
    policy: NonFinitePolicy,
    replacement: f32,
    channels: usize,
    scratch: Vec<f32>,
    producer: Producer<NonFiniteBlockReport>,
    telemetry: Arc<SharedNonFiniteTelemetry>,
    output_frames: Arc<AtomicU64>,
}

impl NonFiniteOutputProcessor {
    pub(crate) fn prepare(
        config: NonFiniteOutputConfig,
        channels: usize,
        max_frames: usize,
        producer: Producer<NonFiniteBlockReport>,
        telemetry: Arc<SharedNonFiniteTelemetry>,
        output_frames: Arc<AtomicU64>,
    ) -> Result<Self, NonFiniteOutputConfigError> {
        config.validate()?;
        let len = channels
            .checked_mul(max_frames)
            .filter(|len| *len > 0)
            .ok_or(NonFiniteOutputConfigError::InvalidGeometry)?;
        Ok(Self {
            policy: config.policy,
            replacement: config.replacement,
            channels,
            scratch: vec![0.0; len],
            producer,
            telemetry,
            output_frames,
        })
    }

    fn write_scratch_output(&self, io: &mut NodeIo<'_>, frames: usize) {
        if let Some(mut output) = io.output(0) {
            for channel in 0..self.channels.min(output.channels()) {
                if let Some(dst) = output.channel_mut(channel) {
                    let start = channel * frames;
                    dst[..frames].copy_from_slice(&self.scratch[start..start + frames]);
                }
            }
        }
    }

    fn write_zero_output(io: &mut NodeIo<'_>, frames: usize) {
        if let Some(mut output) = io.output(0) {
            for channel in 0..output.channels() {
                if let Some(dst) = output.channel_mut(channel) {
                    dst[..frames].fill(0.0);
                }
            }
        }
    }
}

impl GraphProcessor for NonFiniteOutputProcessor {
    fn process(&mut self, io: &mut NodeIo<'_>, _ctx: &RtContext) {
        let frames = io.frames();
        if frames == 0 || frames > self.scratch.len() / self.channels {
            return;
        }
        let first_frame = self
            .output_frames
            .fetch_add(frames as u64, Ordering::Relaxed);
        let len = frames * self.channels;

        {
            let Some(input) = io.input(0) else {
                Self::write_zero_output(io, frames);
                return;
            };
            if input.channels() != self.channels {
                drop(input);
                Self::write_zero_output(io, frames);
                return;
            }
            for channel in 0..self.channels {
                let start = channel * frames;
                if let Some(src) = input.channel(channel) {
                    self.scratch[start..start + frames].copy_from_slice(&src[..frames]);
                } else {
                    self.scratch[start..start + frames].fill(0.0);
                }
            }
        }

        let applied = ruviform_dsp::apply_policy_planar_f32(
            &mut self.scratch[..len],
            self.channels,
            self.policy,
            self.replacement,
        );
        let (scan, outcome) = match applied {
            Ok(scan) if scan.non_finite_samples == 0 => {
                self.write_scratch_output(io, frames);
                return;
            }
            Ok(scan) => {
                let outcome = match self.policy {
                    NonFinitePolicy::Propagate => NonFiniteOutcome::Propagated,
                    NonFinitePolicy::Replace => NonFiniteOutcome::Replaced,
                    // A future unknown variant is conservatively treated as a
                    // rejected terminal block rather than panicking in RT.
                    _ => NonFiniteOutcome::Rejected,
                };
                (scan, outcome)
            }
            Err(ruviform_dsp::NonFiniteApplyError::Rejected { scan }) => {
                self.scratch[..len].fill(0.0);
                (scan, NonFiniteOutcome::Rejected)
            }
            Err(_) => {
                Self::write_zero_output(io, frames);
                return;
            }
        };
        if outcome == NonFiniteOutcome::Rejected {
            self.scratch[..len].fill(0.0);
        }
        self.write_scratch_output(io, frames);

        self.telemetry
            .affected_blocks
            .fetch_add(1, Ordering::Relaxed);
        self.telemetry
            .affected_samples
            .fetch_add(scan.non_finite_samples as u64, Ordering::Relaxed);
        match outcome {
            NonFiniteOutcome::Replaced => {
                self.telemetry
                    .substituted_samples
                    .fetch_add(scan.non_finite_samples as u64, Ordering::Relaxed);
            }
            NonFiniteOutcome::Rejected => {
                self.telemetry
                    .rejected_blocks
                    .fetch_add(1, Ordering::Relaxed);
            }
            _ => {}
        }
        let report = NonFiniteBlockReport {
            first_frame,
            frames,
            channels: self.channels,
            affected_samples: scan.non_finite_samples,
            outcome,
            first_sample: scan.first_sample,
        };
        if self.producer.try_push(report).is_err() {
            self.telemetry
                .dropped_notifications
                .fetch_add(1, Ordering::Relaxed);
        }
    }
}
