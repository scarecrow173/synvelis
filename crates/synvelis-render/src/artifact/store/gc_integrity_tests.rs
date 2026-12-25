//! Actual store integrity-fault regression tests. Fixture artifacts are
//! published through the independent WAV reader first; only then do
//! private, test-only mutations model a damaged stored manifest/refmap.

use super::*;
use crate::DenormalMode;
use crate::artifact::gc::{GcPolicy, sweep};
use crate::artifact::manifest::{
    ArtifactPortSpec, ArtifactProvenance, ArtifactReproducibility, CodecClass, CodecDescriptor,
};
use crate::artifact::publish::{
    ArtifactDraft, PublishExpectation, PublishOutcome, publish_artifact,
};
use crate::recipe::{
    ClockDependency, FrameInterval, PcmFormat, RecipeTarget, RenderBoundary, RenderPrecision,
    RendererProfile, TemporalDomain,
};
use synvelis_project::{ProjectId, SemanticPortId};

const RATE: u32 = 48_000;
const FRAMES: u64 = 4;

fn tiny_wav(sample: i16) -> Vec<u8> {
    let mut bytes = Vec::new();
    // Independently authored four mono PCM16 frames, 8 data bytes.
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&44_u32.to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&16_u32.to_le_bytes());
    bytes.extend_from_slice(&1_u16.to_le_bytes()); // PCM
    bytes.extend_from_slice(&1_u16.to_le_bytes()); // mono
    bytes.extend_from_slice(&RATE.to_le_bytes());
    bytes.extend_from_slice(&(RATE * 2).to_le_bytes());
    bytes.extend_from_slice(&2_u16.to_le_bytes());
    bytes.extend_from_slice(&16_u16.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&8_u32.to_le_bytes());
    for value in [sample, -sample, sample / 2, 0] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes
}

fn verified_artifact(
    store: &mut InMemoryArtifactStore,
    recipe_seed: u8,
    sample: i16,
) -> (RenderArtifactId, ContentDigest, Vec<u8>) {
    let blob = tiny_wav(sample);
    let port = SemanticPortId::new(0xA11);
    let draft = ArtifactDraft {
        recipe_key: RecipeKey(ContentDigest::sha256(&[recipe_seed])),
        target: RecipeTarget {
            boundary: RenderBoundary::new(vec![port]),
            project_id: ProjectId::new(0x291),
            project_schema_version: 1,
            render_input_schema_version: 1,
            branch: None,
        },
        snapshot: None,
        temporal: TemporalDomain {
            sample_rate_hz: RATE,
            channels: 1,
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
        },
        cut_frames: 0,
        latency_frames: 0,
        ports: vec![ArtifactPortSpec {
            port,
            channels: 1,
            channel_offset: 0,
            format: PcmFormat::F32,
        }],
        codec: CodecDescriptor {
            container: "wav".to_owned(),
            codec: "pcm".to_owned(),
            class: CodecClass::Lossless,
        },
        renderer: RendererProfile {
            renderer_id: "test-renderer".to_owned(),
            renderer_version: "0".to_owned(),
            compatibility_profile: ContentDigest::sha256(b"test-compatibility"),
            precision: RenderPrecision::F32,
            backend: "test-backend".to_owned(),
            seed: 0,
            denormal_mode: DenormalMode::Preserve,
        },
        reproducibility: ArtifactReproducibility::BitExactCertified,
        provenance: ArtifactProvenance {
            produced_by: "test/gc-integrity".to_owned(),
            job_id: None,
        },
        trust: None,
    };
    let expect = PublishExpectation {
        frame_count: FRAMES,
        sample_rate_hz: RATE,
        channels: 1,
        codec: "pcm".to_owned(),
        container: "wav".to_owned(),
    };
    let PublishOutcome::Published { artifact, manifest } =
        publish_artifact(store, &draft, &blob, &expect, None, None, None)
    else {
        panic!("actual PCM fixture publication failed");
    };
    let digest = ContentDigest::sha256(&blob);
    assert_eq!(manifest.content_digest, digest);
    assert_eq!(manifest.frame_count, FRAMES);
    assert_eq!(store.read_blob(&digest).unwrap().unwrap(), blob);
    assert!(store.blob_refs[&digest].contains(&artifact));
    (artifact, digest, blob)
}

fn damage_and_quarantine(store: &mut InMemoryArtifactStore, artifact: RenderArtifactId) {
    let bytes = store.manifests.get_mut(&artifact).unwrap();
    bytes[0] ^= 0x80;
    assert!(verify_manifest(&artifact, bytes).is_err());
    store.quarantine(&artifact, "test-only stored manifest corruption");
}

fn collect_unique_and_observe() -> [bool; 3] {
    let mut store = InMemoryArtifactStore::new();
    let (artifact, digest, _) = verified_artifact(&mut store, 0xE0, 1_000);
    damage_and_quarantine(&mut store, artifact);
    let report = sweep(&mut store, &GcPolicy { grace_ticks: 0 }).unwrap();
    assert_eq!(report.quarantined_collected, [artifact]);
    assert!(store.read_manifest(&artifact).unwrap().is_none());
    assert_eq!(store.tombstone(&artifact), Some(0));
    [
        report.blobs_freed == [digest],
        store.read_blob(&digest).unwrap().is_none(),
        !store.blob_refs.contains_key(&digest),
    ]
}

