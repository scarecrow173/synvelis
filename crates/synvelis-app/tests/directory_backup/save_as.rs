//! Actual owner-thread Save As through the same registered service and pump.

use super::*;

#[path = "save_as/owner.rs"]
mod owner;
#[path = "save_as/picture_fork.rs"]
mod picture_fork;
#[path = "save_as/picture_history.rs"]
mod picture_history;
#[path = "save_as/retirement.rs"]
mod retirement;
#[path = "../../src/directory_backup/retirement_fixture.rs"]
mod retirement_fixture;
#[path = "../common/save_as.rs"]
pub(super) mod wire;

fn call(f: &mut Fixture, op: &str, params: Value) -> Result<Value, ErrorBody> {
    wire::call(&mut f.rt, op, params)
}

pub(super) fn pending_params(f: &mut Fixture, dest: &Path) -> Value {
    let mut input = wire::request(&mut f.rt, dest);
    input["new_project_id"] = json!(ProjectId::new(0x1717));
    input
}

pub(super) fn begin(f: &mut Fixture, dest: &Path) -> u64 {
    let params = pending_params(f, dest);
    let ack = call(f, "syn.project.save_as.begin", params).unwrap();
    assert_eq!(ack["state"], "copying", "{ack}");
    ack["job"].as_u64().unwrap()
}

pub(super) fn wait_state(f: &mut Fixture, job: u64, expected: &str) -> Value {
    wire::wait(&mut f.rt, &f.service, job, expected)
}

