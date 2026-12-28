//! Saved ordinary Creative Branch backup via actual App/PCM paths.
use super::pcm_fixture::{Scratch, add_clip, add_track, register_audio, verify_graph_wav};
use super::*;
use ruviform_ui::{
    CallOutcome, DataRegistry, OpInfo, Service, ServiceContext, UiRuntime,
    ipc::{ErrorBody, Event},
};
use std::{
    cell::RefCell,
    collections::BTreeMap,
    fs,
    rc::Rc,
    time::{Duration, Instant},
};
use synvelis_app::AppService;
use synvelis_player::fixture::{fixture_sample_f32, wav_pcm16};
use synvelis_project::{
    ContentDigest, DirectoryBundleStore, ProjectId, ProjectStore, SnapshotEnvelope,
    snapshot::{FixedSnapshotLocator, SnapshotIdentity},
    variant::{BranchContentRef, BranchContentStore, decode_candidate, scope_digest},
};

#[path = "branch_save_as.rs"]
mod save_as;
#[path = "../common/save_as.rs"]
mod save_as_wire;

const END: usize = 200;
const OUT: usize = 256;

fn expected(start: usize) -> Vec<Vec<f32>> {
    (0..2)
        .map(|ch| {
            (0..OUT)
                .map(|frame| {
                    if (start..start + 50).contains(&frame) {
                        0.5 * fixture_sample_f32(ch, frame - start)
                    } else {
                        0.0
                    }
                })
                .collect()
        })
        .collect()
}

fn files(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<PathBuf, Vec<u8>>) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(root, &path, out);
            } else {
                out.insert(
                    path.strip_prefix(root).unwrap().to_owned(),
                    fs::read(path).unwrap(),
                );
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, root, &mut out);
    out
}

struct SharedBackup(Rc<RefCell<AppService>>);
impl Service for SharedBackup {
    fn ops(&self) -> &'static [OpInfo] {
        self.0.borrow().ops()
    }
    fn call(
        &mut self,
        op: &str,
        params: &Value,
        cx: &mut ServiceContext<'_>,
    ) -> Result<CallOutcome, ErrorBody> {
        self.0.borrow_mut().call(op, params, cx)
    }
}

struct BackupWire {
    svc: Rc<RefCell<AppService>>,
    rt: UiRuntime,
}
impl BackupWire {
    fn new(app: SynvelisApp) -> Self {
        let svc = Rc::new(RefCell::new(AppService::new(app)));
        let mut rt = UiRuntime::new(DataRegistry::new());
        rt.register_service(SharedBackup(Rc::clone(&svc))).unwrap();
        Self { svc, rt }
    }
    fn call(&mut self, op: &str, params: Value) -> Result<Value, ErrorBody> {
        self.rt
            .dispatch_op("branch-backup", op, params)
            .into_iter()
            .find_map(|event| {
                if let Event::Result {
                    id,
                    ok,
                    data,
                    error,
                } = event
                    && id == "branch-backup"
                {
                    Some(if ok {
                        Ok(data.unwrap())
                    } else {
                        Err(error.unwrap())
                    })
                } else {
                    None
                }
            })
            .expect("actual AppService result")
    }
    fn backup(&mut self, target: &Path) -> Result<Value, ErrorBody> {
        let mut params = self.call("syn.project.backup.scope", json!({}))?;
        assert_eq!(params["available"], true);
        params["destination"] = json!(target);
        let job = self.call("syn.project.backup.directory", params)?["job"]
            .as_u64()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(30);
        while Instant::now() < deadline {
            for event in self.rt.poll(Some(Duration::from_millis(10))) {
                match event {
                    Event::Job {
                        job: got,
                        state: ruviform_ui::ipc::JobState::Finished,
                        data,
                        ..
                    } if got == job => return Ok(data.unwrap()),
                    Event::Result {
                        id,
                        ok: false,
                        error,
                        ..
                    } if id == "branch-backup" => return Err(error.unwrap()),
                    _ => {}
                }
            }
        }
        panic!("branch backup job did not finish");
    }
    fn live(&self) -> synvelis_project::Project {
        self.svc
            .borrow()
            .app()
            .workspace()
            .session()
            .project()
            .clone()
    }
}

