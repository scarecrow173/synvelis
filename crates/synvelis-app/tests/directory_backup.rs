//! Actual non-GUI `AppService` Directory backup with saved/live separation,
//! ordinary import artifacts, and independently reopened local directory.

mod common;
#[path = "directory_backup/freeze_backup.rs"]
mod freeze_backup;
#[path = "../../synvelis-test-support/fixtures/native_cut_mkv.rs"]
mod native_cut_mkv;
#[path = "directory_backup/plugin_backup.rs"]
mod plugin_backup;
#[path = "directory_backup/save_as.rs"]
mod save_as;
#[path = "directory_backup/smpte_backup.rs"]
mod smpte_backup;

use std::{
    cell::RefCell,
    collections::BTreeMap,
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use common::library::{
    FakeProvider, PROVIDER_TAG, action, action_json, import_key, open_view, wait_job,
};
use ruviform_ui::{
    BackendReport, CallOutcome, DataRegistry, OpInfo, Service, ServiceContext, UiRuntime,
    ipc::{ErrorBody, Event},
};
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};
use synvelis_app::{AppService, SynvelisApp};
use synvelis_library::{
    AssetProvider, ImportManifest, ImportStage, ImportStore, PrincipalId, ProviderDescriptor,
    ProviderRegistry,
};
use synvelis_project::{
    DirectoryBundleStore, ImportId, PluginRef, ProcessorBinding, ProjectId, ProjectOp, ProjectStore,
};
use synvelis_workspace::LibraryBackend;

const RAW: &[u8] = b"ordinary synthetic non-audio raw media fixture";
const IMPORT_ID: u64 = 41;
static SEQUENCE: AtomicU64 = AtomicU64::new(0);

struct OwnedRoot(PathBuf);
impl OwnedRoot {
    fn under(parent: &Path) -> Self {
        let parent = fs::canonicalize(parent).unwrap();
        loop {
            let n = SEQUENCE.fetch_add(1, Ordering::Relaxed);
            let path = parent.join(format!("syn1708-{}-{n}", std::process::id()));
            match fs::create_dir(&path) {
                Ok(()) => return Self(path),
                Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
                Err(error) => panic!("reserve fixture: {error}"),
            }
        }
    }
}
impl Drop for OwnedRoot {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct SharedService(Rc<RefCell<AppService>>);
impl Service for SharedService {
    fn ops(&self) -> &'static [OpInfo] {
        self.0.borrow().ops()
    }
    fn call(
        &mut self,
        op: &str,
        params: &Value,
        ctx: &mut ServiceContext<'_>,
    ) -> Result<CallOutcome, ErrorBody> {
        self.0.borrow_mut().call(op, params, ctx)
    }
}

fn make_app() -> SynvelisApp {
    let provider: Arc<dyn AssetProvider> =
        Arc::new(FakeProvider::new(1, true, true, true).with_asset_bytes(RAW));
    let mut registry = ProviderRegistry::new();
    registry
        .register(
            ProviderDescriptor {
                id: provider.id(),
                kind: provider.kind(),
                display_name: "Controlled local raw fixture".into(),
            },
            provider,
        )
        .unwrap();
    let mut app = SynvelisApp::new_with_local_bundle_imports(BackendReport::available(
        "headless-directory-backup",
        "test".into(),
    ));
    app.set_library_backend(LibraryBackend {
        registry: Arc::new(registry),
        principal: PrincipalId::new("test").unwrap(),
        cache: None,
    });
    app
}

fn rename(app: &mut SynvelisApp, name: &str) {
    let session = app.workspace_mut().session_mut();
    session
        .apply(
            ProjectOp::SetProjectName { name: name.into() },
            session.revision(),
        )
        .unwrap();
}

fn files(root: &Path) -> BTreeMap<String, Vec<u8>> {
    fn walk(root: &Path, path: &Path, output: &mut BTreeMap<String, Vec<u8>>) {
        for entry in fs::read_dir(path).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(root, &path, output);
            } else {
                let key = path
                    .strip_prefix(root)
                    .unwrap()
                    .iter()
                    .map(|part| part.to_str().unwrap())
                    .collect::<Vec<_>>()
                    .join("/");
                output.insert(key, fs::read(path).unwrap());
            }
        }
    }
    let mut result = BTreeMap::new();
    walk(root, root, &mut result);
    result
}

struct Fixture {
    rt: UiRuntime,
    service: Rc<RefCell<AppService>>,
    root: OwnedRoot,
    source: PathBuf,
}