fn commit_saved_project(root: &Path) {
    for args in [
        &["init", "--quiet", "--template="][..],
        // Detached maintenance can change .git/objects between files() snapshots.
        &["config", "--local", "maintenance.auto", "false"],
        &["config", "--local", "gc.auto", "0"],
        &["add", "--", "main.json"],
        &["commit", "--quiet", "-m", "Saved project"],
    ] {
        let out = std::process::Command::new("git")
            .current_dir(root)
            .env_remove("GIT_INDEX_FILE")
            .env_remove("GIT_OBJECT_DIRECTORY")
            .args(["--git-dir=.git", "--work-tree=."])
            .args([
                "-c",
                "user.name=Save As",
                "-c",
                "user.email=test@example.invalid",
            ])
            .args([
                "-c",
                "commit.gpgSign=false",
                "-c",
                "core.hooksPath=.git/no-hooks",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

fn unsaved_import(f: &Fixture) {
    let mut service = f.service.borrow_mut();
    let app = service.app_mut();
    let view = open_view(app);
    action(
        app,
        &view,
        json!({"action":"provider.select","provider":PROVIDER_TAG}),
    );
    action(app, &view, json!({"action":"browse.refresh"}));
    action_json(
        app,
        &view,
        json!({
            "action":"import.submit", "import_id":IMPORT_ID, "locator":"loc-a", "allow_full_object":true
        }),
    );
    let done = wait_job(app, &import_key(IMPORT_ID));
    assert_eq!(done["terminal"]["kind"], "committed-live", "{done}");
}

#[test]
fn save_as_issues_distinct_ids_and_keeps_verified_copies_without_switching() {
    let mut f = Fixture::new(true);
    commit_saved_project(&f.source);
    let before = files(&f.source);
    let original = f.service.borrow().app().project_info();
    let scope = call(&mut f, "syn.project.save_as.status", json!({})).unwrap();
    let mut ids = vec![scope["project_id"].clone()];
    for name in ["first", "second"] {
        let target = f.root.0.join(name);
        let mut request = pending_params(&mut f, &target);
        request.as_object_mut().unwrap().remove("new_project_id");
        let started = call(&mut f, "syn.project.save_as.begin", request).unwrap();
        let job = started["job"].as_u64().unwrap();
        let verified = wait_state(&mut f, job, "verified-copy");
        assert!(!ids.contains(&verified["project_id"]));
        ids.push(verified["project_id"].clone());
        let kept = call(&mut f, "syn.project.save_as.keep", json!({"job":job})).unwrap();
        assert_eq!(kept["state"], "kept-copy");
        assert_eq!(kept["switched"], false);
        assert_eq!(kept["receipt"]["project_id"], verified["project_id"]);
        assert!(call(&mut f, "syn.project.save_as.adopt", json!({"job":job})).is_err());
        let mut fresh = make_app();
        let opened = fresh.project_open(target.to_str().unwrap()).unwrap();
        assert_eq!(opened["project_id"], verified["project_id"]);
        assert_eq!(opened["revision"], original["revision"]);
        assert_eq!(opened["name"], "unsaved");
        assert_eq!(fs::read_dir(target.join("snapshots")).unwrap().count(), 1);
        assert!(!target.join(".git").exists());
        assert_eq!(files(&f.source), before);
        assert_eq!(f.service.borrow().app().project_info(), original);
        assert_eq!(
            call(&mut f, "syn.project.save_as.status", json!({})).unwrap(),
            scope
        );
    }
}

#[test]
fn save_as_refuses_late_source_raw_or_history_changes_outside_the_saved_head() {
    for raw in [false, true] {
        let mut f = Fixture::new(true);
        let before = f.service.borrow().app().project_info();
        let destination = f.root.0.join("changed-source");
        let job = begin(&mut f, &destination);
        let verified = wait_state(&mut f, job, "verified-copy");
        let path = if raw {
            f.blob_path()
        } else {
            let head = fs::read_to_string(f.source.join("HEAD")).unwrap();
            fs::read_dir(f.source.join("snapshots"))
                .unwrap()
                .map(|e| e.unwrap().path())
                .find(|p| p.file_name().unwrap() != head.as_str())
                .unwrap()
        };
        let mut bytes = fs::read(&path).unwrap();
        bytes[0] ^= 1;
        fs::write(&path, bytes).unwrap();
        let changed = files(&f.source);
        call(&mut f, "syn.project.save_as.adopt", json!({"job":job})).unwrap();
        let refused = wait_state(&mut f, job, "not-switched");
        assert_eq!(refused["reason"], "source-basis-changed");
        assert_eq!(files(&f.source), changed);
        assert_eq!(f.service.borrow().app().project_info(), before);
        let saved = fs::read(
            destination
                .join("snapshots")
                .join(verified["head"].as_str().unwrap()),
        )
        .unwrap();
        assert_eq!(
            format!("sha256:{:x}", Sha256::digest(saved)),
            verified["snapshot_sha256"]
        );
    }
}

#[test]
fn save_as_forks_fixed_live_and_only_explicit_verified_adoption_switches() {
    // Saved source contains no raw import; the copied raw is a real
    // committed, not-yet-saved Live import rather than historical material.
    let mut f = Fixture::new(false);
    unsaved_import(&f);
    let source_bytes = files(&f.source);
    let original = f.service.borrow().app().project_info();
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
    let raw = f.blob_path();
    let dest = f.root.0.join("save-as");
    let job = begin(&mut f, &dest);
    let prepared = wait_state(&mut f, job, "verified-copy");
    let expected_id = ProjectId::new(0x1717).to_tagged();
    assert_eq!(prepared["project_id"], expected_id);
    assert_eq!(prepared["source_project_id"], original["project_id"]);
    assert_eq!(prepared["source_revision"], original["revision"]);
    assert_eq!(prepared["saved_revision"], original["revision"]);
    assert_eq!(prepared["switched"], false);
    assert_eq!(f.service.borrow().app().project_info(), original);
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
    assert_eq!(files(&f.source), source_bytes);
    assert_eq!(
        fs::read(dest.join(raw.strip_prefix(&f.source).unwrap())).unwrap(),
        RAW
    );
    assert!(!dest.join("staging").exists());
    assert!(!dest.join(".git").exists());
    assert!(!dest.join("recording-reservation-retirements.json").exists());
    assert!(!dest.join("library-jobs.json").exists());
    let adopted = call(&mut f, "syn.project.save_as.adopt", json!({"job":job})).unwrap();
    assert_eq!(adopted["state"], "adopting");
    let switched = wait_state(&mut f, job, "switched");
    assert_eq!(switched["switched"], true);
    let service = f.service.borrow();
    let app = service.app();
    assert_eq!(app.project_info()["project_id"], expected_id);
    assert_eq!(app.project_info()["name"], "unsaved");
    assert_eq!(app.project_info()["revision"], original["revision"]);
    let controller = app.workspace().session().controller();
    assert_eq!(
        controller.saved().unwrap().revision,
        controller.live_revision()
    );
    assert!(controller.history_states().next().is_none());
    assert!(!controller.has_recording_retirement_authority());
    assert_eq!(controller.live().applied_imports.len(), 1);
    assert_eq!(
        files(&f.source),
        source_bytes,
        "old project unchanged on verified switch"
    );
}

#[test]
fn save_as_stale_owner_never_adopts_copy() {
    let mut f = Fixture::new(false);
    let dest = f.root.0.join("save-as");
    let original_files = files(&f.source);
    let job = begin(&mut f, &dest);
    wait_state(&mut f, job, "verified-copy");
    rename(f.service.borrow_mut().app_mut(), "after preparation");
    let changed = f.service.borrow().app().project_info();
    let error = call(&mut f, "syn.project.save_as.adopt", json!({"job":job})).unwrap_err();
    assert!(error.message.contains("source Saved/Live owner changed"));
    assert_eq!(f.service.borrow().app().project_info(), changed);
    assert_eq!(files(&f.source), original_files);
    assert!(dest.join("HEAD").is_file());
    let status = call(&mut f, "syn.project.save_as.status", json!({"job":job})).unwrap();
    assert_eq!(status["state"], "verified-copy");
    assert_eq!(status["adoption_available"], false);
}

#[test]
fn save_as_owner_reload_retires_copy_even_with_same_project_id_and_revision() {
    let mut f = Fixture::new(false);
    f.service.borrow_mut().app_mut().project_save().unwrap();
    let initial = f.service.borrow().app().project_info();
    let before = files(&f.source);
    let destination = f.root.0.join("save-as");
    let stale_destination = f.root.0.join("stale-request-after-reload");
    let stale_params = pending_params(&mut f, &stale_destination);
    let job = begin(&mut f, &destination);
    wait_state(&mut f, job, "verified-copy");
    let reloaded = f.service.borrow_mut().app_mut().project_reload().unwrap();
    assert_eq!(reloaded["project_id"], initial["project_id"]);
    assert_eq!(reloaded["revision"], initial["revision"]);
    let status = call(&mut f, "syn.project.save_as.status", json!({"job":job})).unwrap();
    assert_eq!(status["state"], "not-switched");
    assert_eq!(status["reason"], "source-retired");
    assert!(call(&mut f, "syn.project.save_as.adopt", json!({"job":job})).is_err());
    assert!(call(&mut f, "syn.project.save_as.begin", stale_params).is_err());
    assert!(!stale_destination.exists());
    assert_eq!(
        f.service.borrow().app().project_info()["project_id"],
        initial["project_id"]
    );
    assert_eq!(files(&f.source), before);
    assert!(destination.join("HEAD").is_file());
}

#[test]
fn save_as_adoption_refuses_changed_source_saved_bytes_even_when_head_is_unchanged() {
    let mut f = Fixture::new(false);
    let original = f.service.borrow().app().project_info();
    let dest = f.root.0.join("save-as");
    let job = begin(&mut f, &dest);
    wait_state(&mut f, job, "verified-copy");
    let head = fs::read(f.source.join("HEAD")).unwrap();
    let name = std::str::from_utf8(&head).unwrap().trim();
    let saved_path = f.source.join("snapshots").join(name);
    let mut bytes = fs::read(&saved_path).unwrap();
    // A controlled external fixture modification, not an App edit. The
    // current Live epoch and the bytes of HEAD stay unchanged.
    bytes[0] = b'!';
    fs::write(&saved_path, &bytes).unwrap();
    call(&mut f, "syn.project.save_as.adopt", json!({"job":job})).unwrap();
    let refused = wait_state(&mut f, job, "not-switched");
    assert_eq!(refused["reason"], "source-basis-changed");
    assert_eq!(f.service.borrow().app().project_info(), original);
    assert_eq!(fs::read(f.source.join("HEAD")).unwrap(), head);
    assert_eq!(fs::read(saved_path).unwrap(), bytes);
    assert!(dest.join("HEAD").is_file());
}

#[test]
fn save_as_adoption_revalidates_raw_bytes_and_never_switches_on_corruption() {
    let mut f = Fixture::new(true);
    let original_files = files(&f.source);
    let original = f.service.borrow().app().project_info();
    let raw = f.blob_path();
    let dest = f.root.0.join("save-as");
    let job = begin(&mut f, &dest);
    wait_state(&mut f, job, "verified-copy");
    let bad = dest.join(raw.strip_prefix(&f.source).unwrap());
    let wrong = vec![0x5a; RAW.len()];
    fs::write(&bad, &wrong).unwrap();
    call(&mut f, "syn.project.save_as.adopt", json!({"job":job})).unwrap();
    let refused = wait_state(&mut f, job, "not-switched");
    assert_eq!(refused["reason"], "destination-content-changed");
    assert_eq!(f.service.borrow().app().project_info(), original);
    assert_eq!(files(&f.source), original_files);
    assert_eq!(fs::read(&bad).unwrap(), wrong);
}

#[test]
fn save_as_never_overwrites_existing_directory_and_cancel_keeps_copy_unswitched() {
    let mut f = Fixture::new(false);
    let original_files = files(&f.source);
    let original = f.service.borrow().app().project_info();
    let occupied = f.root.0.join("occupied");
    fs::create_dir(&occupied).unwrap();
    let job = begin(&mut f, &occupied);
    let refused = wait_state(&mut f, job, "incomplete");
    assert_eq!(refused["reason"], "destination-exists");
    assert_eq!(refused["destination_created"], false);
    assert_eq!(fs::read_dir(&occupied).unwrap().count(), 0);
    let dest = f.root.0.join("cancel-copy");
    let job = begin(&mut f, &dest);
    wait_state(&mut f, job, "verified-copy");
    let cancelled = call(&mut f, "syn.project.save_as.cancel", json!({"job":job})).unwrap();
    assert_eq!(cancelled["state"], "not-switched");
    assert_eq!(cancelled["reason"], "cancelled");
    assert!(dest.join("HEAD").is_file());
    assert_eq!(f.service.borrow().app().project_info(), original);
    assert_eq!(files(&f.source), original_files);
}

#[test]
fn save_as_refuses_late_opaque_state_roots_even_when_saved_head_and_owner_are_unchanged() {
    use synvelis_project::plugin_state::{DirectoryPluginStateStore, PluginStateStore};
    for (source_root, with_blob) in [(true, false), (false, false), (true, true), (false, true)] {
        let mut f = Fixture::new(false);
        let destination = f.root.0.join("opaque-state-appears");
        let original = f.service.borrow().app().project_info();
        let old_head = fs::read(f.source.join("HEAD")).unwrap();
        let job = begin(&mut f, &destination);
        assert_eq!(wait_state(&mut f, job, "verified-copy")["switched"], false);
        let base = if source_root { &f.source } else { &destination };
        let opaque = base.join("plugin-state");
        let raw = b"synthetic partial opaque state";
        let digest = synvelis_project::ContentDigest::sha256(raw);
        let mut pending = DirectoryPluginStateStore::create(&opaque).unwrap();
        if with_blob {
            pending.put_blob(&digest, raw).unwrap();
            assert_eq!(pending.read_blob(&digest).unwrap(), raw);
        }
        assert_eq!(pending.head().unwrap(), None);
        let source_after_injection = files(&f.source);
        let destination_after_injection = files(&destination);
        assert_eq!(fs::read(f.source.join("HEAD")).unwrap(), old_head);
        let started = call(&mut f, "syn.project.save_as.adopt", json!({"job":job})).unwrap();
        assert_eq!(started["state"], "adopting");
        let refused = wait_state(&mut f, job, "not-switched");
        assert_eq!(refused["reason"], "unsupported-opaque-profile");
        assert_eq!(refused["switched"], false);
        assert_eq!(f.service.borrow().app().project_info(), original);
        assert_eq!(files(&f.source), source_after_injection);
        assert_eq!(files(&destination), destination_after_injection);
        if with_blob {
            assert_eq!(pending.read_blob(&digest).unwrap(), raw);
        }
        assert!(destination.join("HEAD").is_file());
        assert!(opaque.is_dir());
    }
}

#[test]
fn save_as_refuses_late_branch_content_roots_even_when_saved_head_and_owner_are_unchanged() {
    use synvelis_project::variant::{BranchContentStore, DirectoryBranchContentStore};
    for (source_root, with_object) in [(true, false), (false, false), (true, true), (false, true)] {
        let mut f = Fixture::new(false);
        let destination = f.root.0.join("branch-content-appears");
        let original = f.service.borrow().app().project_info();
        let old_head = fs::read(f.source.join("HEAD")).unwrap();
        let job = begin(&mut f, &destination);
        assert_eq!(wait_state(&mut f, job, "verified-copy")["switched"], false);
        let base = if source_root { &f.source } else { &destination };
        let branch_root = base.join("branch-content");
        let payload =
            serde_json::to_vec(f.service.borrow().app().workspace().session().project()).unwrap();
        let digest = synvelis_project::ContentDigest::sha256(&payload);
        let mut store = DirectoryBranchContentStore::for_bundle(base);
        if with_object {
            store.put(&digest, &payload).unwrap();
            assert_eq!(store.get(&digest).unwrap(), Some(payload.clone()));
        } else {
            fs::create_dir(&branch_root).unwrap();
        }
        let source_after_injection = files(&f.source);
        let destination_after_injection = files(&destination);
        assert_eq!(fs::read(f.source.join("HEAD")).unwrap(), old_head);
        let started = call(&mut f, "syn.project.save_as.adopt", json!({"job":job})).unwrap();
        assert_eq!(started["state"], "adopting");
        let refused = wait_state(&mut f, job, "not-switched");
        assert_eq!(refused["reason"], "unsupported-branch-profile");
        assert_eq!(refused["switched"], false);
        assert_eq!(f.service.borrow().app().project_info(), original);
        assert_eq!(files(&f.source), source_after_injection);
        assert_eq!(files(&destination), destination_after_injection);
        if with_object {
            assert_eq!(store.get(&digest).unwrap(), Some(payload));
        }
        assert!(destination.join("HEAD").is_file());
        assert!(branch_root.is_dir());
    }
}
