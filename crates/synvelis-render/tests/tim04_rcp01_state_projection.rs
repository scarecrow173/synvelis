//! TIM-04 RCP-01 persisted plugin-state projection fixtures.
//!
//! These tests exercise the persisted-manifest → probe → recipe →
//! artifact-lookup seam through public APIs. They are headless contract
//! evidence only: they are not real-plugin, real-ABI, offline-render,
//! GUI, RT, or final OS acceptance evidence.

use std::env;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use synvelis_project::controller::{Command, ProjectController, ProjectRevision};
use synvelis_project::id::{CounterIdGenerator, ProjectId};
use synvelis_project::ops::ProjectOp;
use synvelis_project::plugin_state::{
    CaptureMode, CaptureObservation, DirectoryPluginStateStore, InMemoryPluginStateStore,
    PLUGIN_STATE_SCHEMA_VERSION, PluginExternalAssetKind, PluginExternalAssetPin,
    PluginExternalAssetPinEvidence, PluginExternalAssetRef, PluginStateBinding, PluginStateCapture,
    PluginStateCaptureError, PluginStateExternalDependencyEvidence,
    PluginStateExternalDependencyNonExact, PluginStateFailureKind, PluginStateManifest,
    PluginStateOutcome, PluginStatePort, PluginStateQualitySummary, PluginStateRecord,
    PluginStateSaveRequest, PluginStateSession, PluginStateStore, PluginStateStoreError,
    StateQualityPolicy,
};
use synvelis_project::routing::{PluginRef, ProcessorBinding, StripOwner};
use synvelis_project::snapshot::ContentDigest;
use synvelis_project::store::SCHEMA_VERSION;
use synvelis_project::{
    ProcessorId, Project, RENDER_INPUT_SCHEMA_VERSION, StateCaptureQuality, StripId, digest_hex,
    render_input::resolve_render_project,
};
use synvelis_render::artifact::lookup::{
    CacheLookup, IntendedUse, LookupOutcome, TrustScope, lookup,
};
use synvelis_render::artifact::manifest::{
    ArtifactPortSpec, ArtifactReproducibility, CodecClass, CodecDescriptor, RenderArtifactId,
};
use synvelis_render::artifact::publish::{
    ArtifactDraft, PublishExpectation, PublishOutcome, publish_artifact,
};
use synvelis_render::artifact::store::{ArtifactReference, InMemoryArtifactStore};
use synvelis_render::recipe::{
    CANONICALIZATION_VERSION, ClockDependency, DenormalMode, FrameInterval, OutputContract,
    OutputPortContract, PcmFormat, RECIPE_SCHEMA_VERSION, RecipeKey, RecipeResolution,
    RenderBoundary, RenderPrecision, RenderRecipeV1, RendererProfile, ResolutionProvenance,
    TemporalDomain, UnknownCause,
};
use synvelis_render::{
    NoExternalAssets, PersistedPluginStateProjection, PluginStateEvidence, PluginStateProbe,
    PluginStateProbeOutcome, PluginStateProjectionError, PluginStateProjectionSource,
    RecipeEnvironment, RecipeRequest, resolve_recipe,
};

const RATE: u32 = 48_000;
const FRAMES: u64 = 48_000;
const PROJECT_ID: u128 = 0x128;
const EVIDENCE_ENV: &str = "SYNVELIS_TIM04_RCP01_EVIDENCE_DIR";
const EVIDENCE_FILE: &str = "tim04_rcp01_state_projection.jsonl";

fn controller() -> ProjectController {
    ProjectController::new(
        Project::new(ProjectId::new(PROJECT_ID), "tim04-rcp01"),
        Box::new(CounterIdGenerator::new(1)),
    )
}

fn apply(c: &mut ProjectController, op: ProjectOp) -> ProjectRevision {
    let rev = c.live_revision();
    let op_dbg = format!("{op:?}");
    c.apply(Command {
        expected_revision: rev,
        op,
    })
    .unwrap_or_else(|e| panic!("op {op_dbg} failed: {e}"))
}

fn base_fx() -> (ProjectController, StripId, ProcessorId) {
    let mut c = controller();
    apply(&mut c, ProjectOp::AddTrack { name: "t".into() });
    let track = *c.live().tracks.keys().next_back().unwrap();
    apply(&mut c, ProjectOp::AddTrackStrip { track_id: track });
    let strip = c
        .live()
        .routing
        .strips
        .values()
        .find(|s| s.owner == StripOwner::Track(track))
        .unwrap()
        .id;
    apply(
        &mut c,
        ProjectOp::InsertProcessor {
            strip_id: strip,
            index: 0,
            name: "fx".into(),
            binding: ProcessorBinding::Resolved(PluginRef {
                descriptor: "test-plugin".into(),
                version: "1.0".into(),
                capability_revision: 1,
            }),
            sidechain_input: false,
        },
    );
    let processor = *c.live().routing.processors.keys().next_back().unwrap();
    (c, strip, processor)
}

fn temporal() -> TemporalDomain {
    TemporalDomain {
        sample_rate_hz: RATE,
        channels: 2,
        format: PcmFormat::F32,
        interval: FrameInterval::new(0, FRAMES).unwrap(),
        preroll_frames: 0,
        warmup_frames: 0,
        tail_frames: 0,
        lookahead_frames: 0,
        pdc_frames: 0,
        clock: ClockDependency::None,
        loop_region: None,
        seek_boundaries: Vec::new(),
    }
}

fn renderer() -> RendererProfile {
    RendererProfile {
        renderer_id: "test-render".into(),
        renderer_version: "0".into(),
        compatibility_profile: ContentDigest::sha256(b"compat-v1"),
        precision: RenderPrecision::F32,
        backend: "offline".into(),
        seed: 0,
        denormal_mode: DenormalMode::Preserve,
    }
}

fn output_for(boundary: &RenderBoundary) -> OutputContract {
    OutputContract {
        ports: boundary
            .ports
            .iter()
            .map(|p| OutputPortContract {
                port: *p,
                channels: 2,
                format: PcmFormat::F32,
            })
            .collect(),
    }
}

fn resolve_with_probe(project: &Project, plugins: &dyn PluginStateProbe) -> RecipeResolution {
    resolve_with_profile(project, plugins, temporal(), renderer())
}

fn resolve_with_profile(
    project: &Project,
    plugins: &dyn PluginStateProbe,
    temporal: TemporalDomain,
    renderer: RendererProfile,
) -> RecipeResolution {
    let resolved = resolve_render_project(project, None).unwrap();
    let boundary = RenderBoundary::master(&resolved.project).expect("master boundary");
    let assets = NoExternalAssets;
    let env = RecipeEnvironment {
        plugin_states: plugins,
        external_assets: &assets,
    };
    let output = output_for(&boundary);
    resolve_recipe(&RecipeRequest {
        project: &resolved.project,
        boundary,
        temporal,
        renderer,
        output,
        environment: &env,
        branch: None,
        provenance: ResolutionProvenance::default(),
        project_schema_version: SCHEMA_VERSION,
        render_input_schema_version: RENDER_INPUT_SCHEMA_VERSION,
    })
}

fn record(processor: ProcessorId, outcome: PluginStateOutcome) -> PluginStateRecord {
    PluginStateRecord {
        processor_id: processor,
        binding: Some(PluginStateBinding {
            descriptor: "test-plugin".into(),
            version: "1.0".into(),
            capability_revision: 1,
            host_runtime_instance: "state-fixture".into(),
            graph_generation: 1,
        }),
        project_revision: 1,
        stored_at: "test".into(),
        outcome,
        detail: None,
        external_dependencies: PluginStateExternalDependencyEvidence::SelfContained,
    }
}

