//! VCS-W06 `VCSW-FAULT-04-TORN`: Apply journal / bundle store の中断
//! publish・torn write に対する fail-closed 回復を検証する。
//!
//! `ruviform-io-file` の staged publish は `<name>.rvf-tmp-<token>`
//! sibling への書き込み後に atomic rename で公開するため、中断が残し
//! 得るディスク状態は temp leftover・torn final record・orphan
//! snapshot の三形態に限られる。本 test はそれらを直接植えて、
//! journal record の load/store 契約と bundle の HEAD/snapshot 読み
//! 書き契約に対する独立 oracle を検査する。真の電源断（dirty page
//! 喪失）は対象外であり、process kill 境界は `vcs_w06_process_recovery`
//! が担当する。

#[path = "fixtures/vcs-w06/mod.rs"]
mod fixture;

use std::fs;
use std::path::{Path, PathBuf};

use fixture::{PinnedPlan, Temp, capture, trio, writer};
use synvelis_project::diff::ComparisonDomain::Arrangement;
use synvelis_project::merge::{
    ConflictSelection, ResolveIntent, ResolveOutcome, ResolveServices, apply_resolution,
};
use synvelis_project::{
    ApplyJournal, ApplyJournalError, ApplyJournalRecord, ApplyJournalState, ContentDigest,
    DirectoryApplyJournal, DirectoryBundleStore, Project, ProjectController, ProjectRevision,
    ProjectStore, SCHEMA_VERSION, SnapshotCancel, SnapshotEnvelope, head_revision, snapshot_name,
};

/// load/store を常に拒否する journal。mutation なしで intent の
/// deterministic key を `receipt.journal_id` から取得するためだけに使う。
struct UnavailableJournal;

impl ApplyJournal for UnavailableJournal {
    fn load(&mut self, _: &str) -> Result<Option<ApplyJournalRecord>, ApplyJournalError> {
        Err(ApplyJournalError::Io("journal unavailable".into()))
    }

    fn store(&mut self, _: ApplyJournalRecord) -> Result<(), ApplyJournalError> {
        Err(ApplyJournalError::Io("journal unavailable".into()))
    }
}

fn services(plans: &PinnedPlan) -> ResolveServices<'_> {
    ResolveServices {
        plans,
        assets: None,
    }
}

/// `UnavailableJournal` 経由で intent の journal key を取得する。
/// load が最初に失敗するため Live/revision は一切変わらない。
fn journal_key(
    controller: &mut ProjectController,
    plans: &PinnedPlan,
    intent: &ResolveIntent,
) -> String {
    let receipt = apply_resolution(
        controller,
        intent,
        &services(plans),
        &mut UnavailableJournal,
        &SnapshotCancel::new(),
    );
    assert_eq!(receipt.outcome, ResolveOutcome::JournalUnavailable);
    assert_eq!(controller.live_revision(), ProjectRevision(0));
    receipt
        .journal_id
        .expect("intent must produce a journal key")
}

fn record_path(journal_dir: &Path, key: &str) -> PathBuf {
    journal_dir.join(format!("{key}.json"))
}

/// unconditional `ProjectStore::save` で revision `revision` の
/// snapshot を publish し、HEAD を進める。torn な旧 snapshot を残した
/// まま前方へ進める回復経路を検査するために使う。
fn save_forward(bundle: &mut DirectoryBundleStore, project: &Project, revision: u64) -> String {
    let envelope = SnapshotEnvelope {
        schema_version: SCHEMA_VERSION,
        project_id: project.project_id,
        revision: ProjectRevision(revision),
        project: project.clone(),
    };
    let bytes = serde_json::to_vec(&envelope).unwrap();
    bundle
        .save(
            &project.project_id.to_tagged(),
            ProjectRevision(revision),
            &bytes,
        )
        .unwrap()
}