impl Fixture {
    fn new(import: bool) -> Self {
        let root = OwnedRoot::under(&synvelis_test_support::test_tmp_dir());
        let source = root.0.join("project");
        let mut app = make_app();
        app.project_new(source.to_str().unwrap(), Some("base"))
            .unwrap();
        if import {
            let view = open_view(&mut app);
            action(
                &mut app,
                &view,
                json!({"action":"provider.select","provider":PROVIDER_TAG}),
            );
            action(&mut app, &view, json!({"action":"browse.refresh"}));
            action_json(
                &mut app,
                &view,
                json!({
                    "action":"import.submit", "import_id":IMPORT_ID,
                    "locator":"loc-a", "allow_full_object":true,
                }),
            );
            let done = wait_job(&mut app, &import_key(IMPORT_ID));
            assert_eq!(done["terminal"]["kind"], "committed-live", "{done}");
        }
        rename(&mut app, "saved");
        app.project_save().unwrap();
        rename(&mut app, "unsaved");
        let service = Rc::new(RefCell::new(AppService::new(app)));
        let mut rt = UiRuntime::new(DataRegistry::new());
        rt.register_service(SharedService(Rc::clone(&service)))
            .unwrap();
        Self {
            rt,
            service,
            root,
            source,
        }
    }

    fn params(&mut self, target: &Path) -> Value {
        let events = self
            .rt
            .dispatch_op("backup-scope", "syn.project.backup.scope", json!({}));
        for event in events {
            if let Event::Result {
                id,
                ok: true,
                data: Some(mut scope),
                ..
            } = event
                && id == "backup-scope"
            {
                assert_eq!(scope["available"], true);
                assert!(scope["owner_epoch"].is_u64());
                scope["destination"] = json!(target);
                return scope;
            }
        }
        panic!("backup scope not returned");
    }

    fn backup(&mut self, params: Value) -> Result<Value, ErrorBody> {
        let events = self
            .rt
            .dispatch_op("backup-id", "syn.project.backup.directory", params);
        let mut job_id = None;
        for event in events {
            if let Event::Result {
                id,
                ok,
                data,
                error,
            } = event
                && id == "backup-id"
            {
                if !ok {
                    return Err(error.expect("typed backup admission failure"));
                }
                job_id = data.and_then(|data| data["job"].as_u64());
            }
        }
        let job_id = job_id.expect("backup must use the existing async job boundary");
        let deadline = Instant::now() + Duration::from_secs(30);
        while Instant::now() < deadline {
            for event in self.rt.poll(Some(Duration::from_millis(10))) {
                match event {
                    Event::Job {
                        job,
                        state: ruviform_ui::ipc::JobState::Finished,
                        data,
                        ..
                    } if job == job_id => return Ok(data.expect("verified backup receipt")),
                    Event::Result {
                        id,
                        ok: false,
                        error,
                        ..
                    } if id == "backup-id" => return Err(error.expect("typed backup failure")),
                    _ => {}
                }
            }
        }
        panic!("backup job did not reach terminal result");
    }

    fn blob_path(&self) -> PathBuf {
        let store = ImportStore::new(self.source.join("staging"), self.source.join("media"));
        let manifest = store
            .staging_dir(ImportId::new(u128::from(IMPORT_ID)))
            .join("import-manifest.json");
        let manifest: ImportManifest =
            serde_json::from_slice(&fs::read(manifest).unwrap()).unwrap();
        assert_eq!(manifest.stage, ImportStage::Committed);
        store.blob_path(&manifest.content_digest.unwrap())
    }
}

