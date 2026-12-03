//! VCS-02 render-policy semantic diff fixtures (synvelis#97).
//!
//! `Project::render_policy` is opaque JSON owned semantically by the
//! render crate. These tests verify only presence and exact stored-value
//! comparison through the public diff engine. They never interpret policy
//! keys, defaults, or render outcomes.

use synvelis_project::controller::ProjectRevision;
use synvelis_project::diff::{
    ChangeKind, ChangeSet, ComparisonCompleteness, ComparisonDomain, ComparisonEquality,
    ComparisonSpec, DIFF_POLICY_VERSION, ObjectKind, SemanticChange, compare_snapshots,
};
use synvelis_project::id::ProjectId;
use synvelis_project::project::Project;
use synvelis_project::snapshot::{
    AssetAvailabilityManifest, BlobProbe, BlobRead, ContentDigest, FixedSnapshotLocator,
    ImmutableSnapshot, ReadOnlyProjectProjection, SnapshotCancel, SnapshotCompleteness,
    SnapshotIdentity, SnapshotOrigin, SnapshotResolver, SnapshotValidation,
};
use synvelis_project::store::{InMemoryStore, ProjectStore, SCHEMA_VERSION, SnapshotEnvelope};

/// Builds an [`ImmutableSnapshot`] directly from a [`Project`] without a
/// serialization round-trip (same technique as `vcs02_diff.rs`). This is
/// the only way a projection can carry `Some(Value::Null)` — persisted
/// bytes cannot, see the persistence-boundary test below.
fn snap_manual(project: Project, schema_version: u32, tag: &str) -> ImmutableSnapshot {
    let bytes = serde_json::to_vec(&project).unwrap();
    let mut material = tag.as_bytes().to_vec();
    material.extend_from_slice(&schema_version.to_le_bytes());
    material.extend_from_slice(&bytes);
    ImmutableSnapshot {
        identity: SnapshotIdentity {
            project_id: project.project_id,
            source: SnapshotOrigin::Live,
            locator: FixedSnapshotLocator::Live {
                project_id: project.project_id,
                live_revision: ProjectRevision(0),
            },
            digest: ContentDigest::sha256(&material),
            schema_version,
            projection_version: SCHEMA_VERSION,
            capture_generation: 0,
        },
        origin: SnapshotOrigin::Live,
        projection: ReadOnlyProjectProjection::new(schema_version, project),
        validation: SnapshotValidation::Valid,
        assets: AssetAvailabilityManifest::default(),
        opaque_state: Vec::new(),
        completeness: SnapshotCompleteness::Complete,
    }
}

struct AllPresentProbe;

impl BlobProbe for AllPresentProbe {
    fn probe(&self, _digest: &str) -> BlobRead {
        BlobRead::Present(vec![0])
    }
}

fn snap_project(project: &Project, revision: u64) -> ImmutableSnapshot {
    SnapshotResolver::new()
        .capture_project(
            project,
            ProjectRevision(revision),
            &SnapshotCancel::new(),
            Some(&AllPresentProbe),
        )
        .unwrap()
}

fn project_with_policy(policy: Option<serde_json::Value>) -> Project {
    let mut project = Project::new(ProjectId::new(1), "render-policy-diff-fixture");
    project.render_policy = policy;
    project
}

fn policy_pair(
    before_policy: Option<serde_json::Value>,
    after_policy: Option<serde_json::Value>,
) -> (ImmutableSnapshot, ImmutableSnapshot) {
    let before_project = project_with_policy(before_policy);
    let mut after_project = before_project.clone();
    after_project.render_policy = after_policy;
    // Different envelope revisions keep the digest fast path out of
    // presence-congruence cases without adding an authored project delta.
    (
        snap_project(&before_project, 0),
        snap_project(&after_project, 1),
    )
}

fn compare(before: &ImmutableSnapshot, after: &ImmutableSnapshot) -> ChangeSet {
    let spec = ComparisonSpec::new(before.identity.clone(), after.identity.clone());
    compare_snapshots(before, after, &spec, &SnapshotCancel::new()).unwrap()
}

fn single_render_policy_change(cs: &ChangeSet) -> &SemanticChange {
    assert_eq!(cs.changes.len(), 1);
    let change = &cs.changes[0];
    assert_eq!(change.object.kind, ObjectKind::Project);
    assert_eq!(change.kind, ChangeKind::Modified);
    assert_eq!(change.evidence.fields.len(), 1);
    assert_eq!(change.evidence.fields[0].field, "render_policy");
    change
}

fn render_policy_alpha() -> serde_json::Value {
    serde_json::json!({
        "opaque-schema": "vcs02-render-policy-fixture/v1",
        "render": {
            "mode": "offline",
            "tail": { "enabled": true, "beats": 2.5 },
            "lanes": ["master", "stem"]
        }
    })
}

