//! Unpublished first-party freeze PCM staging. Never a cache or live-binding grant.
use std::collections::BTreeMap;
use std::io::{self, Read};
use std::path::Path;

use ruviform_audio::render::{
    OutputFacts, PreparedRender, RenderError, SilentFeeder, TailSpec, TapRenderSpec, TapSink,
    TapSpec, TapView, render_taps,
};
use ruviform_audio::typed::{
    CompilerConfig, FactoryError, GraphProcessor, InstalledInfo, PrepareOutcome,
};
use ruviform_audio_core::{AudioBuffer, BufferSpec, ChannelLayout, SampleFormat, SampleRate};
use ruviform_exec::CancellationToken;
use ruviform_graph::{GraphProject, NodeId, NodeSpec, PortId};
use ruviform_io_file::{SealedFile, StagedFile};
use ruviform_io_wav::{WavEncoder, WavMuxer, WavOutputSpec};
use ruviform_media_core::{MediaDuration, MediaTime, MediaTimestamp};
use ruviform_media_io::{AudioFrame, Encoder, Error as MediaError, Frame, Muxer};
use sha2::{Digest, Sha256};
use synvelis_player::error::ResolveError;
use synvelis_player::freeze_wav::verify_freeze_wav;
use synvelis_player::lowering::NodeContent;
use synvelis_player::routing_lower::{
    SemanticLowered, SemanticNodeRole, StripProcessor, TrackPreFaderError, lower_track_pre_fader,
};
use synvelis_project::freeze_wav::{FREEZE_WAV_MAX_BYTES, FREEZE_WAV_MAX_FRAMES, FreezeWavFacts};
use synvelis_project::snapshot::ContentDigest;
use synvelis_project::track_freeze::{
    FREEZE_MAX_BLOCK_FRAMES, FREEZE_MAX_CLIPS, FREEZE_MAX_INPUT_SAMPLES, FreezeCutV1,
    FreezeInputPin, FrozenTrack, freeze_cut_identity,
};
use synvelis_project::{
    BuildBudget, BuildMode, LOWERING_POLICY_VERSION, ProjectController, ProjectId, ProjectRevision,
    RoutingBuildKey, RuntimeClockEpochRef, RuntimeInstanceId, SourceId, StripId, TrackId,
    port_capability_generation, routing_fingerprint,
};

use super::pcm::{capture_source, capture_sources, exact_window};
use super::{FreezeError, FreezeIntent};
use crate::OfflineRenderSupport;
use crate::processor::ClipRenderer;

const BUDGET: BuildBudget = BuildBudget {
    max_nodes: 128,
    max_connections: 256,
    max_frames: FREEZE_MAX_BLOCK_FRAMES,
};

/// Why an unpublished freeze WAV could not be rendered or rechecked.
#[derive(Debug)]
pub enum FreezeStageError {
    /// Cancelled; no staged object is granted.
    Cancelled,
    /// The finite clip, frame, encoded-source or PCM budget was exceeded.
    Budget,
    /// Checked input intent did not match the live original.
    Intent(FreezeError),
    /// No supported isolated post-insert/pre-fader graph exists.
    Lower(TrackPreFaderError),
    /// The isolated graph rejected compilation or a required role.
    Graph(String),
    /// A specific source could not provide the exact pinned bytes and PCM.
    Source {
        /// Logical source identity.
        source: SourceId,
        /// Original source-resolution/decode classification.
        error: ResolveError,
    },
    /// The sample/media writer or independent readback rejected the data.
    Media(MediaError),
    /// The actual isolated render failed.
    Render(RenderError),
    /// Owned staging or readback I/O failed.
    Io(String),
    /// Decoded facts, exact object bytes, or a previously captured input changed.
    Integrity,
}

/// Identity of this versioned track-freeze recipe, not a general render cache key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FreezeWavRecipeId(ContentDigest);

impl FreezeWavRecipeId {
    /// The recipe's versioned canonical SHA-256 digest.
    #[must_use]
    pub const fn digest(self) -> ContentDigest {
        self.0
    }
}

/// Facts about the staged upload-sized object, not an attachable project ref.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FreezeWavReceipt {
    /// Recipe identity, kept distinct from the staged file and PCM identities.
    pub recipe: FreezeWavRecipeId,
    /// Original project identity, not permission to mutate it.
    pub project: ProjectId,
    /// Selected track.
    pub track: TrackId,
    /// Selected strip, whose controls remain outside the baked PCM.
    pub strip: StripId,
    /// Original live revision; future adoption still needs an atomic CAS.
    pub revision: ProjectRevision,
    /// Exact staged sample count per channel, starting at frame zero.
    pub frames: u64,
    /// Sample rate in Hz.
    pub sample_rate: u32,
    /// One or two stored channels.
    pub channels: u16,
    /// SHA-256 of the owned sealed RIFF file.
    pub wav_sha256: [u8; 32],
    /// SHA-256 of the verified PCM's domain, rate, channels, count, and
    /// frame-major little-endian float bits.
    pub pcm_sha256: [u8; 32],
    /// Number of bytes read from the same sealed object.
    pub byte_len: u64,
}