fn manifest_bytes(project: &Project, entries: Vec<PluginStateRecord>) -> Vec<u8> {
    serde_json::to_vec(&PluginStateManifest {
        schema_version: PLUGIN_STATE_SCHEMA_VERSION,
        project_id: project.project_id,
        project_revision: 1,
        project_head: None,
        ordering_key: None,
        entries,
    })
    .unwrap()
}

fn publish_manifest(
    entries: Vec<PluginStateRecord>,
    blobs: &[(ContentDigest, Vec<u8>)],
    project: &Project,
) -> (InMemoryPluginStateStore, String, Vec<u8>) {
    let mut store = InMemoryPluginStateStore::new();
    let bytes = manifest_bytes(project, entries);
    for (digest, blob) in blobs {
        store.put_blob(digest, blob).unwrap();
    }
    let name = store.publish_manifest(&bytes).unwrap();
    store.update_head(&name).unwrap();
    (store, name, bytes)
}

fn captured(
    quality: StateCaptureQuality,
    blob: &[u8],
) -> (PluginStateOutcome, ContentDigest, Vec<u8>) {
    let digest = ContentDigest::sha256(blob);
    (
        PluginStateOutcome::Captured {
            quality,
            blob_digest: digest,
            blob_len: blob.len() as u64,
        },
        digest,
        blob.to_vec(),
    )
}

fn captured_store(
    project: &Project,
    processor: ProcessorId,
    quality: StateCaptureQuality,
    blob: &[u8],
) -> (InMemoryPluginStateStore, String) {
    let (outcome, digest, bytes) = captured(quality, blob);
    let (store, name, _) = publish_manifest(
        vec![record(processor, outcome)],
        &[(digest, bytes)],
        project,
    );
    (store, name)
}

fn unknown_causes(resolution: &RecipeResolution) -> Vec<UnknownCause> {
    match resolution {
        RecipeResolution::Unknown { dependencies } => dependencies
            .iter()
            .map(|dependency| dependency.cause.clone())
            .collect(),
        other => panic!("expected Unknown, got {other:?}"),
    }
}

fn assert_send<T: Send>() {}

struct FaultStore {
    inner: InMemoryPluginStateStore,
    head_error: Option<PluginStateStoreError>,
    manifest_error: Option<PluginStateStoreError>,
    manifest_override: Option<Vec<u8>>,
    blob_error: Option<PluginStateStoreError>,
}

impl FaultStore {
    fn new(inner: InMemoryPluginStateStore) -> Self {
        Self {
            inner,
            head_error: None,
            manifest_error: None,
            manifest_override: None,
            blob_error: None,
        }
    }
}

impl PluginStateStore for FaultStore {
    fn publish_manifest(&mut self, bytes: &[u8]) -> Result<String, PluginStateStoreError> {
        self.inner.publish_manifest(bytes)
    }

    fn update_head(&mut self, name: &str) -> Result<(), PluginStateStoreError> {
        self.inner.update_head(name)
    }

    fn head(&self) -> Result<Option<String>, PluginStateStoreError> {
        if let Some(error) = &self.head_error {
            return Err(error.clone());
        }
        self.inner.head()
    }

    fn read_manifest(&self, name: &str) -> Result<Vec<u8>, PluginStateStoreError> {
        if let Some(error) = &self.manifest_error {
            return Err(error.clone());
        }
        if let Some(bytes) = &self.manifest_override {
            return Ok(bytes.clone());
        }
        self.inner.read_manifest(name)
    }

    fn put_blob(
        &mut self,
        digest: &ContentDigest,
        bytes: &[u8],
    ) -> Result<(), PluginStateStoreError> {
        self.inner.put_blob(digest, bytes)
    }

    fn read_blob(&self, digest: &ContentDigest) -> Result<Vec<u8>, PluginStateStoreError> {
        if let Some(error) = &self.blob_error {
            return Err(error.clone());
        }
        self.inner.read_blob(digest)
    }
}