fn captured_digest(reference: &BranchContentRef) -> ContentDigest {
    match reference {
        BranchContentRef::Captured { payload_digest, .. } => *payload_digest,
        BranchContentRef::Live { .. } => panic!("fixture requires a captured candidate"),
    }
}

fn object_path(bundle: &Path, digest: ContentDigest) -> PathBuf {
    bundle
        .join("branch-content")
        .join(digest.to_string().strip_prefix("sha256:").unwrap())
}

struct SavedBranch {
    root: Scratch,
    bundle: PathBuf,
    app: SynvelisApp,
    set: VariantSetId,
    adopted: BranchId,
    candidate: BranchId,
    clip: synvelis_project::ClipId,
    source: synvelis_project::SourceId,
    before_fork: SnapshotIdentity,
    old_snapshot: PathBuf,
    old_ref: BranchContentRef,
    current_ref: BranchContentRef,
}

fn saved_branch(name: &str) -> SavedBranch {
    fork_branch(name, true)
}

fn fork_branch(name: &str, save: bool) -> SavedBranch {
    let root = Scratch(bundle_dir(name));
    let bundle = root.0.join("project");
    let media = bundle.join("media");
    let mut app = SynvelisApp::new_with_local_bundle_imports(BackendReport::available(
        "test",
        "headless".into(),
    ));
    app.project_new(bundle.to_str().unwrap(), Some("branch backup"))
        .unwrap();
    let bytes = wav_pcm16(2, 48_000, 512);
    let (source, _) = register_audio(&mut app, &media, &bytes);
    let (_, lane) = add_track(&mut app, "branch");
    let clip = add_clip(&mut app, lane, source, 0, 0);
    app.project_save().unwrap();
    let before_fork = SnapshotResolver::new()
        .resolve_saved_head(
            &DirectoryBundleStore::open_existing(&bundle).unwrap(),
            app.workspace().session().project().project_id,
            &SnapshotCancel::new(),
            None,
        )
        .unwrap()
        .identity;
    let adapter = AudioClipAdapter::new();
    let mut store = DirectoryBranchContentStore::for_bundle(&bundle);
    let forked = fork_variant_set(
        app.workspace_mut().session_mut().controller_mut(),
        &adapter,
        &mut store,
        &SnapshotResolver::new(),
        VariantScope::AudioClip { clip },
        &SnapshotCancel::new(),
    )
    .unwrap();
    let set = forked.variant_set;
    let candidate = forked.candidate;
    let old_ref = app.workspace().session().project().variant_sets[&set].branches[&candidate]
        .content
        .clone();
    if save {
        app.project_save().unwrap();
    }
    let old_snapshot = bundle
        .join("snapshots")
        .join(&app.workspace().session().controller().saved().unwrap().head);
    edit_branch(
        app.workspace_mut().session_mut().controller_mut(),
        &adapter,
        &mut store,
        &BranchEditIntent {
            variant_set: set,
            branch: candidate,
            expected_branch_revision: old_ref.revision(),
            op: ProjectOp::MoveClip {
                clip_id: clip,
                anchor: TimeAnchor::Musical(MusicalTick::new(4)),
            },
        },
    )
    .unwrap();
    let current_ref = app.workspace().session().project().variant_sets[&set].branches[&candidate]
        .content
        .clone();
    assert_ne!(captured_digest(&old_ref), captured_digest(&current_ref));
    if save {
        app.project_save().unwrap();
    }
    SavedBranch {
        root,
        bundle,
        app,
        set,
        adopted: forked.adopted,
        candidate,
        clip,
        source,
        before_fork,
        old_snapshot,
        old_ref,
        current_ref,
    }
}

fn compare_copy(source: &BTreeMap<PathBuf, Vec<u8>>, target: &Path) {
    let mut expected = source.clone();
    // This branch fixture registers actual media directly; unlike the
    // import/recording publisher it need not have a permanent writer guard.
    // If present, only that exact nonauthored empty guard is not copied.
    let guard = Path::new("media/.synvelis-import-write.guard");
    if let Some(bytes) = expected.remove(guard) {
        assert_eq!(bytes, Vec::<u8>::new());
    }
    let copied = files(target);
    assert!(!copied.contains_key(guard));
    assert_eq!(
        copied.keys().collect::<Vec<_>>(),
        expected.keys().collect::<Vec<_>>()
    );
    for (path, bytes) in expected {
        assert!(
            copied.get(&path) == Some(&bytes),
            "different bytes at {}",
            path.display()
        );
    }
}

