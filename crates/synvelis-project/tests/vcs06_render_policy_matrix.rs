//! VCS-06 (issue #97): render-policy fixture rows — schema v15
//! `Project::render_policy` (synvelis#518). The value is opaque JSON
//! in this crate: `synvelis-project` cannot depend on the render
//! crate, so these fixtures never interpret keys, defaults, or render
//! outcomes.
//!
//! The diff rows are honest coverage-gap pins, not passes: policy v4
//! `ProjectMetaAdapter` compares name/ppqn/tempo only, so a
//! render-policy-only difference currently reports zero typed changes
//! and zero unresolved issues as `Equal`/`Complete` even when the
//! canonical snapshot content digests differ. That observation is a
//! VCS-02 compare-surface gap and must flip to typed-change coverage
//! in a follow-up implementation. The restore row measures verbatim
//! persistence. The apply row measures only the existing fail-closed
//! singleton field boundary; render-policy apply capability remains
//! unimplemented.
//!
//! Same headless contract as the other `vcs06_*` matrices: real
//! GUI/plugin/render/provider/consumer lanes remain `NotRun`
//! (see `evidence/reports/vcs-06-fixture-matrix-ledger.md`).

use std::collections::BTreeMap;
use std::path::PathBuf;

use synvelis_project::apply::{
    ApplyApproval, ApplyChangeIntent, ApplyError, ApplyJournal, ApplyJournalState, ApplySources,
    ChangeSetSource, InMemoryApplyJournal, ResolvedChangeSet, apply_selected, target_fingerprint,
};
use synvelis_project::controller::{ProjectController, ProjectRevision};
use synvelis_project::diff::{
    ChangeEvidence, ChangeId, ChangeKind, ChangeSet, ComparisonCompleteness, ComparisonDomain,
    ComparisonEquality, ComparisonSpec, DIFF_POLICY_VERSION, ObjectKind, SemanticChange,
    SemanticFieldDiff, SemanticObjectRef, SemanticValueRef, compare_snapshots,
};
use synvelis_project::id::{CounterIdGenerator, ProjectId};
use synvelis_project::project::Project;
use synvelis_project::restore::{
    MissingAssetsPolicy, RestoreBlobSource, RestoreOutcome, RestorePorts, RestoreRequest,
    restore_as_copy,
};
use synvelis_project::snapshot::{
    BlobProbe, BlobRead, ContentDigest, ImmutableSnapshot, SnapshotCancel, SnapshotResolver,
};
use synvelis_project::store::{SCHEMA_VERSION, SnapshotEnvelope};

// ── helpers (mirrors vcs06_* matrix files) ───────────────────────

fn controller_with_policy(policy: serde_json::Value) -> ProjectController {
    let mut project = Project::new(ProjectId::new(1), "render-policy-fixture");
    project.render_policy = Some(policy);
    ProjectController::new(project, Box::new(CounterIdGenerator::new(1)))
}

struct AllPresentProbe;

impl BlobProbe for AllPresentProbe {
    fn probe(&self, _digest: &str) -> BlobRead {
        BlobRead::Present(vec![0])
    }
}

fn snap_live(c: &ProjectController) -> ImmutableSnapshot {
    SnapshotResolver::new()
        .capture_live(
            c,
            c.live_revision(),
            &SnapshotCancel::new(),
            Some(&AllPresentProbe),
        )
        .unwrap()
}

/// Canonical envelope capture for a composed project. Used only for
/// the mutated after-endpoint; `render_policy` has no live project op.
fn snap_project(project: &Project) -> ImmutableSnapshot {
    SnapshotResolver::new()
        .capture_project(
            project,
            ProjectRevision(0),
            &SnapshotCancel::new(),
            Some(&AllPresentProbe),
        )
        .unwrap()
}

fn spec_for(before: &ImmutableSnapshot, after: &ImmutableSnapshot) -> ComparisonSpec {
    ComparisonSpec::new(before.identity.clone(), after.identity.clone())
}

