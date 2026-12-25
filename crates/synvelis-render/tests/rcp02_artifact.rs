//! RCP-02 headless contract tests — immutable artifact manifest,
//! verified publish, CAS references/GC and shared verification
//! (synvelis#291).
//!
//! All tests run against [`InMemoryArtifactStore`] — the injectable,
//! filesystem-free store contract. Blob fixtures are hand-built
//! 16-bit PCM WAV bytes decoded through the real symphonia/
//! `SourceReader` path, so publish verification exercises the same
//! independent reader contract as file export readback. Real
//! OS/filesystem store behavior is a later gate (`NotRun` here).

use std::collections::BTreeMap;

use ruviform_exec::CancellationToken;
use synvelis_player::rcp::model::ArtifactEligibility;
use synvelis_project::snapshot::ContentDigest;
use synvelis_project::{BranchId, ProjectId, SemanticPortId, VariantSetId};
use synvelis_render::DenormalMode;
use synvelis_render::DependencyClosure;
use synvelis_render::artifact::FitRejection;
use synvelis_render::artifact::gc::{GcPolicy, sweep};
use synvelis_render::artifact::lookup::{
    CacheLookup, IntendedUse, LookupOutcome, TrustScope, lookup,
};
use synvelis_render::artifact::manifest::{
    AccessClass, ArtifactManifest, ArtifactPortSpec, ArtifactProvenance, ArtifactReproducibility,
    ArtifactTrust, CodecClass, CodecDescriptor, RenderArtifactId, VerificationReceipt, port_digest,
    ports_tile_channels, verify_manifest,
};
use synvelis_render::artifact::publish::{
    ArtifactDraft, PublishExpectation, PublishOutcome, PublishStage, decode_blob, publish_artifact,
};
use synvelis_render::artifact::share::{
    ExternalManifestRef, RemoteArtifact, ShareRegistration, ShareRejection,
    attach_external_manifest, register_remote,
};
use synvelis_render::artifact::store::{
    ArtifactReference, ArtifactStore, FaultPoint, InMemoryArtifactStore, PublishCommit, RefState,
    StoreError,
};
use synvelis_render::recipe::{
    AUDIO_SEMANTICS_VERSION, CANONICALIZATION_VERSION, ClockDependency, FrameInterval,
    OutputContract, OutputPortContract, PcmFormat, RECIPE_DOMAIN_TAG, RECIPE_HASH_ALGORITHM,
    RECIPE_SCHEMA_VERSION, RecipeKey, RecipeResolution, RecipeTarget, RenderBoundary,
    RenderPrecision, RenderRecipeV1, RendererProfile, ResolutionProvenance, TemporalDomain,
};

// ---------------------------------------------------------------------------
// fixtures
// ---------------------------------------------------------------------------

const RATE: u32 = 48_000;
const FRAMES: u64 = 512;
const CHANNELS: u32 = 2;

fn port() -> SemanticPortId {
    SemanticPortId::new(0xA11)
}

fn recipe_key(seed: u8) -> RecipeKey {
    RecipeKey(ContentDigest::sha256(&[seed]))
}

