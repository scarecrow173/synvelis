//! Optional sealed-output metering. Monitor routing and proposed gain
//! never enter the file path. No meaningful loudness is synthesized from silence.
use super::{Delivery, DeliveryEvidence};
use ruviform_audio::render::OutputFacts;
use ruviform_audio_analysis::{LoudnessMeter, LoudnessRangeMeter, LoudnessState, TruePeak4x};
use ruviform_audio_core::SampleFormat;
use ruviform_io_file::SealedFile;
use ruviform_media_io::{Error, ErrorKind, Result};
use sha2::{Digest, Sha256};
use std::io::{Read, Seek, SeekFrom};

/// Whether a failed or incomplete measurement blocks publication.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QcMode {
    /// Diagnostics only; never reinterpret failure as pass.
    Report,
    /// Reject before publication unless both required measurements pass.
    RequirePass,
}

/// Explicit delivery target. None of these settings modifies a gain.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DeliveryQc {
    /// Full-programme integrated target.
    pub integrated_target_lufs: f64,
    /// Highest channel true peak allowed.
    pub peak_limit_dbtp: f64,
    /// Symmetric loudness tolerance.
    pub tolerance_lu: f64,
    /// Publication policy.
    pub mode: QcMode,
}

/// Prediction, not evidence that a gain was applied.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GainAdvice {
    /// Gain required to reach the loudness target.
    pub requested_db: f64,
    /// Gain allowed by the true peak limit.
    pub maximum_db: f64,
    /// Minimum of requested and permitted change.
    pub suggested_db: f64,
    /// The suggested linear gain still misses the target band.
    pub target_limited: bool,
}

/// Unavailable never means 0 LU or a measured -70 LUFS.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QcState {
    /// Both measured values are in bounds.
    Pass,
    /// At least one target is missed.
    Fail,
    /// No complete 400ms window.
    TooShort,
    /// Complete input but no gated loudness.
    BelowGate,
    /// Unsupported rate, format or layout.
    Unsupported,
    /// Bounded meter could not continue or produced non-finite output.
    Unavailable,
}

impl DeliveryQc {
    pub(crate) fn valid(self) -> bool {
        self.integrated_target_lufs.is_finite()
            && self.peak_limit_dbtp.is_finite()
            && self.tolerance_lu.is_finite()
            && self.tolerance_lu >= 0.
    }
    /// Assess known observations. Unavailable and invalid settings yield no gain.
    #[must_use]
    pub fn assess(self, integrated: f64, peak: f64) -> Option<(QcState, GainAdvice)> {
        let requested_db = self.integrated_target_lufs - integrated;
        let maximum_db = self.peak_limit_dbtp - peak;
        if !self.valid() || !requested_db.is_finite() || !maximum_db.is_finite() {
            return None;
        }
        let suggested_db = requested_db.min(maximum_db);
        let passed = requested_db.abs() <= self.tolerance_lu && maximum_db >= 0.;
        Some((
            if passed { QcState::Pass } else { QcState::Fail },
            GainAdvice {
                requested_db,
                maximum_db,
                suggested_db,
                target_limited: (requested_db - suggested_db).abs() > self.tolerance_lu,
            },
        ))
    }
}

/// Measurements of the exact final PCM, before the publish decision.
/// A report is not evidence of publication: check the export outcome.
#[derive(Debug, Clone, PartialEq)]
pub struct DeliveryMeasurement {
    /// Final interleaved PCM digest, including dither and tail.
    pub pcm_sha256: [u8; 32],
    /// Absolute first sample.
    pub start: u64,
    /// Absolute exclusive end, including tail.
    pub end: u64,
    /// Authoritative sample rate.
    pub rate: u32,
    /// Fixed master layout, 1 = mono, 2 = stereo.
    pub channels: u32,
    /// Meter implementation family and version.
    pub algorithm: &'static str,
    /// Requested gate.
    pub policy: DeliveryQc,
    /// Diagnostic result.
    pub state: QcState,
    /// Count after both loudness gates.
    pub valid_blocks: usize,
    /// Programme level, never a display fallback.
    pub integrated_lufs: Option<f64>,
    /// Maximum finite channel true peak.
    pub peak_dbtp: Option<f64>,
    /// Optional short-term loudness range, separate from acceptance.
    pub lra_lu: Option<f64>,
    /// Prediction only, absent unless both measurements are valid.
    pub advice: Option<GainAdvice>,
}

const BLOCK: usize = 4096;
fn invalid() -> Error {
    Error::from_kind(ErrorKind::InvalidData)
}
fn io(e: std::io::Error) -> Error {
    Error::with_source(ErrorKind::Io, e)
}

fn sample(format: SampleFormat, bytes: &[u8]) -> Option<f64> {
    Some(match format {
        SampleFormat::S16 => f64::from(i16::from_le_bytes(bytes.try_into().ok()?)) / 32768.,
        SampleFormat::F32 => f64::from(f32::from_le_bytes(bytes.try_into().ok()?)),
        SampleFormat::U8 => (f64::from(*bytes.first()?) - 128.) / 128.,
        SampleFormat::S24 => {
            f64::from(i32::from_le_bytes([0, bytes[0], bytes[1], bytes[2]])) / 2_147_483_648.
        }
        SampleFormat::S32 => f64::from(i32::from_le_bytes(bytes.try_into().ok()?)) / 2_147_483_648.,
        _ => return None,
    })
}