fn expected_no_save_as(wire: &mut BackupWire, target: &Path) {
    let scope = wire.call("syn.project.save_as.status", json!({})).unwrap();
    let error = wire
        .call(
            "syn.project.save_as.begin",
            json!({
                "project_id":scope["project_id"],
                "expected_revision":scope["revision"],
                "owner_epoch":scope["owner_epoch"],
                "expected_head":scope["expected_head"],
                "expected_saved_revision":scope["expected_saved_revision"],
                "new_project_id":synvelis_project::ProjectId::new(0x1796).to_tagged(),
                "destination":target,
            }),
        )
        .unwrap_err();
    assert_eq!(error.message, "unsupported-project-profile");
    assert!(!target.exists());
}

#[test]
#[allow(clippy::too_many_lines)] // one actual fixed Saved branch backup/adopt/Undo proof.
fn captured_branch_directory_backup_reopens_actual_candidate_and_adopts_pcm_with_one_undo() {
    let SavedBranch {
        root,
        bundle,
        app,
        set,
        adopted,
        candidate,
        clip,
        source,
        old_ref,
        current_ref,
        ..
    } = saved_branch("backup-branch");
    let saved = app.workspace().session().project().clone();
    let mut wire = BackupWire::new(app);
    apply_op(
        wire.svc.borrow_mut().app_mut(),
        ProjectOp::SetProjectName {
            name: "unsaved".into(),
        },
    );
    let live = wire.live();
    verify_graph_wav(
        wire.svc.borrow().app().workspace().session().controller(),
        &bundle.join("media"),
        root.0.join("before.wav"),
        END,
        expected(0),
        1,
    );
    let original = files(&bundle);
    let target = root.0.join("backup");
    let receipt = wire.backup(&target).unwrap();
    assert_eq!(receipt["state"], "verified");
    assert_eq!(receipt["profile"], "branch-saved-directory/1");
    assert_eq!(receipt["project_id"], saved.project_id.to_tagged());
    assert_eq!(wire.live(), live);
    assert_eq!(files(&bundle), original);
    compare_copy(&original, &target);
    expected_no_save_as(&mut wire, &root.0.join("new-id-refused"));
    assert_eq!(wire.live(), live);
    assert_eq!(files(&bundle), original);
    drop(wire);

    let held = root.0.join("source-held");
    fs::rename(&bundle, &held).unwrap();
    let mut app = SynvelisApp::new_with_local_bundle_imports(BackendReport::available(
        "test",
        "headless".into(),
    ));
    app.project_open(target.to_str().unwrap()).unwrap();
    assert_eq!(app.workspace().session().project(), &saved);
    let store = DirectoryBranchContentStore::for_bundle(&target);
    let scope = &saved.variant_sets[&set].scope;
    for reference in [&old_ref, &current_ref] {
        let project = decode_candidate(&store, reference).unwrap();
        let BranchContentRef::Captured {
            scope_digest: digest,
            ..
        } = reference
        else {
            panic!()
        };
        assert_eq!(scope_digest(&project, scope).unwrap(), *digest);
        assert_eq!(
            fs::read(object_path(&target, captured_digest(reference))).unwrap(),
            fs::read(object_path(&held, captured_digest(reference))).unwrap()
        );
    }
    let mut f = DiffFixture {
        app,
        bundle: target.clone(),
        variant_set: set,
        adopted,
        candidate,
    };
    let before = f.app.workspace().session().project().clone();
    let rev = f.app.workspace().session().revision();
    let view = f.open_view();
    let pin = f.pin(candidate);
    let ack = f
        .action(
            &view,
            json!({
                "action":"adopt", "approval":"explicit-branch-backup",
                "branch":serde_json::to_value(pin.branch).unwrap(), "revision":pin.revision.0,
            }),
        )
        .unwrap();
    assert_eq!(ack["ok"], true);
    let session = f.app.workspace().session();
    assert_eq!(session.revision().0, rev.0 + 1);
    assert_eq!(session.project().variant_sets[&set].adopted, candidate);
    assert_eq!(
        session.project().clips[&clip].placement.anchor,
        TimeAnchor::Musical(MusicalTick::new(4))
    );
    assert_eq!(session.project().sources[&source], before.sources[&source]);
    verify_graph_wav(
        session.controller(),
        &target.join("media"),
        root.0.join("adopted.wav"),
        END,
        expected(100),
        1,
    );
    let session = f.app.workspace_mut().session_mut();
    assert!(session.undo().unwrap());
    assert_eq!(session.project(), &before);
    verify_graph_wav(
        session.controller(),
        &target.join("media"),
        root.0.join("undo.wav"),
        END,
        expected(0),
        1,
    );
    assert_eq!(files(&held), original);
}