fn render_policy_beta() -> serde_json::Value {
    serde_json::json!({
        "opaque-schema": "vcs02-render-policy-fixture/v1",
        "render": {
            "mode": "offline",
            "tail": { "enabled": true, "beats": 3.5 },
            "lanes": ["master", "stem"]
        }
    })
}

#[test]
fn render_policy_only_difference_is_deterministic_typed_change_ab_ba() {
    assert_eq!(DIFF_POLICY_VERSION, 5);
    let (before, after) = policy_pair(Some(render_policy_alpha()), Some(render_policy_beta()));
    assert_ne!(before.identity.digest, after.identity.digest);

    let ab = compare(&before, &after);
    let ab_repeat = compare(&before, &after);
    let ba = compare(&after, &before);

    assert_eq!(ab, ab_repeat);
    for cs in [&ab, &ba] {
        assert_eq!(cs.overall, ComparisonEquality::Different);
        assert_eq!(cs.completeness, ComparisonCompleteness::Complete);
        assert_eq!(cs.unresolved.len(), 0);
        assert_eq!(cs.summary.total, 1);
        assert_eq!(cs.summary.modified, 1);
        let change = single_render_policy_change(cs);
        assert!(change.before.is_some());
        assert!(change.after.is_some());
        assert_ne!(
            change.before.unwrap().digest,
            change.after.unwrap().digest
        );
    }

    // Directional symmetry: both directions observe the same encoded
    // endpoints, only the before/after assignment flips.
    let ab_field = &ab.changes[0].evidence.fields[0];
    let ba_field = &ba.changes[0].evidence.fields[0];
    assert_eq!(ab_field.before, ba_field.after);
    assert_eq!(ab_field.after, ba_field.before);
    assert_eq!(ab.changes[0].before, ba.changes[0].after);
    assert_eq!(ab.changes[0].after, ba.changes[0].before);
}

#[test]
fn render_policy_absence_null_and_congruence_are_distinguished() {
    // Encoding-level presence contract: manual projections carry the
    // exact in-memory values (no persistence round-trip), so `None`
    // (field absent) and `Some(Value::Null)` reach the adapter as the
    // distinct states the encoding must keep apart.
    let null = serde_json::Value::Null;
    let cases: [(Option<serde_json::Value>, Option<serde_json::Value>, bool); 4] = [
        (None, Some(null.clone()), true),
        (Some(null.clone()), None, true),
        (None, None, false),
        (Some(null.clone()), Some(null), false),
    ];

    for (before_policy, after_policy, expect_different) in cases {
        let before = snap_manual(
            project_with_policy(before_policy),
            SCHEMA_VERSION,
            "before",
        );
        let after = snap_manual(
            project_with_policy(after_policy),
            SCHEMA_VERSION,
            "after",
        );
        assert_ne!(before.identity.digest, after.identity.digest);
        let cs = compare(&before, &after);
        assert_eq!(cs.unresolved.len(), 0);
        assert_eq!(cs.completeness, ComparisonCompleteness::Complete);
        if expect_different {
            assert_eq!(cs.overall, ComparisonEquality::Different);
            single_render_policy_change(&cs);
        } else {
            assert_eq!(cs.overall, ComparisonEquality::Equal);
            assert_eq!(cs.changes.len(), 0);
        }
    }
}

#[test]
fn render_policy_some_null_collapses_at_persistence_boundary() {
    // Honest persistence-boundary pin — storage behavior, not a diff
    // contract: `Option<Value>` serde collapses `Some(Value::Null)` to
    // `None` when canonical bytes are re-parsed (`capture_project`
    // round-trips through bytes). No real snapshot pipeline can
    // therefore carry `Some(Value::Null)` in its projection today —
    // changing that is schema/storage work outside this slice
    // (`project.rs` is not in the editable scope). What the diff
    // engine guarantees is the encoding-level distinction pinned in
    // the presence test above.
    let null_project = project_with_policy(Some(serde_json::Value::Null));
    let snap = snap_project(&null_project, 0);
    assert_eq!(snap.projection.project().render_policy, None);

    // The serialized bytes do record the difference (field present as
    // explicit null vs field absent), so the digest fast path never
    // hides the pair — but the re-parsed projections are identical
    // `None` content, and projection-level comparison is Equal.
    let absent_project = project_with_policy(None);
    let absent_snap = snap_project(&absent_project, 0);
    assert_ne!(snap.identity.digest, absent_snap.identity.digest);
    let cs = compare(&snap, &absent_snap);
    assert_eq!(cs.overall, ComparisonEquality::Equal);
    assert_eq!(cs.changes.len(), 0);
}

