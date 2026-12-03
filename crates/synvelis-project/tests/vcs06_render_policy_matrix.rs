//! VCS-06 (issue #97): render-policy fixture rows — schema v15
//! `Project::render_policy` (synvelis#518). The value is opaque JSON
//! in this crate: `synvelis-project` cannot depend on the render
//! crate, so these fixtures never interpret keys, defaults, or render
//! outcomes.
//!
//! diff rows は typed-change coverage を pin する。policy v5 の
//! `ProjectMetaAdapter` は `render_policy` を Project singleton 内の
//! presence-aware opaque exact leaf として比較し、render-policy-only
//! 差分を deterministic な `Modified` change として報告する。restore
//! row は verbatim persistence を測定し、apply rows は real emitted
//! change に対する safe-apply capability、presence branches、journal
//! replay、undo/redo、fail-closed rejection boundaries を測定する。
//!
//! Same headless contract as the other `vcs06_*` matrices: real
//! GUI/plugin/render/provider/consumer lanes remain `NotRun`
//! (see `evidence/reports/vcs-06-fixture-matrix-ledger.md`).

use std::collections::BTreeMap;
use std::path::PathBuf;

use synvelis_project::apply::{
    ApplyApproval, ApplyChangeIntent, ApplyError, ApplyJournal, ApplyJournalState, ApplyOutcome,
    ApplySources, ChangeSetSource, InMemoryApplyJournal, ResolvedChangeSet, apply_selected,
    target_fingerprint,
};
use synvelis_project::controller::{ProjectController, ProjectRevision};
use synvelis_project::diff::{
    ChangeKind, ChangeSet, ComparisonCompleteness, ComparisonDomain, ComparisonEquality,
    ComparisonSpec, DIFF_POLICY_VERSION, ObjectKind, SemanticChange, SemanticObjectRef,
    compare_snapshots,
};
use synvelis_project::id::{CounterIdGenerator, ProjectId, TrackId};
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

fn controller_with_optional_policy(policy: Option<serde_json::Value>) -> ProjectController {
    let mut project = Project::new(ProjectId::new(1), "render-policy-fixture");
    project.render_policy = policy;
    ProjectController::new(project, Box::new(CounterIdGenerator::new(1)))
}