fn wav_i16(frames: usize, sample: impl Fn(usize, usize) -> i16) -> Vec<u8> {
    let channels = 2u16;
    let block_align = channels * 2;
    let byte_rate = RATE * u32::from(block_align);
    let data_len = u32::try_from(frames * 2 * 2).expect("fixture fits u32");
    let mut out = Vec::with_capacity(44 + data_len as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&channels.to_le_bytes());
    out.extend_from_slice(&RATE.to_le_bytes());
    out.extend_from_slice(&byte_rate.to_le_bytes());
    out.extend_from_slice(&block_align.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for frame in 0..frames {
        for channel in 0..2usize {
            out.extend_from_slice(&sample(frame, channel).to_le_bytes());
        }
    }
    out
}

fn artifact_blob(frames: u64) -> Vec<u8> {
    wav_i16(usize::try_from(frames).unwrap(), |frame, channel| {
        (((i32::try_from(frame).unwrap() + i32::try_from(channel).unwrap() * 7) % 97) as i16) * 100
    })
}

fn expectation(frames: u64) -> PublishExpectation {
    PublishExpectation {
        frame_count: frames,
        sample_rate_hz: RATE,
        channels: 2,
        codec: "pcm".to_owned(),
        container: "wav".to_owned(),
    }
}

fn draft_for(key: RecipeKey, recipe: &RenderRecipeV1, frames: u64) -> ArtifactDraft {
    ArtifactDraft {
        recipe_key: key,
        target: recipe.target.clone(),
        snapshot: None,
        temporal: TemporalDomain {
            interval: FrameInterval::new(0, frames).unwrap(),
            ..temporal()
        },
        cut_frames: 0,
        latency_frames: 0,
        ports: recipe
            .output_contract
            .ports
            .iter()
            .map(|p| ArtifactPortSpec {
                port: p.port,
                channels: p.channels,
                channel_offset: 0,
                format: p.format,
            })
            .collect(),
        codec: CodecDescriptor {
            container: "wav".to_owned(),
            codec: "pcm".to_owned(),
            class: CodecClass::Lossless,
        },
        renderer: renderer(),
        reproducibility: ArtifactReproducibility::BitExactCertified,
        provenance: synvelis_render::artifact::manifest::ArtifactProvenance {
            produced_by: "test/tim04-rcp01-state-projection".to_owned(),
            job_id: None,
        },
        trust: None,
    }
}

fn publish_for(
    store: &mut InMemoryArtifactStore,
    key: RecipeKey,
    recipe: &RenderRecipeV1,
) -> RenderArtifactId {
    let draft = draft_for(key, recipe, FRAMES);
    match publish_artifact(
        store,
        &draft,
        &artifact_blob(FRAMES),
        &expectation(FRAMES),
        None,
        None,
        None::<ArtifactReference>,
    ) {
        PublishOutcome::Published { artifact, .. } => artifact,
        other => panic!("expected Published, got {other:?}"),
    }
}

fn query(key: RecipeKey, recipe: &RenderRecipeV1) -> CacheLookup {
    CacheLookup {
        recipe_key: key,
        intended_use: IntendedUse::Exact,
        requested_span: FrameInterval::new(0, FRAMES).unwrap(),
        required_ports: recipe.output_contract.ports.clone(),
        trust_scope: TrustScope::Local,
        compatibility_profile: ContentDigest::sha256(b"compat-v1"),
    }
}

fn ruviform_rev() -> String {
    let lock = include_str!("../../../Cargo.lock");
    let needle = "https://github.com/scarecrow173/ruviform.git#";
    lock.find(needle).map_or_else(
        || "unknown".to_owned(),
        |start| lock[start + needle.len()..start + needle.len() + 40].to_owned(),
    )
}

fn evidence_environment(input_source: &str, store_backend: &str) -> Value {
    json!({
        "os": env::consts::OS,
        "arch": env::consts::ARCH,
        "ruviform_resolved_rev": ruviform_rev(),
        "store_backend": store_backend,
        "projection_input_source": input_source,
        "plugin_state_schema_version": PLUGIN_STATE_SCHEMA_VERSION,
    })
}

fn write_evidence_row(
    file: &mut Option<File>,
    case: &str,
    verdict: &str,
    detail: &str,
    observed: &Value,
    input_source: &str,
    store_backend: &str,
) {
    let Some(file) = file else { return };
    let row = json!({
        "case": case,
        "driver": "crates/synvelis-render/tests/tim04_rcp01_state_projection.rs",
        "verdict": verdict,
        "detail": detail,
        "observed": observed,
        "environment": evidence_environment(input_source, store_backend),
    });
    serde_json::to_writer(&mut *file, &row).unwrap();
    file.write_all(b"\n").unwrap();
}

fn evidence_file() -> Option<File> {
    let dir = evidence_dir()?;
    fs::create_dir_all(&dir).unwrap();
    Some(File::create(dir.join(EVIDENCE_FILE)).unwrap())
}

fn evidence_dir() -> Option<PathBuf> {
    Some(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(env::var_os(EVIDENCE_ENV)?),
    )
}

#[test]
fn exact_captured_projection_resolves_and_preserves_evidence() {
    assert_send::<PersistedPluginStateProjection>();
    let (c, _, processor) = base_fx();
    for quality in [
        StateCaptureQuality::Coordinated,
        StateCaptureQuality::Quiescent,
    ] {
        let blob = format!("state-{quality:?}").into_bytes();
        let digest = ContentDigest::sha256(&blob);
        let (store, name) = captured_store(c.live(), processor, quality, &blob);
        let projection = PersistedPluginStateProjection::from_store_head(&store).unwrap();
        assert_eq!(projection.source(), PluginStateProjectionSource::StoreHead);
        assert_eq!(projection.manifest_name(), Some(name.as_str()));
        assert_eq!(projection.project_id(), c.live().project_id);
        assert_eq!(projection.record_count(), 1);

        let resolution = resolve_with_probe(c.live(), &projection);
        let RecipeResolution::Resolved { recipe, .. } = &resolution else {
            panic!("expected Resolved, got {resolution:?}");
        };
        let evidence = recipe.closure.plugin_states.get(&processor).unwrap();
        assert_eq!(evidence.digest, digest);
        assert_eq!(evidence.quality, quality);

        let explicit = PersistedPluginStateProjection::from_store_manifest(&store, &name).unwrap();
        assert_eq!(
            explicit.source(),
            PluginStateProjectionSource::ExplicitManifest
        );
    }
}

#[test]
fn degraded_unsupported_failed_and_missing_evidence_are_typed_unknown() {
    let (c, _, processor) = base_fx();

    let (store, _) = captured_store(
        c.live(),
        processor,
        StateCaptureQuality::BestEffort,
        b"best-effort-state",
    );
    let projection = PersistedPluginStateProjection::from_store_head(&store).unwrap();
    let causes = unknown_causes(&resolve_with_probe(c.live(), &projection));
    assert!(
        causes
            .iter()
            .any(|cause| matches!(cause, UnknownCause::PluginStateDegraded { quality, .. } if quality == "BestEffort")),
        "missing BestEffort degraded cause: {causes:?}"
    );

    let unsupported_bytes = manifest_bytes(
        c.live(),
        vec![record(processor, PluginStateOutcome::Unsupported)],
    );
    let mut unsupported_store = InMemoryPluginStateStore::new();
    let unsupported_name = unsupported_store
        .publish_manifest(&unsupported_bytes)
        .unwrap();
    unsupported_store.update_head(&unsupported_name).unwrap();
    let projection = PersistedPluginStateProjection::from_store_head(&unsupported_store).unwrap();
    let causes = unknown_causes(&resolve_with_probe(c.live(), &projection));
    assert!(
        causes.iter().any(|cause| matches!(
            cause,
            UnknownCause::PluginStateDegraded { quality, failure_kind, .. }
                if quality == "Unsupported" && failure_kind.is_none()
        )),
        "missing unsupported cause: {causes:?}"
    );

    for (kind, snake) in [
        (PluginStateFailureKind::CaptureFailed, "capture_failed"),
        (PluginStateFailureKind::Timeout, "timeout"),
        (
            PluginStateFailureKind::PermissionDenied,
            "permission_denied",
        ),
        (PluginStateFailureKind::Crashed, "crashed"),
        (PluginStateFailureKind::Corrupt, "corrupt"),
        (PluginStateFailureKind::Unavailable, "unavailable"),
        (PluginStateFailureKind::Missing, "missing"),
    ] {
        let bytes = manifest_bytes(
            c.live(),
            vec![record(processor, PluginStateOutcome::Failed { kind })],
        );
        let mut store = InMemoryPluginStateStore::new();
        let name = store.publish_manifest(&bytes).unwrap();
        store.update_head(&name).unwrap();
        let projection = PersistedPluginStateProjection::from_store_head(&store).unwrap();
        let causes = unknown_causes(&resolve_with_probe(c.live(), &projection));
        assert!(
            causes.iter().any(|cause| matches!(
                cause,
                UnknownCause::PluginStateDegraded { quality, failure_kind, .. }
                    if quality == "Failed" && failure_kind.as_deref() == Some(snake)
            )),
            "missing failed kind {snake}: {causes:?}"
        );
    }

    let empty_bytes = manifest_bytes(c.live(), Vec::new());
    let mut empty_store = InMemoryPluginStateStore::new();
    let empty_name = empty_store.publish_manifest(&empty_bytes).unwrap();
    empty_store.update_head(&empty_name).unwrap();
    let projection = PersistedPluginStateProjection::from_store_head(&empty_store).unwrap();
    let causes = unknown_causes(&resolve_with_probe(c.live(), &projection));
    assert!(
        causes
            .iter()
            .any(|cause| matches!(cause, UnknownCause::PluginStateUnknown { .. })),
        "missing evidence did not become PluginStateUnknown: {causes:?}"
    );
}

#[test]
fn projection_manifest_integrity_failures_are_fail_closed() {
    let (c, _, processor) = base_fx();
    let empty = InMemoryPluginStateStore::new();
    assert!(matches!(
        PersistedPluginStateProjection::from_store_head(&empty),
        Err(PluginStateProjectionError::NoHeadManifest)
    ));
    assert!(matches!(
        PersistedPluginStateProjection::from_store_manifest(&empty, "not-a-manifest"),
        Err(PluginStateProjectionError::InvalidManifestName { .. })
    ));

    let (store, _) = captured_store(
        c.live(),
        processor,
        StateCaptureQuality::Quiescent,
        b"state",
    );
    let mut head_fault = FaultStore::new(store);
    head_fault.head_error = Some(PluginStateStoreError::Failed("head read fault".into()));
    assert!(matches!(
        PersistedPluginStateProjection::from_store_head(&head_fault),
        Err(PluginStateProjectionError::HeadRead { .. })
    ));

    let (store, _) = captured_store(
        c.live(),
        processor,
        StateCaptureQuality::Quiescent,
        b"state",
    );
    let mut manifest_fault = FaultStore::new(store);
    manifest_fault.manifest_error = Some(PluginStateStoreError::PermissionDenied {
        operation: synvelis_project::plugin_state::PluginStateStoreOperation::ManifestRead,
        effect: synvelis_project::plugin_state::PluginStateStorePublishEffect::NotApplicable,
        detail: "denied".into(),
    });
    let name = manifest_fault.inner.head().unwrap().unwrap();
    assert!(matches!(
        PersistedPluginStateProjection::from_store_manifest(&manifest_fault, &name),
        Err(PluginStateProjectionError::ManifestRead { .. })
    ));

    assert!(matches!(
        PersistedPluginStateProjection::from_manifest_bytes(b"{", &empty),
        Err(PluginStateProjectionError::MalformedManifest { .. })
    ));

    let mut wrong_schema = manifest_bytes(c.live(), Vec::new());
    wrong_schema = String::from_utf8(wrong_schema)
        .unwrap()
        .replace("\"schema_version\":1", "\"schema_version\":999")
        .into_bytes();
    assert!(matches!(
        PersistedPluginStateProjection::from_manifest_bytes(&wrong_schema, &empty),
        Err(PluginStateProjectionError::UnsupportedSchema { found: 999, .. })
    ));

    let duplicate = vec![
        record(processor, PluginStateOutcome::Unsupported),
        record(processor, PluginStateOutcome::Unsupported),
    ];
    let duplicate_bytes = manifest_bytes(c.live(), duplicate);
    assert!(matches!(
        PersistedPluginStateProjection::from_manifest_bytes(&duplicate_bytes, &empty),
        Err(PluginStateProjectionError::DuplicateProcessor { .. })
    ));
}

#[test]
fn projection_blob_integrity_failures_are_fail_closed() {
    let (c, _, processor) = base_fx();
    let empty = InMemoryPluginStateStore::new();

    let (outcome, _, _) = captured(StateCaptureQuality::Quiescent, b"missing-state");
    let missing_blob_bytes = manifest_bytes(c.live(), vec![record(processor, outcome)]);
    assert!(matches!(
        PersistedPluginStateProjection::from_manifest_bytes(&missing_blob_bytes, &empty),
        Err(PluginStateProjectionError::MissingBlob { .. })
    ));

    let (outcome, digest, _) = captured(StateCaptureQuality::Quiescent, b"expected");
    let mut corrupt_store = InMemoryPluginStateStore::new();
    corrupt_store.put_blob(&digest, b"different").unwrap();
    let corrupt_bytes = manifest_bytes(c.live(), vec![record(processor, outcome)]);
    assert!(matches!(
        PersistedPluginStateProjection::from_manifest_bytes(&corrupt_bytes, &corrupt_store),
        Err(PluginStateProjectionError::CorruptBlob { .. })
    ));

    let (store, _) = captured_store(
        c.live(),
        processor,
        StateCaptureQuality::Quiescent,
        b"state",
    );
    let mut blob_fault = FaultStore::new(store);
    blob_fault.blob_error = Some(PluginStateStoreError::PermissionDenied {
        operation: synvelis_project::plugin_state::PluginStateStoreOperation::BlobRead,
        effect: synvelis_project::plugin_state::PluginStateStorePublishEffect::NotApplicable,
        detail: "denied".into(),
    });
    assert!(matches!(
        PersistedPluginStateProjection::from_store_head(&blob_fault),
        Err(PluginStateProjectionError::BlobRead { .. })
    ));

    let (store, name) = captured_store(
        c.live(),
        processor,
        StateCaptureQuality::Quiescent,
        b"state",
    );
    let mut mismatched = FaultStore::new(store);
    mismatched.manifest_override = Some(manifest_bytes(c.live(), Vec::new()));
    assert!(matches!(
        PersistedPluginStateProjection::from_store_manifest(&mismatched, &name),
        Err(PluginStateProjectionError::ManifestDigestMismatch { .. })
    ));
}

#[test]
fn non_resolved_resolution_never_promotes_verified_artifact() {
    let (c, _, processor) = base_fx();
    let (exact_store, _) = captured_store(
        c.live(),
        processor,
        StateCaptureQuality::Quiescent,
        b"state",
    );
    let exact_projection = PersistedPluginStateProjection::from_store_head(&exact_store).unwrap();
    let exact_resolution = resolve_with_probe(c.live(), &exact_projection);
    let RecipeResolution::Resolved { recipe, key, .. } = &exact_resolution else {
        panic!("expected exact Resolved, got {exact_resolution:?}");
    };

    let mut artifacts = InMemoryArtifactStore::new();
    let artifact = publish_for(&mut artifacts, *key, recipe);
    let lookup_query = query(*key, recipe);
    let exact_lookup = lookup(&artifacts, &lookup_query, &exact_resolution).unwrap();
    assert!(matches!(
        exact_lookup.outcome,
        LookupOutcome::EligibleExact { artifact: id } if id == artifact
    ));

    let (degraded_store, _) = captured_store(
        c.live(),
        processor,
        StateCaptureQuality::BestEffort,
        b"state",
    );
    let degraded_projection =
        PersistedPluginStateProjection::from_store_head(&degraded_store).unwrap();
    let degraded_resolution = resolve_with_probe(c.live(), &degraded_projection);
    assert!(matches!(
        degraded_resolution,
        RecipeResolution::Unknown { .. }
    ));
    let unknown_lookup = lookup(&artifacts, &lookup_query, &degraded_resolution).unwrap();
    assert!(matches!(
        unknown_lookup.outcome,
        LookupOutcome::Unknown { .. }
    ));
    assert!(unknown_lookup.candidates.is_empty());
    assert!(!matches!(
        unknown_lookup.outcome,
        LookupOutcome::EligibleExact { .. } | LookupOutcome::EligiblePreview { .. }
    ));
}

const REOPEN_STATE: &[u8] = b"tim04-reopen-state";
const REOPEN_DIGEST: &str =
    "sha256:ffb02af46b451617039d38417b0b19b08af08ca192ef147ce3ff05644949d759";

struct ScratchStateDir(PathBuf);

impl ScratchStateDir {
    fn new() -> Self {
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        let root = synvelis_test_support::test_tmp_dir().join(format!(
            "synvelis-tim04-reopen-{}-{}",
            std::process::id(),
            nonce.as_nanos()
        ));
        fs::create_dir(&root).unwrap();
        Self(root)
    }
}

impl Drop for ScratchStateDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct ReopenCaptureFixture {
    processor: ProcessorId,
    quality: Option<StateCaptureQuality>,
}

impl PluginStatePort for ReopenCaptureFixture {
    fn describe(&self, processor: ProcessorId) -> Option<PluginStateBinding> {
        (processor == self.processor).then(|| PluginStateBinding {
            descriptor: "test-plugin".into(),
            version: "1.0".into(),
            capability_revision: 1,
            host_runtime_instance: "state-fixture".into(),
            graph_generation: 1,
        })
    }

    fn capture(
        &mut self,
        _processor: ProcessorId,
        _mode: CaptureMode,
    ) -> Result<PluginStateCapture, PluginStateCaptureError> {
        let achieved = self.quality.ok_or(PluginStateCaptureError::Unsupported)?;
        let stable_boundary = achieved == StateCaptureQuality::Quiescent;
        Ok(PluginStateCapture {
            blob: REOPEN_STATE.to_vec(),
            achieved,
            observation: CaptureObservation {
                processing: !stable_boundary,
                stable_boundary,
            },
            detail: None,
            external_dependencies: PluginStateExternalDependencyEvidence::SelfContained,
        })
    }

    fn restore(
        &mut self,
        _processor: ProcessorId,
        _bytes: &[u8],
    ) -> Result<(), PluginStateCaptureError> {
        panic!("this fixture only captures state")
    }
}

fn publish_and_reopen(
    c: &ProjectController,
    root: &Path,
    processor: ProcessorId,
    quality: Option<StateCaptureQuality>,
    expected_summary: &PluginStateQualitySummary,
) -> PersistedPluginStateProjection {
    let digest: ContentDigest = REOPEN_DIGEST.parse().unwrap();
    let receipt = {
        let store = DirectoryPluginStateStore::create(root).unwrap();
        let mut session =
            PluginStateSession::new(ReopenCaptureFixture { processor, quality }, store);
        session
            .save(&PluginStateSaveRequest {
                project: c.live(),
                project_revision: c.live_revision().0,
                project_head: None,
                mode: CaptureMode::BestEffort,
                policy: StateQualityPolicy::Standard,
                stored_at: "reopen-fixture".into(),
            })
            .unwrap()
    };

    let published_name = receipt
        .manifest_name
        .as_deref()
        .expect("published manifest");
    let published_digest = receipt.manifest_digest.expect("published manifest digest");
    assert_eq!(&receipt.summary, expected_summary, "{quality:?} publish");
    let [record] = receipt.records.as_slice() else {
        panic!("expected one save record, got {:?}", receipt.records);
    };
    assert_eq!(record.processor_id, processor);
    assert_eq!(
        record.outcome,
        quality.map_or(PluginStateOutcome::Unsupported, |quality| {
            PluginStateOutcome::Captured {
                quality,
                blob_digest: digest,
                blob_len: REOPEN_STATE.len() as u64,
            }
        })
    );

    let reopened = DirectoryPluginStateStore::create(root).unwrap();
    let projection = PersistedPluginStateProjection::from_store_head(&reopened).unwrap();
    assert_eq!(projection.manifest_name(), Some(published_name));
    assert_eq!(projection.manifest_digest(), published_digest);
    assert_eq!(projection.project_id(), c.live().project_id);
    assert_eq!(projection.project_revision(), c.live_revision().0);
    if quality.is_some() {
        assert_eq!(reopened.read_blob(&digest).unwrap(), REOPEN_STATE);
    }
    assert_eq!(
        projection.outcome(processor),
        Some(
            quality.map_or(PluginStateProbeOutcome::Unsupported, |quality| {
                PluginStateProbeOutcome::Captured {
                    evidence: PluginStateEvidence { digest, quality },
                    binding: Some(PluginStateBinding {
                        descriptor: "test-plugin".into(),
                        version: "1.0".into(),
                        capability_revision: 1,
                        host_runtime_instance: "state-fixture".into(),
                        graph_generation: 1,
                    }),
                }
            })
        ),
        "{quality:?} reopen"
    );
    projection
}

#[test]
fn non_exact_external_dependency_projection_is_unknown_not_exact() {
    let (c, _, processor) = base_fx();
    let (outcome, digest, blob) = captured(StateCaptureQuality::Coordinated, b"dependent-state");
    let mut entry = record(processor, outcome);
    entry.external_dependencies = PluginStateExternalDependencyEvidence::Referenced {
        assets: vec![PluginExternalAssetPinEvidence {
            reference: PluginExternalAssetRef {
                processor,
                kind: PluginExternalAssetKind::Preset,
                locator: "factory/preset-a".into(),
            },
            pin: PluginExternalAssetPin::Unpinned,
        }],
    };
    let (store, _, _) = publish_manifest(vec![entry], &[(digest, blob)], c.live());

    let projection = PersistedPluginStateProjection::from_store_head(&store).unwrap();
    assert!(matches!(
        projection.outcome(processor),
        Some(PluginStateProbeOutcome::CapturedWithNonExactDependencies {
            reason: PluginStateExternalDependencyNonExact::AssetUnpinned,
            ..
        })
    ));
    let resolution = resolve_with_probe(c.live(), &projection);
    let causes = unknown_causes(&resolution);
    assert!(
        causes.iter().any(|cause| matches!(
            cause,
            UnknownCause::PluginStateUnknown { locator } if *locator == processor.to_tagged()
        )),
        "non-exact external dependency must stay unknown: {causes:?}"
    );
}

#[test]
fn directory_state_reopen_preserves_quality_and_exact_eligibility() {
    let (c, _, processor) = base_fx();
    let root = ScratchStateDir::new();
    let exact = publish_and_reopen(
        &c,
        &root.0,
        processor,
        Some(StateCaptureQuality::Quiescent),
        &PluginStateQualitySummary {
            processors: 1,
            exact: 1,
            ..PluginStateQualitySummary::default()
        },
    );
    let exact_resolution = resolve_with_probe(c.live(), &exact);
    let RecipeResolution::Resolved { recipe, key, .. } = &exact_resolution else {
        panic!("expected exact Resolved after reopen, got {exact_resolution:?}");
    };
    let evidence = &recipe.closure.plugin_states[&processor];
    assert_eq!(evidence.digest.to_string(), REOPEN_DIGEST);
    assert_eq!(evidence.quality, StateCaptureQuality::Quiescent);

    let mut artifacts = InMemoryArtifactStore::new();
    let artifact = publish_for(&mut artifacts, *key, recipe);
    let lookup_query = query(*key, recipe);
    assert!(matches!(
        lookup(&artifacts, &lookup_query, &exact_resolution).unwrap().outcome,
        LookupOutcome::EligibleExact { artifact: id } if id == artifact
    ));

    for (quality, label, expected_summary) in [
        (
            Some(StateCaptureQuality::BestEffort),
            "BestEffort",
            PluginStateQualitySummary {
                processors: 1,
                degraded: 1,
                ..PluginStateQualitySummary::default()
            },
        ),
        (
            None,
            "Unsupported",
            PluginStateQualitySummary {
                processors: 1,
                unsupported: 1,
                ..PluginStateQualitySummary::default()
            },
        ),
    ] {
        let reopened = publish_and_reopen(&c, &root.0, processor, quality, &expected_summary);
        let resolution = resolve_with_probe(c.live(), &reopened);
        assert_eq!(
            unknown_causes(&resolution),
            [UnknownCause::PluginStateDegraded {
                locator: processor.to_tagged(),
                quality: label.into(),
                failure_kind: None,
            }]
        );
        let observed = lookup(&artifacts, &lookup_query, &resolution).unwrap();
        assert!(matches!(observed.outcome, LookupOutcome::Unknown { .. }));
        assert!(observed.candidates.is_empty());
    }
}

#[test]
fn captured_record_without_binding_is_not_exact_evidence() {
    let (c, _, processor) = base_fx();
    let (outcome, digest, blob) = captured(StateCaptureQuality::Quiescent, b"bindingless");
    let mut entry = record(processor, outcome);
    entry.binding = None;
    let bytes = manifest_bytes(c.live(), vec![entry]);
    let mut store = InMemoryPluginStateStore::new();
    store.put_blob(&digest, &blob).unwrap();
    assert!(matches!(
        PersistedPluginStateProjection::from_manifest_bytes(&bytes, &store),
        Err(PluginStateProjectionError::MissingCaptureBinding { processor_id } )
            if processor_id == processor
    ));
}

#[test]
fn stale_binding_is_unknown_but_runtime_provenance_is_not_acoustic_identity() {
    let (mut c, _, processor) = base_fx();
    let (outcome, digest, blob) = captured(StateCaptureQuality::Quiescent, b"identity-state");
    let mut entry = record(processor, outcome);
    let binding = entry.binding.as_mut().unwrap();
    binding.host_runtime_instance = "another-host-runtime".into();
    binding.graph_generation = 99;
    let (store, _, _) = publish_manifest(vec![entry], &[(digest, blob)], c.live());
    let projection = PersistedPluginStateProjection::from_store_head(&store).unwrap();

    let resolution = resolve_with_probe(c.live(), &projection);
    assert!(matches!(resolution, RecipeResolution::Resolved { .. }));

    apply(
        &mut c,
        ProjectOp::SetProcessorBinding {
            processor_id: processor,
            binding: ProcessorBinding::Resolved(PluginRef {
                descriptor: "test-plugin".into(),
                version: "2.0".into(),
                capability_revision: 1,
            }),
        },
    );
    let resolution = resolve_with_probe(c.live(), &projection);
    let causes = unknown_causes(&resolution);
    assert!(
        causes
            .iter()
            .any(|cause| matches!(cause, UnknownCause::PluginStateUnknown { .. })),
        "stale binding did not become PluginStateUnknown: {causes:?}"
    );
}

#[test]
fn exact_evidence_shape_and_recipe_versions_are_unchanged() {
    assert_eq!(RECIPE_SCHEMA_VERSION, 1);
    assert_eq!(CANONICALIZATION_VERSION, 1);
    let evidence = synvelis_render::PluginStateEvidence {
        digest: ContentDigest::sha256(b"state"),
        quality: StateCaptureQuality::Quiescent,
    };
    let value = serde_json::to_value(evidence).unwrap();
    assert_eq!(
        value,
        json!({
            "digest": ContentDigest::sha256(b"state").to_string(),
            "quality": "quiescent",
        })
    );
}

fn matrix_non_claims() -> Value {
    json!([
        "not-real-plugin-offline-render",
        "not-real-abi-capability-evidence",
        "not-gui-or-final-os-acceptance",
    ])
}

fn resolution_label(resolution: &RecipeResolution) -> &'static str {
    match resolution {
        RecipeResolution::Resolved { .. } => "resolved",
        RecipeResolution::Unknown { .. } => "unknown",
        RecipeResolution::Unsupported { .. } => "unsupported",
    }
}

