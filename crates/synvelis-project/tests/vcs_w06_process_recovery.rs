//! 実プロセス終了後の Pending journal と保存済み Project の再照合。

#[path = "fixtures/vcs-w06/mod.rs"]
mod fixture;

use std::fs;
use std::path::Path;
use std::process::{Child, Command};
use std::thread;
use std::time::{Duration, Instant};

use fixture::{PinnedPlan, Temp, capture, trio, writer};
use synvelis_project::diff::ComparisonDomain::Arrangement;
use synvelis_project::merge::{
    ConflictSelection, ResolveOutcome, ResolveServices, apply_resolution,
};
use synvelis_project::{
    ApplyJournal, ApplyJournalError, ApplyJournalRecord, ApplyJournalState, ContentDigest,
    DirectoryApplyJournal, DirectoryBundleStore, ProjectRevision, ProjectStore, SnapshotCancel,
};

const CHILD_ROOT: &str = "SYNVELIS_W06_RECOVERY_ROOT";
const CHILD_PHASE: &str = "SYNVELIS_W06_RECOVERY_PHASE";

struct Boundary {
    disk: DirectoryApplyJournal,
    root: std::path::PathBuf,
    before_apply: bool,
}

fn hold(root: &Path) -> ! {
    fs::write(root.join("ready"), b"pending").unwrap();
    loop {
        thread::sleep(Duration::from_millis(10));
    }
}

impl ApplyJournal for Boundary {
    fn load(&mut self, key: &str) -> Result<Option<ApplyJournalRecord>, ApplyJournalError> {
        self.disk.load(key)
    }

    fn store(&mut self, record: ApplyJournalRecord) -> Result<(), ApplyJournalError> {
        if matches!(record.state, ApplyJournalState::Pending) {
            self.disk.store(record)?;
            if self.before_apply {
                hold(&self.root);
            }
            Ok(())
        } else {
            Err(ApplyJournalError::Io(
                "test-only terminal store fault".into(),
            ))
        }
    }
}

struct KillOnDrop(Child);