fn compare(before: &ImmutableSnapshot, after: &ImmutableSnapshot) -> ChangeSet {
    compare_snapshots(
        before,
        after,
        &spec_for(before, after),
        &SnapshotCancel::new(),
    )
    .unwrap()
}

/// Deterministic opaque JSON with nested objects, arrays, numbers,
/// strings, and booleans. It is intentionally not a `Null` scalar:
/// the fixture exercises persisted content, not an optional-value
/// round-trip artifact.
fn render_policy_alpha() -> serde_json::Value {
    serde_json::json!({
        "opaque-schema": "vcs06-render-policy-fixture/v1",
        "render": {
            "mode": "offline",
            "sample-rate": 48_000,
            "triggers": ["on-save", "on-export"],
            "tail": {
                "enabled": true,
                "beats": 2.5
            },
            "lanes": [
                { "name": "master", "dither": "none" },
                { "name": "stem", "dither": "triangular" }
            ]
        },
        "label": "alpha"
    })
}

fn render_policy_beta() -> serde_json::Value {
    serde_json::json!({
        "opaque-schema": "vcs06-render-policy-fixture/v1",
        "render": {
            "mode": "realtime-bounce",
            "sample-rate": 96_000,
            "triggers": ["manual"],
            "tail": {
                "enabled": false,
                "beats": 0
            },
            "lanes": [
                { "name": "master", "dither": "shaped" },
                { "name": "stem", "dither": "none" },
                { "name": "cue", "dither": "none" }
            ]
        },
        "label": "beta"
    })
}

fn assert_same_except_render_policy(before: &Project, after: &Project) {
    let mut before_without = before.clone();
    let mut after_without = after.clone();
    before_without.render_policy = None;
    after_without.render_policy = None;
    assert_eq!(before_without, after_without);
}

fn render_policy_pair() -> (
    ProjectController,
    ImmutableSnapshot,
    ImmutableSnapshot,
    serde_json::Value,
    serde_json::Value,
) {
    let alpha = render_policy_alpha();
    let beta = render_policy_beta();
    let controller = controller_with_policy(alpha.clone());
    let before = snap_live(&controller);

    // Start from the canonical before projection so schema/envelope
    // bookkeeping such as id_watermark is identical; the authored
    // delta is exactly `render_policy`.
    let mut after_project = before.projection.project().clone();
    after_project.render_policy = Some(beta.clone());
    assert_same_except_render_policy(before.projection.project(), &after_project);
    let after = snap_project(&after_project);

    (controller, before, after, alpha, beta)
}

struct MapBlobs {
    map: BTreeMap<String, Vec<u8>>,
}

impl RestoreBlobSource for MapBlobs {
    fn read_blob(&self, digest: &str, _cancel: &SnapshotCancel) -> Result<BlobRead, String> {
        Ok(match self.map.get(digest) {
            Some(b) => BlobRead::Present(b.clone()),
            None => BlobRead::Absent,
        })
    }

    fn stat_blob(&self, digest: &str) -> Result<Option<u64>, String> {
        Ok(self.map.get(digest).map(|b| b.len() as u64))
    }
}

fn tmp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "synvelis-vcs06-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn request(snapshot: ImmutableSnapshot, output_dir: PathBuf, restore_id: &str) -> RestoreRequest {
    RestoreRequest {
        restore_id: restore_id.into(),
        snapshot,
        output_dir,
        new_project_id: ProjectId::new(777),
        missing_assets: MissingAssetsPolicy::Fail,
    }
}

struct Src {
    resolved: ResolvedChangeSet,
}

impl ChangeSetSource for Src {
    fn resolve(&self, id: &ContentDigest) -> Option<ResolvedChangeSet> {
        (id == &self.resolved.changeset.key.digest()).then(|| self.resolved.clone())
    }
}

fn sources_for(cs: &ChangeSet, before: &ImmutableSnapshot, after: &ImmutableSnapshot) -> Src {
    Src {
        resolved: ResolvedChangeSet {
            changeset: cs.clone(),
            before: before.clone(),
            after: after.clone(),
        },
    }
}