fn write_captured_matrix_rows(
    file: &mut Option<File>,
    project: &Project,
    processor: ProcessorId,
    non_claims: &Value,
) {
    for quality in [
        StateCaptureQuality::Coordinated,
        StateCaptureQuality::Quiescent,
    ] {
        let (store, _) = captured_store(project, processor, quality, b"matrix-state");
        let projection = PersistedPluginStateProjection::from_store_head(&store).unwrap();
        let resolution = resolve_with_probe(project, &projection);
        assert!(matches!(resolution, RecipeResolution::Resolved { .. }));
        write_evidence_row(
            file,
            &format!("captured-{quality:?}"),
            "Pass",
            "exact-eligible captured state projects to Resolved",
            &json!({
                "processor_outcome": "captured",
                "quality": format!("{quality:?}"),
                "digest": ContentDigest::sha256(b"matrix-state").to_string(),
                "resolution_verdict": resolution_label(&resolution),
                "lookup_verdict": "not-applicable",
                "non_claims": (*non_claims).clone(),
            }),
            "store-head",
            "in-memory-plugin-state-store",
        );
    }

    let quality = StateCaptureQuality::BestEffort;
    let (store, _) = captured_store(project, processor, quality, b"matrix-state");
    let projection = PersistedPluginStateProjection::from_store_head(&store).unwrap();
    let resolution = resolve_with_probe(project, &projection);
    assert!(matches!(resolution, RecipeResolution::Unknown { .. }));
    write_evidence_row(
        file,
        "captured-BestEffort",
        "Pass",
        "BestEffort remains exact-ineligible typed Unknown",
        &json!({
            "processor_outcome": "captured",
            "quality": "BestEffort",
            "digest": ContentDigest::sha256(b"matrix-state").to_string(),
            "resolution_verdict": resolution_label(&resolution),
            "lookup_verdict": "not-applicable",
            "non_claims": (*non_claims).clone(),
        }),
        "store-head",
        "in-memory-plugin-state-store",
    );
}

