//! VCSW-RESOLVE-01..06: headless contract and independent state oracles.

#[path = "fixtures/vcs-w04/mod.rs"]
mod fixture;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

use fixture::{
    BASS, DRUMS, MissingAsset, NEW_ASSET, NEW_ID, PresentAsset, add_asset, add_track, base,
    capture, rename_track,
};
use serde_json::json;
use synvelis_project::diff::{ComparisonDomain, ComparisonDomains};
use synvelis_project::merge::{
    ConflictSelection, MergeBudget, MergeConflict, MergeInput, MergePlan, MergePlanSource,
    PinnedMergeInput, ResolutionCandidate, ResolveIntent, ResolveOutcome, ResolveReceipt,
    ResolveServices, ResolveUnsupported, apply_resolution, plan_merge, resolve_merge,
};
use synvelis_project::{
    ApplyJournal, ApplyJournalError, ApplyJournalRecord, ApplyJournalState, ContentDigest,
    CounterIdGenerator, DirectoryApplyJournal, DirectoryBundleStore, FixedSnapshotLocator,
    ImmutableSnapshot, InMemoryApplyJournal, Lane, LaneId, Project, ProjectController,
    ProjectRevision, SnapshotCancel, SnapshotOrigin, TrackId,
};

struct Plans {
    snapshots: [ImmutableSnapshot; 3],
    domains: ComparisonDomains,
    plan: MergePlan,
}

impl Plans {
    fn new(projects: [&Project; 3], domains: &[ComparisonDomain]) -> Self {
        let snapshots = projects.map(|p| capture(p, Some(&PresentAsset)));
        let domains = ComparisonDomains(domains.iter().copied().collect());
        let [base, ours, theirs] = &snapshots;
        let plan = plan_merge(&MergeInput {
            base,
            ours,
            theirs,
            domains: domains.clone(),
            budget: MergeBudget::default(),
        })
        .unwrap();
        Self {
            snapshots,
            domains,
            plan,
        }
    }

    fn input(&self) -> MergeInput<'_> {
        let [base, ours, theirs] = &self.snapshots;
        MergeInput {
            base,
            ours,
            theirs,
            domains: self.domains.clone(),
            budget: MergeBudget::default(),
        }
    }

    fn intent(&self, selection: Option<ConflictSelection>) -> ResolveIntent {
        let plan_digest = self.plan.digest();
        let verified = resolve_merge(self, plan_digest, &SnapshotCancel::new()).unwrap();
        ResolveIntent {
            plan_digest,
            selections: selection.map_or_else(BTreeMap::new, |s| [(0, s)].into()),
            expected_project_revision: ProjectRevision(0),
            expected_target_fingerprint: verified.expected_target_fingerprint().unwrap(),
            approval_ticket: "PRIVATE-APPROVAL".into(),
        }
    }
}

impl MergePlanSource for Plans {
    fn load(&self, _: ContentDigest) -> Option<PinnedMergeInput<'_>> {
        // Deliberately permissive: the production core must verify the requested digest.
        Some(PinnedMergeInput {
            plan: &self.plan,
            input: self.input(),
        })
    }
}

fn writer(project: &Project) -> ProjectController {
    ProjectController::new(
        project.clone(),
        Box::new(CounterIdGenerator::new(project.id_watermark)),
    )
}

fn competing() -> (Project, Project, Project, Plans) {
    let mut base = base();
    add_asset(&mut base);
    let ours = rename_track(&base, DRUMS, "PRIVATE-OURS");
    let theirs = rename_track(&rename_track(&base, DRUMS, "theirs"), BASS, "theirs-bass");
    let plans = Plans::new([&base, &ours, &theirs], &[ComparisonDomain::Arrangement]);
    (base, ours, theirs, plans)
}

fn run(
    controller: &mut ProjectController,
    intent: &ResolveIntent,
    plans: &Plans,
    journal: &mut dyn ApplyJournal,
) -> ResolveReceipt {
    apply_resolution(
        controller,
        intent,
        &ResolveServices {
            plans,
            assets: Some(&PresentAsset),
        },
        journal,
        &SnapshotCancel::new(),
    )
}

