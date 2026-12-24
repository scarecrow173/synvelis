//! One offline graph and one clock; each post-fader delivery has its own
//! staged file and honest publication outcome. No solo/mute audition edits.
use ruviform_audio::render::{
    OutputFacts, PreparedRender, RenderError, RenderSpec, SilentFeeder, TapRenderSpec, TapSink,
    TapSpec, TapView, render_taps,
};
use ruviform_audio_core::{AudioBuffer, BufferSpec, SampleFormat};
use ruviform_graph::PortId;
use ruviform_io_file::{
    Durability, PublishFailure, PublishMode, PublishOptions, PublishReceipt, SealedFile, StagedFile,
};
use ruviform_io_wav::{WavEncoder, WavMuxer, WavOutputSpec};
use ruviform_media_core::{MediaDuration, MediaTime, MediaTimestamp};
use ruviform_media_io::{AudioFrame, Encoder, Error as MediaError, Frame, MediaSink, Muxer};
use sha2::{Digest, Sha256};
use std::{collections::BTreeSet, path::PathBuf};
use synvelis_player::ProcessorHost;
use synvelis_project::{Project, StripId};

use super::{Completed, RunStop, Target, dispatch, failed, graph_failure};
use crate::{
    error::{ExportError, PreflightError},
    job::{ExportJob, ExportStage, stage_of},
    snapshot::{RenderSnapshot, SnapshotIds},
    spec::{ExportRequest, PcmExpect, TailPolicy},
    verify::reopen_check,
};

/// A named destination bound to a stable strip, including explicitly selected
/// return buses. Master itself is not a stem.
pub struct Stem {
    /// Post-fader output of this strip; order is canonicalized by ID.
    pub strip: StripId,
    /// Parent must exist; v1 creates new files only, never replaces originals.
    pub path: PathBuf,
    /// Explicit verified tail, never an estimate.
    pub tail: TailPolicy,
    /// Optional independent sample oracle after the mandatory structural readback.
    pub expect_pcm: Option<PcmExpect>,
}

/// Ordered delivery input. Pins all source digests and revision in addition to
/// the project identity. Every tap traverses the same compiled graph once.
pub struct StemSet {
    request: ExportRequest,
    targets: Targets,
}

pub(super) struct Targets {
    project: Box<Project>,
    media_root: PathBuf,
    ids: SnapshotIds,
    items: Vec<Stem>,
}

fn reject(detail: &str) -> RunStop {
    failed(
        ExportStage::Preflight,
        PreflightError::InsufficientCapability {
            detail: detail.into(),
        },
    )
}
fn io(stage: ExportStage, path: &std::path::Path, error: impl std::fmt::Display) -> RunStop {
    failed(
        stage,
        ExportError::Io {
            detail: format!("{}: {error}", path.display()),
        },
    )
}

impl StemSet {
    /// Pin a set of selected post-fader ports before queuing.
    #[must_use]
    pub fn freeze(snapshot: &RenderSnapshot, request: ExportRequest, mut items: Vec<Stem>) -> Self {
        items.sort_by_key(|stem| stem.strip);
        Self {
            request,
            targets: Targets {
                project: Box::new(snapshot.project.clone()),
                media_root: snapshot.media_root.clone(),
                ids: snapshot.ids.clone(),
                items,
            },
        }
    }
}
impl Targets {
    pub(super) fn strips(&self) -> Vec<StripId> {
        self.items.iter().map(|s| s.strip).collect()
    }