fn write_blob_less_matrix_rows(
    file: &mut Option<File>,
    project: &Project,
    processor: ProcessorId,
    non_claims: &Value,
) {
    for (case, outcome) in [
        ("unsupported", PluginStateOutcome::Unsupported),
        (
            "failed-timeout",
            PluginStateOutcome::Failed {
                kind: PluginStateFailureKind::Timeout,
            },
        ),
    ] {
        let bytes = manifest_bytes(project, vec![record(processor, outcome)]);
        let projection = PersistedPluginStateProjection::from_manifest_bytes(
            &bytes,
            &InMemoryPluginStateStore::new(),
        )
        .unwrap();
        let resolution = resolve_with_probe(project, &projection);
        assert!(matches!(resolution, RecipeResolution::Unknown { .. }));
        write_evidence_row(
            file,
            case,
            "Pass",
            "blob-less outcome maps to typed Unknown without fake digest",
            &json!({
                "processor_outcome": case,
                "digest": Value::Null,
                "resolution_verdict": resolution_label(&resolution),
                "lookup_verdict": "not-applicable",
                "non_claims": (*non_claims).clone(),
            }),
            "manifest-bytes",
            "in-memory-plugin-state-store",
        );
    }
}

fn write_missing_matrix_rows(
    file: &mut Option<File>,
    project: &Project,
    processor: ProcessorId,
    non_claims: &Value,
) {
    let empty_bytes = manifest_bytes(project, Vec::new());
    let projection = PersistedPluginStateProjection::from_manifest_bytes(
        &empty_bytes,
        &InMemoryPluginStateStore::new(),
    )
    .unwrap();
    let missing_resolution = resolve_with_probe(project, &projection);
    assert!(matches!(
        missing_resolution,
        RecipeResolution::Unknown { .. }
    ));
    write_evidence_row(
        file,
        "missing-evidence",
        "Pass",
        "valid manifest without processor record resolves as PluginStateUnknown",
        &json!({
            "processor_outcome": "absent",
            "digest": Value::Null,
            "resolution_verdict": resolution_label(&missing_resolution),
            "lookup_verdict": "not-applicable",
            "non_claims": (*non_claims).clone(),
        }),
        "manifest-bytes",
        "in-memory-plugin-state-store",
    );

    let (outcome, _, _) = captured(StateCaptureQuality::Quiescent, b"missing-state");
    let missing_blob_bytes = manifest_bytes(project, vec![record(processor, outcome)]);
    let Err(missing_blob_error) = PersistedPluginStateProjection::from_manifest_bytes(
        &missing_blob_bytes,
        &InMemoryPluginStateStore::new(),
    ) else {
        panic!("missing blob unexpectedly projected")
    };
    write_evidence_row(
        file,
        "missing-blob",
        "Pass",
        "missing captured blob is a projection error, not exact evidence",
        &json!({
            "processor_outcome": "captured",
            "digest": ContentDigest::sha256(b"missing-state").to_string(),
            "projection_error": missing_blob_error.to_string(),
            "resolution_verdict": "not-run",
            "lookup_verdict": "not-run",
            "non_claims": (*non_claims).clone(),
        }),
        "manifest-bytes",
        "in-memory-plugin-state-store",
    );
}

