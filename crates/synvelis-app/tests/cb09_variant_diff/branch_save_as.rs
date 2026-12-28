use super::*;

fn assert_rebound_candidate(
    original: &synvelis_project::Project,
    fork: &synvelis_project::Project,
    set: VariantSetId,
    candidate: BranchId,
    bundle: &Path,
    dest: &Path,
) {
    let current_ref = &original.variant_sets[&set].branches[&candidate].content;
    let mut expected_candidate = decode_candidate(
        &DirectoryBranchContentStore::for_bundle(bundle),
        current_ref,
    )
    .unwrap();
    let rebound = &fork.variant_sets[&set];
    assert_eq!(rebound.origin, original.variant_sets[&set].origin);
    assert_eq!(
        rebound.branches[&candidate].created_from,
        original.variant_sets[&set].branches[&candidate].created_from
    );
    assert!(
        rebound
            .origin_objects
            .iter()
            .all(|object| object.project_id == fork.project_id)
    );
    let reference = &rebound.branches[&candidate].content;
    assert_ne!(captured_digest(reference), captured_digest(current_ref));
    expected_candidate.project_id = fork.project_id;
    assert_eq!(
        decode_candidate(&DirectoryBranchContentStore::for_bundle(dest), reference).unwrap(),
        expected_candidate
    );
}

#[test]
fn save_as_reads_only_current_branch_payloads_and_adopts_with_source_offline() {
    for save in [true, false] {
        let SavedBranch {
            root,
            bundle,
            app,
            set,
            adopted,
            candidate,
            clip,
            old_ref,
            ..
        } = fork_branch(if save { "fork-saved" } else { "fork-live" }, save);
        let mut wire = BackupWire::new(app);
        apply_op(
            wire.svc.borrow_mut().app_mut(),
            ProjectOp::SetProjectName {
                name: "fixed live".into(),
            },
        );
        let before = files(&bundle);
        let original = wire.live();
        let dest = root.0.join("fork");
        let job = save_as_wire::begin_migration(&mut wire.rt, &dest);
        let receipt = save_as_wire::wait(&mut wire.rt, &wire.svc, job, "verified-copy");
        assert_eq!(receipt["switched"], false);
        assert_ne!(receipt["project_id"], original.project_id.to_tagged());
        assert_eq!(wire.live(), original);
        assert_eq!(files(&bundle), before);
        assert!(!object_path(&dest, captured_digest(&old_ref)).exists());
        assert_eq!(receipt["migrated_branch_payloads"], 1);
        assert_eq!(
            fs::read_dir(dest.join("branch-content")).unwrap().count(),
            1
        );
        assert_eq!(fs::read_dir(dest.join("snapshots")).unwrap().count(), 1);
        wire.call("syn.project.save_as.adopt", json!({"job":job}))
            .unwrap();
        save_as_wire::wait(&mut wire.rt, &wire.svc, job, "switched");
        assert_rebound_candidate(&original, &wire.live(), set, candidate, &bundle, &dest);
        assert_eq!(files(&bundle), before);
        drop(wire);
        let offline = root.0.join("offline");
        fs::rename(&bundle, &offline).unwrap();
        let mut app = SynvelisApp::new_with_local_bundle_imports(BackendReport::available(
            "test",
            "headless".into(),
        ));
        app.project_open(dest.to_str().unwrap()).unwrap();
        let reopened = app.workspace().session().project().clone();
        assert_eq!(reopened.project_id.to_tagged(), receipt["project_id"]);
        assert_eq!(reopened.name, "fixed live");
        let mut f = DiffFixture {
            app,
            bundle: dest.clone(),
            variant_set: set,
            adopted,
            candidate,
        };
        let view = f.open_view();
        let pin = f.pin(candidate);
        let ack = f
            .action(
                &view,
                json!({
                    "action":"adopt","approval":"fork-candidate",
                    "branch":pin.branch,"revision":pin.revision.0,
                }),
            )
            .unwrap();
        assert_eq!(ack["ok"], true);
        let session = f.app.workspace().session();
        assert_eq!(session.project().project_id, reopened.project_id);
        assert_eq!(
            session.project().clips[&clip].placement.anchor,
            TimeAnchor::Musical(MusicalTick::new(4))
        );
        verify_graph_wav(
            session.controller(),
            &dest.join("media"),
            root.0.join("adopted.wav"),
            END,
            expected(100),
            1,
        );
        assert!(f.app.workspace_mut().session_mut().undo().unwrap());
        assert_eq!(f.app.workspace().session().project(), &reopened);
        assert_eq!(files(&offline), before);
    }
}

#[test]
fn save_as_refuses_corrupt_historical_branch_or_late_candidate_replacement() {
    for source in [true, false] {
        let SavedBranch {
            root,
            bundle,
            app,
            old_ref,
            ..
        } = saved_branch(if source { "bad-history" } else { "bad-fork" });
        let dest = root.0.join("fork");
        let mut wire = BackupWire::new(app);
        let before = wire.live();
        let corrupt = |path: &Path| {
            let mut bytes = fs::read(path).unwrap();
            bytes[0] ^= 1;
            fs::write(path, bytes).unwrap();
        };
        if source {
            corrupt(&object_path(&bundle, captured_digest(&old_ref)));
        }
        let bytes = files(&bundle);
        let job = save_as_wire::begin_migration(&mut wire.rt, &dest);
        if source {
            let state = save_as_wire::wait(&mut wire.rt, &wire.svc, job, "incomplete");
            assert_eq!(state["reason"], "invalid-branch-content");
            assert!(!dest.exists());
        } else {
            save_as_wire::wait(&mut wire.rt, &wire.svc, job, "verified-copy");
            let object = fs::read_dir(dest.join("branch-content"))
                .unwrap()
                .next()
                .unwrap()
                .unwrap();
            corrupt(&object.path());
            wire.call("syn.project.save_as.adopt", json!({"job":job}))
                .unwrap();
            let state = save_as_wire::wait(&mut wire.rt, &wire.svc, job, "not-switched");
            assert_eq!(state["reason"], "destination-content-changed");
        }
        assert_eq!(wire.live(), before);
        assert_eq!(files(&bundle), bytes);
    }
}