fn temporal(frames: u64) -> TemporalDomain {
    TemporalDomain {
        sample_rate_hz: RATE,
        channels: CHANNELS,
        format: PcmFormat::F32,
        interval: FrameInterval::new(0, frames).unwrap(),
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

fn target() -> RecipeTarget {
    RecipeTarget {
        boundary: RenderBoundary::new(vec![port()]),
        project_id: ProjectId::new(0x291),
        project_schema_version: 1,
        render_input_schema_version: 1,
        branch: None,
    }
}

fn renderer(seed: u8) -> RendererProfile {
    RendererProfile {
        renderer_id: "test-renderer".to_owned(),
        renderer_version: "0".to_owned(),
        compatibility_profile: ContentDigest::sha256(&[seed]),
        precision: RenderPrecision::F32,
        backend: "test-backend".to_owned(),
        seed: 0,
        denormal_mode: DenormalMode::Preserve,
    }
}

fn draft(key: RecipeKey, codec_class: CodecClass, codec: &str) -> ArtifactDraft {
    ArtifactDraft {
        recipe_key: key,
        target: target(),
        snapshot: None,
        temporal: temporal(FRAMES),
        cut_frames: 0,
        latency_frames: 0,
        ports: vec![ArtifactPortSpec {
            port: port(),
            channels: CHANNELS,
            channel_offset: 0,
            format: PcmFormat::F32,
        }],
        codec: CodecDescriptor {
            container: "wav".to_owned(),
            codec: codec.to_owned(),
            class: codec_class,
        },
        renderer: renderer(0x51),
        reproducibility: ArtifactReproducibility::BitExactCertified,
        provenance: ArtifactProvenance {
            produced_by: "test/publish".to_owned(),
            job_id: None,
        },
        trust: None,
    }
}

fn expect(frames: u64) -> PublishExpectation {
    PublishExpectation {
        frame_count: frames,
        sample_rate_hz: RATE,
        channels: CHANNELS,
        codec: "pcm".to_owned(),
        container: "wav".to_owned(),
    }
}

/// Minimal `Resolved` authority for lookup: the pinned key and the
/// physical sample rate match the fixture's PCM unless explicitly varied.
fn resolved(key: RecipeKey) -> RecipeResolution {
    RecipeResolution::Resolved {
        recipe: Box::new(RenderRecipeV1 {
            schema_version: RECIPE_SCHEMA_VERSION,
            canonicalization_version: CANONICALIZATION_VERSION,
            audio_semantics_version: AUDIO_SEMANTICS_VERSION,
            hash_algorithm: RECIPE_HASH_ALGORITHM.to_owned(),
            domain_separator: RECIPE_DOMAIN_TAG.to_owned(),
            target: target(),
            inputs_digest: ContentDigest::sha256(b"inputs"),
            processor_digest: ContentDigest::sha256(b"processors"),
            temporal_digest: ContentDigest::sha256(b"temporal"),
            temporal: temporal(FRAMES),
            renderer_digest: ContentDigest::sha256(b"renderer"),
            output_contract: OutputContract { ports: Vec::new() },
            closure: DependencyClosure {
                nodes: Vec::new(),
                edges: Vec::new(),
                plugin_states: BTreeMap::new(),
                external_pins: BTreeMap::new(),
            },
        }),
        key,
        provenance: Box::new(ResolutionProvenance::default()),
    }
}

fn query(key: RecipeKey) -> CacheLookup {
    CacheLookup {
        recipe_key: key,
        intended_use: IntendedUse::Exact,
        requested_span: FrameInterval::new(0, FRAMES).unwrap(),
        required_ports: vec![OutputPortContract {
            port: port(),
            channels: CHANNELS,
            format: PcmFormat::F32,
        }],
        trust_scope: TrustScope::Local,
        compatibility_profile: ContentDigest::sha256(&[0x51]),
    }
}

/// Hand-built 16-bit PCM WAV — interleaved frame-major samples.
fn wav_i16(frames: usize, sample: impl Fn(usize, usize) -> i16) -> Vec<u8> {
    let channels = u16::try_from(CHANNELS).expect("channels fits u16");
    let block_align = channels * 2;
    let byte_rate = RATE * u32::from(block_align);
    let data_len = u32::try_from(frames * usize::try_from(CHANNELS).unwrap() * 2)
        .expect("fixture data length fits u32");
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
    let channels_usize = usize::try_from(CHANNELS).unwrap();
    for f in 0..frames {
        for c in 0..channels_usize {
            out.extend_from_slice(&sample(f, c).to_le_bytes());
        }
    }
    out
}

fn sample_i32(value: usize) -> i32 {
    i32::try_from(value).expect("fixture index fits i32")
}

fn sine_blob() -> Vec<u8> {
    let frames = usize::try_from(FRAMES).unwrap();
    wav_i16(frames, |f, c| {
        (((sample_i32(f) + sample_i32(c) * 7) % 97) as i16) * 100
    })
}

fn other_blob() -> Vec<u8> {
    let frames = usize::try_from(FRAMES).unwrap();
    wav_i16(frames, |f, c| {
        -(((sample_i32(f) * 3 + sample_i32(c)) % 89) as i16) * 200
    })
}

fn publish_ok(
    store: &mut InMemoryArtifactStore,
    key: RecipeKey,
    blob: &[u8],
) -> (RenderArtifactId, ArtifactManifest) {
    let d = draft(key, CodecClass::Lossless, "pcm");
    match publish_artifact(store, &d, blob, &expect(FRAMES), None, None, None) {
        PublishOutcome::Published { artifact, manifest } => (artifact, *manifest),
        other => panic!("expected Published, got {other:?}"),
    }
}

/// Commits a caller-mutated manifest + its blob through the same CAS
/// path — used to construct eligibility edge cases publish cannot
/// produce (lossy class, incomplete receipt, foreign trust).
fn commit_manifest(
    store: &mut InMemoryArtifactStore,
    manifest: &ArtifactManifest,
    blob: &[u8],
) -> RenderArtifactId {
    let bytes = manifest.canonical_bytes().unwrap();
    let id = RenderArtifactId::of_manifest_bytes(&bytes);
    let staging = store.stage_begin().unwrap();
    store.stage_write(&staging, blob).unwrap();
    store.stage_seal(&staging, blob.len() as u64).unwrap();
    let expected = store.index_entries(&manifest.recipe_key).unwrap();
    store
        .commit_publish(&PublishCommit {
            staging,
            blob_digest: manifest.content_digest,
            manifest_id: id,
            manifest_bytes: bytes,
            recipe_key: manifest.recipe_key,
            expected_index: expected,
            reference: None,
        })
        .unwrap();
    id
}

fn published_manifest(store: &InMemoryArtifactStore, id: &RenderArtifactId) -> ArtifactManifest {
    let bytes = store.read_manifest(id).unwrap().unwrap();
    verify_manifest(id, &bytes).unwrap()
}

// ---------------------------------------------------------------------------
// RCP-STORE-01 — manifest roundtrip
// ---------------------------------------------------------------------------

#[test]
fn rcp_store_01_manifest_roundtrip_preserves_contract_fields() {
    let mut store = InMemoryArtifactStore::new();
    let key = recipe_key(0x01);
    let blob = sine_blob();
    let (id, manifest) = publish_ok(&mut store, key, &blob);

    // Stored bytes verify against the content-addressed ID.
    let stored = store.read_manifest(&id).unwrap().unwrap();
    let decoded = verify_manifest(&id, &stored).unwrap();
    assert_eq!(decoded, manifest);

    // Roundtrip through canonical bytes is deterministic.
    let bytes1 = manifest.canonical_bytes().unwrap();
    let bytes2 = decoded.canonical_bytes().unwrap();
    assert_eq!(bytes1, bytes2);
    assert_eq!(RenderArtifactId::of_manifest_bytes(&bytes1), id);

    // Contract fields preserved.
    assert_eq!(
        manifest.schema_version,
        synvelis_render::artifact::ARTIFACT_MANIFEST_VERSION
    );
    assert_eq!(manifest.recipe_key, key);
    assert_eq!(manifest.frame_count, FRAMES);
    assert_eq!(
        manifest.temporal.interval,
        FrameInterval::new(0, FRAMES).unwrap()
    );
    assert_eq!(manifest.temporal.sample_rate_hz, RATE);
    assert_eq!(manifest.temporal.channels, CHANNELS);
    assert_eq!(manifest.codec.container, "wav");
    assert_eq!(manifest.codec.codec, "pcm");
    assert_eq!(manifest.codec.class, CodecClass::Lossless);
    assert_eq!(manifest.content_digest, ContentDigest::sha256(&blob));
    assert_eq!(manifest.byte_len, blob.len() as u64);
    assert_eq!(manifest.provenance.produced_by, "test/publish");
    assert_eq!(
        manifest.reproducibility,
        ArtifactReproducibility::BitExactCertified
    );
    assert_eq!(manifest.ports.len(), 1);
    assert_eq!(manifest.ports[0].port, port());
    assert_eq!(manifest.ports[0].channels, CHANNELS);
    assert_eq!(manifest.ports[0].channel_offset, 0);
    assert_eq!(manifest.ports[0].format, PcmFormat::F32);
    assert_ne!(manifest.ports[0].digest, ContentDigest::sha256(b""));
    assert!(manifest.verification.whole_digest_verified);
    assert_eq!(manifest.verification.byte_len, blob.len() as u64);
    assert_ne!(manifest.verification.chunk_digests.len(), 0);
    assert_eq!(manifest.verification.decode.container, "wav");
    assert_eq!(manifest.verification.decode.codec, "pcm");
    assert_eq!(manifest.verification.decode.frames, FRAMES);
    assert_eq!(manifest.verification.decode.sample_rate_hz, RATE);
    assert_eq!(manifest.verification.decode.channels, CHANNELS);
    assert!(manifest.verification.decode.port_digests_verified);

    // Index + blob are reachable.
    assert_eq!(store.index_entries(&key).unwrap(), vec![id]);
    assert_eq!(
        store.read_blob(&manifest.content_digest).unwrap().unwrap(),
        blob
    );
    assert_eq!(store.staging_count(), 0);
}

// ---------------------------------------------------------------------------
// RCP-STORE-02 — verified publish failure classes keep prior state
// ---------------------------------------------------------------------------

#[test]
fn rcp_store_02_publish_success_then_failures_preserve_prior_artifact() {
    let mut store = InMemoryArtifactStore::new();
    let key = recipe_key(0x02);
    let blob_a = sine_blob();
    let (id_a, _) = publish_ok(&mut store, key, &blob_a);

    // Corrupt readback — hash mismatch must fail closed at Readback.
    store.corrupt_next_readback();
    let blob_b = other_blob();
    let d = draft(key, CodecClass::Lossless, "pcm");
    let outcome = publish_artifact(&mut store, &d, &blob_b, &expect(FRAMES), None, None, None);
    assert!(matches!(
        outcome,
        PublishOutcome::Failed {
            stage: PublishStage::Readback,
            ..
        }
    ));
    assert_eq!(store.staging_count(), 0);
    // Prior verified artifact untouched and still indexed.
    assert_eq!(store.index_entries(&key).unwrap(), vec![id_a]);
    assert!(store.read_manifest(&id_a).unwrap().is_some());

    // Decode failure — undecodable bytes never publish.
    let outcome = publish_artifact(
        &mut store,
        &d,
        b"this is not audio",
        &expect(FRAMES),
        None,
        None,
        None,
    );
    assert!(matches!(
        outcome,
        PublishOutcome::Failed {
            stage: PublishStage::Decode,
            ..
        }
    ));

    // Expectation mismatch — declared frame count disagrees with
    // measurement.
    let bad_expect = PublishExpectation {
        frame_count: FRAMES + 1,
        ..expect(FRAMES)
    };
    let outcome = publish_artifact(&mut store, &d, &blob_b, &bad_expect, None, None, None);
    assert!(matches!(
        outcome,
        PublishOutcome::Failed {
            stage: PublishStage::Decode,
            ..
        }
    ));
    assert_eq!(store.index_entries(&key).unwrap(), vec![id_a]);
}

#[test]
fn rcp_store_02_fault_injection_every_stage_fails_closed() {
    let cases: &[(FaultPoint, PublishStage)] = &[
        (FaultPoint::StageWrite, PublishStage::Stage),
        (FaultPoint::StageSeal, PublishStage::Seal),
        (FaultPoint::StageRead, PublishStage::Readback),
        (FaultPoint::CommitIndex, PublishStage::Commit),
        (FaultPoint::CommitBlob, PublishStage::Commit),
        (FaultPoint::CommitManifest, PublishStage::Commit),
    ];
    for (point, stage) in cases {
        let mut store = InMemoryArtifactStore::new();
        store.arm_fault(*point, StoreError::DiskFull);
        let d = draft(recipe_key(0x03), CodecClass::Lossless, "pcm");
        let outcome = publish_artifact(
            &mut store,
            &d,
            &sine_blob(),
            &expect(FRAMES),
            None,
            None,
            None,
        );
        assert!(
            matches!(outcome, PublishOutcome::Failed { stage: s, .. } if s == *stage),
            "fault {point:?} should fail at {stage:?}, got {outcome:?}"
        );
        assert_eq!(store.artifacts().unwrap().len(), 0, "fault {point:?}");
        assert_eq!(store.staging_count(), 0, "fault {point:?} leaked staging");
    }
}

#[test]
fn rcp_store_02_partial_write_and_cas_conflict_rejected() {
    // Partial write: staged length != declared length at seal.
    let mut store = InMemoryArtifactStore::new();
    let staging = store.stage_begin().unwrap();
    store.stage_write(&staging, b"partial").unwrap();
    let err = store.stage_seal(&staging, 1_000_000).unwrap_err();
    assert!(matches!(err, StoreError::PartialWrite { .. }));
    store.stage_abort(&staging);

    // CAS conflict: a commit whose expected_index is stale is
    // rejected and changes nothing.
    let mut store = InMemoryArtifactStore::new();
    let key = recipe_key(0x04);
    let (id_a, manifest_a) = publish_ok(&mut store, key, &sine_blob());
    let blob_b = other_blob();
    // Publish B normally first so the index moves.
    let (id_b, _) = publish_ok(&mut store, key, &blob_b);
    assert_ne!(id_a, id_b);
    // Now hand a commit with the *old* single-entry expectation.
    let staging = store.stage_begin().unwrap();
    store.stage_write(&staging, &sine_blob()).unwrap();
    store
        .stage_seal(&staging, sine_blob().len() as u64)
        .unwrap();
    let stale_index = vec![id_b]; // not the real current [id_a, id_b]
    let bytes_a = manifest_a.canonical_bytes().unwrap();
    let err = store
        .commit_publish(&PublishCommit {
            staging,
            blob_digest: manifest_a.content_digest,
            manifest_id: id_a,
            manifest_bytes: bytes_a,
            recipe_key: key,
            expected_index: stale_index,
            reference: None,
        })
        .unwrap_err();
    assert!(matches!(err, StoreError::Conflict { .. }));
    // State unchanged: both artifacts still indexed.
    let mut entries = store.index_entries(&key).unwrap();
    entries.sort();
    let mut want = vec![id_a, id_b];
    want.sort();
    assert_eq!(entries, want);
}

#[derive(Debug, PartialEq, Eq)]
struct SealedCommitObservation {
    case: &'static str,
    integrity_rejected_and_stage_preserved: (bool, bool),
    index_preserved_and_candidate_manifest_absent: (bool, bool),
    candidate_blob_and_reference_absent: (bool, bool),
    blob_count: usize,
}

struct SealedCommitFixture {
    store: InMemoryArtifactStore,
    key: RecipeKey,
    old_id: RenderArtifactId,
    old_digest: ContentDigest,
    old_bytes: Vec<u8>,
    old_blob: Vec<u8>,
    old_refs: Vec<synvelis_render::artifact::store::ReferenceRecord>,
    new_blob: Vec<u8>,
    new_digest: ContentDigest,
    artifact: RenderArtifactId,
    manifest_bytes: Vec<u8>,
    stage: synvelis_render::artifact::store::StagingId,
    new_reference: ArtifactReference,
}

fn sealed_commit_fixture(case: &'static str) -> SealedCommitFixture {
    let mut store = InMemoryArtifactStore::new();
    let key = recipe_key(0xD2);
    let old_blob = sine_blob();
    let (old_id, old_manifest) = publish_ok(&mut store, key, &old_blob);
    let old_bytes = store.read_manifest(&old_id).unwrap().unwrap();
    let old_reference = ArtifactReference::PlaybackLease {
        lease_id: "active-old-verified".to_owned(),
    };
    store.attach_reference(&old_id, old_reference).unwrap();
    let old_refs = store.references(&old_id).unwrap();

    // New PCM and its manifest are independently verified by the
    // real publication+reader path in a separate store. The target
    // store deliberately has no copy of the new PCM.
    let new_blob = other_blob();
    let (_, mut candidate) = publish_ok(&mut InMemoryArtifactStore::new(), key, &new_blob);
    let measured_digest = ContentDigest::sha256(&new_blob);
    assert_eq!(candidate.content_digest, measured_digest);
    assert_ne!(measured_digest, old_manifest.content_digest);
    match case {
        "foreign-existing-blob" => candidate.content_digest = old_manifest.content_digest,
        "absent-blob" => candidate.content_digest = ContentDigest::sha256(b"absent-CAS-blob"),
        "short-length" => candidate.byte_len -= 1,
        "long-length" => candidate.byte_len += 1,
        "valid" => {}
        _ => panic!("unknown case"),
    }
    // Keep the receipt internally consistent when the false length
    // is declared. Only the independent sealed bytes contradict it.
    candidate.verification.byte_len = candidate.byte_len;
    let manifest_bytes = candidate.canonical_bytes().unwrap();
    let artifact = RenderArtifactId::of_manifest_bytes(&manifest_bytes);
    assert_eq!(
        verify_manifest(&artifact, &manifest_bytes).unwrap(),
        candidate
    );
    assert_ne!(artifact, old_id);

    let stage = store.stage_begin().unwrap();
    store.stage_write(&stage, &new_blob).unwrap();
    store.stage_seal(&stage, new_blob.len() as u64).unwrap();
    assert_eq!(store.stage_read(&stage).unwrap(), new_blob);
    let new_reference = ArtifactReference::InFlightJob {
        job_id: "new-verified-candidate".to_owned(),
    };
    SealedCommitFixture {
        store,
        key,
        old_id,
        old_digest: old_manifest.content_digest,
        old_bytes,
        old_blob,
        old_refs,
        new_blob,
        new_digest: measured_digest,
        artifact,
        manifest_bytes,
        stage,
        new_reference,
    }
}

fn sealed_commit_binding_case(case: &'static str) -> SealedCommitObservation {
    let SealedCommitFixture {
        mut store,
        key,
        old_id,
        old_digest,
        old_bytes,
        old_blob,
        old_refs,
        new_blob,
        new_digest,
        artifact,
        manifest_bytes,
        stage,
        new_reference,
    } = sealed_commit_fixture(case);
    let result = store.commit_publish(&PublishCommit {
        staging: stage,
        blob_digest: new_digest,
        manifest_id: artifact,
        manifest_bytes: manifest_bytes.clone(),
        recipe_key: key,
        expected_index: vec![old_id],
        reference: Some(new_reference.clone()),
    });
    // Prior verified artifact bytes/lease must survive either path.
    assert_eq!(store.read_manifest(&old_id).unwrap().unwrap(), old_bytes);
    assert_eq!(store.read_blob(&old_digest).unwrap().unwrap(), old_blob);
    assert_eq!(store.references(&old_id).unwrap(), old_refs);
    assert_eq!(store.tombstone(&old_id), None);
    assert_eq!(store.tombstone(&artifact), None);

    let observed = SealedCommitObservation {
        case,
        integrity_rejected_and_stage_preserved: (
            matches!(result, Err(StoreError::Integrity { .. })),
            store.staging_count() == 1
                && store
                    .stage_read(&stage)
                    .is_ok_and(|bytes| bytes == new_blob),
        ),
        index_preserved_and_candidate_manifest_absent: (
            store.index_entries(&key).unwrap() == [old_id],
            store.read_manifest(&artifact).unwrap().is_none(),
        ),
        candidate_blob_and_reference_absent: (
            store.read_blob(&new_digest).unwrap().is_none(),
            store.references(&artifact).unwrap().is_empty(),
        ),
        blob_count: store.blob_count(),
    };

    if case == "valid" {
        assert!(result.is_ok());
        assert_eq!(store.staging_count(), 0);
        assert_eq!(
            store.read_manifest(&artifact).unwrap().unwrap(),
            manifest_bytes
        );
        assert_eq!(store.read_blob(&new_digest).unwrap().unwrap(), new_blob);
        let ids = store.index_entries(&key).unwrap();
        assert_eq!(ids.len(), 2);
        assert!(ids.contains(&old_id) && ids.contains(&artifact));
        let refs = store.references(&artifact).unwrap();
        assert_eq!(refs.len(), 1);
        assert_eq!(refs[0].reference, new_reference);
        assert_eq!(refs[0].state, RefState::Active);
        store.release_reference(&artifact, &new_reference).unwrap();
        let collected = sweep(&mut store, &GcPolicy { grace_ticks: 0 }).unwrap();
        assert_eq!(collected.collected, [artifact]);
        assert_eq!(collected.blobs_freed, [new_digest]);
        assert_eq!(collected.kept_reachable, [old_id]);
        assert_eq!(store.read_blob(&old_digest).unwrap().unwrap(), old_blob);
    } else if observed.integrity_rejected_and_stage_preserved.0 {
        // The rejected stage belongs to the caller; cleanup works
        // without adding any published or referenced content.
        store.stage_abort(&stage);
        assert_eq!(store.staging_count(), 0);
    }
    observed
}

#[test]
fn rcp_store_02_atomic_commit_requires_manifest_to_identify_the_sealed_blob() {
    // The explicit positive low-level commit also proves that stage
    // consumption and last-root collection still function.
    let _ = sealed_commit_binding_case("valid");
    let mut observed = Vec::new();
    let mut expected = Vec::new();
    for case in [
        "foreign-existing-blob",
        "absent-blob",
        "short-length",
        "long-length",
    ] {
        observed.push(sealed_commit_binding_case(case));
        expected.push(SealedCommitObservation {
            case,
            integrity_rejected_and_stage_preserved: (true, true),
            index_preserved_and_candidate_manifest_absent: (true, true),
            candidate_blob_and_reference_absent: (true, true),
            blob_count: 1,
        });
    }
    assert_eq!(
        observed, expected,
        "canonical manifest must identify the exact sealed CAS payload before mutation"
    );
}

#[test]
fn rcp_store_02_cancellation_at_stage_boundaries() {
    let cancel = CancellationToken::new();
    cancel.cancel();
    let mut store = InMemoryArtifactStore::new();
    let d = draft(recipe_key(0x05), CodecClass::Lossless, "pcm");
    let outcome = publish_artifact(
        &mut store,
        &d,
        &sine_blob(),
        &expect(FRAMES),
        None,
        Some(&cancel),
        None,
    );
    assert!(matches!(outcome, PublishOutcome::Cancelled { .. }));
    assert_eq!(store.artifacts().unwrap().len(), 0);
    assert_eq!(store.staging_count(), 0);
}

// ---------------------------------------------------------------------------
// RCP-STORE-03 — same recipe, different PCM → distinct artifacts;
// blob dedup never implies recipe identity
// ---------------------------------------------------------------------------

#[test]
fn rcp_store_03_same_recipe_distinct_pcm_distinct_artifacts() {
    let mut store = InMemoryArtifactStore::new();
    let key = recipe_key(0x06);
    let blob_a = sine_blob();
    let blob_b = other_blob();
    let (id_a, ma) = publish_ok(&mut store, key, &blob_a);
    let (id_b, mb) = publish_ok(&mut store, key, &blob_b);

    assert_ne!(id_a, id_b);
    assert_ne!(ma.content_digest, mb.content_digest);
    // Both coexist under one recipe — no "latest wins".
    let mut entries = store.index_entries(&key).unwrap();
    entries.sort();
    let mut want = vec![id_a, id_b];
    want.sort();
    assert_eq!(entries, want);
    // Provenance differs per publish — recorded, not hidden.
    let mut md_a = ma.clone();
    md_a.provenance.job_id = Some("job-a".to_owned());
    let mut md_b = mb.clone();
    md_b.provenance.job_id = Some("job-b".to_owned());
    assert_ne!(md_a, md_b);
}

#[test]
fn rcp_store_03_blob_dedup_does_not_merge_recipe_identity() {
    let mut store = InMemoryArtifactStore::new();
    let key_a = recipe_key(0x07);
    let key_b = recipe_key(0x08);
    let blob = sine_blob();
    let (id_a, ma) = publish_ok(&mut store, key_a, &blob);
    let blobs_before = store.blob_count();
    let (id_b, mb) = publish_ok(&mut store, key_b, &blob);

    // Same bytes → one CAS blob, two manifests, two artifact IDs.
    assert_eq!(store.blob_count(), blobs_before);
    assert_ne!(id_a, id_b);
    assert_eq!(ma.content_digest, mb.content_digest);
    assert_ne!(ma.recipe_key, mb.recipe_key);
    assert_eq!(store.index_entries(&key_a).unwrap(), vec![id_a]);
    assert_eq!(store.index_entries(&key_b).unwrap(), vec![id_b]);
    // Recipe identity is never inferred from blob identity: each
    // manifest carries its own recipe key.
    assert_eq!(published_manifest(&store, &id_a).recipe_key, key_a);
    assert_eq!(published_manifest(&store, &id_b).recipe_key, key_b);
}

// ---------------------------------------------------------------------------
// RCP-STORE-04 — eligibility vocabulary, unconverted
// ---------------------------------------------------------------------------

#[test]
fn rcp_store_04_lookup_states_roundtrip() {
    let mut store = InMemoryArtifactStore::new();
    let key = recipe_key(0x09);

    // Missing — empty index.
    let result = lookup(&store, &query(key), &resolved(key)).unwrap();
    assert!(matches!(result.outcome, LookupOutcome::Missing));

    // Non-resolved current resolution → Unknown, never valid.
    let unknown_current = RecipeResolution::Unknown {
        dependencies: Vec::new(),
    };
    let result = lookup(&store, &query(key), &unknown_current).unwrap();
    assert!(matches!(result.outcome, LookupOutcome::Unknown { .. }));

    // Publish → EligibleExact under matching request.
    let blob = sine_blob();
    let (id, manifest) = publish_ok(&mut store, key, &blob);
    let result = lookup(&store, &query(key), &resolved(key)).unwrap();
    assert!(
        matches!(result.outcome, LookupOutcome::EligibleExact { artifact } if artifact == id),
        "got {:?}",
        result.outcome
    );
    assert_eq!(result.candidates.len(), 1);
    assert_eq!(
        result.candidates[0].eligibility,
        ArtifactEligibility::EligibleExact
    );

    // Stale — artifact's recipe is no longer the current resolution.
    let other_key = recipe_key(0x0A);
    let result = lookup(&store, &query(key), &resolved(other_key)).unwrap();
    assert!(matches!(result.outcome, LookupOutcome::Stale));

    // Quarantined → Corrupt.
    store.quarantine(&id, "test");
    let result = lookup(&store, &query(key), &resolved(key)).unwrap();
    assert!(matches!(result.outcome, LookupOutcome::Corrupt));
    store.delete_artifact(&id).unwrap();
    let _ = manifest;
}

/// Manifest variants exercising each eligibility gate, plus the id
/// of the lossy variant (the only id asserted by value).
struct FitnessVariants {
    lossy: ArtifactManifest,
    preview: ArtifactManifest,
    unknown: ArtifactManifest,
    unverified: ArtifactManifest,
    denied: ArtifactManifest,
    lossy_id: RenderArtifactId,
}

/// Commits manifest variants publish cannot produce (lossy class,
/// preview-only/unknown reproducibility, incomplete receipt, denied
/// trust) through the same CAS path.
fn fitness_variants(
    store: &mut InMemoryArtifactStore,
    manifest: &ArtifactManifest,
    blob: &[u8],
) -> FitnessVariants {
    // Lossy class + foreign codec string: media receipt stays
    // self-consistent, but Exact gates refuse → Preview only.
    let mut lossy = manifest.clone();
    lossy.codec.class = CodecClass::Lossy;
    "mp3".clone_into(&mut lossy.codec.codec);
    "mp3".clone_into(&mut lossy.verification.decode.codec);
    let lossy_id = commit_manifest(store, &lossy, blob);

    // PreviewOnly reproducibility → Preview only.
    let mut preview = manifest.clone();
    preview.reproducibility = ArtifactReproducibility::PreviewOnly;
    // provenance differs → distinct manifest bytes/id
    preview.provenance.job_id = Some("preview".to_owned());
    commit_manifest(store, &preview, blob);

    // Unknown reproducibility → never valid, not even Preview.
    let mut unknown = manifest.clone();
    unknown.reproducibility = ArtifactReproducibility::Unknown;
    unknown.provenance.job_id = Some("unknown".to_owned());
    commit_manifest(store, &unknown, blob);

    // Incomplete receipt → Unverified.
    let mut unverified = manifest.clone();
    unverified.verification.whole_digest_verified = false;
    unverified.provenance.job_id = Some("unverified".to_owned());
    commit_manifest(store, &unverified, blob);

    // Trusted-but-denied ACL → Denied under Shared scope.
    let mut denied = manifest.clone();
    denied.trust = Some(ArtifactTrust {
        principal: "peer".to_owned(),
        acl: AccessClass::None,
        expires_at: None,
        revoked: false,
        share_verified: true,
    });
    denied.provenance.job_id = Some("denied".to_owned());
    commit_manifest(store, &denied, blob);

    FitnessVariants {
        lossy,
        preview,
        unknown,
        unverified,
        denied,
        lossy_id,
    }
}

/// Outcome of a lookup where `manifest` is the only candidate.
fn solo_outcome(
    manifest: &ArtifactManifest,
    blob: &[u8],
    q: &CacheLookup,
    current: &RecipeResolution,
) -> LookupOutcome {
    let mut store = InMemoryArtifactStore::new();
    commit_manifest(&mut store, manifest, blob);
    lookup(&store, q, current).unwrap().outcome
}

#[test]
fn rcp_store_04_fitness_gates_never_promote_to_exact() {
    let mut store = InMemoryArtifactStore::new();
    let key = recipe_key(0x0B);
    let blob = sine_blob();
    let (id, manifest) = publish_ok(&mut store, key, &blob);
    let v = fitness_variants(&mut store, &manifest, &blob);
    let local_id = id;
    let current = resolved(key);
    let q = query(key);

    // Deterministic best pick: Exact artifact wins over Preview.
    let result = lookup(&store, &q, &current).unwrap();
    assert!(
        matches!(result.outcome, LookupOutcome::EligibleExact { artifact } if artifact == local_id),
        "got {:?}",
        result.outcome
    );
    // Candidates are reported in deterministic rank order.
    let els: Vec<_> = result
        .candidates
        .iter()
        .map(|c| (c.artifact, c.eligibility))
        .collect();
    assert_eq!(els.first().unwrap().0, local_id);

    // Lossy artifact alone → EligiblePreview (never Exact).
    let outcome = solo_outcome(&v.lossy, &blob, &q, &current);
    assert!(
        matches!(outcome, LookupOutcome::EligiblePreview { artifact } if artifact == v.lossy_id),
        "got {outcome:?}"
    );

    // PreviewOnly alone → EligiblePreview.
    let outcome = solo_outcome(&v.preview, &blob, &q, &current);
    assert!(matches!(outcome, LookupOutcome::EligiblePreview { .. }));

    // Unknown repro alone → Unknown outcome (verified but unfit).
    let outcome = solo_outcome(&v.unknown, &blob, &q, &current);
    assert!(matches!(outcome, LookupOutcome::Unknown { .. }));

    // Unverified receipt alone → Unverified.
    let outcome = solo_outcome(&v.unverified, &blob, &q, &current);
    assert!(matches!(outcome, LookupOutcome::Unverified));

    // Denied ACL under Shared scope → Denied (all candidates denied).
    let mut shared = q.clone();
    shared.trust_scope = TrustScope::Shared;
    let outcome = solo_outcome(&v.denied, &blob, &shared, &current);
    assert!(matches!(outcome, LookupOutcome::Denied { .. }));

    // Local artifact (trust=None) under Shared scope → Denied.
    let outcome = solo_outcome(&manifest, &blob, &shared, &current);
    assert!(matches!(outcome, LookupOutcome::Denied { .. }));
}

#[test]
fn rcp_store_04_request_fit_gates_never_select_exact() {
    let mut store = InMemoryArtifactStore::new();
    let key = recipe_key(0x10);
    let blob = sine_blob();
    let (_, manifest) = publish_ok(&mut store, key, &blob);
    let current = resolved(key);

    // Insufficient span → verified media but request-unfit.
    let mut wide = query(key);
    wide.requested_span = FrameInterval::new(0, FRAMES + 100).unwrap();

    // Missing required port → request-unfit.
    let mut extra_port = query(key);
    extra_port.required_ports.push(OutputPortContract {
        port: SemanticPortId::new(0xB00),
        channels: 1,
        format: PcmFormat::F32,
    });

    // Incompatible renderer profile → request-unfit.
    let mut wrong_profile = query(key);
    wrong_profile.compatibility_profile = ContentDigest::sha256(b"other-profile");

    for (q, rejection) in [
        (wide, FitRejection::InsufficientSpan),
        (extra_port, FitRejection::PortContract),
        (wrong_profile, FitRejection::IncompatibleProfile),
    ] {
        let result = lookup(&store, &q, &current).unwrap();
        assert!(
            !matches!(result.outcome, LookupOutcome::EligibleExact { .. }),
            "fit gate promoted to Exact: {:?}",
            result.outcome
        );
        assert!(
            result
                .candidates
                .iter()
                .any(|c| c.rejection == Some(rejection)),
            "missing {rejection:?} evidence: {:?}",
            result.candidates
        );
    }

    // Preview intent on a lossy-only artifact still yields Preview.
    let mut lossy = manifest.clone();
    lossy.codec.class = CodecClass::Lossy;
    "mp3".clone_into(&mut lossy.codec.codec);
    "mp3".clone_into(&mut lossy.verification.decode.codec);
    let mut lossy_store = InMemoryArtifactStore::new();
    commit_manifest(&mut lossy_store, &lossy, &blob);
    let mut preview_use = query(key);
    preview_use.intended_use = IntendedUse::Preview;
    let result = lookup(&lossy_store, &preview_use, &current).unwrap();
    assert!(matches!(
        result.outcome,
        LookupOutcome::EligiblePreview { .. }
    ));
}

#[test]
fn rcp_store_04_semantic_contradiction_is_corrupt() {
    let key = recipe_key(0x11);
    let blob = sine_blob();
    let current = resolved(key);
    let q = query(key);

    // Baseline manifest to mutate — committed through the same CAS
    // path a store bypass would use (publish never produces these).
    let mut origin = InMemoryArtifactStore::new();
    let (_, manifest) = publish_ok(&mut origin, key, &blob);

    // Codec class contradicts codec identity — `Lossless` declared
    // for a lossy codec string (the shared-path exploit shape).
    let mut store = InMemoryArtifactStore::new();
    let mut bad = manifest.clone();
    bad.codec.class = CodecClass::Lossless;
    "mp3".clone_into(&mut bad.codec.codec);
    "mp3".clone_into(&mut bad.verification.decode.codec);
    commit_manifest(&mut store, &bad, &blob);
    let result = lookup(&store, &q, &current).unwrap();
    assert!(
        matches!(result.outcome, LookupOutcome::Corrupt),
        "codec class/codec contradiction promoted: {:?}",
        result.outcome
    );

    // Inverse lie — `Lossy` declared for lossless `pcm`.
    let mut store = InMemoryArtifactStore::new();
    let mut bad = manifest.clone();
    bad.codec.class = CodecClass::Lossy;
    commit_manifest(&mut store, &bad, &blob);
    let result = lookup(&store, &q, &current).unwrap();
    assert!(
        matches!(result.outcome, LookupOutcome::Corrupt),
        "inverse codec contradiction promoted: {:?}",
        result.outcome
    );

    // Ports do not tile the declared channel count.
    let mut store = InMemoryArtifactStore::new();
    let mut bad = manifest.clone();
    bad.ports[0].channels = 1;
    commit_manifest(&mut store, &bad, &blob);
    let result = lookup(&store, &q, &current).unwrap();
    assert!(
        matches!(result.outcome, LookupOutcome::Corrupt),
        "non-tiling ports promoted: {:?}",
        result.outcome
    );
}

// ---------------------------------------------------------------------------
// RCP-STORE-05 — GC roots, grace, tombstone, conservative retention
// ---------------------------------------------------------------------------

#[test]
fn rcp_store_05_gc_grace_and_tombstone() {
    let mut store = InMemoryArtifactStore::new();
    let key = recipe_key(0x0C);
    let (id, manifest) = publish_ok(&mut store, key, &sine_blob());
    let digest = manifest.content_digest;
    let policy = GcPolicy { grace_ticks: 10 };

    // Never referenced: grace runs from publish tick.
    let report = sweep(&mut store, &policy).unwrap();
    assert_eq!(report.kept_grace, vec![id]);
    store.advance_clock(9);
    let report = sweep(&mut store, &policy).unwrap();
    assert_eq!(report.kept_grace, vec![id]);
    store.advance_clock(1);
    let report = sweep(&mut store, &policy).unwrap();
    assert_eq!(report.collected, vec![id]);
    assert_eq!(store.tombstone(&id), Some(store.now()));
    assert!(store.read_manifest(&id).unwrap().is_none());
    assert!(store.read_blob(&digest).unwrap().is_none());
    assert!(report.blobs_freed.contains(&digest));
}

#[test]
fn rcp_store_05_gc_reference_lifecycle() {
    let mut store = InMemoryArtifactStore::new();
    let key = recipe_key(0x0D);
    let branch = ArtifactReference::LiveBranch {
        project_id: ProjectId::new(0x291),
        variant_set: VariantSetId::new(0x1),
        branch: BranchId::new(0x2),
    };
    let d = draft(key, CodecClass::Lossless, "pcm");
    let (id, _) = match publish_artifact(
        &mut store,
        &d,
        &sine_blob(),
        &expect(FRAMES),
        None,
        None,
        Some(branch.clone()),
    ) {
        PublishOutcome::Published { artifact, manifest } => (artifact, *manifest),
        other => panic!("expected Published, got {other:?}"),
    };
    let policy = GcPolicy { grace_ticks: 5 };

    // Active reference → reachable regardless of clock.
    store.advance_clock(100);
    let report = sweep(&mut store, &policy).unwrap();
    assert_eq!(report.kept_reachable, vec![id]);

    // Release → grace window from release tick.
    store.release_reference(&id, &branch).unwrap();
    let report = sweep(&mut store, &policy).unwrap();
    assert_eq!(report.kept_grace, vec![id]);
    store.advance_clock(4);
    let report = sweep(&mut store, &policy).unwrap();
    assert_eq!(report.kept_grace, vec![id]);
    store.advance_clock(1);
    let report = sweep(&mut store, &policy).unwrap();
    assert_eq!(report.collected, vec![id]);
}

#[test]
fn rcp_store_05_gc_pending_and_external_roots_conservative() {
    let mut store = InMemoryArtifactStore::new();
    let key = recipe_key(0x0E);
    let pending_ref = ArtifactReference::PinnedSnapshot {
        locator: "remote-pin-1".to_owned(),
        snapshot_digest: ContentDigest::sha256(b"snap"),
    };
    let d = draft(key, CodecClass::Lossless, "pcm");
    let (id_pending, _) = match publish_artifact(
        &mut store,
        &d,
        &sine_blob(),
        &expect(FRAMES),
        None,
        None,
        Some(pending_ref.clone()),
    ) {
        PublishOutcome::Published { artifact, manifest } => (artifact, *manifest),
        other => panic!("expected Published, got {other:?}"),
    };
    // Second artifact, externally attached (commit-associated root).
    let blob_b = other_blob();
    let d2 = draft(recipe_key(0x0F), CodecClass::Lossless, "pcm");
    let (id_ext, _) =
        match publish_artifact(&mut store, &d2, &blob_b, &expect(FRAMES), None, None, None) {
            PublishOutcome::Published { artifact, manifest } => (artifact, *manifest),
            other => panic!("expected Published, got {other:?}"),
        };
    attach_external_manifest(
        &mut store,
        &ExternalManifestRef {
            commit_locator: "commit-deadbeef".to_owned(),
            snapshot_digest: ContentDigest::sha256(b"snap2"),
            artifact: id_ext,
        },
    )
    .unwrap();

    let policy = GcPolicy { grace_ticks: 0 };
    store.advance_clock(10_000);
    let report = sweep(&mut store, &policy).unwrap();
    // Pending = unresolved remote reachability → conservative keep.
    assert!(report.kept_reachable.contains(&id_pending));
    // External manifest attachment = commit-associated root → keep.
    assert!(report.kept_reachable.contains(&id_ext));
    assert_eq!(report.collected.len(), 0);

    // Detach the external root → grace applies (grace_ticks=0 → now).
    store
        .detach_external_manifest("commit-deadbeef", &ContentDigest::sha256(b"snap2"), &id_ext)
        .unwrap();
    let report = sweep(&mut store, &policy).unwrap();
    assert!(report.collected.contains(&id_ext));
    assert!(report.kept_reachable.contains(&id_pending));
}

#[test]
fn rcp_store_05_gc_shared_blob_refcount_and_quarantine() {
    let mut store = InMemoryArtifactStore::new();
    let key_a = recipe_key(0x10);
    let key_b = recipe_key(0x11);
    let blob = sine_blob();
    let (id_a, ma) = publish_ok(&mut store, key_a, &blob);
    let (id_b, mb) = publish_ok(&mut store, key_b, &blob);
    assert_eq!(ma.content_digest, mb.content_digest);
    let digest = ma.content_digest;

    // Keep B alive with an active job reference; A is unreferenced.
    let job = ArtifactReference::InFlightJob {
        job_id: "job-1".to_owned(),
    };
    store.attach_reference(&id_b, job).unwrap();

    let policy = GcPolicy { grace_ticks: 0 };
    store.advance_clock(1);
    let report = sweep(&mut store, &policy).unwrap();
    assert!(report.collected.contains(&id_a));
    // Blob survives — B still references the same digest.
    assert!(!report.blobs_freed.contains(&digest));
    assert!(store.read_blob(&digest).unwrap().is_some());

    // Quarantine C → collected on its own grace like any record.
    let key_c = recipe_key(0x12);
    let (id_c, _) = publish_ok(&mut store, key_c, &other_blob());
    store.quarantine(&id_c, "integrity");
    store.advance_clock(1);
    let report = sweep(&mut store, &policy).unwrap();
    assert!(report.quarantined_collected.contains(&id_c));
    assert!(store.tombstone(&id_c).is_some());

    // Release B's job ref → next sweep collects B and frees the blob.
    let job_ref = ArtifactReference::InFlightJob {
        job_id: "job-1".to_owned(),
    };
    store.release_reference(&id_b, &job_ref).unwrap();
    let report = sweep(&mut store, &policy).unwrap();
    assert!(report.collected.contains(&id_b));
    assert!(report.blobs_freed.contains(&digest));
    assert!(store.read_blob(&digest).unwrap().is_none());
}

// ---------------------------------------------------------------------------
// RCP-STORE-06 — shared verification + external manifest attach
// ---------------------------------------------------------------------------

fn shared_draft(key: RecipeKey) -> ArtifactDraft {
    let mut d = draft(key, CodecClass::Lossless, "pcm");
    d.trust = Some(ArtifactTrust {
        principal: "peer-node".to_owned(),
        acl: AccessClass::Read,
        expires_at: Some(1_000_000),
        revoked: false,
        share_verified: true,
    });
    d
}

fn remote_of(store: &InMemoryArtifactStore, id: &RenderArtifactId, blob: &[u8]) -> RemoteArtifact {
    RemoteArtifact {
        artifact: *id,
        manifest_bytes: store.read_manifest(id).unwrap().unwrap(),
        blob: Some(blob.to_vec()),
        principal: "peer-node".to_owned(),
        expires_at: None,
    }
}

#[test]
fn rcp_store_06_remote_registration_verified_and_idempotent() {
    let mut origin = InMemoryArtifactStore::new();
    let key = recipe_key(0x13);
    let blob = sine_blob();
    let d = shared_draft(key);
    let (id, _) = match publish_artifact(&mut origin, &d, &blob, &expect(FRAMES), None, None, None)
    {
        PublishOutcome::Published { artifact, manifest } => (artifact, *manifest),
        other => panic!("expected Published, got {other:?}"),
    };

    let mut sink = InMemoryArtifactStore::new();
    let remote = remote_of(&origin, &id, &blob);
    let result = register_remote(&mut sink, &remote).unwrap();
    assert!(matches!(result, ShareRegistration::Registered { artifact } if artifact == id));
    // Bytes + manifest + index all landed.
    assert_eq!(
        sink.read_blob(&ContentDigest::sha256(&blob))
            .unwrap()
            .unwrap(),
        blob
    );
    assert!(sink.read_manifest(&id).unwrap().is_some());
    assert_eq!(sink.index_entries(&key).unwrap(), vec![id]);

    // Idempotent re-registration.
    let result = register_remote(&mut sink, &remote).unwrap();
    assert!(matches!(result, ShareRegistration::AlreadyPresent { .. }));
}

#[test]
fn rcp_store_06_remote_repeat_requires_healthy_local_cas() {
    let mut origin = InMemoryArtifactStore::new();
    let key = recipe_key(0xD3);
    let blob = sine_blob();
    let draft = shared_draft(key);
    let PublishOutcome::Published { artifact, manifest } = publish_artifact(
        &mut origin,
        &draft,
        &blob,
        &expect(FRAMES),
        None,
        None,
        None,
    ) else {
        panic!("real shared PCM must publish");
    };
    let remote = remote_of(&origin, &artifact, &blob);
    let mut sink = InMemoryArtifactStore::new();
    assert!(matches!(
        register_remote(&mut sink, &remote).unwrap(),
        ShareRegistration::Registered { artifact: actual } if actual == artifact
    ));
    let lease = ArtifactReference::PlaybackLease {
        lease_id: "retained-shared-artifact".to_owned(),
    };
    sink.attach_reference(&artifact, lease).unwrap();
    let original_refs = sink.references(&artifact).unwrap();
    let mut shared_query = query(key);
    shared_query.trust_scope = TrustScope::Shared;
    let current = resolved(key);
    assert!(matches!(
        lookup(&sink, &shared_query, &current).unwrap().outcome,
        LookupOutcome::EligibleExact { artifact: actual } if actual == artifact
    ));
    assert!(matches!(
        register_remote(&mut sink, &remote).unwrap(),
        ShareRegistration::AlreadyPresent { artifact: actual } if actual == artifact
    ));

    // A healthy identity alone is not proof that its local blob can
    // actually be read. Arm the existing store's one-shot read fault.
    let detail = "injected local CAS read failure";
    sink.arm_fault(
        FaultPoint::ReadBlob,
        StoreError::Io {
            detail: detail.to_owned(),
        },
    );
    let unreadable = register_remote(&mut sink, &remote);
    let read_error_reported =
        matches!(unreadable, Err(StoreError::Io { detail: actual }) if actual == detail);
    // If the old repeat path never inspected its local blob, the fault
    // remains armed. This observation also drains it for the independent
    // quarantine case; the expected corrected path already consumed it.
    let read_fault_consumed = match sink.read_blob(&manifest.content_digest) {
        Ok(Some(bytes)) => {
            assert_eq!(bytes, blob);
            true
        }
        Err(StoreError::Io { detail: actual }) if actual == detail => false,
        other => panic!("unexpected local readback {other:?}"),
    };
    assert_eq!(
        sink.read_blob(&manifest.content_digest).unwrap().unwrap(),
        blob
    );

    // Quarantine is a local integrity state, not cured by a valid
    // remote duplicate. Existing active lease and bytes must remain.
    sink.quarantine(&artifact, "integrity-suspect-local");
    let retry = register_remote(&mut sink, &remote);
    let quarantine_rejected = matches!(retry, Err(StoreError::Conflict { .. }));
    let result = lookup(&sink, &shared_query, &current).unwrap();
    assert!(matches!(result.outcome, LookupOutcome::Corrupt));
    assert_eq!(result.candidates[0].artifact, artifact);
    assert_eq!(
        result.candidates[0].eligibility,
        ArtifactEligibility::Corrupt
    );

    assert!(sink.is_quarantined(&artifact));
    assert_eq!(sink.index_entries(&key).unwrap(), [artifact]);
    assert_eq!(
        sink.read_manifest(&artifact).unwrap().unwrap(),
        remote.manifest_bytes
    );
    assert_eq!(
        sink.read_blob(&manifest.content_digest).unwrap().unwrap(),
        blob
    );
    assert_eq!(sink.references(&artifact).unwrap(), original_refs);
    assert_eq!(sink.tombstone(&artifact), None);
    assert_eq!(sink.blob_count(), 1);
    assert_eq!(sink.staging_count(), 0);
    assert_eq!(
        (
            read_error_reported,
            read_fault_consumed,
            quarantine_rejected
        ),
        (true, true, true),
        "remote repeat must not claim local AlreadyPresent on unreadable or quarantined CAS"
    );
}

/// `RemoteArtifact` carrying explicit manifest bytes + blob.
fn remote_bytes(id: RenderArtifactId, bytes: Vec<u8>, blob: &[u8]) -> RemoteArtifact {
    RemoteArtifact {
        artifact: id,
        manifest_bytes: bytes,
        blob: Some(blob.to_vec()),
        principal: "p".to_owned(),
        expires_at: None,
    }
}

/// Mutated manifest → (id, canonical bytes) for remote submission.
fn remanifest(
    manifest: &ArtifactManifest,
    mutate: impl FnOnce(&mut ArtifactManifest),
) -> (RenderArtifactId, Vec<u8>) {
    let mut m = manifest.clone();
    mutate(&mut m);
    let bytes = m.canonical_bytes().unwrap();
    (RenderArtifactId::of_manifest_bytes(&bytes), bytes)
}

fn assert_share_rejected(
    sink: &mut InMemoryArtifactStore,
    remote: &RemoteArtifact,
    reason: &ShareRejection,
) {
    let result = register_remote(sink, remote).unwrap();
    assert!(
        matches!(&result, ShareRegistration::Rejected { reason: r } if r == reason),
        "expected {reason:?}, got {result:?}"
    );
}

#[test]
fn rcp_store_06_remote_fail_closed_blob_and_manifest() {
    let mut origin = InMemoryArtifactStore::new();
    let key = recipe_key(0x14);
    let blob = sine_blob();
    let d = shared_draft(key);
    let (id, _) = match publish_artifact(&mut origin, &d, &blob, &expect(FRAMES), None, None, None)
    {
        PublishOutcome::Published { artifact, manifest } => (artifact, *manifest),
        other => panic!("expected Published, got {other:?}"),
    };
    let manifest_bytes = origin.read_manifest(&id).unwrap().unwrap();
    let mut sink = InMemoryArtifactStore::new();

    // Missing blob → BlobMissing.
    let remote = RemoteArtifact {
        blob: None,
        ..remote_of(&origin, &id, &blob)
    };
    assert_share_rejected(&mut sink, &remote, &ShareRejection::BlobMissing);

    // Digest mismatch (truncated download) → BlobMismatch.
    let remote = RemoteArtifact {
        blob: Some(blob[..blob.len() / 2].to_vec()),
        ..remote.clone()
    };
    assert_share_rejected(&mut sink, &remote, &ShareRejection::BlobMismatch);

    // Tampered manifest bytes → ManifestInvalid (id no longer matches).
    let mut bad_manifest = manifest_bytes.clone();
    let mid = bad_manifest.len() / 2;
    bad_manifest[mid] ^= 0xFF;
    let remote = RemoteArtifact {
        manifest_bytes: bad_manifest,
        ..remote.clone()
    };
    assert_share_rejected(&mut sink, &remote, &ShareRejection::ManifestInvalid);

    // Nothing was registered by any rejection.
    assert_eq!(sink.artifacts().unwrap().len(), 0);
}

#[test]
fn rcp_store_06_remote_fail_closed_trust_claim_and_receipt() {
    let mut origin = InMemoryArtifactStore::new();
    let key = recipe_key(0x16);
    let blob = sine_blob();
    let d = shared_draft(key);
    let (id, manifest) =
        match publish_artifact(&mut origin, &d, &blob, &expect(FRAMES), None, None, None) {
            PublishOutcome::Published { artifact, manifest } => (artifact, *manifest),
            other => panic!("expected Published, got {other:?}"),
        };
    let mut sink = InMemoryArtifactStore::new();

    // Trust rejections — each trust mutation fails closed.
    for mutate in [
        |t: &mut ArtifactTrust| t.share_verified = false,
        |t: &mut ArtifactTrust| t.revoked = true,
        |t: &mut ArtifactTrust| t.acl = AccessClass::None,
        |t: &mut ArtifactTrust| t.expires_at = Some(0),
    ] {
        let (bad_id, bad_bytes) = remanifest(&manifest, |m| {
            let mut trust = m.trust.clone().unwrap();
            mutate(&mut trust);
            m.trust = Some(trust);
        });
        let remote = remote_bytes(bad_id, bad_bytes, &blob);
        assert_share_rejected(&mut sink, &remote, &ShareRejection::AccessDenied);
    }

    // No trust block at all → AccessDenied for shared path.
    let (local_id, local_bytes) = remanifest(&manifest, |m| m.trust = None);
    let remote = remote_bytes(local_id, local_bytes, &blob);
    assert_share_rejected(&mut sink, &remote, &ShareRejection::AccessDenied);

    // Transport claims longer validity than the manifest → ClaimMismatch.
    let remote = RemoteArtifact {
        expires_at: Some(2_000_000),
        ..remote_of(&origin, &id, &blob)
    };
    assert_share_rejected(&mut sink, &remote, &ShareRejection::ClaimMismatch);

    // Receipt contradicting actual decode → BlobInvalid.
    let (lying_id, lying_bytes) = remanifest(&manifest, |m| {
        m.verification.decode.frames += 1;
    });
    let remote = remote_bytes(lying_id, lying_bytes, &blob);
    assert_share_rejected(&mut sink, &remote, &ShareRejection::BlobInvalid);

    // Nothing was registered by any rejection.
    assert_eq!(sink.artifacts().unwrap().len(), 0);
}

#[test]
fn rcp_store_06_remote_media_contradiction_rejected() {
    let mut origin = InMemoryArtifactStore::new();
    let key = recipe_key(0x17);
    let blob = sine_blob();
    let d = shared_draft(key);
    let (_, manifest) =
        match publish_artifact(&mut origin, &d, &blob, &expect(FRAMES), None, None, None) {
            PublishOutcome::Published { artifact, manifest } => (artifact, *manifest),
            other => panic!("expected Published, got {other:?}"),
        };
    let mut sink = InMemoryArtifactStore::new();

    // Each mutation forges a media fact the receipt claims but the
    // blob never measured — remote re-verification must reject all.
    for mutate in [
        // Codec class contradicts codec identity.
        (|m: &mut ArtifactManifest| m.codec.class = CodecClass::Lossy) as fn(&mut ArtifactManifest),
        // Declared frame count contradicts decoded frames.
        (|m: &mut ArtifactManifest| m.frame_count += 1) as fn(&mut ArtifactManifest),
        // Port layout does not tile decoded channels.
        (|m: &mut ArtifactManifest| m.ports[0].channels = 1) as fn(&mut ArtifactManifest),
        // Per-port PCM digest was never measured.
        (|m: &mut ArtifactManifest| {
            m.ports[0].digest = ContentDigest::sha256(b"forged");
        }) as fn(&mut ArtifactManifest),
        // Chunk digest evidence forged.
        (|m: &mut ArtifactManifest| {
            m.verification.chunk_digests[0] = ContentDigest::sha256(b"forged");
        }) as fn(&mut ArtifactManifest),
        // Receipt admits incomplete verification.
        (|m: &mut ArtifactManifest| {
            m.verification.whole_digest_verified = false;
        }) as fn(&mut ArtifactManifest),
    ] {
        let (bad_id, bad_bytes) = remanifest(&manifest, mutate);
        let remote = remote_bytes(bad_id, bad_bytes, &blob);
        assert_share_rejected(&mut sink, &remote, &ShareRejection::BlobInvalid);
    }

    // Nothing was registered by any rejection.
    assert_eq!(sink.artifacts().unwrap().len(), 0);
}

// Declared coverage uses render-output frames, not bytes, ticks or the
// caller's expectation alone. Reuse the existing deterministic PCM WAV;
// its independent RIFF data-length oracle fixes the actual frame count.
const COVERAGE_START: u64 = 100;

fn coverage_blob() -> Vec<u8> {
    let blob = sine_blob();
    let data_bytes = u64::from(u32::from_le_bytes(blob[40..44].try_into().unwrap()));
    assert_eq!(data_bytes, FRAMES * u64::from(CHANNELS) * 2);
    assert_eq!(u64::try_from(blob.len()).unwrap(), 44 + data_bytes);
    blob
}

fn coverage_span(frames: u64) -> FrameInterval {
    FrameInterval::new(COVERAGE_START, COVERAGE_START + frames).unwrap()
}

#[test]
fn rcp_store_02_uncut_publish_refuses_false_frame_coverage() {
    let key = recipe_key(0x31);
    let blob = coverage_blob();
    let mut store = InMemoryArtifactStore::new();
    let mut draft = shared_draft(key);
    draft.temporal.interval = coverage_span(FRAMES);
    let PublishOutcome::Published {
        artifact: old,
        manifest,
    } = publish_artifact(&mut store, &draft, &blob, &expect(FRAMES), None, None, None)
    else {
        panic!("the true interval must publish");
    };
    assert_eq!(manifest.frame_count, FRAMES);
    let prior_bytes = store.read_manifest(&old).unwrap().unwrap();

    for (interval, tail, stage) in [
        (coverage_span(FRAMES + 1), 0, PublishStage::Decode),
        (coverage_span(FRAMES - 1), 0, PublishStage::Decode),
        (coverage_span(FRAMES - 2), 1, PublishStage::Decode),
        (
            FrameInterval {
                start: COVERAGE_START,
                end: COVERAGE_START,
            },
            0,
            PublishStage::Verify,
        ),
        (
            FrameInterval {
                start: COVERAGE_START,
                end: COVERAGE_START - 1,
            },
            0,
            PublishStage::Verify,
        ),
    ] {
        draft.temporal.interval = interval;
        draft.temporal.tail_frames = tail;
        let outcome =
            publish_artifact(&mut store, &draft, &blob, &expect(FRAMES), None, None, None);
        assert!(
            matches!(outcome, PublishOutcome::Failed { stage: actual, .. } if actual == stage),
            "{interval:?} tail {tail} contradicted measured {FRAMES} frames: {outcome:?}",
        );
        assert_eq!(store.staging_count(), 0);
        assert_eq!(store.index_entries(&key).unwrap(), [old]);
        assert_eq!(store.read_manifest(&old).unwrap().unwrap(), prior_bytes);
        assert_eq!(
            store.read_blob(&manifest.content_digest).unwrap().unwrap(),
            blob
        );
    }
    let mut query = query(key);
    query.requested_span = coverage_span(FRAMES);
    assert!(matches!(
        lookup(&store, &query, &resolved(key)).unwrap().outcome,
        LookupOutcome::EligibleExact { artifact } if artifact == old
    ));
}

#[test]
fn rcp_store_02_true_partial_tail_and_existing_cut_still_work() {
    let blob = coverage_blob();
    let key = recipe_key(0x32);
    // A declared interval can be only part of a recipe's coverage.
    // The payload may omit the declared tail or include up to that tail.
    // Do not invent a different cut-in interpretation for existing manifests.
    for (declared, tail, cut) in [
        (FRAMES, 0, 0),
        (FRAMES, 2, 0),
        (FRAMES - 1, 1, 0),
        (FRAMES + 1, 0, 1),
    ] {
        let mut store = InMemoryArtifactStore::new();
        let mut draft = shared_draft(key);
        draft.temporal.interval = coverage_span(declared);
        draft.temporal.tail_frames = tail;
        draft.cut_frames = cut;
        let PublishOutcome::Published { artifact, manifest } =
            publish_artifact(&mut store, &draft, &blob, &expect(FRAMES), None, None, None)
        else {
            panic!("legal declaration {declared}/{tail}/{cut} was rejected");
        };
        assert_eq!(manifest.frame_count, FRAMES);
        let mut q = query(key);
        q.requested_span =
            FrameInterval::new(COVERAGE_START + cut, COVERAGE_START + declared).unwrap();
        assert!(matches!(
            lookup(&store, &q, &resolved(key)).unwrap().outcome,
            LookupOutcome::EligibleExact { artifact: actual } if actual == artifact
        ));
        // Even stored tail data must not extend the declared coverage.
        q.requested_span = coverage_span(declared + 1);
        let result = lookup(&store, &q, &resolved(key)).unwrap();
        assert!(matches!(result.outcome, LookupOutcome::Unknown { .. }));
        assert_eq!(
            result.candidates[0].rejection,
            Some(FitRejection::InsufficientSpan)
        );

        let mut sink = InMemoryArtifactStore::new();
        let remote = remote_of(&store, &artifact, &blob);
        assert!(matches!(
            register_remote(&mut sink, &remote).unwrap(),
            ShareRegistration::Registered { artifact: actual } if actual == artifact
        ));
        assert!(matches!(
            register_remote(&mut sink, &remote).unwrap(),
            ShareRegistration::AlreadyPresent { .. }
        ));
    }
}

#[test]
fn rcp_store_04_06_legacy_and_remote_frame_coverage_contradictions_are_rejected() {
    let key = recipe_key(0x33);
    let blob = coverage_blob();
    let mut origin = InMemoryArtifactStore::new();
    let mut draft = shared_draft(key);
    draft.temporal.interval = coverage_span(FRAMES);
    let PublishOutcome::Published {
        artifact: old,
        manifest,
    } = publish_artifact(
        &mut origin,
        &draft,
        &blob,
        &expect(FRAMES),
        None,
        None,
        None,
    )
    else {
        panic!("true manifest must publish");
    };
    let mut sink = InMemoryArtifactStore::new();
    let good = remote_of(&origin, &old, &blob);
    assert!(matches!(
        register_remote(&mut sink, &good).unwrap(),
        ShareRegistration::Registered { artifact } if artifact == old
    ));
    for (declared, tail) in [(FRAMES + 1, 0), (FRAMES - 1, 0), (FRAMES - 2, 1)] {
        // Keep every measured value and digest intact, including the
        // complete decode receipt. Change only the claimed temporal span.
        let mut contradictory = (*manifest).clone();
        contradictory.temporal.interval = coverage_span(declared);
        contradictory.temporal.tail_frames = tail;
        let mut bypass = InMemoryArtifactStore::new();
        let bad = commit_manifest(&mut bypass, &contradictory, &blob);
        for intended in [IntendedUse::Exact, IntendedUse::Preview] {
            let mut q = query(key);
            q.requested_span = contradictory.temporal.interval;
            q.intended_use = intended;
            let result = lookup(&bypass, &q, &resolved(key)).unwrap();
            assert!(matches!(result.outcome, LookupOutcome::Corrupt));
            assert_eq!(result.candidates[0].artifact, bad);
            assert_eq!(
                result.candidates[0].eligibility,
                ArtifactEligibility::Corrupt
            );
        }
        let remote = remote_bytes(bad, contradictory.canonical_bytes().unwrap(), &blob);
        assert_share_rejected(&mut sink, &remote, &ShareRejection::BlobInvalid);
        assert_eq!(sink.staging_count(), 0);
        assert_eq!(sink.index_entries(&key).unwrap(), [old]);
        assert!(sink.read_manifest(&bad).unwrap().is_none());
        assert_eq!(
            sink.read_manifest(&old).unwrap().unwrap(),
            good.manifest_bytes
        );
        assert_eq!(
            sink.read_blob(&manifest.content_digest).unwrap().unwrap(),
            blob
        );
    }
}

// The existing stereo fixture has two different channel signals. Use two
// distinct one-channel semantic ports to test identity independently of
// media integrity and the purely geometric channel-tiling helper.
fn two_mono_port_draft(key: RecipeKey) -> ArtifactDraft {
    let mut draft = shared_draft(key);
    let left = port();
    let right = SemanticPortId::new(0xA12);
    draft.target.boundary = RenderBoundary::new(vec![left, right]);
    // Intentionally out of ID order: local draft normalization is lawful.
    draft.ports = vec![
        ArtifactPortSpec {
            port: right,
            channels: 1,
            channel_offset: 1,
            format: PcmFormat::F32,
        },
        ArtifactPortSpec {
            port: left,
            channels: 1,
            channel_offset: 0,
            format: PcmFormat::F32,
        },
    ];
    draft
}

#[test]
fn rcp_store_01_distinct_mono_ports_are_canonical_and_duplicate_draft_is_refused() {
    let key = recipe_key(0x34);
    let blob = coverage_blob();
    // The input has genuinely different PCM16 bytes in L/R.
    assert_ne!(&blob[44..46], &blob[46..48]);
    let decoded = decode_blob(&blob).unwrap();
    assert_eq!(decoded.frames, FRAMES);
    assert_eq!(decoded.channels, CHANNELS);
    assert_ne!(
        decoded.planes[0][0].to_bits(),
        decoded.planes[1][0].to_bits()
    );

    let mut origin = InMemoryArtifactStore::new();
    let mut draft = two_mono_port_draft(key);
    let PublishOutcome::Published { artifact, manifest } = publish_artifact(
        &mut origin,
        &draft,
        &blob,
        &expect(FRAMES),
        None,
        None,
        None,
    ) else {
        panic!("two distinct mono ports covering stereo must publish");
    };
    let left = port();
    let right = SemanticPortId::new(0xA12);
    let entries: Vec<_> = manifest
        .ports
        .iter()
        .map(|port| (port.port, port.channel_offset, port.channels))
        .collect();
    assert_eq!(entries, [(left, 0, 1), (right, 1, 1)]);
    assert!(ports_tile_channels(&manifest.ports, CHANNELS));
    for (channel, port) in manifest.ports.iter().enumerate() {
        assert_eq!(
            port.digest,
            port_digest(&decoded.planes, u32::try_from(channel).unwrap(), 1)
        );
    }
    assert_ne!(manifest.ports[0].digest, manifest.ports[1].digest);
    let mut request = query(key);
    request.required_ports = vec![
        OutputPortContract {
            port: left,
            channels: 1,
            format: PcmFormat::F32,
        },
        OutputPortContract {
            port: right,
            channels: 1,
            format: PcmFormat::F32,
        },
    ];
    assert!(matches!(
        lookup(&origin, &request, &resolved(key)).unwrap().outcome,
        LookupOutcome::EligibleExact { artifact: selected } if selected == artifact
    ));
    let mut sink = InMemoryArtifactStore::new();
    let remote = remote_of(&origin, &artifact, &blob);
    assert!(matches!(
        register_remote(&mut sink, &remote).unwrap(),
        ShareRegistration::Registered { artifact: registered } if registered == artifact
    ));
    assert!(matches!(
        register_remote(&mut sink, &remote).unwrap(),
        ShareRegistration::AlreadyPresent { .. }
    ));
    assert_eq!(sink.index_entries(&key).unwrap(), [artifact]);

    // Two different channel offsets do not make the same ID two signals.
    draft.ports[0].port = left;
    assert!(matches!(
        publish_artifact(
            &mut origin,
            &draft,
            &blob,
            &expect(FRAMES),
            None,
            None,
            None
        ),
        PublishOutcome::Failed {
            stage: PublishStage::Verify,
            ..
        }
    ));
    assert_eq!(origin.index_entries(&key).unwrap(), [artifact]);
    assert_eq!(origin.staging_count(), 0);
    assert_eq!(
        origin.read_manifest(&artifact).unwrap().unwrap(),
        remote.manifest_bytes
    );
    assert_eq!(
        origin.read_blob(&manifest.content_digest).unwrap().unwrap(),
        blob
    );
}

#[test]
fn rcp_store_04_06_reject_noncanonical_or_duplicate_mono_port_identity() {
    let key = recipe_key(0x35);
    let blob = coverage_blob();
    let mut origin = InMemoryArtifactStore::new();
    let draft = two_mono_port_draft(key);
    let PublishOutcome::Published {
        artifact: good_id,
        manifest,
    } = publish_artifact(
        &mut origin,
        &draft,
        &blob,
        &expect(FRAMES),
        None,
        None,
        None,
    )
    else {
        panic!("valid two-port declaration must publish");
    };
    let mut sink = InMemoryArtifactStore::new();
    let good = remote_of(&origin, &good_id, &blob);
    assert!(matches!(
        register_remote(&mut sink, &good).unwrap(),
        ShareRegistration::Registered { artifact } if artifact == good_id
    ));
    let left = port();
    let right = SemanticPortId::new(0xA12);
    for [first, second] in [[left, left], [right, left]] {
        // This local fixture models an inconsistent earlier manifest.
        // Change only the two semantic IDs, not measured PCM, frame receipt,
        // channel ranges, hashes or codec facts. Geometric tiling remains true.
        let mut inconsistent = (*manifest).clone();
        inconsistent.ports[0].port = first;
        inconsistent.ports[1].port = second;
        assert!(ports_tile_channels(&inconsistent.ports, CHANNELS));
        let mut old = InMemoryArtifactStore::new();
        let bad_id = commit_manifest(&mut old, &inconsistent, &blob);
        for intended_use in [IntendedUse::Exact, IntendedUse::Preview] {
            let mut q = query(key);
            // Request a single matching mono output, so a missing required
            // port cannot explain the refusal of ambiguous/unsorted identity.
            q.required_ports = vec![OutputPortContract {
                port: first,
                channels: 1,
                format: PcmFormat::F32,
            }];
            q.intended_use = intended_use;
            let result = lookup(&old, &q, &resolved(key)).unwrap();
            assert!(matches!(result.outcome, LookupOutcome::Corrupt));
            assert_eq!(result.candidates[0].artifact, bad_id);
            assert_eq!(
                result.candidates[0].eligibility,
                ArtifactEligibility::Corrupt
            );
        }
        let remote = remote_bytes(bad_id, inconsistent.canonical_bytes().unwrap(), &blob);
        assert_share_rejected(&mut sink, &remote, &ShareRejection::BlobInvalid);
        assert_eq!(sink.index_entries(&key).unwrap(), [good_id]);
        assert!(sink.read_manifest(&bad_id).unwrap().is_none());
        assert_eq!(
            sink.read_manifest(&good_id).unwrap().unwrap(),
            good.manifest_bytes
        );
        assert_eq!(
            sink.read_blob(&manifest.content_digest).unwrap().unwrap(),
            blob
        );
        assert_eq!(sink.staging_count(), 0);
    }
}

#[test]
fn rcp_store_06_external_manifest_replay_preserves_first_attachment_tick() {
    let mut store = InMemoryArtifactStore::new();
    let (artifact, _) = publish_ok(&mut store, recipe_key(0x15), &sine_blob());
    let reference = ExternalManifestRef {
        commit_locator: "fixed-replay-oid".to_owned(),
        snapshot_digest: ContentDigest::sha256(b"fixed snapshot"),
        artifact,
    };
    let rows = |store: &InMemoryArtifactStore| {
        store
            .external_manifests(&reference.commit_locator, &reference.snapshot_digest)
            .unwrap()
    };
    let manifest = store.read_manifest(&artifact).unwrap().unwrap();
    store.advance_clock(7);
    let first_tick = store.now();
    attach_external_manifest(&mut store, &reference).unwrap();
    let first = rows(&store);
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].attached_tick, first_tick);

    store.advance_clock(11);
    assert_ne!(store.now(), first_tick);
    attach_external_manifest(&mut store, &reference).unwrap();
    assert_eq!(rows(&store), first, "replay is not another attachment");
    assert_eq!(store.read_manifest(&artifact).unwrap(), Some(manifest));

    store
        .detach_external_manifest(
            &reference.commit_locator,
            &reference.snapshot_digest,
            &artifact,
        )
        .unwrap();
    assert!(!store.has_external_manifest(&artifact).unwrap());
    store.advance_clock(13);
    attach_external_manifest(&mut store, &reference).unwrap();
    let reattached = rows(&store);
    assert_eq!(reattached.len(), 1);
    assert_eq!(reattached[0].attached_tick, store.now());
}