#[test]
fn vcsw_resolve_01_choices_unrelated_changes_and_exactly_one_undo() {
    let (_, ours, _, plans) = competing();
    let cases = [
        (ConflictSelection::Base, "drums"),
        (ConflictSelection::Ours, "PRIVATE-OURS"),
        (ConflictSelection::Theirs, "theirs"),
        (
            ConflictSelection::Manual([("name".into(), json!("PRIVATE-MANUAL"))].into()),
            "PRIVATE-MANUAL",
        ),
    ];
    for (choice, expected) in cases {
        let intent = plans.intent(Some(choice));
        let projection = resolve_merge(&plans, intent.plan_digest, &SnapshotCancel::new()).unwrap();
        let conflict = &projection.conflicts()[0];
        assert!(matches!(conflict.conflict, MergeConflict::BothModified(_)));
        assert!(
            conflict
                .candidates
                .iter()
                .all(|c| matches!(c, ResolutionCandidate::Present(_)))
        );
        assert_eq!(conflict.manual_fields, ["name"]);
        let fields = projection.preview_fields(0).unwrap();
        assert_eq!(
            fields[0].values,
            [
                Some(json!("drums")),
                Some(json!("PRIVATE-OURS")),
                Some(json!("theirs"))
            ]
        );
        assert!(!format!("{intent:?} {projection:?} {fields:?}").contains("PRIVATE-"));

        // Distinct read-only view consumers observe the same single writer.
        let track_view = |c: &ProjectController| c.live().tracks[&DRUMS].name.clone();
        let asset_view = |c: &ProjectController| c.live().assets[&NEW_ASSET].clone();
        let mut controller = writer(&ours);
        let asset_before = asset_view(&controller);
        let receipt = run(
            &mut controller,
            &intent,
            &plans,
            &mut InMemoryApplyJournal::new(),
        );
        assert_eq!(receipt.outcome, ResolveOutcome::Applied);
        assert_eq!(receipt.before_revision, ProjectRevision(0));
        assert_eq!(receipt.after_revision, ProjectRevision(1));
        let effects = receipt.effects.as_ref().unwrap();
        assert!(effects.live_applied && effects.single_undo_step && !effects.engine_applied);
        assert!(
            !serde_json::to_string(&receipt)
                .unwrap()
                .contains("PRIVATE-")
        );
        assert_eq!(track_view(&controller), expected);
        assert_eq!(asset_view(&controller), asset_before);
        let expected_project =
            rename_track(&rename_track(&ours, DRUMS, expected), BASS, "theirs-bass");
        assert_eq!(controller.live(), &expected_project);
        assert!(controller.undo().unwrap());
        assert_eq!(controller.live(), &ours);
        assert!(!controller.undo().unwrap());
    }
}

#[test]
fn vcsw_resolve_01_preserves_disjoint_edits_to_the_same_entity() {
    let mut ancestor = base();
    let ids = [LaneId::new(10), LaneId::new(11)];
    for id in ids {
        ancestor.lanes.insert(
            id,
            Lane {
                id,
                track_id: DRUMS,
                clip_ids: vec![],
            },
        );
    }
    ancestor.tracks.get_mut(&DRUMS).unwrap().lane_ids = ids.to_vec();
    ancestor.id_watermark = 12;
    let ours = rename_track(&ancestor, DRUMS, "ours");
    let mut theirs = ancestor.clone();
    theirs.tracks.get_mut(&DRUMS).unwrap().lane_ids.reverse();
    let plans = Plans::new(
        [&ancestor, &ours, &theirs],
        &[ComparisonDomain::Arrangement],
    );
    let mut controller = writer(&ours);
    let receipt = run(
        &mut controller,
        &plans.intent(None),
        &plans,
        &mut InMemoryApplyJournal::new(),
    );
    assert_eq!(receipt.outcome, ResolveOutcome::Applied);
    assert_eq!(controller.live(), &rename_track(&theirs, DRUMS, "ours"));
}

#[test]
fn vcsw_resolve_02_revision_expiry_precedes_mutation() {
    let (_, ours, _, plans) = competing();
    let mut controller = writer(&ours);
    let mut intent = plans.intent(Some(ConflictSelection::Theirs));
    intent.expected_project_revision = ProjectRevision(4);
    assert_unchanged(
        &mut controller,
        &intent,
        &plans,
        ResolveOutcome::RevisionConflict,
    );
    intent.expected_project_revision = ProjectRevision(u64::MAX);
    let mut exhausted = ProjectController::new_at_revision(
        ours.clone(),
        intent.expected_project_revision,
        Box::new(CounterIdGenerator::new(ours.id_watermark)),
    );
    assert_unchanged(
        &mut exhausted,
        &intent,
        &plans,
        ResolveOutcome::Failed { rolled_back: true },
    );
}