#[test]
fn vcsw_fault_04_torn_journal_staged_temp_is_inert() {
    let temp = Temp::new();
    let journal_dir = temp.0.join("journal");
    let [base, ours, theirs] = trio();
    let plans = PinnedPlan::new([&base, &ours, &theirs].map(capture), &[Arrangement]);
    let intent = plans.intent(ConflictSelection::Theirs).unwrap();
    let mut controller = writer(&ours);
    let key = journal_key(&mut controller, &plans, &intent);
    assert_eq!(controller.live(), &ours);

    // Pending publish 中断の残滓: `<key>.json` は未公開で、
    // staged temp sibling だけが残る。
    fs::create_dir_all(&journal_dir).unwrap();
    let leftover = journal_dir.join(format!("{key}.json.rvf-tmp-0123456789abcdef"));
    fs::write(&leftover, b"{\"key\":\"resolve-").unwrap();

    let mut disk = DirectoryApplyJournal::new(&journal_dir);
    assert!(disk.load(&key).unwrap().is_none());

    let receipt = apply_resolution(
        &mut controller,
        &intent,
        &services(&plans),
        &mut disk,
        &SnapshotCancel::new(),
    );
    assert_eq!(receipt.outcome, ResolveOutcome::Applied);
    assert_eq!(receipt.journal_id.as_deref(), Some(key.as_str()));
    assert_eq!(controller.live(), &theirs);
    assert_eq!(controller.live_revision(), ProjectRevision(1));

    // terminal record は通常どおり publish され、leftover は
    // 読み取り対象外のまま残る（自動削除はしない）。
    let record: ApplyJournalRecord =
        serde_json::from_slice(&fs::read(record_path(&journal_dir, &key)).unwrap()).unwrap();
    assert!(matches!(record.state, ApplyJournalState::Applied(_)));
    assert!(leftover.exists());

    // replay は記録済み receipt を返し、二重適用しない。
    let replayed = apply_resolution(
        &mut controller,
        &intent,
        &services(&plans),
        &mut disk,
        &SnapshotCancel::new(),
    );
    assert_eq!(replayed, receipt);
    assert_eq!(controller.live_revision(), ProjectRevision(1));
    assert!(controller.undo().unwrap());
    assert_eq!(controller.live(), &ours);
    assert_eq!(controller.live_revision(), ProjectRevision(2));

    println!(
        "VCSW-FAULT-04-TORN-JOURNAL-TEMP leftover=true outcome=Applied revision=1 replay=1 undo=1->2"
    );
}

#[test]
fn vcsw_fault_04_torn_journal_record_fails_closed() {
    let temp = Temp::new();
    let journal_dir = temp.0.join("journal");
    let [base, ours, theirs] = trio();
    let plans = PinnedPlan::new([&base, &ours, &theirs].map(capture), &[Arrangement]);
    let intent = plans.intent(ConflictSelection::Theirs).unwrap();
    let mut controller = writer(&ours);
    let key = journal_key(&mut controller, &plans, &intent);
    fs::create_dir_all(&journal_dir).unwrap();

    // torn final record: serialize 済み record の途中で切れた bytes。
    // parse 不能な record は「試行の有無を証明できない」ため、
    // load は Io error、apply は JournalUnavailable で fail-closed。
    let foreign = ApplyJournalRecord {
        key: key.clone(),
        intent_digest: ContentDigest::sha256(b"torn"),
        state: ApplyJournalState::Pending,
    };
    let full = serde_json::to_vec(&foreign).unwrap();
    let torn = full[..full.len() / 2].to_vec();
    let path = record_path(&journal_dir, &key);
    fs::write(&path, &torn).unwrap();

    let ids = controller.peek_raw_id();
    let mut disk = DirectoryApplyJournal::new(&journal_dir);
    assert!(matches!(disk.load(&key), Err(ApplyJournalError::Io(_))));

    for _ in 0..2 {
        let receipt = apply_resolution(
            &mut controller,
            &intent,
            &services(&plans),
            &mut disk,
            &SnapshotCancel::new(),
        );
        assert_eq!(receipt.outcome, ResolveOutcome::JournalUnavailable);
        assert_eq!(receipt.journal_id.as_deref(), Some(key.as_str()));
        assert!(receipt.effects.as_ref().is_some_and(|effects| {
            !effects.live_applied && !effects.single_undo_step && !effects.engine_applied
        }));
        // torn record は上書きも削除もされず、再試行も同じ拒否に収束する。
        assert_eq!(fs::read(&path).unwrap(), torn);
        assert_eq!(controller.live(), &ours);
        assert_eq!(controller.live_revision(), ProjectRevision(0));
        assert_eq!(controller.peek_raw_id(), ids);
        assert!(!controller.undo().unwrap());
    }

    println!(
        "VCSW-FAULT-04-TORN-JOURNAL-RECORD outcome=JournalUnavailable retries=2 preserved=true"
    );
}