#[test]
fn rcp_store_06_external_manifest_keeps_distinct_scopes_and_conflict() {
    let mut store = InMemoryArtifactStore::new();
    let (one, _) = publish_ok(&mut store, recipe_key(0x15), &sine_blob());
    let (other, _) = publish_ok(&mut store, recipe_key(0x16), &other_blob());
    assert_ne!(one, other);

    let pinned = ExternalManifestRef {
        commit_locator: "fixed-oid-a".to_owned(),
        snapshot_digest: ContentDigest::sha256(b"a"),
        artifact: one,
    };
    let digest_b = ContentDigest::sha256(b"b");
    for reference in [
        pinned.clone(),
        ExternalManifestRef {
            snapshot_digest: digest_b,
            ..pinned.clone()
        },
        ExternalManifestRef {
            artifact: other,
            ..pinned.clone()
        },
        ExternalManifestRef {
            commit_locator: "fixed-oid-b".to_owned(),
            ..pinned.clone()
        },
    ] {
        store.advance_clock(1);
        attach_external_manifest(&mut store, &reference).unwrap();
    }
    let rows_a = store
        .external_manifests(&pinned.commit_locator, &pinned.snapshot_digest)
        .unwrap();
    assert_eq!(rows_a.len(), 2);
    assert!(rows_a.iter().any(|entry| entry.artifact == one));
    assert!(rows_a.iter().any(|entry| entry.artifact == other));
    for (locator, digest) in [
        (pinned.commit_locator.as_str(), digest_b),
        ("fixed-oid-b", pinned.snapshot_digest),
    ] {
        let rows = store.external_manifests(locator, &digest).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].artifact, one);
    }

    store.quarantine(&one, "fixture quarantine");
    assert!(matches!(
        attach_external_manifest(&mut store, &pinned),
        Err(StoreError::Conflict { .. })
    ));
    assert_eq!(
        store
            .external_manifests(&pinned.commit_locator, &pinned.snapshot_digest)
            .unwrap(),
        rows_a,
        "a rejected replay cannot overwrite existing provenance"
    );
    store
        .detach_external_manifest(&pinned.commit_locator, &pinned.snapshot_digest, &one)
        .unwrap();
    assert!(
        store.has_external_manifest(&one).unwrap(),
        "scoped detach must not release the other fixed roots"
    );
}