impl Drop for KillOnDrop {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn journal_bytes(root: &Path) -> Vec<u8> {
    let paths: Vec<_> = fs::read_dir(root.join("journal"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    assert_eq!(paths.len(), 1);
    fs::read(&paths[0]).unwrap()
}

fn bundle_bytes(root: &Path) -> Vec<(std::path::PathBuf, Vec<u8>)> {
    let mut paths = vec![root.join("bundle/HEAD")];
    paths.extend(
        fs::read_dir(root.join("bundle/snapshots"))
            .unwrap()
            .map(|entry| entry.unwrap().path()),
    );
    paths.sort();
    paths
        .into_iter()
        .map(|path| {
            let bytes = fs::read(&path).unwrap();
            (path, bytes)
        })
        .collect()
}

fn run_child(root: &Path, before_apply: bool) -> ! {
    let [base, ours, theirs] = trio();
    let plans = PinnedPlan::new([&base, &ours, &theirs].map(capture), &[Arrangement]);
    let intent = plans.intent(ConflictSelection::Theirs).unwrap();
    let mut controller = writer(&ours);
    let mut bundle = DirectoryBundleStore::create(root.join("bundle")).unwrap();
    controller.save(&mut bundle).unwrap();
    let receipt = apply_resolution(
        &mut controller,
        &intent,
        &ResolveServices {
            plans: &plans,
            assets: None,
        },
        &mut Boundary {
            disk: DirectoryApplyJournal::new(root.join("journal")),
            root: root.into(),
            before_apply,
        },
        &SnapshotCancel::new(),
    );
    assert!(!before_apply, "Pending 永続化境界を通過してはいけない");
    assert_eq!(receipt.outcome, ResolveOutcome::CommittedPending);
    assert_eq!(controller.live(), &theirs);
    controller.save(&mut bundle).unwrap();
    hold(root)
}

fn kill_at_boundary(root: &Path, before_apply: bool) -> Vec<u8> {
    let mut child = KillOnDrop(
        Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "vcsw_fault_04_apply_process_kill_recovers_saved_pre_and_postimage",
                "--nocapture",
            ])
            .env(CHILD_ROOT, root)
            .env(CHILD_PHASE, if before_apply { "pre" } else { "post" })
            .spawn()
            .unwrap(),
    );
    let deadline = Instant::now() + Duration::from_secs(30);
    while !root.join("ready").exists() {
        assert!(
            child.0.try_wait().unwrap().is_none(),
            "child が境界前に終了した"
        );
        assert!(Instant::now() < deadline, "child が境界に到達しない");
        thread::sleep(Duration::from_millis(10));
    }
    let pending = journal_bytes(root);
    let raw: serde_json::Value = serde_json::from_slice(&pending).unwrap();
    assert_eq!(raw["state"]["state"], "pending");
    assert!(child.0.try_wait().unwrap().is_none());
    child.0.kill().unwrap();
    assert!(!child.0.wait().unwrap().success());
    pending
}

#[test]
fn vcsw_fault_04_apply_process_kill_recovers_saved_pre_and_postimage() {
    if let Some(root) = std::env::var_os(CHILD_ROOT) {
        run_child(
            Path::new(&root),
            std::env::var(CHILD_PHASE).unwrap() == "pre",
        );
    }
    for before_apply in [true, false] {
        let temp = Temp::new();
        let pending = kill_at_boundary(&temp.0, before_apply);
        let saved_bytes = bundle_bytes(&temp.0);
        let saved_revision = u64::from(!before_apply);
        let raw: serde_json::Value = serde_json::from_slice(
            &fs::read(
                temp.0
                    .join(format!("bundle/snapshots/r{saved_revision}.json")),
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(raw["revision"], saved_revision);
        assert_eq!(
            raw["project"]["tracks"]["track-00000000000000000000000000000001"]["name"],
            if before_apply {
                "local lead"
            } else {
                "remote lead"
            }
        );

        let [base, ours, theirs] = trio();
        let plans = PinnedPlan::new([&base, &ours, &theirs].map(capture), &[Arrangement]);
        let intent = plans.intent(ConflictSelection::Theirs).unwrap();
        let services = ResolveServices {
            plans: &plans,
            assets: None,
        };
        let bundle = DirectoryBundleStore::create(temp.0.join("bundle")).unwrap();
        let bundle_head = bundle.head().unwrap();
        let mut reopened = writer(&ours);
        reopened.load(&bundle).unwrap();
        let expected = if before_apply { &ours } else { &theirs };
        let revision = ProjectRevision(u64::from(!before_apply));
        assert_eq!(reopened.live(), expected);
        assert_eq!(reopened.live_revision(), revision);
        assert_eq!(reopened.history_states().count(), 0);
        let ids = reopened.peek_raw_id();
        let mut disk = DirectoryApplyJournal::new(temp.0.join("journal"));
        let recovered = apply_resolution(
            &mut reopened,
            &intent,
            &services,
            &mut disk,
            &SnapshotCancel::new(),
        );
        assert_eq!(
            recovered.outcome,
            if before_apply {
                ResolveOutcome::Failed { rolled_back: true }
            } else {
                ResolveOutcome::Applied
            }
        );
        let terminal = journal_bytes(&temp.0);
        let raw: serde_json::Value = serde_json::from_slice(&terminal).unwrap();
        assert_eq!(
            raw["state"]["state"],
            if before_apply { "failed" } else { "applied" }
        );
        assert_ne!(terminal, pending);
        for _ in 0..2 {
            assert_eq!(
                apply_resolution(
                    &mut reopened,
                    &intent,
                    &services,
                    &mut disk,
                    &SnapshotCancel::new()
                ),
                recovered
            );
            assert_eq!(journal_bytes(&temp.0), terminal);
            assert_eq!(reopened.live(), expected);
            assert_eq!(reopened.live_revision(), revision);
            assert_eq!(reopened.peek_raw_id(), ids);
            assert_eq!(bundle.head().unwrap(), bundle_head);
            assert_eq!(bundle_bytes(&temp.0), saved_bytes);
            assert!(!reopened.undo().unwrap());
        }
        println!(
            "VCSW-FAULT-04-process before_apply={before_apply} killed=true pending={} terminal={} revision={} replay=2 undo=0",
            ContentDigest::sha256(&pending),
            ContentDigest::sha256(&terminal),
            revision.0
        );
    }
}