fn assert_refused(wire: &mut BackupWire, source: &Path, target: &Path, reason: &str) {
    let before = files(source);
    let live = wire.live();
    let error = wire.backup(target).unwrap_err();
    assert_eq!(error.message, reason);
    let details = error.details.unwrap();
    assert_eq!(details["state"], "incomplete");
    assert_eq!(details["destination_created"], false);
    assert!(!target.exists());
    assert_eq!(wire.live(), live);
    assert_eq!(files(source), before);
}

#[test]
fn captured_branch_directory_backup_matches_saved_origins_to_actual_history() {
    let SavedBranch {
        root,
        bundle,
        mut app,
        set,
        candidate,
        before_fork,
        old_snapshot,
        old_ref,
        ..
    } = saved_branch("backup-saved-origin");
    let FixedSnapshotLocator::Saved { head, .. } = &before_fork.locator else {
        panic!("expected a fixed Saved origin")
    };
    let origin_path = bundle.join("snapshots").join(head);
    let origin_bytes = fs::read(&origin_path).unwrap();
    assert_eq!(ContentDigest::sha256(&origin_bytes), before_fork.digest);
    // Keep both reference orders in history. The later edited snapshot
    // sorts before the pre-fork snapshot in the directory inventory.
    let edited = &app.workspace().session().controller().saved().unwrap().head;
    assert!(edited < head);
    let edited_path = bundle.join("snapshots").join(edited);
    apply_op(
        &mut app,
        ProjectOp::SetProjectName {
            name: "later".into(),
        },
    );
    app.project_save().unwrap();

    // Fork normally captures Live. Exercise a persisted pin to the real
    // Saved identity of the same pre-fork state without changing HEAD.
    let mut history: SnapshotEnvelope =
        serde_json::from_slice(&fs::read(&old_snapshot).unwrap()).unwrap();
    history.project.variant_sets.get_mut(&set).unwrap().origin = before_fork.clone();
    fs::write(&old_snapshot, serde_json::to_vec(&history).unwrap()).unwrap();
    let mut edited: SnapshotEnvelope =
        serde_json::from_slice(&fs::read(&edited_path).unwrap()).unwrap();
    let edited_set = edited.project.variant_sets.get_mut(&set).unwrap();
    edited_set
        .branches
        .get_mut(&candidate)
        .unwrap()
        .created_from = before_fork.clone();
    let edited_bytes = serde_json::to_vec(&edited).unwrap();
    fs::write(&edited_path, &edited_bytes).unwrap();
    let mut wire = BackupWire::new(app);
    let original = files(&bundle);
    let target = root.0.join("verified");
    let receipt = wire.backup(&target).unwrap();
    assert_eq!(receipt["state"], "verified");
    assert_eq!(receipt["profile"], "branch-saved-directory/1");
    compare_copy(&original, &target);
    assert_eq!(files(&bundle), original);
    let reopened = DirectoryBundleStore::open_existing(&target).unwrap();
    assert_eq!(reopened.read_snapshot(head).unwrap(), origin_bytes);
    let copy = DirectoryBranchContentStore::for_bundle(&target);
    let body = decode_candidate(&copy, &old_ref).unwrap();
    assert_eq!(body.project_id, before_fork.project_id);

    let refused = root.0.join("refused");
    fs::remove_file(&origin_path).unwrap();
    assert_refused(&mut wire, &bundle, &refused, "missing-branch-origin");
    // A valid snapshot with identical semantics and a different byte hash.
    let mut altered = origin_bytes.clone();
    altered.push(b' ');
    fs::write(&origin_path, altered).unwrap();
    assert_refused(&mut wire, &bundle, &refused, "invalid-branch-origin");
    fs::write(&origin_path, origin_bytes).unwrap();

    let edited_set = edited.project.variant_sets.get_mut(&set).unwrap();
    let branch = edited_set.branches.get_mut(&candidate).unwrap();
    branch.created_from.digest = ContentDigest::sha256(b"stale Saved identity");
    fs::write(&edited_path, serde_json::to_vec(&edited).unwrap()).unwrap();
    assert_refused(&mut wire, &bundle, &refused, "invalid-branch-origin");
    fs::write(&edited_path, edited_bytes).unwrap();

    let mut wrong_schema = before_fork.clone();
    wrong_schema.schema_version -= 1;
    let mut wrong_projection = before_fork.clone();
    wrong_projection.projection_version -= 1;
    let mut foreign = before_fork.clone();
    foreign.project_id = ProjectId::new(0x1716_ffff);
    for (origin, reason) in [
        (wrong_schema, "invalid-branch-origin"),
        (wrong_projection, "invalid-branch-origin"),
        (foreign, "unsupported-branch-profile"),
    ] {
        history.project.variant_sets.get_mut(&set).unwrap().origin = origin;
        fs::write(&old_snapshot, serde_json::to_vec(&history).unwrap()).unwrap();
        assert_refused(&mut wire, &bundle, &refused, reason);
    }
}