    fn validate(
        &self,
        snapshot: &RenderSnapshot,
        request: &mut ExportRequest,
    ) -> Result<(), RunStop> {
        if *self.project != snapshot.project
            || self.ids != snapshot.ids
            || self.media_root != snapshot.media_root
        {
            return Err(reject("stale stem snapshot"));
        }
        if self.items.is_empty()
            || self.items.len() > 64
            || request.replace_existing
            || request.clip_support != ruviform_audio::typed::OfflineRenderSupport::Verified
            || snapshot
                .project
                .routing
                .port_channel_count()
                .and_then(|c| u16::try_from(c).ok())
                != Some(request.engine.channels)
            || !request.inserts.is_empty()
            || request.wire_format != SampleFormat::F32
            || request.preroll != request.range_start
        {
            return Err(reject(
                "stems require 1..64 taps, new f32 files matching the graph, verified clips, no master inserts and play from frame zero",
            ));
        }
        let mut names = BTreeSet::new();
        let mut paths = BTreeSet::new();
        let mut strips = BTreeSet::new();
        let mut longest = 0;
        for stem in &self.items {
            if !strips.insert(stem.strip) {
                return Err(reject("duplicate strip"));
            }
            if matches!(stem.tail, TailPolicy::Estimated(_)) {
                return Err(reject("unverified stem tail"));
            }
            longest = longest.max(stem.tail.frames());
            let name = stem
                .path
                .file_name()
                .and_then(|n| n.to_str())
                .ok_or_else(|| reject("invalid stem filename"))?;
            let parent = stem
                .path
                .parent()
                .filter(|v| !v.as_os_str().is_empty())
                .unwrap_or(std::path::Path::new("."));
            let dir = parent
                .canonicalize()
                .map_err(|e| io(ExportStage::Preflight, parent, e))?;
            if !dir.is_dir() || !names.insert(name.to_lowercase()) || !paths.insert(dir.join(name))
            {
                return Err(reject("duplicate name or destination"));
            }
            match stem.path.symlink_metadata() {
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => (),
                Err(error) => return Err(io(ExportStage::Preflight, &stem.path, error)),
                Ok(_) => {
                    return Err(failed(
                        ExportStage::Preflight,
                        PreflightError::DestinationConflict {
                            path: stem.path.clone(),
                        },
                    ));
                }
            }
        }
        if !matches!(request.tail, Some(TailPolicy::None | TailPolicy::Known(_)))
            || request.tail.map(TailPolicy::frames) != Some(longest)
        {
            return Err(reject("common tail must equal the longest known tail"));
        }
        request.destination.clone_from(&self.items[0].path);
        Ok(())
    }
}

/// Result of one publication attempt. Preserve the underlying failure including
/// its effect and recovery handle: failed durability may still mean published.
#[derive(Debug)]
pub enum Publication {
    /// A durable individual receipt.
    Published(Box<PublishReceipt>),
    /// This attempt failed. Inspect its effect before retrying.
    Failed(Box<PublishFailure>),
    /// No attempt was made after cancellation or a preceding failure.
    NotPublished,
}

/// Fully verified set. Publication is explicitly per-file, never transactional.
#[derive(Debug)]
pub struct Delivery {
    /// Same emitted length for every member, including the common tail.
    pub frames: u64,
    /// Stable strip order, destination, publication disposition and SHA-256
    /// of the verified file, regardless of whether it was published.
    pub outcomes: Vec<(StripId, PathBuf, Publication, [u8; 32])>,
    /// Independently verified effective frozen sources for this delivery,
    /// including absent original source IDs.
    pub frozen_sources: Vec<synvelis_player::freeze_wav::FrozenPlaybackEvidence>,
}
impl Delivery {
    /// Only successful publication of all files is a completed delivery.
    #[must_use]
    pub fn complete(&self) -> bool {
        !self.outcomes.is_empty()
            && self
                .outcomes
                .iter()
                .all(|(_, _, p, _)| matches!(p, Publication::Published(_)))
    }
}