#[test]
fn rcp_store_06_external_manifest_attach_commit_sha_invariant() {
    let mut store = InMemoryArtifactStore::new();
    let key = recipe_key(0x15);
    let blob = sine_blob();
    let (id, _) = publish_ok(&mut store, key, &blob);
    let manifest_before = store.read_manifest(&id).unwrap().unwrap();
    let locator = "feedfacecafebabe".to_owned();
    let snap = ContentDigest::sha256(b"snapshot");

    attach_external_manifest(
        &mut store,
        &ExternalManifestRef {
            commit_locator: locator.clone(),
            snapshot_digest: snap,
            artifact: id,
        },
    )
    .unwrap();

    // Commit SHA/manifest bytes are untouched — attach is registry-only.
    assert_eq!(store.read_manifest(&id).unwrap().unwrap(), manifest_before);
    let entries = store.external_manifests(&locator, &snap).unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].artifact, id);
    assert!(store.has_external_manifest(&id).unwrap());

    // Unsafe locators and unknown artifacts fail closed.
    for bad in ["../escape", "a/b", "with space", ""] {
        let err = attach_external_manifest(
            &mut store,
            &ExternalManifestRef {
                commit_locator: bad.to_owned(),
                snapshot_digest: snap,
                artifact: id,
            },
        )
        .unwrap_err();
        assert!(matches!(
            err,
            StoreError::Conflict { .. } | StoreError::NotFound { .. }
        ));
    }
    let err = attach_external_manifest(
        &mut store,
        &ExternalManifestRef {
            commit_locator: "ok-locator".to_owned(),
            snapshot_digest: snap,
            artifact: RenderArtifactId(ContentDigest::sha256(b"ghost")),
        },
    )
    .unwrap_err();
    assert!(matches!(err, StoreError::NotFound { .. }));

    // Reference records expose the typed vocabulary for GC roots.
    let _ = RefState::Pending; // vocabulary exercised in GC tests
    let _ = VerificationReceipt {
        whole_digest_verified: true,
        byte_len: 0,
        chunk_digests: Vec::new(),
        decode: synvelis_render::artifact::manifest::DecodeReceipt {
            container: String::new(),
            codec: String::new(),
            sample_rate_hz: 0,
            channels: 0,
            frames: 0,
            port_digests_verified: false,
        },
        pcm_compared: false,
    };
}