#[test]
fn vcsw_resolve_03_wrong_fingerprint_and_swapped_endpoints_are_rejected() {
    let (_, ours, _, mut plans) = competing();
    let mut controller = writer(&ours);
    let intent = plans.intent(Some(ConflictSelection::Theirs));
    let mut wrong_fingerprint = intent.clone();
    wrong_fingerprint.expected_target_fingerprint = ContentDigest::sha256(b"wrong");
    assert_unchanged(
        &mut controller,
        &wrong_fingerprint,
        &plans,
        ResolveOutcome::FingerprintMismatch,
    );
    let mut drifted = writer(&rename_track(&ours, DRUMS, "drift-at-the-same-revision"));
    assert_unchanged(
        &mut drifted,
        &intent,
        &plans,
        ResolveOutcome::FingerprintMismatch,
    );
    plans.snapshots.swap(1, 2);
    assert_unchanged(
        &mut controller,
        &intent,
        &plans,
        ResolveOutcome::PlanUnavailable,
    );
    plans.snapshots.swap(1, 2);
    let snapshot = &mut plans.snapshots[2];
    snapshot.origin = SnapshotOrigin::VcsCommitted;
    snapshot.identity.source = SnapshotOrigin::VcsCommitted;
    snapshot.identity.locator = FixedSnapshotLocator::VcsCommitted {
        repository_id: "same-content-different-provenance".into(),
        fixed_revision: "different".into(),
        project_path: "project.json".into(),
    };
    assert_eq!(
        plan_merge(&plans.input()).unwrap().digest(),
        intent.plan_digest
    );
    assert_unchanged(
        &mut controller,
        &intent,
        &plans,
        ResolveOutcome::PlanUnavailable,
    );
}

#[test]
fn vcsw_resolve_04_missing_invalid_and_cancelled_intents_do_not_write() {
    let (_, ours, _, plans) = competing();
    let mut controller = writer(&ours);
    let mut intent = plans.intent(None);
    assert_unchanged(&mut controller, &intent, &plans, ResolveOutcome::Unresolved);
    intent.selections.insert(10, ConflictSelection::Ours);
    assert_unchanged(
        &mut controller,
        &intent,
        &plans,
        ResolveOutcome::InvalidIntent,
    );
    intent.selections = [(0, ConflictSelection::Ours)].into();
    let cancel = SnapshotCancel::new();
    cancel.cancel();
    let receipt = apply_resolution(
        &mut controller,
        &intent,
        &ResolveServices {
            plans: &plans,
            assets: None,
        },
        &mut InMemoryApplyJournal::new(),
        &cancel,
    );
    assert_eq!(receipt.outcome, ResolveOutcome::Cancelled);
    assert_eq!(controller.live(), &ours);
    intent.approval_ticket = "  ".into();
    assert_unchanged(
        &mut controller,
        &intent,
        &plans,
        ResolveOutcome::InvalidIntent,
    );
}

#[test]
fn vcsw_resolve_04_deletion_is_explicit_and_non_deleting_choice_is_valid() {
    let (_, ours, _, _) = competing();
    let mut ancestor = base();
    add_asset(&mut ancestor);
    let mut theirs = rename_track(&ancestor, BASS, "otherwise-applicable");
    theirs.tracks.remove(&DRUMS);
    let plans = Plans::new(
        [&ancestor, &ours, &theirs],
        &[ComparisonDomain::Arrangement],
    );
    let mut controller = writer(&ours);
    let mut intent = plans.intent(Some(ConflictSelection::Theirs));
    let verified = resolve_merge(&plans, intent.plan_digest, &SnapshotCancel::new()).unwrap();
    assert!(matches!(
        verified.conflicts()[0].candidates[2],
        ResolutionCandidate::Absent
    ));
    assert_unchanged(
        &mut controller,
        &intent,
        &plans,
        ResolveOutcome::Unsupported(ResolveUnsupported::Removal),
    );
    intent.selections.insert(0, ConflictSelection::Base);
    assert_eq!(
        run(
            &mut controller,
            &intent,
            &plans,
            &mut InMemoryApplyJournal::new()
        )
        .outcome,
        ResolveOutcome::Applied
    );
    assert_eq!(controller.live().tracks[&DRUMS].name, "drums");
    assert_eq!(controller.live().tracks[&BASS].name, "otherwise-applicable");

    let plans = Plans::new(
        [&ancestor, &ancestor, &theirs],
        &[ComparisonDomain::Arrangement],
    );
    assert_unchanged(
        &mut writer(&ancestor),
        &plans.intent(None),
        &plans,
        ResolveOutcome::Unsupported(ResolveUnsupported::Removal),
    );
}