impl FreezeWavReceipt {
    /// Complete bounded encoded and decoded identity, independent of any
    /// authority to adopt this artifact or to change track playback.
    #[must_use]
    pub const fn output_facts(&self) -> FreezeWavFacts {
        FreezeWavFacts {
            sample_rate: self.sample_rate,
            channels: self.channels,
            frames: self.frames,
            byte_len: self.byte_len,
            wav_sha256: self.wav_sha256,
            pcm_sha256: self.pcm_sha256,
        }
    }
}

/// Owned immutable WAV bytes and the render receipt they match.
///
/// This value describes the original at the time it was rechecked. It is not
/// a store capability, freshness guarantee for later adoption, or permission
/// to change playback. It never contains the private staging path.
pub struct FreezeWavSnapshot {
    bytes: Vec<u8>,
    receipt: FreezeWavReceipt,
    cut: FreezeCutV1,
    authoring: ContentDigest,
    inputs: BTreeMap<SourceId, FreezeInputPin>,
}

impl FreezeWavSnapshot {
    /// Bounded bytes checked against the receipt's exact length and SHA-256.
    #[must_use]
    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// The render facts certified for these exact bytes.
    #[must_use]
    pub const fn receipt(&self) -> &FreezeWavReceipt {
        &self.receipt
    }

    /// Recheck the exact selected authoring against current Project metadata,
    /// without making a filesystem or publication claim.
    ///
    /// # Errors
    /// The selected closed cut or original authored identity changed.
    pub fn validate_authoring(
        &self,
        project: &synvelis_project::Project,
    ) -> Result<(), synvelis_project::Error> {
        let (authoring, recipe) = freeze_cut_identity(
            project,
            &self.cut,
            &self.receipt.output_facts(),
            &self.inputs,
        )?;
        if authoring != self.authoring || recipe != self.receipt.recipe.digest() {
            return Err(synvelis_project::Error::Validation(
                "frozen authored cut changed".into(),
            ));
        }
        Ok(())
    }

    /// Fixed metadata for the verified cut. The caller still needs the
    /// original recheck, existing CAS publication lease, and one expected
    /// revision Project command to adopt these bytes.
    #[must_use]
    pub fn frozen_binding(&self, artifact_source: SourceId) -> FrozenTrack {
        FrozenTrack {
            cut: self.cut,
            authoring: self.authoring,
            recipe: self.receipt.recipe.digest(),
            inputs: self.inputs.clone(),
            artifact_source,
            output: self.receipt.output_facts(),
            artifact_digest: ContentDigest::sha256(&self.bytes),
        }
    }
}

/// Owns exactly one unpublished object, privately tied to its original intent.
///
/// There is no write, rename, publish, or bind surface here. Disposal uses
/// the normal staging object's cleanup, and leaves other files untouched.
pub struct VerifiedFreezeWav<'a> {
    intent: &'a FreezeIntent,
    sealed: SealedFile,
    receipt: FreezeWavReceipt,
    captured_inputs: BTreeMap<SourceId, ContentDigest>,
}