fn run_apply(
    c: &mut ProjectController,
    intent: &ApplyChangeIntent,
    src: &Src,
    journal: &mut dyn ApplyJournal,
) -> Result<synvelis_project::apply::ApplyReceipt, ApplyError> {
    let sources = ApplySources {
        changesets: src,
        assets: Some(&AllPresentProbe),
        plugins: None,
    };
    apply_selected(c, intent, &sources, journal, &SnapshotCancel::new())
}

fn journal_key(intent: &ApplyChangeIntent) -> String {
    let digest = ContentDigest::sha256(&serde_json::to_vec(intent).unwrap());
    format!("apply-{}", digest.to_string().replace(':', ""))
}

// ── VCS-DIFF-12: render_policy compare-surface gap ───────────────
//
// These assertions intentionally pin the current misreport. They are
// coverage evidence for VCS-02 follow-up work, not semantic equality
// acceptance: the persisted bytes differ, but the curated compare
// projection has no render-policy adapter surface in policy v4.

#[test]
fn render_policy_only_difference_is_compare_surface_gap() {
    let (controller, before, after, alpha, beta) = render_policy_pair();
    let revision_before = controller.live_revision();
    let history_before = controller.history_states().count();

    assert_eq!(before.identity.schema_version, SCHEMA_VERSION);
    assert_eq!(after.identity.schema_version, SCHEMA_VERSION);
    assert_eq!(SCHEMA_VERSION, 16);
    assert_eq!(DIFF_POLICY_VERSION, 4);
    assert_eq!(before.projection.project().render_policy(), Some(&alpha));
    assert_eq!(after.projection.project().render_policy(), Some(&beta));
    assert_ne!(before.identity.digest, after.identity.digest);

    for (left, right) in [(&before, &after), (&after, &before)] {
        let cs = compare(left, right);
        assert_eq!(cs.comparison.policy_version, DIFF_POLICY_VERSION);
        assert!(cs.comparison.domains.contains(ComparisonDomain::Project));
        assert_eq!(cs.changes.len(), 0);
        assert_eq!(cs.unresolved.len(), 0);
        assert_eq!(cs.summary.total, 0);
        assert_eq!(cs.completeness, ComparisonCompleteness::Complete);
        assert_eq!(cs.overall, ComparisonEquality::Equal);
    }

    // Read-only oracle: comparison consumed immutable snapshots only.
    assert_eq!(controller.live_revision(), revision_before);
    assert_eq!(controller.history_states().count(), history_before);
    assert_eq!(controller.live().render_policy(), Some(&alpha));
}

#[test]
fn render_policy_aa_equal_is_fast_path_not_gap() {
    let (_controller, before, _after, _alpha, _beta) = render_policy_pair();
    let same = before.clone();
    assert_eq!(before.identity.digest, same.identity.digest);

    // AA is the existing identical-bytes fast path. It is genuinely
    // equal input, unlike the AB/BA coverage-gap observation above.
    let cs = compare(&before, &same);
    assert_eq!(cs.changes.len(), 0);
    assert_eq!(cs.unresolved.len(), 0);
    assert_eq!(cs.completeness, ComparisonCompleteness::Complete);
    assert_eq!(cs.overall, ComparisonEquality::Equal);
}

// ── VCS-RESTORE-11: render_policy verbatim restore-as-copy ───────