/// Prior to publication no file is replaced. Publication failures are reported
/// in the delivery instead, so partial success cannot be hidden.
#[derive(Debug)]
pub enum StemError {
    /// Preflight through verification failure. All staging objects are dropped.
    Failed(ExportStage, Box<ExportError>),
    /// Cancellation before publication.
    Cancelled(&'static str),
}

impl From<RunStop> for StemError {
    fn from(stop: RunStop) -> Self {
        match stop {
            RunStop::Cancelled { phase } => Self::Cancelled(phase),
            RunStop::Failed { stage, error } => Self::Failed(stage, Box::new(error)),
        }
    }
}

/// Deliver a continuous, exact, f32 offline set using the normal verified
/// processor host. Only per-strip paths are used, never request.destination.
/// Supply full preroll (start from zero) and the longest known common tail.
/// Check [`Delivery::complete`] before claiming success.
///
/// # Errors
/// Rejects mismatched snapshots, unbound taps, unsafe outputs, unsupported
/// processors, invalid graph or alignment, staging, rendering and readback errors.
pub fn export_stems(
    snapshot: &RenderSnapshot,
    set: StemSet,
    job: &ExportJob,
    host: Option<&mut dyn ProcessorHost>,
) -> Result<Delivery, StemError> {
    let StemSet {
        mut request,
        targets: set,
    } = set;
    set.validate(snapshot, &mut request)?;
    match dispatch(snapshot, &request, &[], None, Target::Stems(set), job, host)? {
        Completed::Stems(result) => Ok(result),
        _ => Err(graph_failure("unexpected non-stem receipt").into()),
    }
}

pub(super) struct Output<S: MediaSink> {
    encoder: WavEncoder,
    muxer: WavMuxer<S>,
}
fn output_error(source: MediaError) -> RenderError {
    RenderError::Output { source }
}

impl Output<StagedFile> {
    fn open(path: &std::path::Path, spec: &RenderSpec) -> Result<Self, RunStop> {
        let info = WavOutputSpec {
            sample_rate: spec.sample_rate,
            layout: spec.layout,
            sample_format: SampleFormat::F32,
        }
        .stream_info();
        let encoder = WavEncoder::new(&info).map_err(|e| io(ExportStage::Preflight, path, e))?;
        let staged = StagedFile::create(path).map_err(|e| io(ExportStage::Output, path, e))?;
        let muxer = WavMuxer::new(staged, &[info]).map_err(|e| io(ExportStage::Output, path, e))?;
        Ok(Self { encoder, muxer })
    }

    fn seal(self, path: &std::path::Path) -> Result<SealedFile, RunStop> {
        Ok(self.finish(|stage, error| io(stage, path, error))?.seal())
    }
}

impl<S: MediaSink> Output<S> {
    pub(super) fn memory(sink: S, spec: &RenderSpec) -> Result<Self, MediaError> {
        let info = WavOutputSpec {
            sample_rate: spec.sample_rate,
            layout: spec.layout,
            sample_format: SampleFormat::F32,
        }
        .stream_info();
        Ok(Self {
            encoder: WavEncoder::new(&info)?,
            muxer: WavMuxer::new(sink, &[info])?,
        })
    }

    fn pump(&mut self) -> Result<(), MediaError> {
        while let Some(packet) = self.encoder.receive_packet()? {
            self.muxer.write_packet(packet)?;
        }
        Ok(())
    }

    pub(super) fn finish(
        mut self,
        report: impl Fn(ExportStage, MediaError) -> RunStop,
    ) -> Result<S, RunStop> {
        self.encoder
            .drain()
            .map_err(|e| report(ExportStage::Drain, e))?;
        self.pump().map_err(|e| report(ExportStage::Output, e))?;
        self.muxer
            .finalize()
            .map_err(|e| report(ExportStage::Finalize, e))?;
        Ok(self.muxer.into_sink())
    }
}

pub(super) struct Group<'a, S: MediaSink> {
    pub(super) common: &'a RenderSpec,
    pub(super) outputs: Vec<Output<S>>,
    pub(super) first_tap_pcm: Option<Vec<Vec<f32>>>,
}

impl<S: MediaSink> TapSink for Group<'_, S> {
    fn write_group(
        &mut self,
        start: MediaTime,
        frames: u32,
        planes: &[TapView<'_>],
    ) -> Result<(), RenderError> {
        if planes.len() != self.outputs.len() {
            return Err(RenderError::Process {
                detail: "missing stem".into(),
            });
        }
        for (index, (output, view)) in self.outputs.iter_mut().zip(planes).enumerate() {
            let mut buffer = AudioBuffer::new(BufferSpec {
                layout: self.common.layout,
                frames: frames as usize,
                sample_rate: self.common.sample_rate,
            });
            for channel in 0..self.common.layout.channels() as usize {
                let Some((dst, src)) = buffer.channel_mut(channel).zip(view.channel(channel))
                else {
                    return Err(RenderError::Process {
                        detail: "stem channel missing".into(),
                    });
                };
                if dst.len() != src.len() || !src.iter().all(|x| x.is_finite()) {
                    return Err(RenderError::Process {
                        detail: "invalid stem PCM".into(),
                    });
                }
                dst.copy_from_slice(src);
                if index == 0
                    && let Some(pcm) = &mut self.first_tap_pcm
                {
                    pcm[channel].extend_from_slice(src);
                }
            }
            let mut frame = AudioFrame::new(buffer, MediaTimestamp::derived(start));
            frame.set_duration(Some(MediaDuration::new(
                i64::from(frames),
                self.common.sample_rate.time_base(),
            )));
            output
                .encoder
                .send_frame(Frame::Audio(frame))
                .map_err(output_error)?;
            output.pump().map_err(output_error)?;
        }
        Ok(())
    }
}