#[test]
fn vcsw_fault_04_foreign_journal_record_is_indeterminate() {
    let temp = Temp::new();
    let journal_dir = temp.0.join("journal");
    let [base, ours, theirs] = trio();
    let plans = PinnedPlan::new([&base, &ours, &theirs].map(capture), &[Arrangement]);
    let intent = plans.intent(ConflictSelection::Theirs).unwrap();
    let mut controller = writer(&ours);
    let key = journal_key(&mut controller, &plans, &intent);
    fs::create_dir_all(&journal_dir).unwrap();

    // parse 可能だが intent digest に対応しない record。key が同じでも
    // 別 intent の試行をこの key の証拠に使えないため Indeterminate。
    let foreign = ApplyJournalRecord {
        key: key.clone(),
        intent_digest: ContentDigest::sha256(b"foreign-intent"),
        state: ApplyJournalState::Pending,
    };
    let bytes = serde_json::to_vec(&foreign).unwrap();
    let path = record_path(&journal_dir, &key);
    fs::write(&path, &bytes).unwrap();

    let ids = controller.peek_raw_id();
    let mut disk = DirectoryApplyJournal::new(&journal_dir);
    for _ in 0..2 {
        let receipt = apply_resolution(
            &mut controller,
            &intent,
            &services(&plans),
            &mut disk,
            &SnapshotCancel::new(),
        );
        assert_eq!(receipt.outcome, ResolveOutcome::JournalIndeterminate);
        assert_eq!(receipt.journal_id.as_deref(), Some(key.as_str()));
        assert!(receipt.effects.is_none());
        assert_eq!(fs::read(&path).unwrap(), bytes);
        assert_eq!(controller.live(), &ours);
        assert_eq!(controller.live_revision(), ProjectRevision(0));
        assert_eq!(controller.peek_raw_id(), ids);
        assert!(!controller.undo().unwrap());
    }

    println!(
        "VCSW-FAULT-04-TORN-JOURNAL-FOREIGN outcome=JournalIndeterminate retries=2 preserved=true"
    );
}

#[test]
fn vcsw_fault_04_torn_bundle_leftovers_are_inert() {
    let temp = Temp::new();
    let bundle_dir = temp.0.join("bundle");
    let mut bundle = DirectoryBundleStore::create(&bundle_dir).unwrap();
    let [_, ours, theirs] = trio();
    let mut controller = writer(&ours);
    let saved = controller.save(&mut bundle).unwrap();
    assert_eq!(saved.revision, ProjectRevision(0));
    assert_eq!(saved.head, snapshot_name(ProjectRevision(0)));

    // 中断 publish の残滓: snapshot/HEAD の temp sibling と、
    // HEAD が指さない orphan snapshot。
    let snap_dir = bundle_dir.join("snapshots");
    let snap_temp = snap_dir.join("r0.json.rvf-tmp-0123456789abcdef");
    let head_temp = bundle_dir.join("HEAD.rvf-tmp-fedcba9876543210");
    let orphan = snap_dir.join("r99.json");
    fs::write(&snap_temp, b"{\"schema_version\":16").unwrap();
    fs::write(&head_temp, b"r0.jso").unwrap();
    fs::write(&orphan, b"unreachable orphan").unwrap();

    // store の読み取りは HEAD が指す snapshot だけを見る。
    assert_eq!(bundle.head().unwrap().as_deref(), Some(saved.head.as_str()));
    assert_eq!(head_revision(&bundle).unwrap(), Some(ProjectRevision(0)));
    assert!(bundle.read_snapshot(&saved.head).is_ok());

    let mut reopened = writer(&ours);
    reopened.load(&bundle).unwrap();
    assert_eq!(reopened.live(), &ours);
    assert_eq!(reopened.live_revision(), ProjectRevision(0));
    assert_eq!(reopened.saved(), Some(&saved));

    // 前方への publish は残滓に影響されない。
    let forward = save_forward(&mut bundle, &theirs, 1);
    assert_eq!(forward, snapshot_name(ProjectRevision(1)));
    assert_eq!(bundle.head().unwrap().as_deref(), Some(forward.as_str()));
    assert_eq!(head_revision(&bundle).unwrap(), Some(ProjectRevision(1)));

    let mut third = writer(&theirs);
    third.load(&bundle).unwrap();
    assert_eq!(third.live(), &theirs);
    assert_eq!(third.live_revision(), ProjectRevision(1));

    // 残滓は自動削除されず、そのまま観測できる。
    assert!(snap_temp.exists() && head_temp.exists() && orphan.exists());
    assert!(bundle.read_snapshot(&saved.head).is_ok());

    println!("VCSW-FAULT-04-TORN-BUNDLE-LEFTOVERS temps=2 orphan=1 head=r1.json revision=1");
}