struct MultiChunkArtifact {
    blob: Vec<u8>,
    manifest: ArtifactManifest,
    artifact: RenderArtifactId,
    query: CacheLookup,
    current: RecipeResolution,
}

fn multi_chunk_artifact() -> MultiChunkArtifact {
    let frames = 20_000_u64;
    let blob = wav_i16(usize::try_from(frames).unwrap(), |f, c| {
        i16::try_from((sample_i32(f) * 17 + sample_i32(c) * 3) % 20_003 - 10_001).unwrap()
    });
    // Independently pin the 64 KiB wire boundary, including the short
    // final fragment. This is a real WAV with distinct measured chunks.
    let width = 65_536;
    assert!(blob.len() > width && blob.len() < 2 * width);
    let chunks = [
        ContentDigest::sha256(&blob[..width]),
        ContentDigest::sha256(&blob[width..]),
    ];
    assert_ne!(chunks[0], chunks[1]);
    let key = recipe_key(0xC9);
    let mut d = shared_draft(key);
    d.temporal = temporal(frames);
    let mut store = InMemoryArtifactStore::new();
    let (artifact, manifest) =
        match publish_artifact(&mut store, &d, &blob, &expect(frames), None, None, None) {
            PublishOutcome::Published { artifact, manifest } => (artifact, *manifest),
            other => panic!("real multi-chunk WAV failed to publish: {other:?}"),
        };
    assert_eq!(manifest.verification.chunk_digests, chunks);
    assert_eq!(manifest.content_digest, ContentDigest::sha256(&blob));
    let mut query = query(key);
    query.requested_span = FrameInterval::new(0, frames).unwrap();
    let current = resolved(key);
    assert!(
        matches!(lookup(&store, &query, &current).unwrap().outcome, LookupOutcome::EligibleExact { artifact: hit } if hit == artifact)
    );
    let preview = CacheLookup {
        intended_use: IntendedUse::Preview,
        ..query.clone()
    };
    assert!(
        matches!(lookup(&store, &preview, &current).unwrap().outcome, LookupOutcome::EligiblePreview { artifact: hit } if hit == artifact)
    );
    MultiChunkArtifact {
        blob,
        manifest,
        artifact,
        query,
        current,
    }
}