#[test]
fn directory_backup_keeps_saved_identity_history_raw_and_live_selection() {
    let mut f = Fixture::new(true);
    let dest = f.root.0.join("backup");
    fs::create_dir(f.source.join(".git")).unwrap();
    fs::write(f.source.join(".git/excluded"), b"not authored data").unwrap();
    let original = files(&f.source);
    let (live, history): (_, Vec<_>) = {
        let service = f.service.borrow();
        let app = service.app();
        (
            app.project_info(),
            app.workspace()
                .session()
                .controller()
                .history_states()
                .cloned()
                .collect(),
        )
    };
    let params = f.params(&dest);
    let receipt = f.backup(params.clone()).unwrap();
    assert_eq!(receipt["state"], "verified", "{receipt}");
    assert_eq!(receipt["switched"], false);
    assert_eq!(receipt["project_id"], params["project_id"]);
    assert_eq!(receipt["saved_revision"], params["expected_saved_revision"]);
    assert_eq!(receipt["head"], params["expected_head"]);
    let copied = files(&dest);
    assert!(!copied.contains_key(".git/excluded"));
    assert_eq!(
        copied
            .keys()
            .filter(|k| k.starts_with("snapshots/"))
            .count(),
        2
    );
    assert_eq!(receipt["files"].as_object().unwrap().len(), copied.len());
    for (name, bytes) in &copied {
        assert_eq!(original.get(name), Some(bytes), "{name}");
        assert_eq!(
            receipt["files"][name]["sha256"],
            format!("sha256:{:x}", Sha256::digest(bytes))
        );
        assert_eq!(receipt["files"][name]["bytes"], bytes.len());
    }
    assert!(copied.values().any(|bytes| bytes == RAW));
    assert_eq!(files(&f.source), original, "source tree is unchanged");
    let service = f.service.borrow();
    assert_eq!(service.app().project_info(), live);
    assert_eq!(
        service
            .app()
            .workspace()
            .session()
            .controller()
            .history_states()
            .cloned()
            .collect::<Vec<_>>(),
        history,
    );
    drop(service);
    let store = DirectoryBundleStore::open_existing(&dest).unwrap();
    assert_eq!(
        store.head().unwrap().as_deref(),
        params["expected_head"].as_str()
    );
    // Retire the original path in the isolated fixture; a new ordinary App
    // must reopen the copied bundle and use its own manifest/CAS.
    let Fixture {
        rt,
        service,
        root,
        source,
    } = f;
    drop(rt);
    drop(service);
    fs::rename(&source, root.0.join("source-offline")).unwrap();
    let mut reopened = make_app();
    let info = reopened.project_open(dest.to_str().unwrap()).unwrap();
    assert_eq!(info["project_id"], params["project_id"]);
    assert_eq!(info["revision"], params["expected_saved_revision"]);
    assert_eq!(info["name"], "saved");
    let copy_store = ImportStore::new(dest.join("staging"), dest.join("media"));
    let recovery =
        synvelis_library::read_import_recovery(&copy_store, ImportId::new(u128::from(IMPORT_ID)))
            .unwrap();
    let digest = recovery.manifest.content_digest.unwrap();
    assert_eq!(fs::read(copy_store.blob_path(&digest)).unwrap(), RAW);
    assert_eq!(
        reopened
            .workspace()
            .session()
            .project()
            .applied_imports
            .len(),
        1
    );
}

#[test]
fn directory_backup_refuses_existing_nested_stale_and_unknown_source() {
    let mut f = Fixture::new(false);
    let occupied = f.root.0.join("existing");
    fs::create_dir(&occupied).unwrap();
    let params = f.params(&occupied);
    let error = f.backup(params).unwrap_err();
    assert_eq!(error.message, "destination-exists");
    assert_eq!(fs::read_dir(&occupied).unwrap().count(), 0);

    let nested = f.source.join("nested");
    let params = f.params(&nested);
    let error = f.backup(params).unwrap_err();
    assert_eq!(error.message, "destination-inside-source");
    assert!(!nested.exists());

    let target = f.root.0.join("unused");
    let mut params = f.params(&target);
    params["expected_head"] = json!("r999.json");
    let error = f.backup(params).unwrap_err();
    assert_eq!(error.message, "saved-basis-changed");
    assert!(!target.exists());

    // The actual on-disk immutable envelope and HEAD must still belong to
    // the selected Saved basis, independently of caller admission.
    let params = f.params(&target);
    let head_path = f.source.join("HEAD");
    let saved_head = fs::read(&head_path).unwrap();
    let historic = fs::read_dir(f.source.join("snapshots"))
        .unwrap()
        .map(Result::unwrap)
        .find(|entry| entry.file_name().to_str() != params["expected_head"].as_str())
        .unwrap()
        .path();
    fs::write(&head_path, historic.file_name().unwrap().to_str().unwrap()).unwrap();
    assert_eq!(
        f.backup(params.clone()).unwrap_err().message,
        "saved-basis-changed"
    );
    assert!(!target.exists());
    fs::write(&head_path, saved_head).unwrap();

    let old_snapshot = fs::read(&historic).unwrap();
    let mut foreign: Value = serde_json::from_slice(&old_snapshot).unwrap();
    let foreign_id = ProjectId::new(999).to_tagged();
    foreign["project_id"] = json!(foreign_id);
    foreign["project"]["project_id"] = json!(foreign_id);
    fs::write(&historic, serde_json::to_vec(&foreign).unwrap()).unwrap();
    let foreign_before = files(&f.source);
    assert_eq!(f.backup(params).unwrap_err().message, "invalid-snapshot");
    assert!(!target.exists());
    assert_eq!(files(&f.source), foreign_before);
    fs::write(&historic, old_snapshot).unwrap();

    fs::write(f.source.join("unknown-sidecar.json"), b"{}").unwrap();
    let before = files(&f.source);
    let params = f.params(&target);
    let error = f.backup(params).unwrap_err();
    assert_eq!(error.message, "unsupported-entry-or-limit");
    assert!(!target.exists());
    assert_eq!(files(&f.source), before);
}

