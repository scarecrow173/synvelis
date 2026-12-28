//! The same real retirement receipts as the same-ID Directory Backup tests.
use super::retirement_fixture::{RetiredFixture, SESSION, Temp, assert_retired_replay_refused};
use super::*;
use synvelis_project::store::recording_reservations::{
    RECORDING_RETIREMENTS_SIDECAR, RecordingRetirementLedger,
};

fn select(f: &mut Fixture, selected: &RetiredFixture) {
    f.service
        .borrow_mut()
        .app_mut()
        .project_open(selected.source.to_str().unwrap())
        .unwrap();
    assert_eq!(
        selected.reopen(&selected.source).live(),
        selected.owner.live()
    );
    let scope = call(f, "syn.project.save_as.status", json!({})).unwrap();
    assert_eq!(scope["identity_migration_required"], true);
    assert_eq!(scope["candidate_available"], false);
}

#[test]
fn save_as_reissues_negative_claims_only_under_the_new_identity() {
    let root = Temp::new();
    let selected = RetiredFixture::new(&root.0, "old", ProjectId::new(45), 3);
    let mut f = Fixture::new(false);
    select(&mut f, &selected);
    let before = files(&selected.source);
    let dest = root.0.join("new");
    let source_scope = wire::request(&mut f.rt, &dest);
    let error = call(&mut f, "syn.project.save_as.begin", source_scope.clone()).unwrap_err();
    assert_eq!(error.message, "unsupported-retirement-profile");
    assert!(!dest.exists());
    let job = wire::begin_migration(&mut f.rt, &dest);
    let verified = wait_state(&mut f, job, "verified-copy");
    assert_eq!(verified["switched"], false);
    assert_eq!(verified["migrated_retirements"], 1);
    assert_eq!(verified["retired_id_floor"], selected.floor.to_string());
    assert_eq!(verified["recording_stage_copied"], false);
    assert_eq!(wire::request(&mut f.rt, &dest), source_scope);
    assert_eq!(files(&selected.source), before);
    let target_id = serde_json::from_value(verified["project_id"].clone()).unwrap();
    assert_ne!(target_id, selected.id);
    let bytes = fs::read(dest.join(RECORDING_RETIREMENTS_SIDECAR)).unwrap();
    assert!(RecordingRetirementLedger::from_bytes(&bytes, selected.id).is_err());
    let ledger = RecordingRetirementLedger::from_bytes(&bytes, target_id).unwrap();
    assert_eq!(ledger.entries(), std::slice::from_ref(&selected.retired));
    assert_eq!(ledger.allocator_floor(), selected.floor);
    call(&mut f, "syn.project.save_as.adopt", json!({"job":job})).unwrap();
    wait_state(&mut f, job, "switched");
    assert_ne!(
        wire::request(&mut f.rt, &dest)["owner_epoch"],
        source_scope["owner_epoch"]
    );
    for reload in [false, true] {
        let mut service = f.service.borrow_mut();
        if reload {
            service
                .app_mut()
                .project_open(dest.to_str().unwrap())
                .unwrap();
        }
        let controller = service
            .app_mut()
            .workspace_mut()
            .session_mut()
            .controller_mut();
        assert_eq!(controller.live().project_id, target_id);
        assert!(controller.history_states().next().is_none());
        assert!(controller.peek_raw_id() >= selected.floor);
        assert!(controller.recording_reservation_retired(SESSION, selected.retired.content_hash()));
        assert_retired_replay_refused(
            controller,
            selected.retired.reserved_ids()[0],
            selected.floor,
        );
    }
    selected.assert_original_bytes();
    assert_eq!(files(&selected.source), before);
}

#[test]
fn save_as_rejects_a_changed_same_head_ledger_or_a_missing_migration_before_switch() {
    for change_source in [true, false] {
        let root = Temp::new();
        let selected = RetiredFixture::new(&root.0, "selected", ProjectId::new(9), 5);
        let other = RetiredFixture::new(&root.0, "other", selected.id, 2);
        assert_eq!(selected.head_bytes, other.head_bytes);
        assert_eq!(selected.snapshot_bytes, other.snapshot_bytes);
        let mut f = Fixture::new(false);
        select(&mut f, &selected);
        let before = f.service.borrow().app().project_info();
        let dest = root.0.join("new");
        let job = wire::begin_migration(&mut f.rt, &dest);
        wait_state(&mut f, job, "verified-copy");
        if change_source {
            fs::write(
                selected.source.join(RECORDING_RETIREMENTS_SIDECAR),
                other.ledger_bytes,
            )
            .unwrap();
        } else {
            fs::remove_file(dest.join(RECORDING_RETIREMENTS_SIDECAR)).unwrap();
        }
        let observed = files(&selected.source);
        call(&mut f, "syn.project.save_as.adopt", json!({"job":job})).unwrap();
        let rejected = wait_state(&mut f, job, "not-switched");
        assert_eq!(rejected["switched"], false);
        assert_eq!(f.service.borrow().app().project_info(), before);
        assert_eq!(files(&selected.source), observed);
    }
}