#[test]
fn captured_branch_directory_backup_refuses_valid_hash_from_a_foreign_project() {
    let SavedBranch {
        root,
        bundle,
        app,
        set,
        candidate,
        old_snapshot,
        old_ref,
        ..
    } = saved_branch("backup-foreign-object");
    let mut store = DirectoryBranchContentStore::for_bundle(&bundle);
    let mut foreign = decode_candidate(&store, &old_ref).unwrap();
    foreign.project_id = ProjectId::new(0x1716_ffff);
    foreign.validate_references().unwrap();
    let bytes = serde_json::to_vec(&foreign).unwrap();
    let digest = ContentDigest::sha256(&bytes);
    store.put(&digest, &bytes).unwrap();
    let mut history: SnapshotEnvelope =
        serde_json::from_slice(&fs::read(&old_snapshot).unwrap()).unwrap();
    assert_ne!(history.project_id, foreign.project_id);
    let set = history.project.variant_sets.get_mut(&set).unwrap();
    let content = &mut set.branches.get_mut(&candidate).unwrap().content;
    let BranchContentRef::Captured {
        payload_digest,
        scope_digest: expected,
        ..
    } = content
    else {
        panic!("expected a captured candidate")
    };
    *payload_digest = digest;
    assert_eq!(scope_digest(&foreign, &set.scope).unwrap(), *expected);
    assert_eq!(decode_candidate(&store, content).unwrap(), foreign);
    fs::write(&old_snapshot, serde_json::to_vec(&history).unwrap()).unwrap();
    assert_refused(
        &mut BackupWire::new(app),
        &bundle,
        &root.0.join("foreign"),
        "unsupported-branch-profile",
    );
}