#[test]
fn restore_as_copy_preserves_render_policy_verbatim() {
    let alpha = render_policy_alpha();
    let controller = controller_with_policy(alpha.clone());
    let source_before = controller.live().clone();
    let revision_before = controller.live_revision();
    let history_before = controller.history_states().count();
    let saved_before = controller.saved().cloned();
    let snap = snap_live(&controller);
    let source_snapshot_digest = snap.identity.digest;
    assert_eq!(snap.projection.project().render_policy(), Some(&alpha));

    let parent = tmp_dir("render-policy-restore");
    let dest = parent.join("copy-render-policy");
    let blobs = MapBlobs {
        map: BTreeMap::default(),
    };
    let ports = RestorePorts {
        blobs: &blobs,
        plugin_state: None,
        storage: None,
        branch_content: None,
    };
    let receipt = restore_as_copy(
        &request(snap.clone(), dest.clone(), "r-render-policy"),
        &ports,
        &SnapshotCancel::new(),
    )
    .unwrap();

    assert_eq!(receipt.outcome, RestoreOutcome::Published);
    assert_eq!(receipt.source_project_id, ProjectId::new(1));
    assert_eq!(receipt.new_project_id, ProjectId::new(777));
    assert_ne!(receipt.new_project_id, receipt.source_project_id);
    assert!(receipt.effects.source.project_unchanged);
    assert!(receipt.effects.source.saved_head_unchanged);
    assert!(receipt.effects.git.index_untouched);
    assert!(receipt.effects.git.worktree_untouched);

    // HEAD → snapshot → envelope readback: the opaque JSON survives
    // verbatim and only the top-level project identity is renumbered.
    let head = std::fs::read_to_string(dest.join("HEAD")).unwrap();
    let snap_bytes = std::fs::read(dest.join("snapshots").join(head.trim())).unwrap();
    let envelope: SnapshotEnvelope = serde_json::from_slice(&snap_bytes).unwrap();
    assert_eq!(envelope.schema_version, SCHEMA_VERSION);
    assert_eq!(envelope.project_id, ProjectId::new(777));
    assert_eq!(envelope.project.project_id, ProjectId::new(777));
    assert_eq!(envelope.project.render_policy, Some(alpha.clone()));
    assert_eq!(
        serde_json::to_vec(envelope.project.render_policy.as_ref().unwrap()).unwrap(),
        serde_json::to_vec(&alpha).unwrap()
    );

    let mut expected_project = snap.projection.project().clone();
    expected_project.project_id = ProjectId::new(777);
    assert_eq!(envelope.project, expected_project);
    envelope.project.validate_references().unwrap();

    // Source invariance: the immutable snapshot, live project,
    // revision/history, saved state, and Git-facing receipt invariants
    // are unchanged by the read/copy operation.
    assert_eq!(snap.identity.digest, source_snapshot_digest);
    assert_eq!(controller.live(), &source_before);
    assert_eq!(controller.live_revision(), revision_before);
    assert_eq!(controller.history_states().count(), history_before);
    assert_eq!(controller.saved().cloned(), saved_before);

    let _ = std::fs::remove_dir_all(&parent);
}

// ── VCS-APPLY-11: render_policy field evidence stays fail-closed ──

fn project_meta_view(project: &Project) -> serde_json::Value {
    serde_json::json!({
        "name": project.name.clone(),
        "ppqn": project.ppqn,
        "tempo_map": project.tempo_map.clone(),
    })
}

fn semantic_value_ref<T: serde::Serialize>(entity: &T) -> SemanticValueRef {
    SemanticValueRef {
        digest: ContentDigest::sha256(&serde_json::to_vec(entity).unwrap()),
    }
}

/// Mirrors the deterministic VCS-02 change-ID shape using public value
/// types. This is a synthetic selection fixture: the current diff
/// engine emits no render-policy change, so the test does not claim a
/// product render-policy apply capability.
fn synthetic_change_id(
    key_digest: ContentDigest,
    object: &SemanticObjectRef,
    kind: ChangeKind,
    fields: &[SemanticFieldDiff],
) -> ChangeId {
    let field_key = fields
        .iter()
        .map(|f| f.field.as_str())
        .collect::<Vec<_>>()
        .join(";");
    let material = format!(
        "{}|{}|{}|{}|{}|{}",
        key_digest,
        object.kind as u8,
        object.stable_id,
        kind as u8,
        field_key,
        object.project_id.to_tagged(),
    );
    let digest = ContentDigest::sha256(material.as_bytes()).to_string();
    ChangeId(format!("chg-{}", &digest[7..31]))
}