#[test]
fn vcsw_resolve_04_unverifiable_conflict_cannot_be_overridden() {
    let ancestor = base();
    let mut ours = ancestor.clone();
    let mut theirs = ancestor.clone();
    for (project, name) in [(&mut ours, "new-ours"), (&mut theirs, "new-theirs")] {
        add_track(project, TrackId::new(NEW_ID), name);
    }
    let plans = Plans::new(
        [&ancestor, &ours, &theirs],
        &[ComparisonDomain::Arrangement],
    );
    let digest = plan_merge(&plans.input()).unwrap().digest();
    let verified = resolve_merge(&plans, digest, &SnapshotCancel::new()).unwrap();
    assert!(matches!(
        verified.conflicts()[0].conflict,
        MergeConflict::AmbiguousIdentity(_)
    ));
    let intent = plans.intent(Some(ConflictSelection::Ours));
    assert_unchanged(
        &mut writer(&ours),
        &intent,
        &plans,
        ResolveOutcome::Unsupported(ResolveUnsupported::Unverifiable),
    );
}

#[test]
fn vcsw_resolve_05_noop_is_journaled_without_advancing_revision_or_undo() {
    let ancestor = base();
    let ours = rename_track(&ancestor, DRUMS, "ours");
    let theirs = rename_track(&ancestor, DRUMS, "theirs");
    let plans = Plans::new(
        [&ancestor, &ours, &theirs],
        &[ComparisonDomain::Arrangement],
    );
    let intent = plans.intent(Some(ConflictSelection::Ours));
    let mut controller = writer(&ours);
    let mut journal = InMemoryApplyJournal::new();
    let first = run(&mut controller, &intent, &plans, &mut journal);
    assert_eq!(first.outcome, ResolveOutcome::NoChange);
    assert_eq!(first, run(&mut controller, &intent, &plans, &mut journal));
    assert_eq!(controller.live(), &ours);
    assert_eq!(controller.live_revision(), ProjectRevision(0));
    assert!(!controller.undo().unwrap());
}

#[derive(Default)]
struct FaultJournal {
    inner: InMemoryApplyJournal,
    fail_applied_once: bool,
}

impl ApplyJournal for FaultJournal {
    fn load(&mut self, key: &str) -> Result<Option<ApplyJournalRecord>, ApplyJournalError> {
        self.inner.load(key)
    }

    fn store(&mut self, record: ApplyJournalRecord) -> Result<(), ApplyJournalError> {
        if self.fail_applied_once && matches!(record.state, ApplyJournalState::Applied(_)) {
            self.fail_applied_once = false;
            return Err(ApplyJournalError::Io("fault injection".into()));
        }
        self.inner.store(record)
    }
}

#[test]
fn vcsw_resolve_05_ack_gap_and_terminal_record_never_double_apply() {
    let (_, ours, _, plans) = competing();
    let mut controller = writer(&ours);
    let intent = plans.intent(Some(ConflictSelection::Theirs));
    let mut journal = FaultJournal {
        fail_applied_once: true,
        ..FaultJournal::default()
    };
    let pending = run(&mut controller, &intent, &plans, &mut journal);
    assert_eq!(pending.outcome, ResolveOutcome::CommittedPending);
    let key = pending.journal_id.as_deref().unwrap();
    assert!(matches!(
        journal.load(key).unwrap().unwrap().state,
        ApplyJournalState::Pending
    ));
    let recovered = run(&mut controller, &intent, &plans, &mut journal);
    assert_eq!(recovered.outcome, ResolveOutcome::Applied);
    assert_eq!(recovered.before_revision, ProjectRevision(0));
    assert_eq!(recovered.after_revision, ProjectRevision(1));
    assert_eq!(
        recovered,
        run(&mut controller, &intent, &plans, &mut journal)
    );
    assert_eq!(controller.live_revision(), ProjectRevision(1));
    assert!(controller.undo().unwrap());
    assert_eq!(controller.live(), &ours);
    assert!(!controller.undo().unwrap());
    assert_eq!(
        recovered,
        run(&mut controller, &intent, &plans, &mut journal)
    );
    assert_eq!(controller.live(), &ours);
}