#[test]
#[allow(clippy::too_many_lines)] // independent historic payload, scope, and raw CAS contrasts.
fn captured_branch_directory_backup_refuses_incomplete_historic_payload_and_payload_only_cas() {
    let SavedBranch {
        root,
        bundle,
        app,
        set,
        candidate,
        source,
        old_snapshot,
        old_ref,
        ..
    } = saved_branch("backup-branch-invalid");
    let mut wire = BackupWire::new(app);
    let target = root.0.join("refused");
    let older_payload = object_path(&bundle, captured_digest(&old_ref));
    let bytes = fs::read(&older_payload).unwrap();
    fs::remove_file(&older_payload).unwrap();
    assert_refused(&mut wire, &bundle, &target, "missing-branch-content");
    let mut damaged = bytes.clone();
    damaged[0] ^= 1;
    fs::write(&older_payload, damaged).unwrap();
    assert_refused(&mut wire, &bundle, &target, "invalid-branch-content");
    fs::write(&older_payload, bytes).unwrap();

    let original = fs::read(&old_snapshot).unwrap();
    let mut snapshot: Value = serde_json::from_slice(&original).unwrap();
    let key = set.to_tagged();
    let branch = candidate.to_tagged();
    let row = &mut snapshot["project"]["variant_sets"][key.as_str()]["branches"][branch.as_str()]["content"];
    row["scope_digest"] = json!(ContentDigest::sha256(b"unrelated scope"));
    fs::write(&old_snapshot, serde_json::to_vec(&snapshot).unwrap()).unwrap();
    assert_refused(&mut wire, &bundle, &target, "invalid-branch-content");
    fs::write(&old_snapshot, &original).unwrap();

    // Persisted restore provenance can refer to another project; this
    // first same-ID native branch profile intentionally does not claim it.
    let mut foreign: Value = serde_json::from_slice(&original).unwrap();
    let origin = &mut foreign["project"]["variant_sets"][key.as_str()]["branches"][branch.as_str()]
        ["created_from"];
    let other_project = synvelis_project::ProjectId::new(0x0017_96ff).to_tagged();
    origin["project_id"] = json!(other_project);
    origin["locator"]["project_id"] = json!(other_project);
    fs::write(&old_snapshot, serde_json::to_vec(&foreign).unwrap()).unwrap();
    assert_refused(&mut wire, &bundle, &target, "unsupported-branch-profile");
    fs::write(&old_snapshot, &original).unwrap();

    // The branch store is addressed by the exact immutable Project body,
    // not just by changed fields. Construct a parse-valid historic payload
    // with a distinct real source identity but the old selected scope.
    // This is a controlled storage contrast, not a claim that the branch
    // authoring adapter offers source replacement.
    let mut store = DirectoryBranchContentStore::for_bundle(&bundle);
    let mut payload = decode_candidate(&store, &old_ref).unwrap();
    let asset = payload.sources[&source].asset_id;
    let other_audio = wav_pcm16(2, 48_000, 768);
    let other_digest = ContentDigest::sha256(&other_audio).to_string();
    assert_ne!(payload.assets[&asset].digest, other_digest);
    payload
        .assets
        .get_mut(&asset)
        .unwrap()
        .digest
        .clone_from(&other_digest);
    payload.sources.get_mut(&source).unwrap().content_digest = other_digest.clone();
    payload.validate_references().unwrap();
    let current = wire.live();
    let scope = &current.variant_sets[&set].scope;
    let digest = scope_digest(&payload, scope).unwrap();
    let body = serde_json::to_vec(&payload).unwrap();
    let payload_digest = ContentDigest::sha256(&body);
    store.put(&payload_digest, &body).unwrap();
    let mut snapshot: Value = serde_json::from_slice(&original).unwrap();
    let row = &mut snapshot["project"]["variant_sets"][key.as_str()]["branches"][branch.as_str()]["content"];
    row["payload_digest"] = json!(payload_digest);
    row["scope_digest"] = json!(digest);
    fs::write(&old_snapshot, serde_json::to_vec(&snapshot).unwrap()).unwrap();
    assert!(
        !bundle
            .join("media/blobs/sha256")
            .join(other_digest.strip_prefix("sha256:").unwrap())
            .exists()
    );
    assert_refused(&mut wire, &bundle, &target, "missing-raw-content");
    fs::write(&old_snapshot, original).unwrap();

    // The now-orphan SHA object is copied exactly but is not a Saved
    // candidate reference and is not certified as usable.
    let before = files(&bundle);
    let receipt = wire.backup(&target).unwrap();
    assert_eq!(receipt["state"], "verified");
    assert_eq!(
        fs::read(object_path(&target, payload_digest)).unwrap(),
        body
    );
    compare_copy(&before, &target);
    assert_eq!(files(&bundle), before);
}