#[test]
fn rcp_store_04_local_lookup_refuses_incomplete_or_contradictory_chunk_receipts_like_remote() {
    let fixture = multi_chunk_artifact();
    let MultiChunkArtifact {
        blob,
        manifest,
        artifact,
        query,
        current,
    } = fixture;
    let key = manifest.recipe_key;
    let mut sink = InMemoryArtifactStore::new();
    let valid = remote_bytes(artifact, manifest.canonical_bytes().unwrap(), &blob);
    assert!(
        matches!(register_remote(&mut sink, &valid).unwrap(), ShareRegistration::Registered { artifact: hit } if hit == artifact)
    );
    let old_bytes = sink.read_manifest(&artifact).unwrap().unwrap();
    let mut observed = Vec::new();
    let mut expected = Vec::new();
    for case in [
        "empty",
        "wrong digest",
        "reverse order",
        "missing suffix",
        "extra",
    ] {
        let mut bad = manifest.clone();
        let chunks = &mut bad.verification.chunk_digests;
        match case {
            "empty" => chunks.clear(),
            "wrong digest" => chunks[0] = ContentDigest::sha256(b"forged per-chunk receipt"),
            "reverse order" => chunks.swap(0, 1),
            "missing suffix" => {
                chunks.pop().unwrap();
            }
            "extra" => chunks.push(chunks[0]),
            _ => unreachable!("fixed variants only"),
        }
        // Real whole SHA, PCM, decode facts, codec and every port
        // digest remain unchanged. Only the receipt sequence differs.
        assert_eq!(bad.content_digest, manifest.content_digest);
        assert_eq!(bad.verification.decode, manifest.verification.decode);
        assert_eq!(bad.ports, manifest.ports);
        let mut local = InMemoryArtifactStore::new();
        let id = commit_manifest(&mut local, &bad, &blob);
        let manifest_bytes = local.read_manifest(&id).unwrap().unwrap();
        assert_eq!(verify_manifest(&id, &manifest_bytes).unwrap(), bad);
        for usage in [IntendedUse::Exact, IntendedUse::Preview] {
            let q = CacheLookup {
                intended_use: usage,
                ..query.clone()
            };
            let result = lookup(&local, &q, &current).unwrap();
            let [candidate] = &result.candidates[..] else {
                panic!("one actual indexed candidate")
            };
            observed.push((
                case,
                usage,
                candidate.eligibility,
                matches!(
                    result.outcome,
                    LookupOutcome::EligibleExact { .. } | LookupOutcome::EligiblePreview { .. }
                ),
            ));
            let status = if case == "empty" {
                ArtifactEligibility::Unverified
            } else {
                ArtifactEligibility::Corrupt
            };
            expected.push((case, usage, status, false));
        }
        // Remote registration already independently rejects the exact
        // same receipt sequence, keeping the established artifact intact.
        let remote = remote_bytes(id, manifest_bytes, &blob);
        assert_share_rejected(&mut sink, &remote, &ShareRejection::BlobInvalid);
        assert_eq!(sink.index_entries(&key).unwrap(), [artifact]);
        assert_eq!(sink.read_manifest(&artifact).unwrap().unwrap(), old_bytes);
        assert_eq!(
            sink.read_blob(&manifest.content_digest).unwrap().unwrap(),
            blob
        );
        assert_eq!(sink.staging_count(), 0);
    }
    assert_eq!(
        observed, expected,
        "a whole SHA cannot launder false ordered chunk receipt evidence"
    );
}