fn write_lookup_matrix_row(
    file: &mut Option<File>,
    project: &Project,
    processor: ProcessorId,
    non_claims: &Value,
) {
    let (exact_store, _) = captured_store(
        project,
        processor,
        StateCaptureQuality::Quiescent,
        b"lookup-state",
    );
    let exact_projection = PersistedPluginStateProjection::from_store_head(&exact_store).unwrap();
    let exact_resolution = resolve_with_probe(project, &exact_projection);
    let RecipeResolution::Resolved { recipe, key, .. } = &exact_resolution else {
        panic!("expected exact Resolved, got {exact_resolution:?}")
    };
    let mut artifacts = InMemoryArtifactStore::new();
    publish_for(&mut artifacts, *key, recipe);
    let lookup_query = query(*key, recipe);
    let exact_lookup = lookup(&artifacts, &lookup_query, &exact_resolution).unwrap();
    assert!(matches!(
        exact_lookup.outcome,
        LookupOutcome::EligibleExact { .. }
    ));

    let (degraded_store, _) = captured_store(
        project,
        processor,
        StateCaptureQuality::BestEffort,
        b"lookup-state",
    );
    let degraded_projection =
        PersistedPluginStateProjection::from_store_head(&degraded_store).unwrap();
    let degraded_resolution = resolve_with_probe(project, &degraded_projection);
    let degraded_lookup = lookup(&artifacts, &lookup_query, &degraded_resolution).unwrap();
    assert!(matches!(
        degraded_lookup.outcome,
        LookupOutcome::Unknown { .. }
    ));
    assert!(degraded_lookup.candidates.is_empty());
    write_evidence_row(
        file,
        "artifact-lookup-non-resolved",
        "Pass",
        "verified exact candidate is not promoted when current resolution is Unknown",
        &json!({
            "processor_outcome": "captured",
            "quality": "BestEffort",
            "digest": ContentDigest::sha256(b"lookup-state").to_string(),
            "resolution_verdict": resolution_label(&degraded_resolution),
            "lookup_verdict": "unknown",
            "control_lookup_verdict": "eligible-exact-with-resolved-control",
            "non_claims": (*non_claims).clone(),
        }),
        "store-head",
        "in-memory-plugin-state-store",
    );
}