impl Delivery {
    pub(super) fn measure(
        &self,
        source: &mut SealedFile,
        facts: &OutputFacts,
        evidence: &DeliveryEvidence,
    ) -> Result<()> {
        let Some(policy) = self.qc else {
            return Ok(());
        };
        let mut report = DeliveryMeasurement {
            pcm_sha256: evidence.pcm_sha256,
            start: facts.range_start,
            end: facts.range_end_with_tail,
            rate: facts.sample_rate.get(),
            channels: facts.layout.channels(),
            algorithm: "RF/48k/K-gated+TP4x+file-LRA/v1",
            policy,
            state: QcState::Unavailable,
            valid_blocks: 0,
            integrated_lufs: None,
            peak_dbtp: None,
            lra_lu: None,
            advice: None,
        };
        if report.rate != 48000
            || !(1..=2).contains(&report.channels)
            || !matches!(
                self.format,
                SampleFormat::S16
                    | SampleFormat::S24
                    | SampleFormat::S32
                    | SampleFormat::U8
                    | SampleFormat::F32
            )
        {
            report.state = QcState::Unsupported;
        } else {
            self.read_meters(source, facts, &mut report)?;
        }
        let reject = policy.mode == QcMode::RequirePass && report.state != QcState::Pass;
        self.state.lock().map_err(|_| invalid())?.measurement = Some(report);
        if reject {
            return Err(invalid());
        }
        Ok(())
    }

    fn read_meters(
        &self,
        source: &mut SealedFile,
        facts: &OutputFacts,
        report: &mut DeliveryMeasurement,
    ) -> Result<()> {
        let channels = report.channels as usize;
        let width = usize::from(self.format.bits_per_sample()) / 8;
        let frames = self.plan.frames;
        let Ok(windows) = usize::try_from(frames / 4800 + 16) else {
            return Ok(());
        };
        if windows > 1_000_000 {
            return Ok(());
        }
        let Ok(mut integrated) =
            LoudnessMeter::prepare(facts.sample_rate, facts.layout, BLOCK, windows)
        else {
            return Ok(());
        };
        let mut range =
            LoudnessRangeMeter::prepare(facts.sample_rate, facts.layout, BLOCK, windows).ok();
        let Ok(tp) = TruePeak4x::prepare(facts.sample_rate, BLOCK) else {
            return Ok(());
        };
        let mut peaks = vec![tp; channels];
        let mut file = source
            .open_readback()
            .map_err(|e| Error::with_source(ErrorKind::Io, e))?;
        file.seek(SeekFrom::Start(self.plan.header_bytes))
            .map_err(io)?;
        let mut planes = vec![vec![0f64; BLOCK]; channels];
        let mut buf = vec![0; BLOCK * width * channels];
        let mut hash = Sha256::new();
        let mut remaining = frames;
        while remaining > 0 {
            let n = usize::try_from(remaining).unwrap_or(usize::MAX).min(BLOCK);
            let pcm = &mut buf[..n * channels * width];
            file.read_exact(pcm).map_err(io)?;
            hash.update(&*pcm);
            for (frame, chunk) in pcm.chunks_exact(width * channels).enumerate() {
                for (ch, wire) in chunk.chunks_exact(width).enumerate() {
                    planes[ch][frame] = sample(self.format, wire).ok_or_else(invalid)?;
                }
            }
            let slices: Vec<_> = planes.iter().map(|p| &p[..n]).collect();
            if integrated.push(&slices).is_err() {
                return Ok(());
            }
            for (peak, input) in peaks.iter_mut().zip(&slices) {
                if peak.push(input).is_err() {
                    return Ok(());
                }
            }
            if range.as_mut().is_some_and(|m| m.push(&slices).is_err()) {
                range = None;
            }
            remaining -= n as u64;
        }
        if <[u8; 32]>::from(hash.finalize()) != report.pcm_sha256 {
            return Err(invalid());
        }
        let value = integrated.report();
        report.valid_blocks = value.relative_count;
        report.integrated_lufs = value.integrated_lkfs.filter(|n| n.is_finite());
        report.peak_dbtp = peaks
            .iter_mut()
            .filter_map(|p| p.finish()?.dbtp)
            .filter(|n| n.is_finite())
            .reduce(f64::max);
        report.lra_lu = range
            .and_then(|mut r| r.finish_file().ok()?.range_lu)
            .filter(|n| n.is_finite());
        match value.state {
            LoudnessState::Insufficient => report.state = QcState::TooShort,
            LoudnessState::BelowGate => report.state = QcState::BelowGate,
            LoudnessState::Measured if report.valid_blocks > 0 => {
                if let Some((i, tp)) = report.integrated_lufs.zip(report.peak_dbtp)
                    && let Some((state, advice)) = report.policy.assess(i, tp)
                {
                    report.state = state;
                    report.advice = Some(advice);
                }
            }
            _ => {}
        }
        Ok(())
    }
}