impl VerifiedFreezeWav<'_> {
    /// Inspection only: a receipt cannot authorize playback or artifact reuse.
    #[must_use]
    pub const fn receipt(&self) -> &FreezeWavReceipt {
        &self.receipt
    }

    /// Check the live original plus re-opened input and staged bytes again.
    /// This does not grant or perform a project CAS, publish, or live swap.
    ///
    /// # Errors
    /// Returns an error on cancellation or any inconsistent original/input/output.
    pub fn verify_for(
        &mut self,
        controller: &ProjectController,
        cancel: &CancellationToken,
    ) -> Result<&FreezeWavReceipt, FreezeStageError> {
        self.verify_original(controller, cancel)?;
        if seal_hash(&mut self.sealed, cancel)? != (self.receipt.byte_len, self.receipt.wav_sha256)
        {
            return Err(FreezeStageError::Integrity);
        }
        cancellable(cancel)?;
        Ok(&self.receipt)
    }

    /// Recheck the live original and capture an immutable copy of the verified WAV.
    ///
    /// Read the owned stage once for the copy and compare the exact captured
    /// bytes to the already minted WAV digest and length. Unlike a separate
    /// check followed by a fresh file read, later stage changes cannot alter
    /// the returned bytes. The original receipt's independent PCM verification
    /// applies to that exact digest. This method never publishes or edits.
    ///
    /// # Errors
    /// Rejects cancellation, stale original or changed dependencies, over-budget
    /// requests (no more than the smaller of `max_bytes` and the render cap),
    /// and stage readback inconsistent with the receipt.
    pub fn detach_for(
        &mut self,
        controller: &ProjectController,
        max_bytes: u64,
        cancel: &CancellationToken,
    ) -> Result<FreezeWavSnapshot, FreezeStageError> {
        cancellable(cancel)?;
        let limit = max_bytes.min(FREEZE_WAV_MAX_BYTES);
        if self.receipt.byte_len > limit {
            return Err(FreezeStageError::Budget);
        }
        self.verify_original(controller, cancel)?;
        let bytes = snapshot_bytes(&mut self.sealed, limit, cancel)?;
        let size = u64::try_from(bytes.len()).map_err(|_| FreezeStageError::Budget)?;
        let digest: [u8; 32] = Sha256::digest(&bytes).into();
        if size != self.receipt.byte_len || digest != self.receipt.wav_sha256 {
            return Err(FreezeStageError::Integrity);
        }
        let cut = FreezeCutV1 {
            project: self.receipt.project,
            track: self.receipt.track,
            strip: self.receipt.strip,
            main: self.intent.main,
            revision: self.receipt.revision,
            lowering_version: LOWERING_POLICY_VERSION,
            block_frames: u64::try_from(self.intent.engine.block_frames)
                .map_err(|_| FreezeStageError::Budget)?,
        };
        let inputs = self
            .captured_inputs
            .iter()
            .map(|(&id, &digest)| {
                let pin = self
                    .intent
                    .sources
                    .get(&id)
                    .ok_or(FreezeStageError::Integrity)?;
                Ok((
                    id,
                    FreezeInputPin {
                        digest,
                        frames: pin.frames,
                    },
                ))
            })
            .collect::<Result<BTreeMap<_, _>, FreezeStageError>>()?;
        let (authoring, recipe) = freeze_cut_identity(
            controller.live(),
            &cut,
            &self.receipt.output_facts(),
            &inputs,
        )
        .map_err(|_| FreezeStageError::Integrity)?;
        if recipe != self.receipt.recipe.digest() {
            return Err(FreezeStageError::Integrity);
        }
        cancellable(cancel)?;
        Ok(FreezeWavSnapshot {
            bytes,
            receipt: self.receipt.clone(),
            cut,
            authoring,
            inputs,
        })
    }

    fn verify_original(
        &self,
        controller: &ProjectController,
        cancel: &CancellationToken,
    ) -> Result<(), FreezeStageError> {
        cancellable(cancel)?;
        self.intent
            .check_project(controller)
            .map_err(FreezeStageError::Intent)?;
        for (&id, digest) in &self.captured_inputs {
            let input = capture_source(self.intent, id, cancel)?;
            if input.digest != *digest {
                return Err(FreezeStageError::Integrity);
            }
        }
        Ok(())
    }
}

impl FreezeIntent {
    /// Make a real, bounded and independently verified pre-fader WAV stage.
    ///
    /// The destination supplies only an **owned staging directory/name**:
    /// the final name is never published or replaced. Empty inserts only;
    /// this is not permission to play or recover a frozen track. Legacy
    /// stored-digest verification is not a SHA-256 trust claim: the actual
    /// detached copy is hashed independently for this transient receipt.
    ///
    /// # Errors
    /// Rejects unsupported/forged plans, budget or timestamp drift,
    /// source/encoder/readback failures, or cancellation.
    pub fn stage_wav(
        &self,
        approved_stage_destination: &Path,
        cancel: &CancellationToken,
    ) -> Result<VerifiedFreezeWav<'_>, FreezeStageError> {
        cancellable(cancel)?;
        let engine = self.engine;
        if self.end_frame == 0
            || self.end_frame > FREEZE_WAV_MAX_FRAMES
            || engine.block_frames > BUDGET.max_frames
        {
            return Err(FreezeStageError::Budget);
        }
        let graph = self.isolated_graph()?;
        let prepared = prepare(self, graph.graph(), cancel)?;
        let (sealed, verified) = drive(
            prepared.render,
            graph.boundary(),
            self,
            approved_stage_destination,
            cancel,
        )?;
        let project = self.snapshot.project.project_id;
        let receipt = FreezeWavReceipt {
            recipe: prepared.recipe,
            project,
            track: self.track,
            strip: self.strip,
            revision: self.revision(),
            frames: self.end_frame,
            sample_rate: engine.sample_rate,
            channels: engine.channels,
            wav_sha256: verified.wav_sha256,
            pcm_sha256: verified.pcm_sha256,
            byte_len: verified.byte_len,
        };
        Ok(VerifiedFreezeWav {
            intent: self,
            sealed,
            receipt,
            captured_inputs: prepared.digests,
        })
    }

    fn isolated_graph(
        &self,
    ) -> Result<synvelis_player::routing_lower::IsolatedTrackPreFader, FreezeStageError> {
        let project = &self.snapshot.project;
        let key = RoutingBuildKey {
            project_id: project.project_id,
            project_revision: self.snapshot.ids.live_revision,
            routing_fingerprint: routing_fingerprint(project),
            capability_generation: port_capability_generation(project),
            engine_config_generation: 0,
            source_format_generation: 0,
            lowering_policy_version: LOWERING_POLICY_VERSION,
            build_mode: BuildMode::Offline,
            device_clock_epoch: RuntimeClockEpochRef(0),
            runtime_instance: RuntimeInstanceId(0),
        };
        lower_track_pre_fader(
            project,
            self.track,
            &|id| self.sources.get(&id).map(|p| p.format),
            &self.engine,
            &key,
            0,
            &BUDGET,
        )
        .map_err(FreezeStageError::Lower)
    }
}