#[test]
fn projection_matrix_evidence_rows() {
    let mut file = evidence_file();
    let (c, _, processor) = base_fx();
    let non_claims = matrix_non_claims();
    write_captured_matrix_rows(&mut file, c.live(), processor, &non_claims);
    write_blob_less_matrix_rows(&mut file, c.live(), processor, &non_claims);
    write_missing_matrix_rows(&mut file, c.live(), processor, &non_claims);
    write_lookup_matrix_row(&mut file, c.live(), processor, &non_claims);
    if let Some(dir) = evidence_dir() {
        let evidence = fs::read_to_string(dir.join("tim04-offline-attestation.jsonl"))
            .unwrap_or_else(|error| {
                write_evidence_row(
                    &mut file,
                    "real-plugin-offline-render",
                    "NotRun",
                    "L1 measurement evidence missing or unreadable",
                    &json!({"error": error.to_string()}),
                    "L1 measurement",
                    "not-applicable",
                );
                panic!("run the TIM-04 L1 evidence lane into the same directory first: {error}");
            });
        let rows: Vec<Value> = evidence
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        for abi in ["vst3", "clap"] {
            let case = format!("{abi}-baseline");
            let row = rows
                .iter()
                .find(|row| row["case"] == case)
                .expect("missing measured ABI row");
            let observed = std::panic::catch_unwind(|| verify_offline_artifact(row))
                .unwrap_or_else(|error| {
                    write_evidence_row(
                        &mut file,
                        "real-plugin-offline-render",
                        "Fail",
                        "Scoped L1 evidence or artifact verification failed",
                        &json!({"abi": abi, "measurement_verdict": row["verdict"]}),
                        "L1 measurement + store-head",
                        "in-memory-plugin-state-store",
                    );
                    std::panic::resume_unwind(error);
                });
            write_evidence_row(
                &mut file,
                "real-plugin-offline-render",
                "Pass",
                "Scoped L1 WAV decode/PCM and coordinated state verified; exact lookup rejects a BestEffort projection",
                &observed,
                "L1 measurement + store-head",
                "in-memory-plugin-state-store",
            );
        }
    }
}

fn verified_state_for(
    project: &Project,
    processor: ProcessorId,
    quality: StateCaptureQuality,
    bytes: &[u8],
) -> PersistedPluginStateProjection {
    let ProcessorBinding::Resolved(plugin) = &project.routing.processors[&processor].binding else {
        panic!("expected resolved fixture plugin");
    };
    let (outcome, digest, blob) = captured(quality, bytes);
    let mut entry = record(processor, outcome);
    let binding = entry.binding.as_mut().unwrap();
    binding.descriptor.clone_from(&plugin.descriptor);
    binding.version.clone_from(&plugin.version);
    binding.capability_revision = plugin.capability_revision;
    let (store, _, _) = publish_manifest(vec![entry], &[(digest, blob)], project);
    PersistedPluginStateProjection::from_store_head(&store).unwrap()
}

struct MeasuredOfflineOutput {
    state: Vec<u8>,
    wav: Vec<u8>,
    frames: u64,
    latency: u64,
}

fn read_offline_measurement(row: &Value) -> MeasuredOfflineOutput {
    let observed = &row["observed"];
    let environment = &row["environment"];
    assert_eq!(row["verdict"], "Pass", "L1 measurement did not pass: {row}");
    assert_eq!(environment["ruviform_resolved_rev"], ruviform_rev());
    assert_eq!(environment["os"], env::consts::OS);
    assert_eq!(environment["arch"], env::consts::ARCH);
    assert_eq!(environment["host_mode"], "L1");
    for key in [
        "verified_issued",
        "provenance_match",
        "runtime_transport_digest_match",
        "post_start_state_matches_capture",
    ] {
        assert_eq!(observed[key], true, "missing L1 evidence: {key}");
    }
    assert_eq!(observed["capture"]["token_outcome"], "ExactEchoConsumed");
    assert_eq!(
        observed["capture"]["save_state_oracle_byte_identical"],
        true
    );
    assert_eq!(observed["independent_oracle"], "bit-exact");
    assert_eq!(
        observed["l1_counters"],
        json!({
            "passthrough_submits": 64, "dropped_submits": 0,
            "results_failed_observed": 0, "results_dropped": 0,
        })
    );
    let capture = &observed["capture"];
    let state_hex = capture["state_hex"].as_str().unwrap();
    let state: Vec<u8> = (0..state_hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&state_hex[i..i + 2], 16).unwrap())
        .collect();
    assert_eq!(
        capture["initial_state_sha256"],
        digest_hex(&ContentDigest::sha256(&state))
    );
    let wav = fs::read(observed["output"]["path"].as_str().unwrap()).unwrap();
    assert_eq!(
        observed["output"]["sha256"],
        digest_hex(&ContentDigest::sha256(&wav))
    );
    let frames = observed["render_receipt"]["frames_emitted"]
        .as_u64()
        .unwrap();
    assert_eq!(frames, 8_192);
    let latency = observed["render_receipt"]["latency_frames"]
        .as_u64()
        .unwrap();
    assert_eq!(latency, 524_288);
    MeasuredOfflineOutput {
        state,
        wav,
        frames,
        latency,
    }
}