struct SaturatedGcFixture {
    store: InMemoryArtifactStore,
    artifact: RenderArtifactId,
    root_artifact: RenderArtifactId,
    digest: ContentDigest,
    root: ArtifactReference,
}

fn saturated_gc_fixture(released: bool, quarantined: bool) -> SaturatedGcFixture {
    let mut store = InMemoryArtifactStore::new();
    let blob = sine_blob();
    let reference = ArtifactReference::InFlightJob {
        job_id: "finite-released".to_owned(),
    };
    // In one case the grace base is publish; in the other, the latest
    // actual release long after publish. Both bases must equal MAX-2.
    if !released {
        store.advance_clock(u64::MAX - 2);
    }
    let (artifact, manifest) = publish_ok(&mut store, recipe_key(0xD0), &blob);
    if released {
        store
            .attach_reference(&artifact, reference.clone())
            .unwrap();
        store.advance_clock(u64::MAX - 2);
        store.release_reference(&artifact, &reference).unwrap();
    }
    assert_eq!(store.now(), u64::MAX - 2);
    if quarantined {
        // Same actual tick as the intended grace base: no new policy
        // regarding the quarantine timestamp is needed in this case.
        store.quarantine(&artifact, "test-integrity");
    }
    let (root_artifact, root_manifest) = publish_ok(&mut store, recipe_key(0xD1), &blob);
    assert_ne!(artifact, root_artifact);
    let digest = manifest.content_digest;
    assert_eq!(root_manifest.content_digest, digest);
    let root = ArtifactReference::InFlightJob {
        job_id: "still-reachable".to_owned(),
    };
    store
        .attach_reference(&root_artifact, root.clone())
        .unwrap();
    SaturatedGcFixture {
        store,
        artifact,
        root_artifact,
        digest,
        root,
    }
}