struct PreparedClipCut {
    render: PreparedRender,
    recipe: FreezeWavRecipeId,
    digests: BTreeMap<SourceId, ContentDigest>,
}

fn prepare(
    intent: &FreezeIntent,
    lowered: &SemanticLowered,
    cancel: &CancellationToken,
) -> Result<PreparedClipCut, FreezeStageError> {
    let prepared_windows = selected_count(lowered, intent.engine.channels)?;
    let captured = capture_sources(intent, cancel)?;
    let mut decoded = BTreeMap::new();
    let mut material = recipe_prefix(intent)?;
    material.extend_from_slice(&(prepared_windows as u64).to_le_bytes());
    for binding in &lowered.playbacks {
        let NodeContent::Clip(clip) = binding.content else {
            return Err(FreezeStageError::Integrity);
        };
        if binding.loop_window.is_some()
            || binding.fade.is_some()
            || binding
                .window
                .engine_start
                .checked_add(binding.window.engine_len)
                .is_none_or(|end| end > intent.end_frame)
        {
            return Err(FreezeStageError::Integrity);
        }
        let source = captured
            .get(&binding.source_id)
            .ok_or(FreezeStageError::Integrity)?;
        let mut reader = source.reader(binding.source_id)?;
        let pin = intent
            .sources
            .get(&binding.source_id)
            .ok_or(FreezeStageError::Integrity)?;
        if reader.metadata().canonical != pin.format
            || reader.metadata().frame_count.get().copied() != Some(pin.frames)
            || binding.canonical != pin.format
            || binding
                .window
                .source_start
                .checked_add(binding.window.source_len)
                .is_none_or(|end| end > pin.frames)
        {
            return Err(FreezeStageError::Integrity);
        }
        let pcm = exact_window(&mut reader, binding.canonical, binding.window, cancel)
            .map_err(|error| source_error(binding.source_id, error))?;
        let processor = ClipRenderer::new(
            pcm,
            0,
            binding.window,
            None,
            0,
            OfflineRenderSupport::Verified,
        );
        if decoded.insert(binding.node_id, processor).is_some() {
            return Err(FreezeStageError::Integrity);
        }
        material.extend_from_slice(&clip.raw().to_le_bytes());
        material.extend_from_slice(&binding.source_id.raw().to_le_bytes());
        material.extend_from_slice(source.digest.as_bytes());
        for value in [
            pin.frames,
            binding.window.engine_start,
            binding.window.engine_len,
            binding.window.source_start,
            binding.window.source_len,
        ] {
            material.extend_from_slice(&value.to_le_bytes());
        }
    }
    let render = compile_cut(lowered, decoded, intent.strip, intent.engine.block_frames)?;
    let digests = captured
        .into_iter()
        .map(|(id, source)| (id, source.digest))
        .collect();
    Ok(PreparedClipCut {
        render,
        recipe: FreezeWavRecipeId(ContentDigest::sha256(&material)),
        digests,
    })
}

// Reject unsupported cut topology and arithmetic before capturing any source.
fn selected_count(
    lowered: &SemanticLowered,
    engine_channels: u16,
) -> Result<usize, FreezeStageError> {
    let prepared_windows = lowered.playbacks.len();
    let channels = u64::from(engine_channels);
    let sum = lowered.playbacks.iter().try_fold(0_u64, |n, binding| {
        n.checked_add(binding.window.source_len.checked_mul(channels)?)
    });
    if prepared_windows == 0
        || prepared_windows > FREEZE_MAX_CLIPS
        || sum.is_none_or(|s| s > FREEZE_MAX_INPUT_SAMPLES)
    {
        return Err(FreezeStageError::Budget);
    }
    if !lowered.inserts.is_empty()
        || !lowered.inputs.is_empty()
        || lowered.nonfinite_output.is_some()
    {
        return Err(FreezeStageError::Integrity);
    }
    Ok(prepared_windows)
}