#[test]
fn vcsw_resolve_05_pending_can_be_reconciled_on_a_reopened_writer_without_history() {
    let (_, ours, _, plans) = competing();
    let mut controller = writer(&ours);
    let intent = plans.intent(Some(ConflictSelection::Theirs));
    let mut journal = FaultJournal {
        fail_applied_once: true,
        ..FaultJournal::default()
    };
    assert_eq!(
        run(&mut controller, &intent, &plans, &mut journal).outcome,
        ResolveOutcome::CommittedPending
    );
    let mut reopened = ProjectController::new_at_revision(
        controller.live().clone(),
        controller.live_revision(),
        Box::new(CounterIdGenerator::new(controller.live().id_watermark)),
    );
    let receipt = run(&mut reopened, &intent, &plans, &mut journal);
    assert_eq!(receipt.outcome, ResolveOutcome::Applied);
    assert_eq!(receipt.before_revision, ProjectRevision(0));
    assert_eq!(receipt.after_revision, ProjectRevision(1));
    assert_eq!(reopened.live(), controller.live());
    assert!(!reopened.undo().unwrap());
}

#[test]
fn vcsw_resolve_06_bad_manual_value_discards_prior_scratch_write() {
    let mut ancestor = base();
    add_asset(&mut ancestor);
    let ours = rename_track(&ancestor, DRUMS, "ours");
    let mut theirs = rename_track(&ancestor, DRUMS, "theirs");
    theirs.name = "project-write-staged-first".into();
    let plans = Plans::new(
        [&ancestor, &ours, &theirs],
        &[ComparisonDomain::Arrangement, ComparisonDomain::Project],
    );
    let intent = plans.intent(Some(ConflictSelection::Manual(
        [("name".into(), json!(43))].into(),
    )));
    let mut controller = writer(&ours);
    let mut journal = InMemoryApplyJournal::new();
    let receipt = run(&mut controller, &intent, &plans, &mut journal);
    assert_eq!(
        receipt.outcome,
        ResolveOutcome::Failed { rolled_back: true }
    );
    assert_eq!(controller.live(), &ours);
    assert_eq!(controller.live_revision(), ProjectRevision(0));
    assert_eq!(controller.peek_raw_id(), ours.id_watermark);
    assert!(!controller.undo().unwrap());
    let record = journal
        .load(receipt.journal_id.as_deref().unwrap())
        .unwrap()
        .unwrap();
    assert_eq!(
        record.state,
        ApplyJournalState::Failed {
            detail: "rolled-back".into()
        }
    );
}

#[test]
fn vcsw_resolve_06_missing_blob_preflight_keeps_ids_and_live_state() {
    let ours = base();
    let mut theirs = ours.clone();
    add_asset(&mut theirs);
    add_track(&mut theirs, TrackId::new(NEW_ID + 1), "new-track");
    let plans = Plans::new(
        [&ours, &ours, &theirs],
        &[ComparisonDomain::Arrangement, ComparisonDomain::Media],
    );
    let intent = plans.intent(None);
    let mut controller = writer(&ours);
    let mut journal = InMemoryApplyJournal::new();
    let receipt = apply_resolution(
        &mut controller,
        &intent,
        &ResolveServices {
            plans: &plans,
            assets: Some(&MissingAsset),
        },
        &mut journal,
        &SnapshotCancel::new(),
    );
    assert_eq!(
        receipt.outcome,
        ResolveOutcome::Failed { rolled_back: true }
    );
    assert_eq!(controller.live(), &ours);
    assert_eq!(controller.peek_raw_id(), ours.id_watermark);
    assert!(!controller.undo().unwrap());
    let receipt = run(&mut controller, &intent, &plans, &mut journal);
    assert_eq!(receipt.outcome, ResolveOutcome::Applied);
    assert_eq!(controller.live(), &theirs);
    assert!(controller.undo().unwrap());
    assert_eq!(controller.live().assets, ours.assets);
    assert_eq!(controller.live().tracks, ours.tracks);
}

