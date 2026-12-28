use super::*;

#[test]
fn save_as_preserves_both_history_stacks_and_rejects_the_old_writers_durable_completion() {
    let mut f = Fixture::new(false);
    unsaved_import(&f);
    commit_saved_project(&f.source);
    let isolated = f.root.0.join("old-writer");
    let mut old_store = DirectoryBundleStore::create(&isolated).unwrap();
    let (undo, redo, history, captured) = {
        let mut service = f.service.borrow_mut();
        rename(service.app_mut(), "redo entry");
        let session = service.app_mut().workspace_mut().session_mut();
        assert!(session.undo().unwrap());
        let controller = session.controller();
        (
            controller.undo_candidate().unwrap().clone(),
            controller.redo_candidate().unwrap().clone(),
            controller.history_states().cloned().collect::<Vec<_>>(),
            controller
                .freeze_save(controller.live_revision())
                .unwrap()
                .prepare()
                .unwrap(),
        )
    };
    let before = files(&f.source);
    let dest = f.root.0.join("new-project");
    let staged = old_store.stage_frozen_save(captured).unwrap();
    let original_scope = wire::request(&mut f.rt, &dest);
    let job = wire::begin_migration(&mut f.rt, &dest);
    let receipt = wait_state(&mut f, job, "verified-copy");
    assert_eq!(receipt["history_copied"], false);
    assert_eq!(wire::request(&mut f.rt, &dest), original_scope);
    {
        let service = f.service.borrow();
        let controller = service.app().workspace().session().controller();
        assert_eq!(controller.undo_candidate(), Some(&undo));
        assert_eq!(controller.redo_candidate(), Some(&redo));
        assert_eq!(
            controller.history_states().cloned().collect::<Vec<_>>(),
            history
        );
    }
    assert_eq!(files(&f.source), before);
    call(&mut f, "syn.project.save_as.adopt", json!({"job":job})).unwrap();
    wait_state(&mut f, job, "switched");
    let current_scope = wire::request(&mut f.rt, &dest);
    assert_ne!(current_scope["owner_epoch"], original_scope["owner_epoch"]);
    assert_eq!(
        current_scope["expected_revision"],
        original_scope["expected_revision"]
    );
    assert!(!dest.join(".git").exists());
    let target = files(&dest);
    let (late, ()) = old_store
        .commit_frozen_save(staged, None, |_, _| ())
        .unwrap();
    assert_eq!(
        late.snapshot().digest().to_string(),
        receipt["source_snapshot_sha256"]
    );
    {
        let mut service = f.service.borrow_mut();
        let session = service.app_mut().workspace_mut().session_mut();
        let project = session.project().clone();
        assert!(matches!(
            session.adopt_frozen_head(late),
            Err(synvelis_project::Error::WrongOwner(_))
        ));
        assert_eq!(session.project(), &project);
        assert!(session.controller().undo_candidate().is_none());
        assert!(session.controller().redo_candidate().is_none());
    }
    assert_eq!(wire::request(&mut f.rt, &dest), current_scope);
    assert_eq!(files(&f.source), before);
    assert_eq!(files(&dest), target);
}

#[test]
fn save_as_new_reservation_without_revision_change_invalidates_adoption() {
    let mut f = Fixture::new(false);
    let dest = f.root.0.join("copy");
    let job = begin(&mut f, &dest);
    let proof = wait_state(&mut f, job, "verified-copy");
    let reserved = f
        .service
        .borrow_mut()
        .app_mut()
        .workspace_mut()
        .session_mut()
        .controller_mut()
        .draw_raw_id();
    let after = f.service.borrow().app().project_info();
    assert_eq!(after["revision"], proof["source_revision"]);
    let status = call(&mut f, "syn.project.save_as.status", json!({"job":job})).unwrap();
    assert_eq!(status["adoption_available"], false);
    assert!(call(&mut f, "syn.project.save_as.adopt", json!({"job":job})).is_err());
    assert_eq!(f.service.borrow().app().project_info(), after);
    assert!(
        f.service
            .borrow()
            .app()
            .workspace()
            .session()
            .controller()
            .peek_raw_id()
            > reserved
    );
}

#[test]
fn save_as_cancel_and_new_selection_retire_an_in_flight_adoption_before_owner_delivery() {
    for change_selection in [false, true] {
        let mut f = Fixture::new(true);
        let dest = f.root.0.join("copy");
        let before = files(&f.source);
        let job = begin(&mut f, &dest);
        wait_state(&mut f, job, "verified-copy");
        let adopting = call(&mut f, "syn.project.save_as.adopt", json!({"job":job})).unwrap();
        assert_eq!(adopting["state"], "adopting");
        if change_selection {
            let other = f.root.0.join("other");
            f.service
                .borrow_mut()
                .app_mut()
                .project_new(other.to_str().unwrap(), Some("chosen"))
                .unwrap();
        } else {
            call(&mut f, "syn.project.save_as.cancel", json!({"job":job})).unwrap();
        }
        let selection = f.service.borrow().app().project_info();
        let result = wait_state(&mut f, job, "not-switched");
        assert_eq!(result["switched"], false);
        assert_eq!(f.service.borrow().app().project_info(), selection);
        assert_eq!(files(&f.source), before);
        assert!(dest.join("HEAD").is_file());
    }
}