fn synthetic_render_policy_changeset(
    observed: &ChangeSet,
    before: &ImmutableSnapshot,
    after: &ImmutableSnapshot,
    alpha: &serde_json::Value,
    beta: &serde_json::Value,
) -> (ChangeSet, SemanticChange) {
    let object = SemanticObjectRef {
        project_id: before.identity.project_id,
        kind: ObjectKind::Project,
        stable_id: before.identity.project_id.to_tagged(),
        lineage: None,
    };
    let fields = vec![SemanticFieldDiff {
        field: "render_policy".into(),
        before: alpha.clone(),
        after: beta.clone(),
    }];
    let before_view = project_meta_view(before.projection.project());
    let after_view = project_meta_view(after.projection.project());
    let change = SemanticChange {
        id: synthetic_change_id(
            observed.key.digest(),
            &object,
            ChangeKind::Modified,
            &fields,
        ),
        object,
        kind: ChangeKind::Modified,
        before: Some(semantic_value_ref(&before_view)),
        after: Some(semantic_value_ref(&after_view)),
        affected_range: None,
        evidence: ChangeEvidence { fields },
        dependencies: Vec::new(),
    };

    let mut cs = observed.clone();
    cs.changes.push(change.clone());
    cs.overall = ComparisonEquality::Different;
    cs.completeness = ComparisonCompleteness::Complete;
    cs.summary.total = 1;
    cs.summary.modified = 1;
    cs.summary.unresolved = 0;
    (cs, change)
}

#[test]
fn render_policy_field_evidence_is_fail_closed_unsupported() {
    let (mut controller, before, after, alpha, beta) = render_policy_pair();
    let live_before = controller.live().clone();
    let revision_before = controller.live_revision();
    let history_before = controller.history_states().count();

    // First pin the prerequisite: the real policy-v4 comparison emits
    // no render-policy change for these endpoints.
    let observed = compare(&before, &after);
    assert_eq!(observed.overall, ComparisonEquality::Equal);
    assert_eq!(observed.changes.len(), 0);
    assert_eq!(observed.unresolved.len(), 0);

    let (cs, change) = synthetic_render_policy_changeset(&observed, &before, &after, &alpha, &beta);
    assert_eq!(change.evidence.fields.len(), 1);
    assert_eq!(change.evidence.fields[0].field, "render_policy");

    // The public fingerprint surface also has no render-policy input:
    // before/after project singleton fingerprints are identical here.
    assert_eq!(
        target_fingerprint(controller.live(), std::slice::from_ref(&change.object)).unwrap(),
        target_fingerprint(
            after.projection.project(),
            std::slice::from_ref(&change.object)
        )
        .unwrap()
    );

    let intent = ApplyChangeIntent {
        change_set_id: cs.key.digest(),
        source_snapshot_id: after.identity.digest,
        target_object: change.object.clone(),
        expected_project_revision: controller.live_revision(),
        selected_change_ids: vec![change.id.clone()],
        expected_target_fingerprint: target_fingerprint(
            controller.live(),
            std::slice::from_ref(&change.object),
        )
        .unwrap(),
        approval: ApplyApproval {
            ticket: "user-approved".into(),
        },
    };
    let src = sources_for(&cs, &before, &after);
    let mut journal = InMemoryApplyJournal::new();

    let err = run_apply(&mut controller, &intent, &src, &mut journal).unwrap_err();
    assert_eq!(
        err,
        ApplyError::UnsupportedField {
            kind: ObjectKind::Project,
            field: "render_policy".into(),
        }
    );

    // Fail-closed boundary: no live mutation, no revision or undo
    // entry, and the journal reaches a terminal Failed record rather
    // than staying Pending or becoming Applied.
    assert_eq!(controller.live(), &live_before);
    assert_eq!(controller.live().render_policy(), Some(&alpha));
    assert_eq!(controller.live_revision(), revision_before);
    assert_eq!(controller.history_states().count(), history_before);
    let record = journal.load(&journal_key(&intent)).unwrap().unwrap();
    match record.state {
        ApplyJournalState::Failed { detail } => {
            assert!(detail.contains("render_policy"), "{detail}");
        }
        other => panic!("expected terminal Failed journal record, got {other:?}"),
    }
}