#[test]
fn vcsw_fault_04_torn_bundle_head_fails_closed() {
    let temp = Temp::new();
    let bundle_dir = temp.0.join("bundle");
    let mut bundle = DirectoryBundleStore::create(&bundle_dir).unwrap();
    let [_, ours, _] = trio();
    let mut controller = writer(&ours);
    let saved = controller.save(&mut bundle).unwrap();

    let mut reopened = writer(&ours);
    reopened.load(&bundle).unwrap();
    assert_eq!(reopened.saved(), Some(&saved));

    // torn HEAD: 公開名が途中で切れた状態を直接植える。
    let head_path = bundle_dir.join("HEAD");
    fs::write(&head_path, b"r0.jso").unwrap();

    // 読み取りは嘘をつかない: head() は torn bytes をそのまま返し、
    // revision 解決と load は fail-closed で拒否する。
    assert_eq!(bundle.head().unwrap().as_deref(), Some("r0.jso"));
    let err = head_revision(&bundle).unwrap_err();
    assert!(err.to_string().contains("non-canonical"), "{err}");

    assert!(reopened.load(&bundle).is_err());
    assert_eq!(reopened.live(), &ours);
    assert_eq!(reopened.live_revision(), ProjectRevision(0));
    assert_eq!(reopened.saved(), Some(&saved));

    // CAS save も Conflict で拒否し、torn HEAD を勝手に修復しない。
    assert!(reopened.save(&mut bundle).is_err());
    assert_eq!(fs::read(&head_path).unwrap(), b"r0.jso");
    assert!(reopened.load(&bundle).is_err());

    println!("VCSW-FAULT-04-TORN-BUNDLE-HEAD load=err save=conflict preserved=true");
}

#[test]
fn vcsw_fault_04_torn_bundle_snapshot_fails_closed() {
    let temp = Temp::new();
    let bundle_dir = temp.0.join("bundle");
    let mut bundle = DirectoryBundleStore::create(&bundle_dir).unwrap();
    let [_, ours, theirs] = trio();
    let mut controller = writer(&ours);
    let saved = controller.save(&mut bundle).unwrap();
    let snap_path = bundle_dir
        .join("snapshots")
        .join(snapshot_name(ProjectRevision(0)));

    let mut reopened = writer(&ours);
    reopened.load(&bundle).unwrap();
    assert_eq!(reopened.saved(), Some(&saved));

    // HEAD が指す snapshot が torn: read は bytes を返すが envelope
    // parse で load は fail-closed、直前の正常 state を保持する。
    let good = fs::read(&snap_path).unwrap();
    let torn = good[..good.len() / 3].to_vec();
    fs::write(&snap_path, &torn).unwrap();

    assert!(reopened.load(&bundle).is_err());
    assert_eq!(reopened.live(), &ours);
    assert_eq!(reopened.live_revision(), ProjectRevision(0));
    assert_eq!(reopened.saved(), Some(&saved));

    // 同名 immutable snapshot への再 save は内容の等価性を証明できず
    // 拒否する。torn bytes と HEAD はそのまま残る。
    assert!(reopened.save(&mut bundle).is_err());
    assert_eq!(fs::read(&snap_path).unwrap(), torn);
    assert_eq!(bundle.head().unwrap().as_deref(), Some(saved.head.as_str()));

    // 前方 revision への publish は新名で回復し、torn snapshot は
    // 参照されない orphan として残る。
    save_forward(&mut bundle, &theirs, 1);
    assert_eq!(head_revision(&bundle).unwrap(), Some(ProjectRevision(1)));
    assert_eq!(fs::read(&snap_path).unwrap(), torn);
    let mut third = writer(&theirs);
    third.load(&bundle).unwrap();
    assert_eq!(third.live(), &theirs);
    assert_eq!(third.live_revision(), ProjectRevision(1));

    println!("VCSW-FAULT-04-TORN-BUNDLE-SNAPSHOT load=err resave=conflict forward=r1.json");
}
