//! A current availability observation is not the canonical Project digest.
use super::*;
use std::{
    fs,
    io::ErrorKind,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};
use synvelis_project::{
    SourceState,
    diff::{ComparisonKey, SnapshotSide},
};

static SEQUENCE: AtomicU64 = AtomicU64::new(0);
// Four synthetic PCM16 marker samples, mono 48 kHz, real RIFF/WAVE.
const WAV: &[u8] = b"RIFF\x2c\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x80\xbb\0\0\0\x77\x01\0\x02\0\x10\0data\x08\0\0\0\0\0\x01\0\xff\xff\0\0";

struct OwnedMedia {
    root: PathBuf,
    object: PathBuf,
    parked: PathBuf,
    digest: String,
}

impl OwnedMedia {
    fn new() -> Self {
        let temp = synvelis_test_support::test_tmp_dir();
        let root = loop {
            let seq = SEQUENCE.fetch_add(1, Ordering::Relaxed);
            let path = temp.join(format!("syn1917-media-{}-{seq}", std::process::id()));
            match fs::create_dir(&path) {
                Ok(()) => break path,
                Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
                Err(e) => panic!("reserve owned fixture: {e}"),
            }
        };
        let digest = ContentDigest::sha256(WAV).to_string();
        let object = root
            .join("media/blobs/sha256")
            .join(digest.strip_prefix("sha256:").unwrap());
        fs::create_dir_all(object.parent().unwrap()).unwrap();
        fs::write(&object, WAV).unwrap();
        let parked = root.join("parked.wav");
        Self {
            root,
            object,
            parked,
            digest,
        }
    }

    fn park(&self) {
        fs::rename(&self.object, &self.parked).unwrap();
        assert!(!self.object.exists());
        assert_eq!(fs::read(&self.parked).unwrap().as_slice(), WAV);
    }

    fn restore(&self) {
        fs::rename(&self.parked, &self.object).unwrap();
        assert!(!self.parked.exists());
        assert_eq!(fs::read(&self.object).unwrap().as_slice(), WAV);
    }

    fn registered_project(&self) -> (Project, ProjectRevision, AssetId) {
        let mut c = controller();
        apply(
            &mut c,
            ProjectOp::RegisterAsset {
                digest: self.digest.clone(),
            },
        );
        let asset = *c.live().assets.keys().next_back().unwrap();
        apply(
            &mut c,
            ProjectOp::RegisterSource {
                asset_id: asset,
                content_digest: self.digest.clone(),
            },
        );
        let source_id = *c.live().sources.keys().next_back().unwrap();
        apply(
            &mut c,
            ProjectOp::SetSourceState {
                source_id,
                state: SourceState::Verified,
            },
        );
        (c.live().clone(), c.live_revision(), asset)
    }
}

