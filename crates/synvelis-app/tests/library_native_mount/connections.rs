//! Mounted `ViewHost` buttons/inputs exercise the real B3 shell/service route.
use super::*;
use std::fs;
use std::path::{Path, PathBuf};
use synvelis_app::library_provider::settings::{LibraryConnection, LibraryConnections};
use synvelis_library::{
    AssetProvider, ImportIntent, LocalFolderProvider, OpaqueLocator, PrincipalId, ProviderContext,
    ProviderId, ProviderRegistry, RemoteAssetRef,
};
use synvelis_project::{ImportId, ProjectRevision};
use synvelis_workspace::{LibraryBackend, LibraryJobBegin, LibraryJobKind, LibraryJobTerminal};

#[path = "../../src/bin/synvelis-native/library_git.rs"]
mod library_git;
#[path = "../../src/bin/synvelis-native/library_connections.rs"]
mod saved_connections;

struct Files(PathBuf);
impl Files {
    fn new() -> Self {
        let dir = synvelis_test_support::test_tmp_dir().join(format!(
            "syn1417-form-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&dir).unwrap();
        Self(dir.canonicalize().unwrap())
    }
    fn join(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}
impl Drop for Files {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn app(prefs: &Path) -> SynvelisApp {
    let startup = saved_connections::Startup {
        local: None,
        remote: None,
        mirror: None,
        reference: None,
        project: None,
    };
    assert!(
        saved_connections::load_saved(Some(prefs), &startup)
            .unwrap()
            .is_none()
    );
    let mut registry = ProviderRegistry::new();
    assert!(
        library_git::register(&mut registry, None, None, None, &[])
            .unwrap()
            .is_none()
    );
    let mut app = SynvelisApp::new(BackendReport::available("fake", "B3".into()));
    app.set_library_backend(LibraryBackend {
        registry: Arc::new(registry),
        principal: PrincipalId::new("user").unwrap(),
        cache: None,
    });
    app.install_library_connection_editor(
        prefs.to_owned(),
        saved_connections::identify,
        |saved, project| {
            saved_connections::assemble(
                saved,
                &saved_connections::Startup {
                    local: None,
                    remote: None,
                    mirror: None,
                    reference: None,
                    project,
                },
            )
        },
    );
    app
}

fn mounted(
    shell: &mut NativeShell,
    driver: &mut FakeDriver,
    window: WindowId,
    view: &str,
    field: &str,
    text: Option<&str>,
    expected: bool,
) {
    let current = proj_shell(shell, driver, window, view);
    let spec: ViewSpec = serde_json::from_value(current["spec"].clone()).unwrap();
    let mut host =
        mount_library_view(&shell.attach_epoch_allocator(), instance_of(view), spec).unwrap();
    let key = ComponentKey(format!("library.connections.{field}"));
    if let Some(text) = text {
        host.submit_input(host.generation(), &key, text).unwrap();
    } else {
        host.invoke(host.generation(), &key).unwrap();
    }
    let intents: Vec<_> = host.drain_events().into_iter().filter_map(|event| {
        if let ViewEvent::Intent { intent, command_id, expect_receipt } = event {
            Some(Intent::new(command_id.clone(), "rvf.ui.command.v1", json!({
                "command_id": command_id, "expect_receipt": expect_receipt, "intent": intent,
            })))
        } else { None }
    }).collect();
    assert_eq!(intents.len(), 1);
    let command = intents.into_iter().next().unwrap();
    let id = command.id.clone();
    send_intent(shell, driver, window, command);
    assert_eq!(result_ok(driver, window, &id), expected, "{field}");
}

fn typed_action(
    shell: &mut NativeShell,
    driver: &mut FakeDriver,
    window: WindowId,
    view: &str,
    params: Value,
) {
    let mut params = params;
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let id = format!(
        "typed-B3-{}",
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    );
    params["view_id"] = json!(view);
    assert!(dispatch_op(shell, driver, window, &id, "syn.library.action", params).0);
}

fn select_pin(
    shell: &mut NativeShell,
    driver: &mut FakeDriver,
    window: WindowId,
    view: &str,
    id: ProviderId,
) {
    for params in [
        json!({"action":"provider.select","provider":id.to_tagged()}),
        json!({"action":"browse.refresh"}),
        json!({"action":"entry.select","locator":"take.wav"}),
        json!({"action":"entry.pin","locator":"take.wav"}),
    ] {
        typed_action(shell, driver, window, view, params);
    }
    assert_eq!(
        proj_shell(shell, driver, window, view)["state"]["pin"]["state"],
        "pinned"
    );
}

#[test]
#[allow(clippy::too_many_lines)] // sequential two-window settings transaction scenario
fn mounted_saved_connection_editor_isolates_views_and_only_publishes_explicit_saves() {
    let files = Files::new();
    let prefs = files.join("prefs");
    let a = files.join("a");
    let b = files.join("b");
    for p in [&a, &b] {
        fs::create_dir(p).unwrap();
    }
    fs::write(a.join("take.wav"), b"dry").unwrap();
    fs::write(b.join("take.wav"), b"wet").unwrap();
    let aid = synvelis_app::provider_id_for_root(&a.canonicalize().unwrap());
    let bid = synvelis_app::provider_id_for_root(&b.canonicalize().unwrap());

    let mut app = app(&prefs);
    let left = open_view(&mut app);
    let right = open_view(&mut app);
    let ledger = shared_job_ledger(&app);
    let (mut shell, mut driver) = shell_harness(app);
    let main = ready_window(&mut shell, &mut driver);
    let wl = second_window(&mut shell, &mut driver);
    let wr = second_window(&mut shell, &mut driver);
    shell.attach_view(&mut driver, wl, &left, &[]).unwrap();
    shell.attach_view(&mut driver, wr, &right, &[]).unwrap();

    // A wrong-window invocation is rejected before settings authority.
    let (ok, _) = dispatch_op(
        &mut shell,
        &mut driver,
        main,
        "foreign-settings",
        "syn.library.connections",
        json!({"view_id":left,"target":"synvelis.library.connections","action":"new_local","params":{}}),
    );
    assert!(!ok);
    mounted(&mut shell, &mut driver, wl, &left, "new_local", None, true);
    mounted(
        &mut shell,
        &mut driver,
        wl,
        &left,
        "name",
        Some("Dry"),
        true,
    );
    mounted(
        &mut shell,
        &mut driver,
        wl,
        &left,
        "source",
        a.to_str(),
        true,
    );
    assert!(!prefs.exists(), "typing must not create settings");
    assert!(
        proj_shell(&mut shell, &mut driver, wr, &right)["spec"]
            .to_string()
            .contains("Add local folder")
    );
    mounted(&mut shell, &mut driver, wl, &left, "save", None, true);
    let one = LibraryConnections::load(&prefs).unwrap().unwrap();
    assert_eq!(one.connections.len(), 1);
    assert_eq!(one.connections[0].id(), aid);
    mounted(&mut shell, &mut driver, wr, &right, "new_local", None, true);
    mounted(
        &mut shell,
        &mut driver,
        wr,
        &right,
        "name",
        Some("Wet"),
        true,
    );
    mounted(
        &mut shell,
        &mut driver,
        wr,
        &right,
        "source",
        b.to_str(),
        true,
    );
    mounted(&mut shell, &mut driver, wr, &right, "cancel", None, true);
    assert!(LibraryConnections::load(&prefs).unwrap().unwrap() == one);
    mounted(&mut shell, &mut driver, wr, &right, "new_local", None, true);
    mounted(
        &mut shell,
        &mut driver,
        wr,
        &right,
        "name",
        Some("Wet"),
        true,
    );
    mounted(
        &mut shell,
        &mut driver,
        wr,
        &right,
        "source",
        b.to_str(),
        true,
    );
    mounted(&mut shell, &mut driver, wr, &right, "save", None, true);

    select_pin(&mut shell, &mut driver, wl, &left, aid);
    select_pin(&mut shell, &mut driver, wr, &right, bid);
    let right_before = proj_shell(&mut shell, &mut driver, wr, &right)["state"].clone();
    let left_before = proj_shell(&mut shell, &mut driver, wl, &left)["state"].clone();
    mounted(
        &mut shell,
        &mut driver,
        wl,
        &left,
        &format!("set_default.{}", bid.to_tagged()),
        None,
        true,
    );
    assert_eq!(
        proj_shell(&mut shell, &mut driver, wl, &left)["state"],
        left_before
    );
    assert_eq!(
        proj_shell(&mut shell, &mut driver, wr, &right)["state"],
        right_before
    );

    mounted(
        &mut shell,
        &mut driver,
        wl,
        &left,
        &format!("edit.{}", aid.to_tagged()),
        None,
        true,
    );
    mounted(
        &mut shell,
        &mut driver,
        wl,
        &left,
        "name",
        Some("Dry renamed"),
        true,
    );
    mounted(&mut shell, &mut driver, wl, &left, "save", None, true);
    let renamed = LibraryConnections::load(&prefs).unwrap().unwrap();
    assert_eq!(renamed.connections[0].id(), aid);
    assert_eq!(renamed.connections[0].name(), "Dry renamed");
    assert_eq!(
        proj_shell(&mut shell, &mut driver, wl, &left)["state"],
        left_before
    );
    assert_eq!(
        proj_shell(&mut shell, &mut driver, wr, &right)["state"],
        right_before
    );

    // Edits through two views to the same saved row cannot silently
    // overwrite each other even when the source identity is unchanged.
    for (w, view, name) in [(wl, &left, "Wet renamed"), (wr, &right, "Stale")] {
        mounted(
            &mut shell,
            &mut driver,
            w,
            view,
            &format!("edit.{}", bid.to_tagged()),
            None,
            true,
        );
        mounted(&mut shell, &mut driver, w, view, "name", Some(name), true);
    }
    mounted(&mut shell, &mut driver, wl, &left, "save", None, true);
    let current = fs::read(prefs.join("library-connections.json")).unwrap();
    mounted(&mut shell, &mut driver, wr, &right, "save", None, false);
    assert_eq!(
        fs::read(prefs.join("library-connections.json")).unwrap(),
        current
    );
    mounted(&mut shell, &mut driver, wr, &right, "cancel", None, true);

    // Put a concrete pinned import in the live ledger without starting a
    // worker. This exercises the service's no-change boundary deterministically.
    let id = ImportId::new(1417);
    let source = LocalFolderProvider::new(aid, &a)
        .unwrap()
        .pin(
            &RemoteAssetRef {
                provider: aid,
                locator: OpaqueLocator::new("take.wav").unwrap(),
            },
            &ProviderContext::new(PrincipalId::new("user").unwrap()),
        )
        .unwrap();
    let job_key = LibraryJobLedger::import_key(id);
    assert!(matches!(
        ledger.lock().unwrap().begin(
            job_key.clone(),
            LibraryJobKind::ImportSubmit,
            instance_of(&left),
            Some(id.to_tagged()),
            Some(ImportIntent {
                import_id: id,
                expected_project_revision: ProjectRevision(0),
                source,
                target: None
            }),
        ),
        LibraryJobBegin::Spawn { .. }
    ));
    let before = fs::read(prefs.join("library-connections.json")).unwrap();
    mounted(
        &mut shell,
        &mut driver,
        wr,
        &right,
        &format!("remove.{}", aid.to_tagged()),
        None,
        false,
    );
    assert_eq!(
        fs::read(prefs.join("library-connections.json")).unwrap(),
        before
    );
    assert_eq!(
        proj_shell(&mut shell, &mut driver, wl, &left)["state"]["pin"]["state"],
        "pinned"
    );
    assert_eq!(
        proj_shell(&mut shell, &mut driver, wr, &right)["state"],
        right_before
    );
    ledger.lock().unwrap().finish(
        &job_key,
        LibraryJobTerminal::Cancelled {
            resumable: false,
            stage: None,
        },
    );

    // Remove one connection; only its selected view loses its source pin.
    mounted(
        &mut shell,
        &mut driver,
        wr,
        &right,
        &format!("remove.{}", aid.to_tagged()),
        None,
        true,
    );
    let gone = proj_shell(&mut shell, &mut driver, wl, &left);
    assert!(gone["state"]["provider"].is_null());
    assert_eq!(gone["state"]["pin"]["state"], "idle");
    assert_eq!(
        proj_shell(&mut shell, &mut driver, wr, &right)["state"],
        right_before
    );
    assert_eq!(fs::read(a.join("take.wav")).unwrap(), b"dry");

    // A material source edit must retire the old identity and its pin,
    // unlike a label-only edit. It does not disturb the other mounted view.
    let c = files.join("c");
    fs::create_dir(&c).unwrap();
    fs::write(c.join("take.wav"), b"changed source").unwrap();
    let cid = synvelis_app::provider_id_for_root(&c.canonicalize().unwrap());
    for (slot, value) in [
        ("new_local", None),
        ("name", Some("Change source")),
        ("source", a.to_str()),
        ("save", None),
    ] {
        mounted(&mut shell, &mut driver, wl, &left, slot, value, true);
    }
    select_pin(&mut shell, &mut driver, wl, &left, aid);
    mounted(
        &mut shell,
        &mut driver,
        wl,
        &left,
        &format!("set_default.{}", aid.to_tagged()),
        None,
        true,
    );
    mounted(
        &mut shell,
        &mut driver,
        wl,
        &left,
        &format!("edit.{}", aid.to_tagged()),
        None,
        true,
    );
    mounted(
        &mut shell,
        &mut driver,
        wl,
        &left,
        "source",
        c.to_str(),
        true,
    );
    mounted(&mut shell, &mut driver, wl, &left, "save", None, true);
    let changed = LibraryConnections::load(&prefs).unwrap().unwrap();
    assert!(changed.connections.iter().all(|row| row.id() != aid));
    assert!(changed.connections.iter().any(|row| row.id() == cid));
    assert_eq!(changed.selected_id(), None);
    let left_state = proj_shell(&mut shell, &mut driver, wl, &left);
    assert!(left_state["state"]["provider"].is_null());
    assert_eq!(left_state["state"]["pin"]["state"], "idle");
    assert_eq!(
        proj_shell(&mut shell, &mut driver, wr, &right)["state"],
        right_before
    );
    assert_eq!(fs::read(a.join("take.wav")).unwrap(), b"dry");
    mounted(
        &mut shell,
        &mut driver,
        wl,
        &left,
        &format!("remove.{}", cid.to_tagged()),
        None,
        true,
    );
    mounted(
        &mut shell,
        &mut driver,
        wr,
        &right,
        &format!("set_default.{}", bid.to_tagged()),
        None,
        true,
    );

    // A supplied credential-shaped source cannot reach the durable file
    // or projection feedback. Failed save keeps the live registry.
    let before = fs::read(prefs.join("library-connections.json")).unwrap();
    mounted(&mut shell, &mut driver, wl, &left, "new_git", None, true);
    mounted(
        &mut shell,
        &mut driver,
        wl,
        &left,
        "name",
        Some("Invalid"),
        true,
    );
    mounted(
        &mut shell,
        &mut driver,
        wl,
        &left,
        "source",
        Some("https://user:PRIVATE_SENTINEL@example.invalid/repo"),
        true,
    );
    mounted(
        &mut shell,
        &mut driver,
        wl,
        &left,
        "mirror",
        files.0.to_str(),
        true,
    );
    mounted(&mut shell, &mut driver, wl, &left, "save", None, false);
    let projected = proj_shell(&mut shell, &mut driver, wl, &left);
    assert!(!projected.to_string().contains("PRIVATE_SENTINEL"));
    assert_eq!(
        fs::read(prefs.join("library-connections.json")).unwrap(),
        before
    );
    assert_eq!(
        proj_shell(&mut shell, &mut driver, wr, &right)["state"],
        right_before
    );
    mounted(&mut shell, &mut driver, wl, &left, "cancel", None, true);
    let settings = LibraryConnections::load(&prefs).unwrap().unwrap();
    assert_eq!(settings.connections.len(), 1);
    assert!(
        matches!(&settings.connections[0],LibraryConnection::LocalFolder {id,..} if *id == bid)
    );
    assert_eq!(settings.selected_id(), Some(bid));

    // An externally changed/corrupt authority must never be overwritten
    // or allow a failed settings Save to change the live provider state.
    let corrupt = b"{invalid";
    fs::write(prefs.join("library-connections.json"), corrupt).unwrap();
    mounted(
        &mut shell,
        &mut driver,
        wr,
        &right,
        &format!("remove.{}", bid.to_tagged()),
        None,
        false,
    );
    assert_eq!(
        fs::read(prefs.join("library-connections.json")).unwrap(),
        corrupt
    );
    assert_eq!(
        proj_shell(&mut shell, &mut driver, wr, &right)["state"],
        right_before
    );
}