#[test]
fn directory_backup_refuses_opaque_processor_project_without_claiming_complete() {
    let mut f = Fixture::new(false);
    {
        let mut service = f.service.borrow_mut();
        let app = service.app_mut();
        let session = app.workspace_mut().session_mut();
        session
            .apply(
                ProjectOp::AddTrack {
                    name: "opaque fixture".into(),
                },
                session.revision(),
            )
            .unwrap();
        let track_id = *session.project().tracks.keys().next_back().unwrap();
        session
            .apply(ProjectOp::AddTrackStrip { track_id }, session.revision())
            .unwrap();
        let strip_id = session
            .project()
            .routing
            .strip_of_track(track_id)
            .unwrap()
            .id;
        session
            .apply(
                ProjectOp::InsertProcessor {
                    strip_id,
                    index: 0,
                    name: "Opaque".into(),
                    sidechain_input: false,
                    binding: ProcessorBinding::Resolved(PluginRef {
                        descriptor: "org.synvelis.test.directory-backup-opaque".into(),
                        version: "0.1.0".into(),
                        capability_revision: 0,
                    }),
                },
                session.revision(),
            )
            .unwrap();
        app.project_save().unwrap();
    }
    let before = files(&f.source);
    let target = f.root.0.join("incomplete");
    let params = f.params(&target);
    let error = f.backup(params).unwrap_err();
    assert_eq!(error.message, "unsupported-project-profile");
    assert_eq!(error.details.unwrap()["state"], "incomplete");
    assert!(!target.exists());
    assert_eq!(files(&f.source), before);
}

#[test]
fn directory_backup_never_publishes_head_for_missing_or_corrupt_cas() {
    let mut f = Fixture::new(true);
    let blob = f.blob_path();
    fs::remove_file(&blob).unwrap();
    let first = f.root.0.join("missing");
    let params = f.params(&first);
    let error = f.backup(params).unwrap_err();
    assert_eq!(error.message, "missing-raw-content");
    assert!(!first.exists());

    let corrupt = vec![0x5au8; RAW.len()];
    fs::write(&blob, &corrupt).unwrap();
    let before = files(&f.source);
    let second = f.root.0.join("corrupt");
    let params = f.params(&second);
    let error = f.backup(params).unwrap_err();
    assert_eq!(error.message, "content-verification-failed");
    assert_eq!(error.details.unwrap()["destination_created"], true);
    assert!(second.is_dir());
    assert!(!second.join("HEAD").exists());
    assert_eq!(files(&f.source), before);
    assert_eq!(fs::read(blob).unwrap(), corrupt);
}

#[cfg(unix)]
#[test]
fn directory_backup_does_not_follow_alias_or_source_symlink() {
    use std::os::unix::fs::symlink;
    let mut f = Fixture::new(false);
    let alias = f.root.0.join("alias");
    symlink(&f.source, &alias).unwrap();
    let target = alias.join("nested");
    let params = f.params(&target);
    let error = f.backup(params).unwrap_err();
    assert_eq!(error.message, "invalid-destination-parent");
    assert!(!target.exists());
    let outside = f.root.0.join("outside-data");
    fs::write(&outside, b"outside").unwrap();
    symlink(&outside, f.source.join("unknown-link")).unwrap();
    let dest = f.root.0.join("copy");
    let params = f.params(&dest);
    assert!(f.backup(params).is_err());
    assert!(!dest.exists());
    assert_eq!(fs::read(outside).unwrap(), b"outside");
}

fn select_other_bundle(f: &Fixture, path: &Path) {
    let mut service = f.service.borrow_mut();
    let app = service.app_mut();
    app.project_new(path.to_str().unwrap(), Some("other-base"))
        .unwrap();
    rename(app, "other saved");
    app.project_save().unwrap();
    rename(app, "other unsaved");
}

