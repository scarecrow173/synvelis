//! New identity native originals retain no old source authority.
use super::*;
use crate::save_as::{begin, wait_state};

fn assert_native_candidate(
    target: &Path,
    source: &Path,
    expected: &synvelis_project::Project,
    originals: &[(&Path, &[u8])],
) {
    // Read the verified candidate independently through the actual store,
    // without prematurely opening the App (which may write its mirror).
    let store = DirectoryBundleStore::open_existing(target).unwrap();
    let head = store.head().unwrap().unwrap();
    let envelope: synvelis_project::SnapshotEnvelope =
        serde_json::from_slice(&store.read_snapshot(&head).unwrap()).unwrap();
    assert_eq!(envelope.project_id, expected.project_id);
    assert_eq!(&envelope.project, expected);
    for (blob, bytes) in originals {
        assert_eq!(
            fs::read(target.join(blob.strip_prefix(source).unwrap()))
                .unwrap()
                .as_slice(),
            *bytes
        );
    }
    assert!(!target.join("staging").exists());
    assert!(!target.join("library-jobs.json").exists());
    assert!(
        !target
            .join("recording-reservation-retirements.json")
            .exists()
    );
}

fn assert_old_native_basis_refused(f: &mut Fixture, old_basis: &Value) {
    let stale_output = f.root.0.join("stale-owner.mid");
    // Old request must not inherit authority merely because all authored
    // asset and import IDs remain inside the new Project copy.
    let stale = call(
        &mut f.rt,
        "syn.project.export_smpte_original",
        json!({
            "path":stale_output,
            "basis":old_basis,
        }),
    )
    .unwrap_err();
    assert_eq!(stale.details.unwrap()["smf_error"]["kind"], "project_basis");
    assert!(!stale_output.exists());
}

fn assert_new_native_owner(f: &Fixture, expected: &synvelis_project::Project, revision: u64) {
    let service = f.service.borrow();
    let controller = service.app().workspace().session().controller();
    assert_eq!(controller.live(), expected);
    assert_eq!(controller.live_revision().0, revision);
    assert!(controller.history_states().next().is_none());
}

#[test]
fn save_as_native_smpte_copies_fixed_live_absolute_clip_and_only_explicit_adoption_changes_owner() {
    let mut f = Fixture::new(false);
    let (first, first_bytes, first_blob) = import(&mut f, 0, 0xe350);
    save(&mut f);
    let (second, second_bytes, second_blob) = import(&mut f, 1, 0xe250);
    let (track, lane_id) = lane(&f);
    let placement_basis = inspect(&mut f.rt, &second)["basis"].clone();
    let placed = ok(
        &mut f.rt,
        "syn.project.place_smpte_clip",
        json!({
            "basis":placement_basis, "track_id":track, "lane_id":lane_id,
            "absolute_origin":{"value":-1,"numerator":1,"denominator":96_000},
            "frame_rate":48_000,
        }),
    );
    assert_eq!(placed["state"], "placed-absolute");
    let old_basis = inspect(&mut f.rt, &second)["basis"].clone();
    let old_output = f.root.0.join("before-switch-original.mid");
    assert_eq!(
        ok(
            &mut f.rt,
            "syn.project.export_smpte_original",
            json!({"basis":old_basis, "path":old_output})
        )["state"],
        "exported-original"
    );
    assert_eq!(fs::read(old_output).unwrap(), second_bytes);
    // This second original and its absolute clip are committed Live, not Saved.
    let live = f.service.borrow().app().project_info();
    let mut expected = f
        .service
        .borrow()
        .app()
        .workspace()
        .session()
        .project()
        .clone();
    let new_id = ProjectId::new(0x1717);
    expected.project_id = new_id;
    let history = f
        .service
        .borrow()
        .app()
        .workspace()
        .session()
        .controller()
        .history_states()
        .cloned()
        .collect::<Vec<_>>();
    let source_before = files(&f.source);
    let current = ok(&mut f.rt, "syn.project.save_as.status", json!({}));
    assert_eq!(current["candidate_available"], true);
    let target = f.root.0.join("native-save-as");
    let job = begin(&mut f, &target);
    let prepared = wait_state(&mut f, job, "verified-copy");
    assert_eq!(prepared["switched"], false);
    assert_eq!(prepared["source_project_id"], live["project_id"]);
    assert_eq!(prepared["project_id"], new_id.to_tagged());
    assert_eq!(prepared["source_revision"], live["revision"]);
    assert_eq!(f.service.borrow().app().project_info(), live);
    assert_eq!(
        f.service
            .borrow()
            .app()
            .workspace()
            .session()
            .controller()
            .history_states()
            .cloned()
            .collect::<Vec<_>>(),
        history
    );
    assert_eq!(files(&f.source), source_before);
    assert_native_candidate(
        &target,
        &f.source,
        &expected,
        &[
            (first_blob.as_path(), first_bytes.as_slice()),
            (second_blob.as_path(), second_bytes.as_slice()),
        ],
    );

    let ack = ok(&mut f.rt, "syn.project.save_as.adopt", json!({"job":job}));
    assert_eq!(ack["state"], "adopting");
    wait_state(&mut f, job, "switched");
    assert_new_native_owner(&f, &expected, live["revision"].as_u64().unwrap());
    assert_eq!(files(&f.source), source_before);
    assert_old_native_basis_refused(&mut f, &old_basis);
    assert_exported_original(&mut f.rt, &f.root.0, 0, &first, &first_bytes);
    assert_exported_original(&mut f.rt, &f.root.0, 1, &second, &second_bytes);
    assert_eq!(
        f.service.borrow().app().workspace().session().project(),
        &expected
    );
}

#[test]
fn save_as_native_smpte_refuses_bad_live_original_before_create_and_keeps_selected_project() {
    let mut f = Fixture::new(false);
    let (_, bytes, blob) = import(&mut f, 0, 0xe350);
    // This original is only Live; validating historical manifest roots
    // cannot prove it. The separate fixed capture must be qualified.
    fs::write(&blob, vec![0x55; bytes.len()]).unwrap();
    let source_before = files(&f.source);
    let live = f.service.borrow().app().project_info();
    let target = f.root.0.join("corrupt-live-original");
    let job = begin(&mut f, &target);
    let failure = wait_state(&mut f, job, "incomplete");
    assert_eq!(failure["reason"], "invalid-smpte-original");
    assert_eq!(failure["switched"], false);
    assert_eq!(failure["destination_created"], false);
    assert!(!target.exists());
    assert_eq!(f.service.borrow().app().project_info(), live);
    assert_eq!(files(&f.source), source_before);
    fs::write(blob, bytes).unwrap();
}