fn assert_unchanged(
    controller: &mut ProjectController,
    intent: &ResolveIntent,
    plans: &Plans,
    outcome: ResolveOutcome,
) {
    let before = controller.live().clone();
    let revision = controller.live_revision();
    let next_id = controller.peek_raw_id();
    let mut journal = InMemoryApplyJournal::new();
    let receipt = run(controller, intent, plans, &mut journal);
    assert_eq!(receipt.outcome, outcome);
    assert_eq!(controller.live(), &before);
    assert_eq!(controller.live_revision(), revision);
    assert_eq!(controller.peek_raw_id(), next_id);
    assert!(!controller.undo().unwrap());
    assert!(
        journal
            .load(receipt.journal_id.as_deref().unwrap_or(""))
            .unwrap()
            .is_none()
    );
}

struct Temp(PathBuf);

impl Temp {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let name = format!(
            "synvelis-w05-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        let path = synvelis_test_support::test_tmp_dir().join(name);
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn git(root: &Path, args: &[&str]) -> Vec<u8> {
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args([
            "-c",
            "user.email=fixture@example.invalid",
            "-c",
            "user.name=Fixture",
            "-c",
            "commit.gpgSign=false",
            "-c",
            "core.hooksPath=.no-hooks",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{:?}: {}",
        args,
        String::from_utf8_lossy(&output.stderr)
    );
    output.stdout
}

#[test]
fn save_reload_two_views_and_untouched_oracle() {
    let temp = Temp::new();
    let git_root = temp.0.join("repository");
    std::fs::create_dir(&git_root).unwrap();
    git(&git_root, &["init"]);
    let tracked = git_root.join("project-marker");
    std::fs::write(&tracked, b"committed").unwrap();
    git(&git_root, &["add", "project-marker"]);
    git(&git_root, &["commit", "-m", "fixture"]);
    std::fs::write(&tracked, b"staged").unwrap();
    git(&git_root, &["add", "project-marker"]);
    std::fs::write(&tracked, b"unstaged").unwrap();
    let git_state = || {
        [
            git(&git_root, &["rev-parse", "HEAD"]),
            std::fs::read(git_root.join(".git/HEAD")).unwrap(),
            std::fs::read(git_root.join(".git/index")).unwrap(),
            std::fs::read(&tracked).unwrap(),
        ]
    };
    let untouched_before = git_state();
    let (_, ours, theirs, plans) = competing();
    let mut store = DirectoryBundleStore::create(temp.0.join("bundle")).unwrap();
    let mut controller = writer(&ours);
    let saved = controller.save(&mut store).unwrap();
    let intent = plans.intent(Some(ConflictSelection::Theirs));
    let journal_dir = temp.0.join("journal");
    let receipt = run(
        &mut controller,
        &intent,
        &plans,
        &mut DirectoryApplyJournal::new(&journal_dir),
    );
    assert_eq!(receipt.outcome, ResolveOutcome::Applied);
    assert!(receipt.git_head_untouched);
    assert_eq!(controller.saved(), Some(&saved));
    let mut reloaded = writer(&ours);
    reloaded.load(&store).unwrap();
    assert_eq!(reloaded.live(), &ours);
    assert_eq!(reloaded.saved(), Some(&saved));
    assert_eq!(untouched_before, git_state());
    assert_eq!(controller.live().assets, ours.assets);
    assert_eq!(controller.live(), &theirs);
    let view_a = |c: &ProjectController| c.live().tracks[&DRUMS].name.clone();
    let view_b = |c: &ProjectController| (c.live_revision(), c.live().tracks[&DRUMS].clone());
    assert_eq!(view_a(&controller), view_b(&controller).1.name);
    assert_eq!(view_b(&controller).0, ProjectRevision(1));
    assert_eq!(
        receipt,
        run(
            &mut controller,
            &intent,
            &plans,
            &mut DirectoryApplyJournal::new(&journal_dir)
        )
    );
    controller.save(&mut store).unwrap();
    reloaded.load(&store).unwrap();
    assert_eq!(reloaded.live(), &theirs);
    assert_eq!(untouched_before, git_state());
}