fn controller_with_policy(policy: serde_json::Value) -> ProjectController {
    controller_with_optional_policy(Some(policy))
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

fn render_policy_transition_pair(
    before_policy: Option<serde_json::Value>,
    after_policy: Option<serde_json::Value>,
) -> (ProjectController, ImmutableSnapshot, ImmutableSnapshot) {
    let controller = controller_with_optional_policy(before_policy);
    let before = snap_live(&controller);

    // Start from the canonical before projection so schema/envelope
    // bookkeeping such as id_watermark is identical; the authored
    // delta is exactly `render_policy`.
    let mut after_project = before.projection.project().clone();
    after_project.render_policy = after_policy;
    assert_same_except_render_policy(before.projection.project(), &after_project);
    let after = snap_project(&after_project);

    (controller, before, after)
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
    let (controller, before, after) =
        render_policy_transition_pair(Some(alpha.clone()), Some(beta.clone()));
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

fn intent_for(
    c: &ProjectController,
    cs: &ChangeSet,
    after: &ImmutableSnapshot,
    change: &SemanticChange,
) -> ApplyChangeIntent {
    let fingerprint = target_fingerprint(c.live(), std::slice::from_ref(&change.object)).unwrap();
    ApplyChangeIntent {
        change_set_id: cs.key.digest(),
        source_snapshot_id: after.identity.digest,
        target_object: change.object.clone(),
        expected_project_revision: c.live_revision(),
        selected_change_ids: vec![change.id.clone()],
        expected_target_fingerprint: fingerprint,
        approval: ApplyApproval {
            ticket: "user-approved".into(),
        },
    }
}

fn single_render_policy_apply_change(cs: &ChangeSet) -> &SemanticChange {
    assert_eq!(cs.changes.len(), 1);
    let change = &cs.changes[0];
    assert_eq!(change.object.kind, ObjectKind::Project);
    assert_eq!(change.kind, ChangeKind::Modified);
    assert_eq!(change.evidence.fields.len(), 1);
    assert_eq!(change.evidence.fields[0].field, "render_policy");
    change
}

// ── VCS-DIFF-12: render_policy typed-change compare coverage ─────

#[test]
fn render_policy_only_difference_is_typed_change() {
    let (controller, before, after, alpha, beta) = render_policy_pair();
    let revision_before = controller.live_revision();
    let history_before = controller.history_states().count();

    assert_eq!(before.identity.schema_version, SCHEMA_VERSION);
    assert_eq!(after.identity.schema_version, SCHEMA_VERSION);
    assert_eq!(SCHEMA_VERSION, 16);
    assert_eq!(DIFF_POLICY_VERSION, 5);
    assert_eq!(before.projection.project().render_policy(), Some(&alpha));
    assert_eq!(after.projection.project().render_policy(), Some(&beta));
    assert_ne!(before.identity.digest, after.identity.digest);

    for (left, right) in [(&before, &after), (&after, &before)] {
        let cs = compare(left, right);
        assert_eq!(cs.comparison.policy_version, DIFF_POLICY_VERSION);
        assert!(cs.comparison.domains.contains(ComparisonDomain::Project));
        assert_eq!(cs.completeness, ComparisonCompleteness::Complete);
        assert_eq!(cs.overall, ComparisonEquality::Different);
        assert_eq!(cs.unresolved.len(), 0);
        assert_eq!(cs.summary.total, 1);
        assert_eq!(cs.summary.modified, 1);

        assert_eq!(cs.changes.len(), 1);
        let change = &cs.changes[0];
        assert_eq!(change.object.kind, ObjectKind::Project);
        assert_eq!(change.kind, ChangeKind::Modified);
        // One opaque exact leaf — never a per-key decomposition into
        // the policy's internal structure.
        assert_eq!(change.evidence.fields.len(), 1);
        assert_eq!(change.evidence.fields[0].field, "render_policy");
        assert!(change.before.is_some());
        assert!(change.after.is_some());
        assert_ne!(change.before.unwrap().digest, change.after.unwrap().digest);

        // Deterministic: repeated comparison is bit-identical.
        assert_eq!(&cs, &compare(left, right));
    }

    // Directional symmetry: both directions encode the same endpoints.
    let ab = compare(&before, &after);
    let ba = compare(&after, &before);
    let ab_field = &ab.changes[0].evidence.fields[0];
    let ba_field = &ba.changes[0].evidence.fields[0];
    assert_eq!(ab_field.before, ba_field.after);
    assert_eq!(ab_field.after, ba_field.before);

    // Read-only oracle: comparison consumed immutable snapshots only.
    assert_eq!(controller.live_revision(), revision_before);
    assert_eq!(controller.history_states().count(), history_before);
    assert_eq!(controller.live().render_policy(), Some(&alpha));
}

#[test]
fn render_policy_aa_equal_is_fast_path() {
    let (_controller, before, _after, _alpha, _beta) = render_policy_pair();
    let same = before.clone();
    assert_eq!(before.identity.digest, same.identity.digest);

    // AA is the existing identical-bytes fast path.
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

// ── VCS-APPLY-11: render_policy safe apply capability ───────────

#[test]
fn render_policy_real_emitted_change_applies_representative_presence_branches() {
    let alpha = render_policy_alpha();
    let beta = render_policy_beta();
    let cases = [
        ("absent-to-present", None, Some(alpha.clone())),
        ("present-to-absent", Some(alpha.clone()), None),
        (
            "present-to-different-present",
            Some(alpha.clone()),
            Some(beta.clone()),
        ),
    ];

    for (label, before_policy, after_policy) in cases {
        let (mut controller, before, after) =
            render_policy_transition_pair(before_policy.clone(), after_policy.clone());
        let revision_before = controller.live_revision();
        let history_before = controller.history_states().count();
        let cs = compare(&before, &after);
        assert_eq!(cs.overall, ComparisonEquality::Different, "{label}");
        assert_eq!(cs.completeness, ComparisonCompleteness::Complete, "{label}");
        assert_eq!(cs.unresolved.len(), 0, "{label}");
        let change = single_render_policy_apply_change(&cs).clone();

        // fingerprint extraction も presence-aware であり、同じ Project
        // singleton が異なる render-policy state を潰さない。
        let live_fp =
            target_fingerprint(controller.live(), std::slice::from_ref(&change.object)).unwrap();
        let after_fp = target_fingerprint(
            after.projection.project(),
            std::slice::from_ref(&change.object),
        )
        .unwrap();
        assert_ne!(live_fp, after_fp, "{label}");

        let intent = intent_for(&controller, &cs, &after, &change);
        let src = sources_for(&cs, &before, &after);
        let mut journal = InMemoryApplyJournal::new();
        let receipt = run_apply(&mut controller, &intent, &src, &mut journal).unwrap();

        assert_eq!(receipt.outcome, ApplyOutcome::Applied, "{label}");
        assert_eq!(
            receipt.applied_change_ids,
            vec![change.id.clone()],
            "{label}"
        );
        assert!(receipt.effects.live_applied, "{label}");
        assert!(receipt.effects.single_undo_step, "{label}");
        assert!(!receipt.effects.engine_applied, "{label}");
        assert_eq!(controller.live().render_policy, after_policy, "{label}");
        assert_eq!(
            controller.live_revision().0,
            revision_before.0 + 1,
            "{label}"
        );
        assert_eq!(
            controller.history_states().count(),
            history_before + 1,
            "{label}"
        );

        // journal replay は記録済み receipt を返し、2 つ目の undo step
        // 追加や再 transplant を行わない。
        let replayed = run_apply(&mut controller, &intent, &src, &mut journal).unwrap();
        assert_eq!(replayed.outcome, ApplyOutcome::Replayed, "{label}");
        assert_eq!(
            controller.history_states().count(),
            history_before + 1,
            "{label}"
        );
        assert_eq!(controller.live().render_policy, after_policy, "{label}");

        // undo はちょうど 1 step で以前の presence state を復元し、
        // redo は transplant 後の state を復元する。
        assert!(controller.undo().unwrap(), "{label}");
        assert_eq!(controller.live().render_policy, before_policy, "{label}");
        assert!(controller.redo().unwrap(), "{label}");
        assert_eq!(controller.live().render_policy, after_policy, "{label}");

        let record = journal.load(&journal_key(&intent)).unwrap().unwrap();
        match record.state {
            ApplyJournalState::Applied(recorded) => {
                assert_eq!(
                    recorded.applied_change_ids,
                    vec![change.id.clone()],
                    "{label}"
                );
            }
            other => panic!("expected terminal Applied journal record for {label}, got {other:?}"),
        }
    }
}

#[test]
fn render_policy_and_name_in_one_emitted_change_apply_atomically() {
    let alpha = render_policy_alpha();
    let beta = render_policy_beta();
    let controller = controller_with_policy(alpha.clone());
    let before = snap_live(&controller);
    let mut after_project = before.projection.project().clone();
    after_project.name = "renamed-render-policy".into();
    after_project.render_policy = Some(beta.clone());
    let after = snap_project(&after_project);
    let cs = compare(&before, &after);
    assert_eq!(cs.changes.len(), 1);
    let change = cs.changes[0].clone();
    assert_eq!(change.object.kind, ObjectKind::Project);
    let fields: std::collections::BTreeSet<&str> = change
        .evidence
        .fields
        .iter()
        .map(|field| field.field.as_str())
        .collect();
    assert_eq!(
        fields,
        std::collections::BTreeSet::from(["name", "render_policy"])
    );

    let mut live = controller;
    let intent = intent_for(&live, &cs, &after, &change);
    let src = sources_for(&cs, &before, &after);
    let mut journal = InMemoryApplyJournal::new();
    let receipt = run_apply(&mut live, &intent, &src, &mut journal).unwrap();

    assert_eq!(receipt.outcome, ApplyOutcome::Applied);
    assert_eq!(live.live().name, "renamed-render-policy");
    assert_eq!(live.live().render_policy(), Some(&beta));
    assert!(live.undo().unwrap());
    assert_eq!(live.live().name, "render-policy-fixture");
    assert_eq!(live.live().render_policy(), Some(&alpha));
}

#[test]
fn render_policy_stale_target_fingerprint_fails_closed() {
    let (controller, before, after, _alpha, beta) = render_policy_pair();
    let cs = compare(&before, &after);
    let change = single_render_policy_apply_change(&cs).clone();
    let intent = intent_for(&controller, &cs, &after, &change);
    let src = sources_for(&cs, &before, &after);

    let mut gamma = beta.clone();
    gamma["label"] = serde_json::json!("gamma");
    let mut stale_live = controller_with_policy(gamma.clone());
    let revision_before = stale_live.live_revision();
    let mut journal = InMemoryApplyJournal::new();
    let err = run_apply(&mut stale_live, &intent, &src, &mut journal).unwrap_err();

    assert!(
        matches!(err, ApplyError::FingerprintMismatch { .. }),
        "expected fingerprint mismatch, got {err:?}"
    );
    assert_eq!(stale_live.live().render_policy(), Some(&gamma));
    assert_eq!(stale_live.live_revision(), revision_before);
    let record = journal.load(&journal_key(&intent)).unwrap().unwrap();
    assert!(
        matches!(record.state, ApplyJournalState::Failed { .. }),
        "expected terminal Failed journal record"
    );
}

#[test]
fn render_policy_apply_with_missing_contextual_target_fails_closed() {
    let (mut controller, before, after, alpha, _beta) = render_policy_pair();
    let cs = compare(&before, &after);
    let change = single_render_policy_apply_change(&cs).clone();
    let mut intent = intent_for(&controller, &cs, &after, &change);
    let ghost = SemanticObjectRef {
        project_id: ProjectId::new(1),
        kind: ObjectKind::Track,
        stable_id: TrackId::new(0x0808).to_tagged(),
        lineage: None,
    };
    intent.target_object = ghost.clone();
    intent.expected_target_fingerprint =
        target_fingerprint(controller.live(), &[change.object.clone(), ghost.clone()]).unwrap();
    let src = sources_for(&cs, &before, &after);
    let mut journal = InMemoryApplyJournal::new();
    let revision_before = controller.live_revision();

    let err = run_apply(&mut controller, &intent, &src, &mut journal).unwrap_err();
    assert_eq!(err, ApplyError::TargetMissing { object: ghost });
    assert_eq!(controller.live().render_policy(), Some(&alpha));
    assert_eq!(controller.live_revision(), revision_before);
}

#[test]
fn render_policy_nested_shape_is_rejected_without_partial_apply() {
    let (mut controller, before, after, alpha, _beta) = render_policy_pair();
    let mut cs = compare(&before, &after);
    cs.changes[0].evidence.fields[0].field = "render_policy.render.tail".into();
    let change = cs.changes[0].clone();
    let intent = intent_for(&controller, &cs, &after, &change);
    let src = sources_for(&cs, &before, &after);
    let mut journal = InMemoryApplyJournal::new();
    let revision_before = controller.live_revision();

    let err = run_apply(&mut controller, &intent, &src, &mut journal).unwrap_err();
    assert_eq!(
        err,
        ApplyError::UnsupportedField {
            kind: ObjectKind::Project,
            field: "render_policy.render.tail".into(),
        }
    );
    assert_eq!(controller.live().render_policy(), Some(&alpha));
    assert_eq!(controller.live_revision(), revision_before);
}

#[test]
fn render_policy_mixed_with_non_whitelisted_project_field_rejects_without_partial_apply() {
    let alpha = render_policy_alpha();
    let beta = render_policy_beta();
    let mut controller = controller_with_policy(alpha.clone());
    let before = snap_live(&controller);
    let mut after_project = before.projection.project().clone();
    after_project.render_policy = Some(beta);
    after_project.ppqn.0 = 480;
    after_project.tempo_map.ppqn = 480;
    let after = snap_project(&after_project);
    let cs = compare(&before, &after);
    assert_eq!(cs.changes.len(), 1);
    let change = cs.changes[0].clone();
    assert_eq!(change.object.kind, ObjectKind::Project);
    assert!(
        change
            .evidence
            .fields
            .iter()
            .any(|field| field.field == "render_policy")
    );
    assert!(
        change
            .evidence
            .fields
            .iter()
            .any(|field| field.field != "render_policy")
    );

    let intent = intent_for(&controller, &cs, &after, &change);
    let src = sources_for(&cs, &before, &after);
    let mut journal = InMemoryApplyJournal::new();
    let revision_before = controller.live_revision();
    let err = run_apply(&mut controller, &intent, &src, &mut journal).unwrap_err();

    assert!(
        matches!(err, ApplyError::UnsupportedField { .. }),
        "expected unsupported field rejection, got {err:?}"
    );
    assert_eq!(controller.live().render_policy(), Some(&alpha));
    assert_eq!(controller.live().ppqn.0, 960);
    assert_eq!(controller.live_revision(), revision_before);
}