#[cfg(any(unix, windows))]
#[cfg_attr(windows, ignore = "requires permission to create directory symlinks")]
#[test]
fn directory_backup_rejects_a_linked_ancestor_that_project_new_accepts() {
    #[cfg(unix)]
    use std::os::unix::fs::symlink as symlink_dir;
    #[cfg(windows)]
    use std::os::windows::fs::symlink_dir;

    let mut f = Fixture::new(false);
    let physical = f.root.0.join("private");
    let alias = f.root.0.join("var");
    fs::create_dir_all(physical.join("folders")).unwrap();
    symlink_dir(&physical, &alias).unwrap();
    let tmp = alias.join("folders");
    let root = OwnedRoot::under(&tmp);
    let linked_root = tmp.join(root.0.file_name().unwrap());
    let project = linked_root.join("project");
    select_other_bundle(&f, &project);
    let saved_head = fs::read(project.join("HEAD")).unwrap();

    let linked_target = linked_root.join("backup");
    let params = f.params(&linked_target);
    let error = f.backup(params).unwrap_err();
    assert_eq!(error.message, "invalid-destination-parent");
    assert_eq!(error.details.unwrap()["destination_created"], false);
    assert!(!linked_target.try_exists().unwrap());

    let params = f.params(&root.0.join("backup"));
    let receipt = f.backup(params).unwrap();
    assert_eq!(receipt["state"], "verified");
    assert_eq!(fs::read(linked_target.join("HEAD")).unwrap(), saved_head);
}

fn same_saved_numbers(a: &Value, b: &Value) {
    for key in ["project_id", "expected_saved_revision", "expected_head"] {
        assert_eq!(a[key], b[key], "{key}");
    }
}

#[test]
fn directory_backup_requires_current_owner_before_destination_creation() {
    let mut f = Fixture::new(false);
    let stale_destination = f.root.0.join("stale");
    let old = f.params(&stale_destination);
    let source_before = files(&f.source);
    let other = f.root.0.join("other");
    select_other_bundle(&f, &other);
    let dest = f.root.0.join("fresh");
    let current = f.params(&dest);
    same_saved_numbers(&old, &current);
    assert_ne!(old["owner_epoch"], current["owner_epoch"]);
    let (live, history): (_, Vec<_>) = {
        let service = f.service.borrow();
        (
            service.app().project_info(),
            service
                .app()
                .workspace()
                .session()
                .controller()
                .history_states()
                .cloned()
                .collect(),
        )
    };
    let other_before = files(&other);
    let missing_destination = f.root.0.join("missing-owner");
    let mut missing = f.params(&missing_destination);
    missing.as_object_mut().unwrap().remove("owner_epoch");
    for (params, target) in [(old, stale_destination), (missing, missing_destination)] {
        let error = f.backup(params).unwrap_err();
        assert_eq!(error.message, "source-owner-changed");
        assert_eq!(error.details.unwrap()["destination_created"], false);
        assert!(!target.exists());
    }
    let receipt = f.backup(current).unwrap();
    assert_eq!(receipt["state"], "verified");
    let mut reopened = make_app();
    assert_eq!(
        reopened.project_open(dest.to_str().unwrap()).unwrap()["name"],
        "other saved"
    );
    assert_eq!(files(&f.source), source_before);
    assert_eq!(files(&other), other_before);
    let service = f.service.borrow();
    assert_eq!(service.app().project_info(), live);
    assert_eq!(
        service
            .app()
            .workspace()
            .session()
            .controller()
            .history_states()
            .cloned()
            .collect::<Vec<_>>(),
        history
    );
}

#[test]
fn directory_backup_reloaded_same_bundle_retires_previous_owner() {
    let mut f = Fixture::new(false);
    let dest = f.root.0.join("stale-after-reload");
    let old = f.params(&dest);
    f.service.borrow_mut().app_mut().project_reload().unwrap();
    let fresh_dest = f.root.0.join("current-after-reload");
    let current = f.params(&fresh_dest);
    same_saved_numbers(&old, &current);
    assert_ne!(old["owner_epoch"], current["owner_epoch"]);
    let original = files(&f.source);
    let err = f.backup(old).unwrap_err();
    assert_eq!(err.message, "source-owner-changed");
    assert_eq!(err.details.unwrap()["destination_created"], false);
    assert!(!dest.exists());
    assert_eq!(f.backup(current).unwrap()["state"], "verified");
    assert_eq!(files(&f.source), original);
}