#[test]
fn render_policy_nested_value_is_one_opaque_exact_leaf() {
    let alpha = render_policy_alpha();
    let (same_before, same_after) = policy_pair(Some(alpha.clone()), Some(alpha.clone()));
    let same = compare(&same_before, &same_after);
    assert_eq!(same.overall, ComparisonEquality::Equal);
    assert_eq!(same.changes.len(), 0);

    // A single deeply nested scalar change is one opaque leaf diff —
    // never a per-key recursive decomposition.
    let mut different_number = alpha.clone();
    different_number["render"]["tail"]["beats"] = serde_json::json!(3.0);
    let (before, after) = policy_pair(Some(alpha.clone()), Some(different_number));
    let cs = compare(&before, &after);
    assert_eq!(cs.overall, ComparisonEquality::Different);
    let change = single_render_policy_change(&cs);
    assert_eq!(change.evidence.fields.len(), 1);
    assert_eq!(change.evidence.fields[0].field, "render_policy");

    // Exact serialized-value comparison: the stored `1` and `1.0`
    // are distinct opaque content, not numerically interchangeable.
    let integer = serde_json::json!({ "value": 1 });
    let float = serde_json::json!({ "value": 1.0 });
    let (before, after) = policy_pair(Some(integer), Some(float));
    let cs = compare(&before, &after);
    assert_eq!(cs.overall, ComparisonEquality::Different);
    single_render_policy_change(&cs);
}

/// Resolves a schema-v14 envelope through the real migration ladder.
/// v14 bodies predate `render_policy` entirely; the v14→v15 step is a
/// pass-through, so the projection's `None` is true absence of authored
/// state — never a migration artifact the diff should report.
fn resolve_v14_true_absence(project: &Project) -> ImmutableSnapshot {
    let mut v14_project = project.clone();
    v14_project.render_policy = None;
    let envelope = SnapshotEnvelope {
        schema_version: 14,
        project_id: v14_project.project_id,
        revision: ProjectRevision(0),
        project: v14_project,
    };
    let bytes = serde_json::to_vec(&envelope).unwrap();
    let mut store = InMemoryStore::new();
    store.save("unused", ProjectRevision(0), &bytes).unwrap();
    let snapshot = SnapshotResolver::new()
        .resolve_saved_head(
            &store,
            ProjectId::new(1),
            &SnapshotCancel::new(),
            Some(&AllPresentProbe),
        )
        .unwrap();
    assert_eq!(snapshot.identity.schema_version, 14);
    assert_eq!(snapshot.projection.project().render_policy, None);
    snapshot
}

#[test]
fn pre_v15_absence_is_true_absence_not_migration_projection() {
    let absent_project = project_with_policy(None);
    let pre_v15 = resolve_v14_true_absence(&absent_project);

    // Absent-in-v14 vs absent-in-current is genuinely equal — the
    // schema-version gap alone must not fabricate a render-policy
    // change or a partial-projection unresolved entry.
    let current_absent = snap_project(&absent_project, 1);
    let cs = compare(&pre_v15, &current_absent);
    assert_eq!(cs.overall, ComparisonEquality::Equal);
    assert_eq!(cs.changes.len(), 0);
    assert_eq!(cs.unresolved.len(), 0);
    assert_eq!(cs.completeness, ComparisonCompleteness::Complete);

    // Absent-in-v14 vs present-in-current is the typed presence
    // transition, still a Complete projection both ways.
    let current_present = snap_project(&project_with_policy(Some(render_policy_alpha())), 1);
    for (left, right) in [(&pre_v15, &current_present), (&current_present, &pre_v15)] {
        let cs = compare(left, right);
        assert_eq!(cs.overall, ComparisonEquality::Different);
        assert_eq!(cs.unresolved.len(), 0);
        assert_eq!(cs.completeness, ComparisonCompleteness::Complete);
        single_render_policy_change(&cs);
    }
}

#[test]
fn render_policy_respects_project_domain_exclusion() {
    let (before, after) = policy_pair(Some(render_policy_alpha()), Some(render_policy_beta()));
    let mut spec = ComparisonSpec::new(before.identity.clone(), after.identity.clone());
    spec.domains.0.remove(&ComparisonDomain::Project);

    let cs = compare_snapshots(&before, &after, &spec, &SnapshotCancel::new()).unwrap();
    assert_eq!(cs.overall, ComparisonEquality::Equal);
    assert_eq!(cs.completeness, ComparisonCompleteness::Complete);
    assert_eq!(cs.changes.len(), 0);
    assert_eq!(cs.unresolved.len(), 0);
}