fn collect_shared_and_observe() -> [bool; 4] {
    let mut store = InMemoryArtifactStore::new();
    let (artifact, digest, _) = verified_artifact(&mut store, 0xE1, 2_000);
    let (peer, peer_digest, blob) = verified_artifact(&mut store, 0xE2, 2_000);
    assert_ne!(artifact, peer);
    assert_eq!(digest, peer_digest);
    let lease = ArtifactReference::PlaybackLease {
        lease_id: "live-shared-owner".to_owned(),
    };
    store.attach_reference(&peer, lease.clone()).unwrap();
    damage_and_quarantine(&mut store, artifact);
    let policy = GcPolicy { grace_ticks: 0 };
    let report = sweep(&mut store, &policy).unwrap();
    assert_eq!(report.quarantined_collected, [artifact]);
    assert_eq!(report.kept_reachable, [peer]);
    assert_eq!(report.blobs_freed, []);
    assert_eq!(store.read_blob(&digest).unwrap().unwrap(), blob);
    assert!(store.blob_refs[&digest].contains(&peer));
    assert_eq!(store.tombstone(&artifact), Some(0));
    let damaged_ref_removed = !store.blob_refs[&digest].contains(&artifact);
    store.release_reference(&peer, &lease).unwrap();
    let last = sweep(&mut store, &policy).unwrap();
    assert_eq!(last.collected, [peer]);
    assert_eq!(store.tombstone(&peer), Some(0));
    [
        damaged_ref_removed,
        last.blobs_freed == [digest],
        store.read_blob(&digest).unwrap().is_none(),
        !store.blob_refs.contains_key(&digest),
    ]
}

#[test]
fn gc_damaged_manifest_releases_only_committed_derived_blob_ownership() {
    let unique = collect_unique_and_observe();
    let shared = collect_shared_and_observe();
    assert_eq!(
        (unique, shared),
        ([true; 3], [true; 4]),
        "quarantined damaged manifest must not orphan its proven unique or shared CAS ownership"
    );
}

#[test]
fn gc_damaged_manifest_unknown_or_ambiguous_ownership_preserves_store() {
    let mut observed = Vec::new();
    for ambiguous in [false, true] {
        let mut store = InMemoryArtifactStore::new();
        let (artifact, digest, _) = verified_artifact(&mut store, 0xE3, 3_000);
        let (peer, peer_digest, _) = verified_artifact(&mut store, 0xE4, 4_000);
        assert_ne!(digest, peer_digest);
        store
            .attach_reference(
                &peer,
                ArtifactReference::RetentionPin {
                    pin_id: "other-live-owner".to_owned(),
                },
            )
            .unwrap();
        if ambiguous {
            // Historical malformed commit could associate a single
            // manifest id with two blobs. The existing public receipt
            // cannot report multiple freed digests.
            store
                .blob_refs
                .get_mut(&peer_digest)
                .unwrap()
                .insert(artifact);
        } else {
            // No trustworthy commit-time ownership remains.
            store.blob_refs.remove(&digest);
        }
        damage_and_quarantine(&mut store, artifact);
        let manifests = store.manifests.clone();
        let blobs = store.blobs.clone();
        let blob_refs = store.blob_refs.clone();
        let index = store.index.clone();
        let refs = store.references.clone();
        let published = store.published.clone();
        let quarantine = store.quarantine.clone();
        let tombstones = store.tombstones.clone();
        let result = sweep(&mut store, &GcPolicy { grace_ticks: 0 });
        observed.push((
            ambiguous,
            matches!(result, Err(StoreError::Integrity { .. })),
            store.manifests == manifests
                && store.blobs == blobs
                && store.blob_refs == blob_refs
                && store.index == index
                && store.references == refs
                && store.published == published
                && store.quarantine == quarantine
                && store.tombstones == tombstones,
        ));
    }
    assert_eq!(
        observed,
        [(false, true, true), (true, true, true)],
        "unknown or ambiguous derived ownership must fail closed before any GC mutation"
    );
}

#[test]
fn gc_absent_blob_is_not_reported_as_freed() {
    let mut store = InMemoryArtifactStore::new();
    let (artifact, digest, _) = verified_artifact(&mut store, 0xE5, 5_000);
    // Storage already lost the payload, while its durable association
    // remains. Removal may retire that association, not claim a free.
    assert!(store.blobs.remove(&digest).is_some());
    store.quarantine(&artifact, "test-only missing blob");
    let result = sweep(&mut store, &GcPolicy { grace_ticks: 0 }).unwrap();
    assert_eq!(result.quarantined_collected, [artifact]);
    assert_eq!(store.tombstone(&artifact), Some(0));
    assert!(!store.blob_refs.contains_key(&digest));
    assert_eq!(
        result.blobs_freed,
        [],
        "already absent payload cannot be freed"
    );
}