// Consume every prepared playback exactly once, and only the admitted fader
// and private sink. No decoder, filesystem operation or recipe change here.
fn compile_cut(
    lowered: &SemanticLowered,
    mut decoded: BTreeMap<NodeId, ClipRenderer>,
    selected_strip: StripId,
    block: usize,
) -> Result<PreparedRender, FreezeStageError> {
    let mut project = GraphProject::new();
    project
        .prepare(lowered.spec.clone())
        .map_err(|error| FreezeStageError::Graph(error.to_string()))?;
    let graph = project
        .published()
        .ok_or(FreezeStageError::Integrity)?
        .graph();
    let mut compiler =
        |node: &NodeSpec, _: Option<&InstalledInfo>| -> Result<PrepareOutcome, FactoryError> {
            let processor: Box<dyn GraphProcessor> = match lowered.node_roles.get(&node.id()) {
                Some(SemanticNodeRole::Playback(_)) => Box::new(
                    decoded
                        .remove(&node.id())
                        .ok_or_else(|| FactoryError::from("missing verified freeze PCM"))?,
                ),
                Some(SemanticNodeRole::StripFader { strip, gains }) if *strip == selected_strip => {
                    Box::new(StripProcessor::new(*gains))
                }
                None if node
                    .ports()
                    .iter()
                    .any(|port| port.id() == lowered.device_in) =>
                {
                    return Ok(PrepareOutcome::Boundary);
                }
                _ => return Err(FactoryError::from("unadmitted freeze graph role")),
            };
            Ok(PrepareOutcome::New(processor))
        };
    let render = PreparedRender::compile(
        graph,
        &mut compiler,
        CompilerConfig {
            max_frames: block,
            ..CompilerConfig::default()
        },
        block,
        block,
    )
    .map_err(FreezeStageError::Render)?;
    if !decoded.is_empty() {
        return Err(FreezeStageError::Integrity);
    }
    Ok(render)
}

fn recipe_prefix(intent: &FreezeIntent) -> Result<Vec<u8>, FreezeStageError> {
    let mut bytes = b"synvelis/track-freeze/wav/v1\0".to_vec();
    for id in [
        intent.snapshot.project.project_id.raw(),
        intent.track.raw(),
        intent.strip.raw(),
        intent.main.raw(),
    ] {
        bytes.extend_from_slice(&id.to_le_bytes());
    }
    bytes.extend_from_slice(&LOWERING_POLICY_VERSION.to_le_bytes());
    bytes.extend_from_slice(&intent.engine.sample_rate.to_le_bytes());
    bytes.extend_from_slice(&intent.engine.channels.to_le_bytes());
    let block = u64::try_from(intent.engine.block_frames).map_err(|_| FreezeStageError::Budget)?;
    bytes.extend_from_slice(&block.to_le_bytes());
    bytes.extend_from_slice(&intent.end_frame.to_le_bytes());
    Ok(bytes)
}

struct Output {
    encoder: WavEncoder,
    muxer: WavMuxer<StagedFile>,
    expected: Vec<Vec<f32>>,
    rate: SampleRate,
    layout: ChannelLayout,
    frames: u64,
}

fn invalid_pcm(detail: &str) -> RenderError {
    RenderError::Process {
        detail: detail.into(),
    }
}

fn output_error(source: MediaError) -> RenderError {
    RenderError::Output { source }
}

impl Output {
    fn pump(&mut self) -> Result<(), MediaError> {
        while let Some(packet) = self.encoder.receive_packet()? {
            self.muxer.write_packet(packet)?;
        }
        Ok(())
    }
}