pub(super) fn deliver(
    set: Targets,
    prepared: PreparedRender,
    common: &RenderSpec,
    ports: &[PortId],
    request: &ExportRequest,
    job: &ExportJob,
    frozen_sources: Vec<synvelis_player::freeze_wav::FrozenPlaybackEvidence>,
) -> Result<Delivery, RunStop> {
    if set.items.len() != ports.len() {
        return Err(graph_failure("missing boundary"));
    }
    let outputs = set
        .items
        .iter()
        .map(|s| Output::open(&s.path, common))
        .collect::<Result<Vec<_>, _>>()?;
    let mut group = Group {
        common,
        outputs,
        first_tap_pcm: None,
    };
    let facts = render_group(prepared, &mut group, ports, request, job)?;
    let mut sealed = Vec::with_capacity(ports.len());
    for (stem, output) in set.items.into_iter().zip(group.outputs) {
        if job.cancel.is_cancelled() {
            return Err(RunStop::Cancelled { phase: "verify" });
        }
        let mut file = output.seal(&stem.path)?;
        reopen_check(&mut file, &facts, stem.expect_pcm.as_deref())
            .map_err(|e| io(ExportStage::Verify, &stem.path, e))?;
        let mut hash = Sha256::new();
        let mut reader = file
            .open_readback()
            .map_err(|e| io(ExportStage::Verify, &stem.path, e))?;
        std::io::copy(&mut reader, &mut hash)
            .map_err(|e| io(ExportStage::Verify, &stem.path, e))?;
        sealed.push((stem.strip, stem.path, file, hash.finalize().into()));
    }
    if job.cancel.is_cancelled() {
        return Err(RunStop::Cancelled { phase: "publish" });
    }
    let mut proceed = true;
    let mut outcomes = Vec::with_capacity(sealed.len());
    for (strip, path, file, digest) in sealed {
        let status = if !proceed || job.cancel.is_cancelled() {
            Publication::NotPublished
        } else {
            match file.publish(PublishOptions::new(
                PublishMode::CreateNew,
                Durability::FileSync,
            )) {
                Ok(receipt) => Publication::Published(Box::new(receipt)),
                Err(error) => {
                    proceed = false;
                    Publication::Failed(Box::new(error))
                }
            }
        };
        outcomes.push((strip, path, status, digest));
    }
    Ok(Delivery {
        frames: facts.frames_emitted,
        outcomes,
        frozen_sources,
    })
}

pub(super) fn render_group<S: MediaSink>(
    prepared: PreparedRender,
    group: &mut Group<'_, S>,
    ports: &[PortId],
    request: &ExportRequest,
    job: &ExportJob,
) -> Result<OutputFacts, RunStop> {
    let common = group.common;
    let taps: Vec<_> = ports
        .iter()
        .map(|port| TapSpec {
            port: *port,
            layout: common.layout,
        })
        .collect();
    let spec = TapRenderSpec {
        sample_rate: common.sample_rate,
        range_start: common.range_start,
        range_end: common.range_end,
        tail: common.tail,
        job_start: common.job_start,
        job_end: common.job_end,
        block_frames: request.max_block,
        scratch_budget: 128 * 1024 * 1024,
        taps: &taps,
    };
    let frames = render_taps(prepared, &spec, &mut SilentFeeder, group, &job.cancel).map_err(
        |e| match e {
            RenderError::Cancelled { phase } => RunStop::Cancelled { phase },
            other => failed(stage_of(&other), other),
        },
    )?;
    Ok(OutputFacts {
        sample_rate: spec.sample_rate,
        layout: common.layout,
        frames_emitted: frames,
        range_start: spec.range_start,
        range_end_with_tail: spec
            .range_start
            .checked_add(frames)
            .ok_or_else(|| graph_failure("frame count overflow"))?,
    })
}