fn verify_exact_expiry_and_shared_root(fixture: &mut SaturatedGcFixture, quarantined: bool) {
    let SaturatedGcFixture {
        store,
        artifact,
        root_artifact,
        digest,
        root,
    } = fixture;
    // No elapsed tick can be manufactured by saturating again.
    store.advance_clock(10);
    assert_eq!(store.now(), u64::MAX);
    let still = sweep(store, &GcPolicy { grace_ticks: 3 }).unwrap();
    assert_eq!(still.kept_grace, [*artifact]);
    assert_eq!(still.kept_reachable, [*root_artifact]);
    let elapsed = sweep(store, &GcPolicy { grace_ticks: 2 }).unwrap();
    if quarantined {
        assert_eq!(elapsed.quarantined_collected, [*artifact]);
        assert_eq!(elapsed.collected, []);
    } else {
        assert_eq!(elapsed.collected, [*artifact]);
        assert_eq!(elapsed.quarantined_collected, []);
    }
    assert_eq!(store.tombstone(artifact), Some(u64::MAX));
    assert!(store.read_manifest(artifact).unwrap().is_none());
    assert_eq!(elapsed.kept_reachable, [*root_artifact]);
    assert_eq!(elapsed.blobs_freed, []);
    assert!(store.read_blob(digest).unwrap().is_some());
    // Zero grace at the exact same tick remains a valid immediate
    // expiry, and the shared CAS blob is freed exactly once at last root.
    store.release_reference(root_artifact, root).unwrap();
    let last = sweep(store, &GcPolicy { grace_ticks: 0 }).unwrap();
    assert_eq!(last.collected, [*root_artifact]);
    assert_eq!(last.blobs_freed, [*digest]);
    assert_eq!(store.tombstone(root_artifact), Some(u64::MAX));
    assert_eq!(store.blob_count(), 0);
    assert!(store.read_blob(digest).unwrap().is_none());
}

#[test]
fn rcp_store_05_gc_saturated_clock_cannot_manufacture_elapsed_grace() {
    let mut observed = Vec::new();
    let mut expected = Vec::new();
    for released in [false, true] {
        for quarantined in [false, true] {
            let mut fixture = saturated_gc_fixture(released, quarantined);
            let before = sweep(&mut fixture.store, &GcPolicy { grace_ticks: 3 }).unwrap();
            assert_eq!(before.kept_grace, [fixture.artifact]);
            assert_eq!(before.kept_reachable, [fixture.root_artifact]);
            fixture.store.advance_clock(2);
            assert_eq!(fixture.store.now(), u64::MAX);
            let at_max = sweep(&mut fixture.store, &GcPolicy { grace_ticks: 3 }).unwrap();
            let retained = at_max.kept_grace.contains(&fixture.artifact);
            observed.push((
                released,
                quarantined,
                retained,
                fixture
                    .store
                    .read_manifest(&fixture.artifact)
                    .unwrap()
                    .is_some(),
                fixture.store.tombstone(&fixture.artifact).is_some(),
                fixture.store.read_blob(&fixture.digest).unwrap().is_some(),
            ));
            expected.push((released, quarantined, true, true, false, true));
            assert_eq!(at_max.kept_reachable, [fixture.root_artifact]);
            // In the pre-fix red case the artifact is already lost;
            // collect all four real observations before failing.
            if retained {
                verify_exact_expiry_and_shared_root(&mut fixture, quarantined);
            }
        }
    }
    assert_eq!(
        observed, expected,
        "saturation must not shorten the three-tick grace to two"
    );
}

fn resolved_recipe_at_sample_rate(rate: u32) -> RecipeResolution {
    let mut current = resolved(recipe_key(0xD5));
    let RecipeResolution::Resolved { recipe, key, .. } = &mut current else {
        panic!("current recipe fixture must resolve");
    };
    recipe.target = two_mono_port_draft(*key).target;
    recipe.temporal.sample_rate_hz = rate;
    recipe.temporal_digest = ContentDigest::sha256(&serde_json::to_vec(&recipe.temporal).unwrap());
    recipe.renderer_digest = ContentDigest::sha256(&serde_json::to_vec(&renderer(0x51)).unwrap());
    recipe.output_contract = OutputContract {
        ports: vec![
            OutputPortContract {
                port: port(),
                channels: 1,
                format: PcmFormat::F32,
            },
            OutputPortContract {
                port: SemanticPortId::new(0xA12),
                channels: 1,
                format: PcmFormat::F32,
            },
        ],
    };
    // The fixture declares a canonical recipe key, not an arbitrary
    // digest reused across two physical sample rates.
    *key = recipe.key().unwrap();
    current
}

fn publish_at_real_sample_rate(
    store: &mut InMemoryArtifactStore,
    key: RecipeKey,
    rate: u32,
) -> RenderArtifactId {
    let mut blob = sine_blob();
    // WAV sample-rate and byte-rate fields; unchanged independent
    // stereo PCM payload remains FRAMES long at the new physical rate.
    blob[24..28].copy_from_slice(&rate.to_le_bytes());
    blob[28..32].copy_from_slice(&(rate * CHANNELS * 2).to_le_bytes());
    let measured = decode_blob(&blob).unwrap();
    assert_eq!(measured.sample_rate_hz, rate);
    assert_eq!(measured.frames, FRAMES);
    assert_eq!(measured.channels, CHANNELS);

    let mut draft = two_mono_port_draft(key);
    draft.temporal.sample_rate_hz = rate;
    let expected = PublishExpectation {
        sample_rate_hz: rate,
        ..expect(FRAMES)
    };
    let PublishOutcome::Published { artifact, manifest } =
        publish_artifact(store, &draft, &blob, &expected, None, None, None)
    else {
        panic!("actual independently decoded PCM at {rate} Hz must publish");
    };
    assert_eq!(manifest.recipe_key, key);
    assert_eq!(manifest.temporal.sample_rate_hz, rate);
    assert_eq!(manifest.verification.decode.sample_rate_hz, rate);
    assert_eq!(manifest.verification.decode.frames, FRAMES);
    assert!(manifest.verification.whole_digest_verified);
    assert_eq!(
        store.read_blob(&manifest.content_digest).unwrap().unwrap(),
        blob
    );
    artifact
}

#[test]
fn rcp_store_04_current_recipe_sample_rate_is_authoritative_for_lookup() {
    let mut observed = Vec::new();
    let mut expected = Vec::new();
    for (recipe_rate, payload_rate) in [(48_000, 44_100), (44_100, 48_000)] {
        let current = resolved_recipe_at_sample_rate(recipe_rate);
        let stale = resolved_recipe_at_sample_rate(payload_rate);
        let RecipeResolution::Resolved { key, recipe, .. } = &current else {
            panic!("fixture current recipe must resolve");
        };
        let RecipeResolution::Resolved { key: stale_key, .. } = &stale else {
            panic!("fixture stale recipe must resolve");
        };
        assert_eq!(recipe.temporal.sample_rate_hz, recipe_rate);
        assert_eq!(recipe.key().unwrap(), *key);
        assert_ne!(key, stale_key);

        let mut wrong = InMemoryArtifactStore::new();
        // A physically correct 44.1k/48k artifact can still carry a
        // contradictory 48k/44.1k recipe key: publication independently
        // verifies bytes against its supplied draft, not current input.
        let bad = publish_at_real_sample_rate(&mut wrong, *key, payload_rate);
        let mut right = InMemoryArtifactStore::new();
        let good = publish_at_real_sample_rate(&mut right, *key, recipe_rate);
        let mut request = query(*key);
        // A legitimate one-port subset and partial half-open span must
        // remain usable at the correct sample rate.
        request.required_ports = vec![OutputPortContract {
            port: port(),
            channels: 1,
            format: PcmFormat::F32,
        }];
        request.requested_span = FrameInterval::new(1, FRAMES - 1).unwrap();
        for usage in [IntendedUse::Exact, IntendedUse::Preview] {
            request.intended_use = usage;
            let correct = lookup(&right, &request, &current).unwrap();
            let selected = match (usage, correct.outcome) {
                (IntendedUse::Exact, LookupOutcome::EligibleExact { artifact })
                | (IntendedUse::Preview, LookupOutcome::EligiblePreview { artifact }) => artifact,
                (_, other) => panic!("correct-rate partial subset must qualify: {other:?}"),
            };
            assert_eq!(selected, good);

            let wrong_rate = lookup(&wrong, &request, &current).unwrap();
            let [candidate] = &wrong_rate.candidates[..] else {
                panic!("one wrong-rate indexed artifact expected");
            };
            assert_eq!(candidate.artifact, bad);
            observed.push((
                recipe_rate,
                payload_rate,
                usage,
                candidate.eligibility,
                matches!(
                    wrong_rate.outcome,
                    LookupOutcome::EligibleExact { .. } | LookupOutcome::EligiblePreview { .. }
                ),
            ));
            expected.push((
                recipe_rate,
                payload_rate,
                usage,
                ArtifactEligibility::Corrupt,
                false,
            ));

            // A different currently resolved key is Stale regardless
            // of its physical rate. Do not reclassify against unrelated
            // current conditions before the existing currency guard.
            assert!(matches!(
                lookup(&wrong, &request, &stale).unwrap().outcome,
                LookupOutcome::Stale
            ));
        }
    }
    assert_eq!(
        observed, expected,
        "actual verified PCM at a contradictory recipe sample rate cannot qualify"
    );
}