impl Drop for OwnedMedia {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

impl BlobProbe for OwnedMedia {
    fn probe(&self, digest: &str) -> BlobRead {
        if digest != self.digest {
            return BlobRead::Unknown;
        }
        match fs::read(&self.object) {
            Ok(bytes) if ContentDigest::sha256(&bytes).to_string() == self.digest => {
                BlobRead::Present(bytes)
            }
            Err(error) if error.kind() == ErrorKind::NotFound => BlobRead::Absent,
            _ => BlobRead::Unknown,
        }
    }
}

fn observed(
    resolver: &SnapshotResolver,
    project: &Project,
    revision: ProjectRevision,
    blob: Option<&dyn BlobProbe>,
    asset: AssetId,
    status: ContentStatus,
) -> ImmutableSnapshot {
    let snap = resolver
        .capture_project(project, revision, &SnapshotCancel::new(), blob)
        .unwrap();
    assert_eq!(snap.projection.project(), project);
    assert_eq!(snap.projection.source_revision(), Some(revision));
    assert_eq!(
        snap.assets.entries,
        [AssetResolution {
            asset_id: asset,
            digest: project.assets[&asset].digest.clone(),
            status,
        }]
    );
    assert_eq!(
        snap.completeness,
        if status == ContentStatus::Present {
            SnapshotCompleteness::Complete
        } else {
            SnapshotCompleteness::Partial
        }
    );
    snap
}

fn canonical(
    before: &ImmutableSnapshot,
    after: &ImmutableSnapshot,
    spec: &ComparisonSpec,
) -> ComparisonKey {
    ComparisonKey::new(&before.identity, &after.identity, spec)
}

fn observation(
    cache: &mut ChangeSetCache,
    before: &ImmutableSnapshot,
    after: &ImmutableSnapshot,
    spec: &ComparisonSpec,
    expect_hit: bool,
) -> Arc<ChangeSet> {
    let cancel = SnapshotCancel::new();
    let direct = compare_snapshots(before, after, spec, &cancel).unwrap();
    let reported_hit = cache.contains(before, after, spec);
    let cached = cache.get_or_compare(before, after, spec, &cancel).unwrap();
    assert_eq!(
        cached.key, direct.key,
        "public canonical key must not change"
    );
    assert_eq!(
        cached.overall, direct.overall,
        "cached equality must reflect the newly observed manifest"
    );
    assert_eq!(cached.completeness, direct.completeness);
    assert_eq!(cached.unresolved, direct.unresolved);
    assert_eq!(cached.changes, direct.changes);
    assert_eq!(cached.summary, direct.summary);
    assert_eq!(reported_hit, expect_hit);
    assert!(cache.contains(before, after, spec));
    let repeat = cache.get_or_compare(before, after, spec, &cancel).unwrap();
    assert!(Arc::ptr_eq(&cached, &repeat));
    cached
}

fn assert_complete(cs: &ChangeSet) {
    assert_eq!(cs.overall, ComparisonEquality::Equal);
    assert_eq!(cs.completeness, ComparisonCompleteness::Complete);
    assert!(cs.changes.is_empty() && cs.unresolved.is_empty());
}

fn assert_unresolved(cs: &ChangeSet, issue: ComparisonIssue) {
    assert_eq!(cs.overall, ComparisonEquality::Unknown(issue.clone()));
    assert_eq!(cs.completeness, ComparisonCompleteness::Partial);
    assert_eq!(cs.unresolved, [issue]);
    assert_eq!(
        cs.changes,
        [] as [synvelis_project::diff::SemanticChange; 0]
    );
    assert_eq!(cs.summary.total, 0);
    assert_eq!(cs.summary.unresolved, 1);
}

fn missing(asset_id: AssetId, side: SnapshotSide) -> ComparisonIssue {
    ComparisonIssue::MissingAsset {
        asset_id,
        side,
        status: ContentStatus::Missing,
    }
}

#[test]
fn media_cache_observes_actual_missing_unknown_and_restored_blob_without_new_canonical_key() {
    let media = OwnedMedia::new();
    let (project, revision, asset) = media.registered_project();
    let resolver = SnapshotResolver::new();
    let present = observed(
        &resolver,
        &project,
        revision,
        Some(&media),
        asset,
        ContentStatus::Present,
    );
    let spec = spec_for(&present, &present);
    let key = canonical(&present, &present, &spec);
    let mut cache = ChangeSetCache::new(8);
    let good = observation(&mut cache, &present, &present, &spec, false);
    assert_complete(&good);
    let mut other = spec.clone();
    other.domains.0.remove(&ComparisonDomain::Media);
    let excluded = observation(&mut cache, &present, &present, &other, false);
    assert_complete(&excluded);

    media.park();
    let absent = observed(
        &resolver,
        &project,
        revision,
        Some(&media),
        asset,
        ContentStatus::Missing,
    );
    assert_eq!(present.identity.digest, absent.identity.digest);
    let absent_spec = spec_for(&absent, &absent);
    assert_eq!(canonical(&absent, &absent, &absent_spec), key);
    let partial = observation(&mut cache, &absent, &absent, &absent_spec, false);
    assert_unresolved(&partial, missing(asset, SnapshotSide::Both));
    assert!(!Arc::ptr_eq(&good, &partial));

    let ab = spec_for(&present, &absent);
    assert_eq!(canonical(&present, &absent, &ab), key);
    let after_missing = observation(&mut cache, &present, &absent, &ab, false);
    assert_unresolved(&after_missing, missing(asset, SnapshotSide::After));
    let ba = spec_for(&absent, &present);
    assert_eq!(canonical(&absent, &present, &ba), key);
    let before_missing = observation(&mut cache, &absent, &present, &ba, false);
    assert_unresolved(&before_missing, missing(asset, SnapshotSide::Before));

    let unknown = observed(
        &resolver,
        &project,
        revision,
        None,
        asset,
        ContentStatus::Unknown,
    );
    let unknown_spec = spec_for(&unknown, &unknown);
    assert_eq!(canonical(&unknown, &unknown, &unknown_spec), key);
    let unresolved = observation(&mut cache, &unknown, &unknown, &unknown_spec, false);
    assert_unresolved(
        &unresolved,
        ComparisonIssue::UnresolvedSource {
            asset_id: asset,
            side: SnapshotSide::Both,
        },
    );

    let mut other = absent_spec;
    other.domains.0.remove(&ComparisonDomain::Media);
    let nonmedia = observation(&mut cache, &absent, &absent, &other, true);
    assert_complete(&nonmedia);
    assert!(Arc::ptr_eq(&excluded, &nonmedia));

    media.restore();
    let restored = observed(
        &resolver,
        &project,
        revision,
        Some(&media),
        asset,
        ContentStatus::Present,
    );
    let restored_spec = spec_for(&restored, &restored);
    assert_eq!(canonical(&restored, &restored, &restored_spec), key);
    let restored_result = observation(&mut cache, &restored, &restored, &restored_spec, true);
    assert_complete(&restored_result);
    assert!(Arc::ptr_eq(&good, &restored_result));
}

#[test]
fn media_cache_with_only_missing_entry_does_not_reuse_partial_after_restore() {
    let media = OwnedMedia::new();
    let (project, revision, asset) = media.registered_project();
    let resolver = SnapshotResolver::new();
    media.park();
    let absent = observed(
        &resolver,
        &project,
        revision,
        Some(&media),
        asset,
        ContentStatus::Missing,
    );
    let a = spec_for(&absent, &absent);
    let mut cache = ChangeSetCache::new(1);
    let partial = observation(&mut cache, &absent, &absent, &a, false);
    assert_unresolved(&partial, missing(asset, SnapshotSide::Both));

    media.restore();
    let restored = observed(
        &resolver,
        &project,
        revision,
        Some(&media),
        asset,
        ContentStatus::Present,
    );
    let b = spec_for(&restored, &restored);
    assert_eq!(
        canonical(&absent, &absent, &a),
        canonical(&restored, &restored, &b)
    );
    let complete = observation(&mut cache, &restored, &restored, &b, false);
    assert_complete(&complete);
    assert!(!Arc::ptr_eq(&partial, &complete));
    assert!(!cache.contains(&absent, &absent, &a));
}