impl TapSink for Output {
    fn write_group(
        &mut self,
        start: MediaTime,
        frames: u32,
        taps: &[TapView<'_>],
    ) -> Result<(), RenderError> {
        let [view] = taps else {
            return Err(invalid_pcm("expected one freeze tap"));
        };
        let base = self.rate.time_base();
        let width = usize::try_from(frames).map_err(|_| invalid_pcm("tap width invalid"))?;
        let expected_start =
            u64::try_from(self.expected[0].len()).map_err(|_| invalid_pcm("tap cursor invalid"))?;
        if start
            .convert_exact(base)
            .and_then(|v| u64::try_from(v.value()).ok())
            != Some(expected_start)
            || frames == 0
            || expected_start
                .checked_add(u64::from(frames))
                .is_none_or(|end| end > self.frames)
        {
            return Err(invalid_pcm("freeze output stream is not contiguous"));
        }
        let mut buffer = AudioBuffer::new(BufferSpec {
            layout: self.layout,
            sample_rate: self.rate,
            frames: width,
        });
        for (channel, expected) in self.expected.iter_mut().enumerate() {
            let source = view
                .channel(channel)
                .ok_or_else(|| invalid_pcm("missing freeze channel"))?;
            if source.len() != width || source.iter().any(|value| !value.is_finite()) {
                return Err(invalid_pcm("invalid freeze samples"));
            }
            expected.extend_from_slice(source);
            buffer
                .channel_mut(channel)
                .ok_or_else(|| invalid_pcm("missing freeze buffer channel"))?
                .copy_from_slice(source);
        }
        let mut frame = AudioFrame::new(buffer, MediaTimestamp::derived(start));
        frame.set_duration(Some(MediaDuration::new(i64::from(frames), base)));
        self.encoder
            .send_frame(Frame::Audio(frame))
            .map_err(output_error)?;
        self.pump().map_err(output_error)
    }
}

fn drive(
    render: PreparedRender,
    boundary: PortId,
    intent: &FreezeIntent,
    destination: &Path,
    cancel: &CancellationToken,
) -> Result<(SealedFile, VerifiedSnapshot), FreezeStageError> {
    cancellable(cancel)?;
    let rate =
        SampleRate::new(intent.engine.sample_rate).map_err(|_| FreezeStageError::Integrity)?;
    let block = u32::try_from(intent.engine.block_frames).map_err(|_| FreezeStageError::Budget)?;
    let frames = intent.end_frame;
    let layout = match intent.engine.channels {
        1 => ChannelLayout::Mono,
        2 => ChannelLayout::Stereo,
        _ => return Err(FreezeStageError::Integrity),
    };
    let info = WavOutputSpec {
        sample_rate: rate,
        layout,
        sample_format: SampleFormat::F32,
    }
    .stream_info();
    let encoder = WavEncoder::new(&info).map_err(FreezeStageError::Media)?;
    let stage =
        StagedFile::create(destination).map_err(|error| FreezeStageError::Io(error.to_string()))?;
    let muxer = WavMuxer::new(stage, &[info]).map_err(FreezeStageError::Media)?;
    let capacity = usize::try_from(frames).map_err(|_| FreezeStageError::Budget)?;
    let channels = usize::try_from(layout.channels()).map_err(|_| FreezeStageError::Integrity)?;
    let expected = (0..channels)
        .map(|_| Vec::with_capacity(capacity))
        .collect();
    let mut output = Output {
        encoder,
        muxer,
        expected,
        rate,
        layout,
        frames,
    };
    let taps = [TapSpec {
        port: boundary,
        layout,
    }];
    let spec = TapRenderSpec {
        sample_rate: rate,
        range_start: 0,
        range_end: frames,
        tail: TailSpec::None,
        job_start: 0,
        job_end: frames,
        block_frames: block,
        scratch_budget: 4 * 1024 * 1024,
        taps: &taps,
    };
    let actual = render_taps(render, &spec, &mut SilentFeeder, &mut output, cancel).map_err(
        |err| match err {
            RenderError::Cancelled { .. } => FreezeStageError::Cancelled,
            other => FreezeStageError::Render(other),
        },
    )?;
    if actual != frames || output.expected.iter().any(|plane| plane.len() != capacity) {
        return Err(FreezeStageError::Integrity);
    }
    output.encoder.drain().map_err(FreezeStageError::Media)?;
    output.pump().map_err(FreezeStageError::Media)?;
    if output
        .muxer
        .finalize()
        .map_err(FreezeStageError::Media)?
        .total_frames
        != frames
    {
        return Err(FreezeStageError::Integrity);
    }
    let facts = OutputFacts {
        sample_rate: rate,
        layout,
        frames_emitted: frames,
        range_start: 0,
        range_end_with_tail: frames,
    };
    let mut sealed = output.muxer.into_sink().seal();
    let verified = verify_snapshot(&mut sealed, &facts, &output.expected, cancel)?;
    confirm_stage(&mut sealed, &verified, cancel)?;
    Ok((sealed, verified))
}

// Facts describe one bounded immutable copy, not the OS status of the
// file. The private owner still has to match before we issue a receipt.
struct VerifiedSnapshot {
    byte_len: u64,
    wav_sha256: [u8; 32],
    pcm_sha256: [u8; 32],
}

fn verify_snapshot(
    sealed: &mut SealedFile,
    facts: &OutputFacts,
    expected: &[Vec<f32>],
    cancel: &CancellationToken,
) -> Result<VerifiedSnapshot, FreezeStageError> {
    let bytes = snapshot_bytes(sealed, FREEZE_WAV_MAX_BYTES, cancel)?;
    let byte_len = u64::try_from(bytes.len()).map_err(|_| FreezeStageError::Budget)?;
    let wav_sha256 = Sha256::digest(&bytes).into();
    let pcm_sha256 = pcm_digest(facts, expected, cancel)?;
    // The playback-side verifier consumes the exact immutable byte copy and
    // compares all decoded bits with the independently captured render output.
    // Neither the renderer nor a later re-open trusts the claimed PCM hash alone.
    verify_freeze_wav(
        bytes,
        FreezeWavFacts {
            sample_rate: facts.sample_rate.get(),
            channels: u16::try_from(facts.layout.channels())
                .map_err(|_| FreezeStageError::Budget)?,
            frames: facts.frames_emitted,
            byte_len,
            wav_sha256,
            pcm_sha256,
        },
        Some(expected),
        cancel,
    )
    .map_err(|error| match error {
        ResolveError::Cancelled => FreezeStageError::Cancelled,
        error => FreezeStageError::Media(MediaError::with_source(
            ruviform_media_io::ErrorKind::InvalidData,
            error,
        )),
    })?;
    Ok(VerifiedSnapshot {
        byte_len,
        wav_sha256,
        pcm_sha256,
    })
}

fn snapshot_bytes(
    stage: &mut SealedFile,
    max_bytes: u64,
    cancel: &CancellationToken,
) -> Result<Vec<u8>, FreezeStageError> {
    cancellable(cancel)?;
    let cap = max_bytes.min(FREEZE_WAV_MAX_BYTES);
    let limit = usize::try_from(cap).map_err(|_| FreezeStageError::Budget)?;
    let input = stage
        .open_readback()
        .map_err(|err| FreezeStageError::Io(err.to_string()))?;
    // Probe at most one byte beyond the cap. Never append the excess byte
    // or trust a physical file-length observation for this read.
    let mut input = input.take(cap + 1);
    let mut bytes = Vec::new();
    let mut scratch = vec![0u8; 64 * 1024];
    loop {
        cancellable(cancel)?;
        let n = input.read(&mut scratch).map_err(|error| io_error(&error))?;
        if n == 0 {
            break;
        }
        if n > limit - bytes.len() {
            return Err(FreezeStageError::Budget);
        }
        bytes.extend_from_slice(&scratch[..n]);
    }
    Ok(bytes)
}

fn pcm_digest(
    facts: &OutputFacts,
    expected: &[Vec<f32>],
    cancel: &CancellationToken,
) -> Result<[u8; 32], FreezeStageError> {
    let mut pcm = Sha256::new();
    pcm.update(b"synvelis/track-freeze/pcm/v1\0");
    pcm.update(facts.sample_rate.get().to_le_bytes());
    pcm.update(facts.layout.channels().to_le_bytes());
    pcm.update(facts.frames_emitted.to_le_bytes());
    let frames = usize::try_from(facts.frames_emitted).map_err(|_| FreezeStageError::Budget)?;
    for frame in 0..frames {
        if frame % 4096 == 0 {
            cancellable(cancel)?;
        }
        for plane in expected {
            pcm.update(plane[frame].to_bits().to_le_bytes());
        }
    }
    Ok(pcm.finalize().into())
}

fn confirm_stage(
    sealed: &mut SealedFile,
    verified: &VerifiedSnapshot,
    cancel: &CancellationToken,
) -> Result<(), FreezeStageError> {
    if seal_hash(sealed, cancel)? != (verified.byte_len, verified.wav_sha256) {
        return Err(FreezeStageError::Integrity);
    }
    cancellable(cancel)
}

fn seal_hash(
    file: &mut SealedFile,
    cancel: &CancellationToken,
) -> Result<(u64, [u8; 32]), FreezeStageError> {
    cancellable(cancel)?;
    let mut input = file
        .open_readback()
        .map_err(|err| FreezeStageError::Io(err.to_string()))?;
    let mut bytes = 0_u64;
    let mut sha = Sha256::new();
    let mut scratch = vec![0u8; 64 * 1024];
    loop {
        cancellable(cancel)?;
        let n = input.read(&mut scratch).map_err(|error| io_error(&error))?;
        if n == 0 {
            break;
        }
        bytes = bytes
            .checked_add(u64::try_from(n).map_err(|_| FreezeStageError::Budget)?)
            .filter(|n| *n <= FREEZE_WAV_MAX_BYTES)
            .ok_or(FreezeStageError::Budget)?;
        sha.update(&scratch[..n]);
    }
    Ok((bytes, sha.finalize().into()))
}

fn io_error(error: &io::Error) -> FreezeStageError {
    FreezeStageError::Io(error.to_string())
}

pub(super) fn cancellable(cancel: &CancellationToken) -> Result<(), FreezeStageError> {
    super::checkpoint(cancel).map_err(|_| FreezeStageError::Cancelled)
}

pub(super) fn source_error(source: SourceId, error: ResolveError) -> FreezeStageError {
    match error {
        ResolveError::Cancelled => FreezeStageError::Cancelled,
        other => FreezeStageError::Source {
            source,
            error: other,
        },
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT: AtomicU64 = AtomicU64::new(0);

    struct StageRoot(PathBuf);
    impl StageRoot {
        fn new() -> Self {
            let root = synvelis_test_support::test_tmp_dir().join(format!(
                "freeze-mint-window-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&root).unwrap();
            Self(root)
        }
    }
    impl Drop for StageRoot {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn encoded_stage(path: &Path, expected: &[Vec<f32>], rate: SampleRate) -> SealedFile {
        let info = WavOutputSpec {
            sample_rate: rate,
            layout: ChannelLayout::Mono,
            sample_format: SampleFormat::F32,
        }
        .stream_info();
        let mut encoder = WavEncoder::new(&info).unwrap();
        let staged = StagedFile::create(path).unwrap();
        let mut mux = WavMuxer::new(staged, &[info]).unwrap();
        let width = expected[0].len();
        let mut buffer = AudioBuffer::new(BufferSpec {
            layout: ChannelLayout::Mono,
            sample_rate: rate,
            frames: width,
        });
        buffer.channel_mut(0).unwrap().copy_from_slice(&expected[0]);
        let mut frame = AudioFrame::new(
            buffer,
            MediaTimestamp::derived(MediaTime::new(0, rate.time_base())),
        );
        frame.set_duration(Some(MediaDuration::new(
            i64::try_from(width).unwrap(),
            rate.time_base(),
        )));
        encoder.send_frame(Frame::Audio(frame)).unwrap();
        encoder.drain().unwrap();
        while let Some(packet) = encoder.receive_packet().unwrap() {
            mux.write_packet(packet).unwrap();
        }
        assert_eq!(
            mux.finalize().unwrap().total_frames,
            u64::try_from(width).unwrap()
        );
        mux.into_sink().seal()
    }

    #[test]
    fn verified_snapshot_never_mints_a_different_same_length_stage_after_pcm_check() {
        // The actual RF writer and independent verifier run first. Only
        // then inject a real same-file write into the old validation -> SHA
        // race window, targeting our own single temporary file.
        let root = StageRoot::new();
        let destination = root.0.join("must-not-change.wav");
        fs::write(&destination, b"existing output").unwrap();
        let rate = SampleRate::new(48_000).unwrap();
        let expected = vec![vec![0.25_f32, -0.5, 0.75, 0.125]];
        let facts = OutputFacts {
            sample_rate: rate,
            layout: ChannelLayout::Mono,
            frames_emitted: 4,
            range_start: 0,
            range_end_with_tail: 4,
        };
        let cancel = CancellationToken::new();
        {
            let mut sealed = encoded_stage(&destination, &expected, rate);
            let certified = verify_snapshot(&mut sealed, &facts, &expected, &cancel).unwrap();
            confirm_stage(&mut sealed, &certified, &cancel).unwrap();
            let staging = sealed.temp_path().unwrap();
            assert_ne!(staging, destination.as_path());
            let mut changed = fs::read(staging).unwrap();
            assert_eq!(u64::try_from(changed.len()).unwrap(), certified.byte_len);
            let payload = changed.len() - 16;
            changed[payload..payload + 4].copy_from_slice(&0.5_f32.to_le_bytes());
            fs::write(staging, &changed).unwrap();

            // The former order could use this new digest as its baseline.
            // It has the same length and valid container but different PCM.
            let changed_hash = seal_hash(&mut sealed, &cancel).unwrap();
            assert_eq!(changed_hash.0, certified.byte_len);
            assert_ne!(changed_hash.1, certified.wav_sha256);
            let changed_facts = FreezeWavFacts {
                sample_rate: rate.get(),
                channels: 1,
                frames: 4,
                byte_len: changed_hash.0,
                wav_sha256: changed_hash.1,
                pcm_sha256: certified.pcm_sha256,
            };
            assert!(
                verify_freeze_wav(changed.clone(), changed_facts, Some(&expected), &cancel)
                    .is_err()
            );
            let changed_expected = vec![vec![0.5_f32, -0.5, 0.75, 0.125]];
            verify_freeze_wav(
                changed,
                FreezeWavFacts {
                    pcm_sha256: pcm_digest(&facts, &changed_expected, &cancel).unwrap(),
                    ..changed_facts
                },
                Some(&changed_expected),
                &cancel,
            )
            .unwrap();
            assert!(matches!(
                confirm_stage(&mut sealed, &certified, &cancel),
                Err(FreezeStageError::Integrity)
            ));
        }
        assert_eq!(fs::read(&destination).unwrap(), b"existing output");
        assert_eq!(fs::read_dir(&root.0).unwrap().count(), 1);
    }
}