fn measured_project(environment: &Value) -> (ProjectController, ProcessorId) {
    let (mut project, _, processor) = base_fx();
    apply(
        &mut project,
        ProjectOp::SetProcessorBinding {
            processor_id: processor,
            binding: ProcessorBinding::Resolved(PluginRef {
                descriptor: environment["descriptor"]["id"].as_str().unwrap().into(),
                version: environment["descriptor"]["version"]
                    .as_str()
                    .unwrap()
                    .into(),
                capability_revision: 1,
            }),
        },
    );
    (project, processor)
}

fn interleaved_pcm_matches(planes: &[Vec<f32>], frames: u64, pcm_hash: &str) -> bool {
    let [left, right] = planes else { return false };
    if left.len() as u64 != frames || right.len() != left.len() {
        return false;
    }
    let interleaved: Vec<_> = left
        .iter()
        .zip(right)
        .flat_map(|(l, r)| [l.to_le_bytes(), r.to_le_bytes()].into_iter().flatten())
        .collect();
    digest_hex(&ContentDigest::sha256(&interleaved)) == pcm_hash
}

fn verify_offline_artifact(row: &Value) -> Value {
    let MeasuredOfflineOutput {
        state,
        wav,
        frames,
        latency,
    } = read_offline_measurement(row);
    let observed = &row["observed"];
    let environment = &row["environment"];
    let state_digest = ContentDigest::sha256(&state);
    let (project, processor) = measured_project(environment);
    let project = project.live();
    // The fixture renderer profile binds the generated source and gain program.
    let measured_renderer = RendererProfile {
        renderer_id: "tim04-l1-fixture".into(),
        compatibility_profile: ContentDigest::sha256(
            environment["scope_digest"].as_str().unwrap().as_bytes(),
        ),
        ..renderer()
    };
    let measured_temporal = TemporalDomain {
        interval: FrameInterval::new(0, 4_096).unwrap(),
        tail_frames: 4_096,
        lookahead_frames: latency,
        pdc_frames: latency,
        ..temporal()
    };
    let exact = verified_state_for(project, processor, StateCaptureQuality::Coordinated, &state);
    let resolution = resolve_with_profile(
        project,
        &exact,
        measured_temporal.clone(),
        measured_renderer.clone(),
    );
    let RecipeResolution::Resolved { recipe, key, .. } = &resolution else {
        panic!("measured recipe must resolve: {resolution:?}");
    };
    assert_eq!(
        recipe.closure.plugin_states[&processor].digest,
        state_digest
    );
    assert_eq!(
        recipe.closure.plugin_states[&processor].quality,
        StateCaptureQuality::Coordinated
    );
    let mut draft = draft_for(*key, recipe, frames);
    draft.renderer = measured_renderer.clone();
    draft.temporal = measured_temporal.clone();
    draft.latency_frames = latency;
    draft.provenance.produced_by = format!(
        "tim04-offline-attestation.jsonl#{}",
        row["case"].as_str().unwrap()
    );
    let pcm_hash = observed["output"]["pcm_sha256"].as_str().unwrap();
    let pcm_matches = |planes: &[Vec<f32>]| interleaved_pcm_matches(planes, frames, pcm_hash);
    let mut artifacts = InMemoryArtifactStore::new();
    let PublishOutcome::Published { artifact, manifest } = publish_artifact(
        &mut artifacts,
        &draft,
        &wav,
        &expectation(frames),
        Some(&pcm_matches),
        None,
        None::<ArtifactReference>,
    ) else {
        panic!("the independently checked measurement WAV did not verify during publish");
    };
    let query = CacheLookup {
        requested_span: draft.temporal.interval,
        compatibility_profile: draft.renderer.compatibility_profile,
        ..query(*key, recipe)
    };
    assert!(matches!(
        lookup(&artifacts, &query, &resolution).unwrap().outcome,
        LookupOutcome::EligibleExact { artifact: id } if id == artifact
    ));
    let weaker = verified_state_for(project, processor, StateCaptureQuality::BestEffort, &state);
    let degraded = resolve_with_profile(project, &weaker, measured_temporal, measured_renderer);
    assert!(matches!(degraded, RecipeResolution::Unknown { .. }));
    let rejected = lookup(&artifacts, &query, &degraded).unwrap();
    assert!(matches!(rejected.outcome, LookupOutcome::Unknown { .. }));
    assert!(rejected.candidates.is_empty());
    json!({
        "abi": environment["abi"], "evidence_case": row["case"], "scope_digest": environment["scope_digest"],
        "quality": "Coordinated", "state_sha256": digest_hex(&state_digest),
        "output_sha256": observed["output"]["sha256"], "pcm_sha256": pcm_hash,
        "artifact_id": format!("{artifact:?}"), "resolution_verdict": resolution_label(&resolution),
        "lookup_verdict": "EligibleExact", "reproducibility": format!("{:?}", manifest.reproducibility),
        "best_effort_resolution": resolution_label(&degraded), "best_effort_lookup": "Unknown",
        "non_claims": observed["non_claims"],
    })
}

#[test]
fn ordered_v1_projection_is_accepted_and_malformed_key_is_rejected() {
    let (c, _, processor) = base_fx();
    let blob = b"ordered-render-state".to_vec();
    let (mut store, _legacy_name) =
        captured_store(c.live(), processor, StateCaptureQuality::Coordinated, &blob);
    let legacy_head = store.head().unwrap().unwrap();
    let legacy_bytes = store.read_manifest(&legacy_head).unwrap();
    let mut ordered: Value = serde_json::from_slice(&legacy_bytes).unwrap();
    ordered["ordering_key"] = json!(1);
    let ordered_bytes = serde_json::to_vec(&ordered).unwrap();
    let ordered_name = store.publish_manifest(&ordered_bytes).unwrap();
    store.update_head(&ordered_name).unwrap();

    let projection = PersistedPluginStateProjection::from_store_head(&store).unwrap();
    assert_eq!(projection.manifest_name(), Some(ordered_name.as_str()));
    assert_eq!(projection.record_count(), 1);
    let resolution = resolve_with_probe(c.live(), &projection);
    assert!(
        matches!(resolution, RecipeResolution::Resolved { .. }),
        "ordered schema v1 must remain a valid projection input"
    );

    for replacement in [json!(0), json!("1"), Value::Null] {
        let mut malformed = ordered.clone();
        malformed["ordering_key"] = replacement;
        let malformed_bytes = serde_json::to_vec(&malformed).unwrap();
        let malformed_name = store.publish_manifest(&malformed_bytes).unwrap();
        store.update_head(&malformed_name).unwrap();
        assert!(
            PersistedPluginStateProjection::from_store_head(&store).is_err(),
            "malformed ordering metadata must fail closed"
        );
        store.update_head(&ordered_name).unwrap();
    }
}
