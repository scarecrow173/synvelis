//! ALIB-05 native mount wiring — headless lane (synvelis#89).
//!
//! Covers the *mount* half of the ALIB-05 native slice that
//! `tests/library_browser.rs` cannot: an `AssetLibrary` view opened
//! through `syn.library.visual{action:"open"}` mounts the
//! `syn.library.view` wire spec verbatim on a [`ViewHost`]
//! ([`mount_library_view`], the same contract
//! `mount_variant_diff_view` follows), the `NativeShell` +
//! `FakeDriver` lane attaches it as a registry-adopted dock-domain
//! view, and a `syn.library.*` dispatch re-reads the spec through
//! the op itself (the library model lives inside the sealed app's
//! `LibraryViews`, not in a shared screen-state cell).
//!
//! The provider backend is the product's own
//! `LocalFolderProvider` over a real temp-dir fixture — the same
//! provider kind `synvelis-native`'s `SYNVELIS_LIBRARY_DIR` wiring
//! binds — plus the real `ImportStore`/`LocalBlobDir`/
//! `StagedBlobPublisher` import ports.
//!
//! Real OS window/IME/pixel evidence stays a separate gate
//! (synvelis#114); nothing here asserts it.

mod common;
#[path = "library_native_mount/connections.rs"]
mod connections;
#[cfg(all(feature = "gpui-test", feature = "uitest"))]
#[path = "library_native_mount/gpui_delivery.rs"]
mod gpui_delivery;
#[cfg(any(
    all(feature = "gpui-test", feature = "uitest"),
    all(windows, feature = "real-os-scenario")
))]
#[path = "library_native_mount/local_widget_fixture.rs"]
mod local_widget_fixture;
#[cfg(all(windows, feature = "real-os-scenario"))]
#[path = "library_native_mount/real_os_import.rs"]
mod real_os_import;
#[path = "library_native_mount/provider_origin.rs"]
mod provider_origin;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::library::*;
use common::vcs::authority;
use ruviform_ui::BackendReport;
use ruviform_ui::dock::ViewInstanceId;
use ruviform_ui::ipc::{Event, Intent, codes};
use ruviform_ui::view::{ComponentKey, ViewEvent, ViewSpec};
use ruviform_ui::{DriverEvent, WindowDriver, WindowId, WindowLifecycle, WindowSpec};
use ruviform_ui_test::FakeDriver;
use serde_json::{Value, json};

use synvelis_app::screens::{MountSpec, PendingMount, mount_library_view};
use synvelis_app::{MainScreenState, NativeShell, SynvelisApp};
use synvelis_workspace::LibraryJobLedger;

/// `view-{n}` wire id → `ViewInstanceId`, the same parse
/// `synvelis-native::open_library_view` performs.
fn instance_of(view: &str) -> ViewInstanceId {
    view.strip_prefix("view-")
        .and_then(|n| n.parse::<u64>().ok())
        .and_then(ViewInstanceId::new)
        .expect("view id parses")
}

// ---------------------------------------------------------------------------
// mount: wire spec → ViewHost, verbatim
// ---------------------------------------------------------------------------

#[test]
fn library_view_mounts_wire_spec_verbatim() {
    let (mut app, lib_root, _proj) = app_with_local_provider(
        "verbatim",
        &[("a.wav", b"fixture-a"), ("sub/b.wav", b"fixture-b")],
    );
    let view = open_view(&mut app);
    let proj = proj(&mut app, &view);
    let spec: ViewSpec =
        serde_json::from_value(proj["spec"].clone()).expect("wire spec deserializes");

    let host = mount_library_view(
        &app.attach_epoch_allocator(),
        instance_of(&view),
        spec.clone(),
    )
    .expect("mount library view");
    assert_eq!(host.view_id(), instance_of(&view));
    // The mounted host carries exactly what `syn.library.view`
    // returned — the mount path never re-interprets the state into a
    // second spec shape.
    assert_eq!(host.spec(), Some(&spec));

    let keys: BTreeSet<String> = host.mounted_keys().iter().map(|k| k.0.clone()).collect();
    for expected in [
        "library.providers",
        "library.entries",
        "library.browse.refresh",
        "library.detail.selected",
        "library.preview.state",
        "library.import.state",
    ] {
        assert!(keys.contains(expected), "missing component {expected}");
    }
    let _ = std::fs::remove_dir_all(lib_root.parent().unwrap());
}

// ---------------------------------------------------------------------------
// real provider typed projection (browse / pin / preview surfaces)
// ---------------------------------------------------------------------------

#[test]
fn mounted_view_projects_real_local_folder_state() {
    let (mut app, lib_root, _proj) = app_with_local_provider(
        "typed",
        &[("a.wav", b"aaaa"), ("b.wav", b"bb"), ("sub/c.wav", b"cccc")],
    );
    let view = open_view(&mut app);

    // The product provider kind — a local-folder connection, not a
    // fixture double.
    let catalog = providers(&app);
    let list = catalog["providers"].as_array().expect("provider list");
    assert_eq!(list.len(), 1);
    assert_eq!(list[0]["kind"], "local-folder");
    assert_eq!(list[0]["id"], PROVIDER_TAG);

    action(
        &mut app,
        &view,
        json!({ "action": "provider.select", "provider": PROVIDER_TAG }),
    );
    action(&mut app, &view, json!({ "action": "browse.refresh" }));
    let v = proj(&mut app, &view);
    let locators: Vec<&str> = v["state"]["entries"]
        .as_array()
        .expect("browse entries")
        .iter()
        .map(|e| e["locator"].as_str().unwrap())
        .collect();
    // The real filesystem listing: two files + the `sub` container.
    assert!(locators.contains(&"a.wav"), "entries: {locators:?}");
    assert!(locators.contains(&"b.wav"), "entries: {locators:?}");
    assert!(locators.contains(&"sub"), "entries: {locators:?}");

    action(
        &mut app,
        &view,
        json!({ "action": "entry.select", "locator": "a.wav" }),
    );
    let v = proj(&mut app, &view);
    assert_eq!(v["state"]["selected_locator"], "a.wav");
    assert_eq!(v["state"]["stat"]["availability"]["state"], "available");

    action(
        &mut app,
        &view,
        json!({ "action": "entry.pin", "locator": "a.wav" }),
    );
    let v = proj(&mut app, &view);
    // ContentHash pin — the ConditionalStrong proof a real provider
    // reports, never `ImmutableObject` from a scripted fake.
    assert_eq!(v["state"]["pin"]["state"], "pinned");
    assert_eq!(v["state"]["pin"]["proof"], "conditional-strong");
    assert_eq!(v["state"]["pin"]["expected_size"], 4);

    action(
        &mut app,
        &view,
        json!({ "action": "preview.plan", "locator": "a.wav" }),
    );
    action(
        &mut app,
        &view,
        json!({ "action": "preview.fetch", "locator": "a.wav" }),
    );
    wait_job(&mut app, &preview_key(&view));
    let v = proj(&mut app, &view);
    assert_eq!(v["state"]["preview"]["state"], "ready");
    assert_eq!(v["state"]["preview"]["byte_len"], 4);

    // The typed state reaches the mounted spec verbatim — the wire
    // spec serialization carries the same pin/proof vocabulary.
    let spec_json = serde_json::to_string(&v["spec"]).unwrap();
    assert!(
        spec_json.contains("conditional-strong"),
        "pin proof must appear in the spec: {spec_json}"
    );
    let _ = std::fs::remove_dir_all(lib_root.parent().unwrap());
}

// ---------------------------------------------------------------------------
// real verified-import ports end-to-end
// ---------------------------------------------------------------------------

#[test]
fn import_submits_through_real_import_ports() {
    let (mut app, lib_root, project_dir) =
        app_with_local_provider("import", &[("a.wav", b"real-asset-bytes")]);
    let view = open_view(&mut app);
    action(
        &mut app,
        &view,
        json!({ "action": "provider.select", "provider": PROVIDER_TAG }),
    );
    action(&mut app, &view, json!({ "action": "browse.refresh" }));
    let rev_before = app.workspace().session().revision();

    action(
        &mut app,
        &view,
        json!({
            "action": "import.submit",
            "import_id": 7,
            "locator": "a.wav",
            "allow_full_object": true,
        }),
    );
    wait_job(&mut app, &import_key(7));
    let v = proj(&mut app, &view);
    let import = &v["state"]["import"];
    assert_eq!(import["state"], "committed-live", "state: {import}");
    assert_eq!(import["byte_len"], 16);
    assert!(import["asset_id"].is_string());
    assert!(import["source_id"].is_string());
    assert!(import["content_digest"].is_string());
    // CommittedLive advanced the live revision — the only sanctioned
    // project mutation on this surface.
    assert!(app.workspace().session().revision() > rev_before);
    // The verified blob landed in the real project media root.
    assert!(
        project_dir.join("media").join("blobs").exists(),
        "blob store must hold the committed object"
    );
    let _ = std::fs::remove_dir_all(lib_root.parent().unwrap());
}

#[test]
fn import_uses_the_displayed_pin_when_the_local_file_changes() {
    let (mut app, root, project) =
        app_with_local_provider("displayed-pin", &[("take.wav", b"take-A")]);
    let view = open_view(&mut app);
    action(
        &mut app,
        &view,
        json!({ "action": "provider.select", "provider": PROVIDER_TAG }),
    );
    let pin = json!({ "action": "entry.pin", "locator": "take.wav" });
    let submit = |id: u64| {
        json!({
            "action": "import.submit", "locator": "take.wav", "import_id": id
        })
    };
    action(&mut app, &view, pin.clone());
    let before = authority(&app);
    let original_pin = proj(&mut app, &view)["state"]["pin"].clone();
    assert_eq!(original_pin["state"], "pinned");

    // Same path and length, different bytes. Re-pinning at submit would
    // import take-B and advance the Project without the operator seeing B.
    std::fs::write(root.join("take.wav"), b"take-B").unwrap();
    action(&mut app, &view, submit(21));
    let failed = wait_job(&mut app, &import_key(21));
    assert_eq!(failed["terminal"]["kind"], "failed", "{failed}");
    assert_eq!(failed["terminal"]["reason"], "integrity-mismatch");
    assert_eq!(authority(&app), before);
    assert_eq!(proj(&mut app, &view)["state"]["pin"], original_pin);
    let replacement_digest = "a02b5dc725a43259dbca75725a407b97126bf024cfb47af4d1f6ca391ab9eec6";
    let replacement_blob = project.join("media/blobs/sha256").join(replacement_digest);
    assert!(!replacement_blob.exists());

    // Only an explicit new pin and a new intent select the replacement.
    action(&mut app, &view, pin);
    let replacement_pin = proj(&mut app, &view)["state"]["pin"].clone();
    assert_ne!(
        original_pin["proof_revision"],
        replacement_pin["proof_revision"]
    );
    action(&mut app, &view, submit(22));
    let committed = wait_job(&mut app, &import_key(22));
    assert_eq!(
        committed["terminal"]["kind"], "committed-live",
        "{committed}"
    );
    assert_eq!(
        proj(&mut app, &view)["state"]["import"]["content_digest"],
        replacement_digest
    );
    assert_eq!(std::fs::read(replacement_blob).unwrap(), b"take-B");
    assert_eq!(app.workspace().session().revision().0, before.0 + 1);
    let _ = std::fs::remove_dir_all(root.parent().unwrap());
}

// ---------------------------------------------------------------------------
// project-authority invariance (mount/attach/browse/pin/preview/close)
// ---------------------------------------------------------------------------

#[test]
fn mount_lifecycle_and_browse_ops_leave_project_authority_untouched() {
    let (mut app, lib_root, _proj) = app_with_local_provider("invariance", &[("a.wav", b"aaaa")]);
    let before = authority(&app);
    let view = open_view(&mut app);
    app.op_window_adopt(&json!({ "window_id": "w1", "title": "main" }))
        .expect("adopt w1");
    app.op_view_attach(&json!({ "view_id": view, "window_id": "w1" }))
        .expect("attach");
    action(
        &mut app,
        &view,
        json!({ "action": "provider.select", "provider": PROVIDER_TAG }),
    );
    action(&mut app, &view, json!({ "action": "browse.refresh" }));
    action(
        &mut app,
        &view,
        json!({ "action": "entry.select", "locator": "a.wav" }),
    );
    action(
        &mut app,
        &view,
        json!({ "action": "entry.pin", "locator": "a.wav" }),
    );
    action(
        &mut app,
        &view,
        json!({ "action": "preview.plan", "locator": "a.wav" }),
    );
    action(
        &mut app,
        &view,
        json!({ "action": "preview.fetch", "locator": "a.wav" }),
    );
    wait_job(&mut app, &preview_key(&view));
    app.op_view_detach(&json!({ "view_id": view }))
        .expect("detach");
    app.op_view_attach(&json!({ "view_id": view, "window_id": "w1" }))
        .expect("reattach");
    app.op_view_close(&json!({ "view_id": view }))
        .expect("close");
    assert_eq!(authority(&app), before);
    let _ = std::fs::remove_dir_all(lib_root.parent().unwrap());
}

// ---------------------------------------------------------------------------
// unbound backend: typed `unavailable`, never a panic or empty spec
// ---------------------------------------------------------------------------

#[test]
fn unbound_backend_ops_answer_typed_unavailable() {
    let mut app = SynvelisApp::new(BackendReport::available("gpui", "test-0.1".to_string()));
    // providers is an honest empty list, not an error.
    let catalog = providers(&app);
    assert_eq!(catalog["providers"], json!([]));

    // `open` still adopts the view — it is the *projection* that
    // needs the backend.
    let view = open_view(&mut app);
    let err = app
        .op_library_view(&json!({ "view_id": view }))
        .expect_err("unbound view read must fail");
    assert_eq!(err.code.as_str(), codes::UNAVAILABLE);
    let err = app
        .op_library_action(&json!({ "view_id": view, "action": "browse.refresh" }))
        .expect_err("unbound action must fail");
    assert_eq!(err.code.as_str(), codes::UNAVAILABLE);

    // The shell-side spec re-read path degrades identically — `None`,
    // never a fabricated spec, and the op error still reaches the
    // window as a typed result.
    let (mut shell, mut driver) = shell_harness(app);
    let w = ready_window(&mut shell, &mut driver);
    assert!(shell.library_view_spec(&view, &mut driver).is_none());
    let (ok, _data) = dispatch_op(
        &mut shell,
        &mut driver,
        w,
        "lib-action",
        "syn.library.action",
        json!({ "view_id": view, "action": "browse.refresh" }),
    );
    assert!(!ok, "unbound action must answer a typed failure");
}

// ---------------------------------------------------------------------------
// NativeShell + FakeDriver — mount record, attach, re-read, pool
// ---------------------------------------------------------------------------

fn shell_harness(app: SynvelisApp) -> (NativeShell, FakeDriver) {
    let shell = NativeShell::new(app, Duration::from_millis(16)).expect("compose shell");
    (shell, FakeDriver::new())
}

fn pump(shell: &mut NativeShell, driver: &mut FakeDriver) {
    driver.pump(&mut |ev, d| shell.handle(ev, d));
}

fn inject(shell: &mut NativeShell, driver: &mut FakeDriver, ev: DriverEvent) {
    driver.inject(ev);
    pump(shell, driver);
}

fn send_intent(shell: &mut NativeShell, driver: &mut FakeDriver, window: WindowId, intent: Intent) {
    inject(
        shell,
        driver,
        DriverEvent::Windowed {
            window,
            event: WindowLifecycle::Action(intent),
        },
    );
}

fn ready_window(shell: &mut NativeShell, driver: &mut FakeDriver) -> WindowId {
    let window = shell.open_main(driver).expect("main window");
    for event in [WindowLifecycle::Created, WindowLifecycle::Ready] {
        inject(shell, driver, DriverEvent::Windowed { window, event });
    }
    assert!(shell.is_ready(window));
    window
}

fn second_window(shell: &mut NativeShell, driver: &mut FakeDriver) -> WindowId {
    let window = driver
        .create_window(&WindowSpec::default())
        .expect("second driver window");
    for event in [WindowLifecycle::Created, WindowLifecycle::Ready] {
        inject(shell, driver, DriverEvent::Windowed { window, event });
    }
    assert!(shell.is_ready(window));
    window
}

/// Dispatches one `syn.*` op intent on `window` and returns the last
/// `(ok, data)` result pair — the same helper `vcs04_native_mount`
/// uses.
fn dispatch_op(
    shell: &mut NativeShell,
    driver: &mut FakeDriver,
    window: WindowId,
    id: &str,
    op: &str,
    params: Value,
) -> (bool, Option<Value>) {
    send_intent(shell, driver, window, Intent::new(id, op, params));
    driver
        .events_for(window)
        .iter()
        .filter_map(|e| match e {
            Event::Result {
                id: rid, ok, data, ..
            } if rid == id => Some((*ok, data.clone())),
            _ => None,
        })
        .next_back()
        .unwrap_or_else(|| panic!("no result for {id}"))
}

#[test]
fn native_shell_attaches_marks_dirty_and_re_reads_library_spec() {
    let (mut app, lib_root, _proj) = app_with_local_provider("shell", &[("a.wav", b"aaaa")]);
    let view = open_view(&mut app);
    let initial_spec: ViewSpec =
        serde_json::from_value(proj(&mut app, &view)["spec"].clone()).expect("wire spec");
    let (mut shell, mut driver) = shell_harness(app);
    let w1 = ready_window(&mut shell, &mut driver);
    let w2 = second_window(&mut shell, &mut driver);

    // The same mount record `open_windows` builds for the env-gated
    // library window — stored wire spec, no control subscriptions.
    let mut mount = PendingMount {
        window: w2,
        view_id: view.clone(),
        targets: Vec::new(),
        spec_kind: MountSpec::Library(instance_of(&view), Box::new(initial_spec.clone())),
        attached: false,
    };
    let attach = shell
        .attach_view(&mut driver, w2, &view, &[])
        .expect("attach library view");
    mount.attached = true;
    assert_eq!(attach["attached"], true);
    // A registry-adopted AssetLibrary view is dock-domain — the same
    // bookkeeping the VCS mount lane relies on.
    assert_eq!(attach["dock_domain"], true);
    assert_eq!(shell.view_window(&view), Some(w2));

    // `PendingMount::spec` returns the stored wire spec verbatim.
    assert_eq!(
        mount.spec(
            &MainScreenState::default(),
            &BTreeMap::new(),
            &BTreeMap::new()
        ),
        Some(initial_spec.clone())
    );

    // A `syn.library.*` dispatch through the window-intent path sets
    // the dirty mark the run loop polls.
    assert!(!shell.take_library_dirty());
    let (ok, _) = dispatch_op(
        &mut shell,
        &mut driver,
        w1,
        "provider-select",
        "syn.library.action",
        json!({ "view_id": view, "action": "provider.select", "provider": PROVIDER_TAG }),
    );
    assert!(ok);
    assert!(shell.take_library_dirty(), "library op must mark dirty");
    assert!(!shell.take_library_dirty(), "dirty mark consumes");

    // The re-read op returns the wire spec again — and it moved,
    // because provider.select + browse.refresh materialized entries.
    let (ok, _) = dispatch_op(
        &mut shell,
        &mut driver,
        w1,
        "browse-refresh",
        "syn.library.action",
        json!({ "view_id": view, "action": "browse.refresh" }),
    );
    assert!(ok);
    let fresh = shell
        .library_view_spec(&view, &mut driver)
        .expect("library spec re-read");
    assert_ne!(fresh, initial_spec, "spec must refresh after ops");

    // Window destroy pools the dock-domain view — the model survives
    // and the view still answers its projection op.
    inject(
        &mut shell,
        &mut driver,
        DriverEvent::Windowed {
            window: w2,
            event: WindowLifecycle::Destroyed,
        },
    );
    assert_eq!(shell.view_window(&view), None);
    let (ok, _data) = dispatch_op(
        &mut shell,
        &mut driver,
        w1,
        "view-after-destroy",
        "syn.library.view",
        json!({ "view_id": view }),
    );
    assert!(ok, "pooled library view must still answer syn.library.view");

    // And it closes cleanly through the library op.
    let (ok, _) = dispatch_op(
        &mut shell,
        &mut driver,
        w1,
        "lib-close",
        "syn.library.visual",
        json!({ "action": "close", "view_id": view }),
    );
    assert!(ok);
    let (ok, _) = dispatch_op(
        &mut shell,
        &mut driver,
        w1,
        "view-after-close",
        "syn.library.view",
        json!({ "view_id": view }),
    );
    assert!(!ok, "closed view must refuse syn.library.view");
    let _ = std::fs::remove_dir_all(lib_root.parent().unwrap());
}

// ---------------------------------------------------------------------------
// rvf.ui.command.v1 → synvelis.library admission + routing
// ---------------------------------------------------------------------------

fn mounted_row(shell: &NativeShell, view: &str, data: &Value) -> Intent {
    let spec = serde_json::from_value(data["spec"].clone()).unwrap();
    let mut host =
        mount_library_view(&shell.attach_epoch_allocator(), instance_of(view), spec).unwrap();
    host.select_row(
        host.generation(),
        &ComponentKey("library.entries".to_owned()),
        0,
    )
    .unwrap();
    let mut actions = host
        .drain_events()
        .into_iter()
        .filter_map(|event| match event {
            ViewEvent::Intent {
                intent,
                command_id,
                expect_receipt,
            } => Some(Intent::new(
                command_id.clone(),
                "rvf.ui.command.v1",
                json!({
                    "command_id": command_id, "expect_receipt": expect_receipt, "intent": intent,
                }),
            )),
            _ => None,
        });
    let command = actions.next().expect("table emitted one selection");
    assert!(actions.next().is_none());
    command
}

#[test]
fn delayed_row_from_previous_listing_cannot_select_the_replacement() {
    let (mut app, dir, _) =
        app_with_local_provider("stale-row", &[("a.wav", b"aaaa"), ("b.wav", b"bbbb")]);
    let view = open_view(&mut app);
    action(
        &mut app,
        &view,
        json!({"action":"provider.select", "provider":PROVIDER_TAG}),
    );
    action(&mut app, &view, json!({"action":"browse.refresh"}));
    let (mut shell, mut driver) = shell_harness(app);
    let w1 = ready_window(&mut shell, &mut driver);
    let w2 = second_window(&mut shell, &mut driver);
    shell.attach_view(&mut driver, w2, &view, &[]).unwrap();
    let old = proj_shell(&mut shell, &mut driver, w1, &view);
    let pending = mounted_row(&shell, &view, &old);
    let command_id = pending.id.clone();
    let first = old["state"]["entries"][0]["locator"].as_str().unwrap();
    assert!(matches!(first, "a.wav" | "b.wav"));
    std::fs::remove_file(dir.join(first)).unwrap();
    assert!(
        dispatch_op(
            &mut shell,
            &mut driver,
            w1,
            "replace",
            "syn.library.action",
            json!({"action":"browse.refresh", "view_id":view})
        )
        .0
    );
    send_intent(&mut shell, &mut driver, w2, pending);
    let results: Vec<_> = driver
        .events_for(w2)
        .into_iter()
        .filter(|e| matches!(e, Event::Result {id,..} if id == &command_id))
        .collect();
    assert!(matches!(results.as_slice(), [Event::Result {
        ok:false,error:Some(e),..}] if e.message == "stale-library-listing"));
    let legacy = library_intent(
        &view,
        "legacy",
        "library.entries",
        "select",
        &json!({"row":0}),
    );
    send_intent(&mut shell, &mut driver, w2, legacy);
    assert!(!result_ok(&driver, w2, "legacy"));
    let fresh = proj_shell(&mut shell, &mut driver, w1, &view);
    assert!(fresh["state"]["selected_locator"].is_null());
    let replacement = &fresh["state"]["entries"][0]["locator"];
    assert_ne!(first, replacement.as_str().unwrap());
    let mut current = mounted_row(&shell, &view, &fresh);
    let id = current.id.clone();
    let target = current.params["intent"]["target"].clone();
    for invalid in [
        "synvelis.library.entries.v1:01:2",
        "synvelis.library.entries.v1:+1:2",
        "synvelis.library.entries.v1:18446744073709551616:2",
        "synvelis.library.entries.v1:1:2:3",
    ] {
        current.params["intent"]["target"] = json!(invalid);
        send_intent(&mut shell, &mut driver, w2, current.clone());
        assert!(!result_ok(&driver, w2, &id));
    }
    current.params["intent"]["target"] = target;
    current.params["intent"]["control_id"] = json!("other.entries");
    send_intent(&mut shell, &mut driver, w2, current.clone());
    assert!(!result_ok(&driver, w2, &id));
    current.params["intent"]["control_id"] = json!("library.entries");
    for params in [
        json!({"row":-1}),
        json!({"row":0,"other":true}),
        json!({"row":1}),
    ] {
        current.params["intent"]["params"] = params;
        send_intent(&mut shell, &mut driver, w2, current.clone());
        assert!(!result_ok(&driver, w2, &id));
    }
    current.params["intent"]["params"] = json!({"row":0});
    send_intent(&mut shell, &mut driver, w2, current);
    assert!(result_ok(&driver, w2, &id));
    assert_eq!(
        &proj_shell(&mut shell, &mut driver, w1, &view)["state"]["selected_locator"],
        replacement
    );
    let _ = std::fs::remove_dir_all(dir.parent().unwrap());
}

#[test]
fn current_row_refuses_non_owner_and_emptied_list_without_side_effects() {
    let (mut app, dir, _) = app_with_local_provider("wrong-window-empty", &[("a.wav", b"aaaa")]);
    let view = open_view(&mut app);
    action(
        &mut app,
        &view,
        json!({"action":"provider.select","provider":PROVIDER_TAG}),
    );
    action(&mut app, &view, json!({"action":"browse.refresh"}));
    let (mut shell, mut driver) = shell_harness(app);
    let other = ready_window(&mut shell, &mut driver);
    let owner = second_window(&mut shell, &mut driver);
    shell.attach_view(&mut driver, owner, &view, &[]).unwrap();
    let listing = proj_shell(&mut shell, &mut driver, owner, &view);
    let pending = mounted_row(&shell, &view, &listing);
    let command_id = pending.id.clone();
    assert_eq!(pending.params["intent"]["origin_view"], view);
    let snapshot = |shell: &mut NativeShell, driver: &mut FakeDriver| {
        let state = proj_shell(shell, driver, owner, &view)["state"].clone();
        let (ok, project) = dispatch_op(
            shell,
            driver,
            owner,
            "oracle-project",
            "syn.project.info",
            json!({}),
        );
        assert!(ok);
        let (ok, imports) = dispatch_op(
            shell,
            driver,
            owner,
            "oracle-imports",
            "syn.library.imports",
            json!({}),
        );
        assert!(ok);
        json!({
            "selected": state["selected_locator"],
            "pin": state["pin"],
            "imports": imports.unwrap()["imports"],
            "revision": project.unwrap()["revision"],
            "jobs": jobs_on(shell, driver, owner, "oracle-jobs"),
        })
    };
    let reject_once = |driver: &FakeDriver, window, reason: &str| {
        let results: Vec<_> = driver
            .events_for(window)
            .into_iter()
            .filter(|event| matches!(event, Event::Result { id, .. } if id == &command_id))
            .collect();
        assert!(
            matches!(
                results.as_slice(),
                [Event::Result { ok:false, error:Some(error), .. }] if error.message.contains(reason)
            ),
            "{results:?}"
        );
    };
    let before = snapshot(&mut shell, &mut driver);
    send_intent(&mut shell, &mut driver, other, pending.clone());
    reject_once(&driver, other, "not this one");
    assert_eq!(snapshot(&mut shell, &mut driver), before);

    std::fs::remove_file(dir.join("a.wav")).unwrap();
    assert!(
        dispatch_op(
            &mut shell,
            &mut driver,
            other,
            "empty-replace",
            "syn.library.action",
            json!({"action":"browse.refresh","view_id":view}),
        )
        .0
    );
    let empty = proj_shell(&mut shell, &mut driver, owner, &view);
    assert_eq!(empty["state"]["entries"], json!([]));
    let before = snapshot(&mut shell, &mut driver);
    send_intent(&mut shell, &mut driver, owner, pending);
    reject_once(&driver, owner, "stale-library-listing");
    assert_eq!(snapshot(&mut shell, &mut driver), before);
    let _ = std::fs::remove_dir_all(dir.parent().unwrap());
}

/// Every mounted Asset Library control fires `rvf.ui.command.v1`
/// action intents carrying `params` — Buttons their declared payload,
/// the entries table `select{row}`. `decode_view_command`'s params
/// admission covers `synvelis.library`, so the command survives decode
/// and the shell routes it to `syn.library.action` — Button params
/// verbatim, the table row resolved to `entry.select{locator}`. A
/// params-carrying intent for any other non-view target still dies at
/// decode — the admission is narrow.
#[test]
fn library_command_intent_decodes_and_routes_to_library_action() {
    let (mut app, lib_root, _proj) =
        app_with_local_provider("wire", &[("a.wav", b"aaaa"), ("b.wav", b"bbbb")]);
    let view = open_view(&mut app);
    let (mut shell, mut driver) = shell_harness(app);
    let w1 = ready_window(&mut shell, &mut driver);
    let w2 = second_window(&mut shell, &mut driver);
    shell
        .attach_view(&mut driver, w2, &view, &[])
        .expect("attach library view");

    // Materialize the entries the table select resolves against —
    // the same op the existing tests drive.
    for (id, params) in [
        (
            "provider-select",
            json!({ "view_id": view, "action": "provider.select", "provider": PROVIDER_TAG }),
        ),
        (
            "browse-refresh",
            json!({ "view_id": view, "action": "browse.refresh" }),
        ),
    ] {
        let (ok, _) = dispatch_op(
            &mut shell,
            &mut driver,
            w1,
            id,
            "syn.library.action",
            params,
        );
        assert!(ok);
    }
    let _ = shell.take_library_dirty();

    // The entries table's own wire vocabulary, verbatim — row 0's
    // locator is whatever the real provider listing produced.
    let v = proj_shell(&mut shell, &mut driver, w1, &view);
    let first_locator = v["state"]["entries"][0]["locator"]
        .as_str()
        .expect("entry locator")
        .to_string();

    let row = mounted_row(&shell, &view, &v);
    // A mounted Button intent — `synvelis.library` target + params —
    // decodes (admission) and routes to `syn.library.action`.
    send_intent(
        &mut shell,
        &mut driver,
        w2,
        library_intent(
            &view,
            "lib-btn",
            "library.detail.pin.button",
            "entry.pin",
            &json!({ "locator": first_locator }),
        ),
    );
    assert!(
        result_ok(&driver, w2, "lib-btn"),
        "mounted Button command must settle ok"
    );
    let v = proj_shell(&mut shell, &mut driver, w1, &view);
    assert_eq!(v["state"]["pin"]["state"], "pinned");

    // The entries table fires `select{row}` — the shell resolves it to
    // `entry.select{locator}` against the live spec.
    let row_id = row.id.clone();
    send_intent(&mut shell, &mut driver, w2, row);
    assert!(
        result_ok(&driver, w2, &row_id),
        "entries select must resolve row→locator and settle ok"
    );
    let v = proj_shell(&mut shell, &mut driver, w1, &view);
    assert_eq!(v["state"]["selected_locator"], first_locator);
    assert!(
        shell.take_library_dirty(),
        "routed library action must mark dirty"
    );
    let _ = std::fs::remove_dir_all(lib_root.parent().unwrap());
}

/// The admission stays narrow — a params-carrying action intent for a
/// target the decoder does not admit still dies at decode with
/// `invalid_params`, never reaching a domain op.
#[test]
fn library_command_intent_rejects_params_on_non_admitted_target() {
    let (mut app, lib_root, _proj) = app_with_local_provider("reject", &[]);
    let view = open_view(&mut app);
    let (mut shell, mut driver) = shell_harness(app);
    let _w1 = ready_window(&mut shell, &mut driver);
    let w2 = second_window(&mut shell, &mut driver);
    shell
        .attach_view(&mut driver, w2, &view, &[])
        .expect("attach library view");

    send_intent(
        &mut shell,
        &mut driver,
        w2,
        Intent::new(
            "lib-bogus",
            "rvf.ui.command.v1",
            json!({
                "command_id": "lib-bogus",
                "expect_receipt": true,
                "intent": {
                    "kind": "action",
                    "target": "synvelis.unknown",
                    "control_id": "x",
                    "sequence": 1,
                    "origin_view": view,
                    "action": "entry.pin",
                    "params": { "locator": "a.wav" },
                },
            }),
        ),
    );
    assert!(
        !result_ok(&driver, w2, "lib-bogus"),
        "params on a non-admitted target must reject"
    );
    let _ = std::fs::remove_dir_all(lib_root.parent().unwrap());
}

/// Builds one `rvf.ui.command.v1` action intent the way a mounted
/// library control emits it — `synvelis.library` target, the control
/// key, the declared action and params.
fn library_intent(
    view: &str,
    command_id: &str,
    control_id: &str,
    action: &str,
    params: &Value,
) -> Intent {
    Intent::new(
        command_id,
        "rvf.ui.command.v1",
        json!({
            "command_id": command_id,
            "expect_receipt": true,
            "intent": {
                "kind": "action",
                "target": "synvelis.library",
                "control_id": control_id,
                "sequence": 1,
                "origin_view": view,
                "action": action,
                "params": params,
            },
        }),
    )
}

/// `syn.library.view` on `window` and unwrap its `(ok, data)` — the
/// shell-internal `proj` helper reaches the same op the wire serves.
fn proj_shell(
    shell: &mut NativeShell,
    driver: &mut FakeDriver,
    window: WindowId,
    view: &str,
) -> Value {
    let (ok, data) = dispatch_op(
        shell,
        driver,
        window,
        "proj",
        "syn.library.view",
        json!({ "view_id": view }),
    );
    assert!(ok, "syn.library.view must answer");
    data.expect("view data")
}

/// The last `Result` the driver recorded on `window` for `id`.
fn result_ok(driver: &FakeDriver, window: WindowId, id: &str) -> bool {
    driver
        .events_for(window)
        .iter()
        .filter_map(|e| match e {
            Event::Result { id: rid, ok, .. } if rid == id => Some(*ok),
            _ => None,
        })
        .next_back()
        .unwrap_or_else(|| panic!("no result for {id}"))
}

/// The run loop's dirty→re-read→push block for one `MountSpec::Library`
/// mount: re-reads the wire spec through `syn.library.view` and reports
/// it when it moved past `applied` (updating `applied`), `None` when
/// unchanged — the same compare-and-push `synvelis-native`'s run loop
/// performs per attached mount.
fn refresh_library_mount(
    shell: &mut NativeShell,
    driver: &mut FakeDriver,
    view: &str,
    applied: &mut ViewSpec,
) -> Option<ViewSpec> {
    let fresh = shell.library_view_spec(view, driver)?;
    if *applied == fresh {
        return None;
    }
    *applied = fresh.clone();
    Some(fresh)
}

fn fail_push() -> ruviform_ui::UiError {
    ruviform_ui::UiError::Host {
        message: "injected view delivery failure".to_string(),
    }
}

fn acknowledged(mount: &PendingMount) -> &ViewSpec {
    let MountSpec::Library(_, spec) = &mount.spec_kind else {
        panic!("library mount")
    };
    spec
}

#[test]
fn library_ack_retry_is_bounded_rereads_and_does_not_replay_sibling_or_action() {
    use std::cell::Cell;
    let (mut app, dir, _) = app_with_local_provider("ack-retry", &[("a.wav", b"a")]);
    let a = open_view(&mut app);
    let b = open_view(&mut app);
    let (mut shell, mut driver) = shell_harness(app);
    let w1 = ready_window(&mut shell, &mut driver);
    let w2 = second_window(&mut shell, &mut driver);
    let mut mounts = [(w1, &a), (w2, &b)].map(|(window, id)| {
        shell.attach_view(&mut driver, window, id, &[]).unwrap();
        let spec = shell.library_view_spec(id, &mut driver).unwrap();
        PendingMount {
            window,
            view_id: id.clone(),
            targets: Vec::new(),
            attached: true,
            spec_kind: MountSpec::Library(instance_of(id), Box::new(spec)),
        }
    });
    let first = acknowledged(&mounts[0]).clone();
    let attempts = Cell::new(0);
    let other = Cell::new(0);
    let fail = Cell::new(true);
    let push = |window, _: ViewSpec| {
        if window == w1 {
            attempts.set(attempts.get() + 1);
            if fail.get() {
                return Err(fail_push());
            }
        } else {
            other.set(other.get() + 1);
        }
        Ok(())
    };
    shell.refresh_library_mounts(&mut mounts, &[0, 1], &mut driver, push);
    assert_eq!((attempts.get(), other.get()), (1, 1));
    fail.set(false);
    shell.refresh_library_mounts(&mut mounts, &[], &mut driver, push);
    assert_eq!((attempts.get(), other.get()), (2, 1));
    fail.set(true);
    let action = |shell: &mut NativeShell, driver: &mut FakeDriver, name| {
        assert!(
            dispatch_op(
                shell,
                driver,
                w1,
                name,
                "syn.library.action",
                if name == "provider.select" {
                    json!({"action":name,"view_id":a, "provider":PROVIDER_TAG})
                } else {
                    json!({"action":name,"view_id":a})
                }
            )
            .0
        );
    };
    action(&mut shell, &mut driver, "provider.select");
    shell.refresh_library_mounts(&mut mounts, &[], &mut driver, push);
    assert_eq!(attempts.get(), 3);
    assert_eq!(acknowledged(&mounts[0]), &first);
    action(&mut shell, &mut driver, "browse.refresh");
    fail.set(false);
    let latest = shell.library_view_spec(&a, &mut driver).unwrap();
    assert_ne!(first, latest);
    shell.refresh_library_mounts(&mut mounts, &[], &mut driver, push);
    assert_eq!(acknowledged(&mounts[0]), &latest);
    assert_eq!(attempts.get(), 4);
    fail.set(true);
    action(&mut shell, &mut driver, "browse.refresh");
    for _ in 0..4 {
        shell.refresh_library_mounts(&mut mounts, &[], &mut driver, push);
    }
    assert_eq!(attempts.get(), 6);
    assert_eq!(acknowledged(&mounts[0]), &latest);
    action(&mut shell, &mut driver, "browse.refresh");
    shell.refresh_library_mounts(&mut mounts, &[], &mut driver, push);
    assert_eq!(attempts.get(), 7);
    assert!(
        dispatch_op(
            &mut shell,
            &mut driver,
            w1,
            "close",
            "syn.library.visual",
            json!({"action":"close","view_id":a})
        )
        .0
    );
    shell.refresh_library_mounts(&mut mounts, &[], &mut driver, push);
    assert_eq!((attempts.get(), other.get()), (7, 1));
    let _ = std::fs::remove_dir_all(dir.parent().unwrap());
}

// ---------------------------------------------------------------------------
// uitest adapter — the run loop's mount/push semantics on the seam
// ---------------------------------------------------------------------------

/// `PendingMount::Library` + the dirty-mark → `syn.library.view`
/// re-read → `SpecPush` path, exercised through the real
/// [`SynvelisTestApp`] adapter — the same semantics `synvelis-native`'s
/// run loop applies (the seam's whole point). Gated on `uitest`
/// because the adapter is.
#[cfg(feature = "uitest")]
#[test]
fn uitest_adapter_pushes_refreshed_library_spec() {
    use std::cell::RefCell;
    use std::rc::Rc;

    use ruviform_ui_test::TestApp;
    use synvelis_app::uitest::SynvelisTestApp;

    let (mut app, lib_root, _proj) = app_with_local_provider("uitest", &[("a.wav", b"aaaa")]);
    let view = open_view(&mut app);
    let initial_spec: ViewSpec =
        serde_json::from_value(proj(&mut app, &view)["spec"].clone()).expect("wire spec");
    let screen_state = app.main_screen_cell();
    let vcs_screens = app.vcs_screen_cell();
    let autx_screens = app.automation_screen_cell();
    let shell = NativeShell::new(app, Duration::from_millis(16)).expect("compose shell");
    let mut driver = FakeDriver::new();
    let lib_window = driver
        .create_window(&WindowSpec {
            title: "Synvelis — Asset Library".to_string(),
            ..WindowSpec::default()
        })
        .expect("library window");

    let pushes: Rc<RefCell<Vec<(WindowId, ViewSpec)>>> = Rc::new(RefCell::new(Vec::new()));
    let recorder = Rc::clone(&pushes);
    let mounts = vec![PendingMount {
        window: lib_window,
        view_id: view.clone(),
        targets: Vec::new(),
        spec_kind: MountSpec::Library(instance_of(&view), Box::new(initial_spec.clone())),
        attached: false,
    }];
    let mut test_app = SynvelisTestApp::new(
        shell,
        mounts,
        screen_state,
        vcs_screens,
        autx_screens,
        Box::new(move |window, spec| {
            recorder.borrow_mut().push((window, spec));
            if recorder.borrow().len() == 2 {
                return Err(fail_push());
            }
            Ok(())
        }),
    );

    // Created + Ready → attach + post-attach push of the stored spec.
    for event in [WindowLifecycle::Created, WindowLifecycle::Ready] {
        test_app.on_event(
            DriverEvent::Windowed {
                window: lib_window,
                event,
            },
            &mut driver,
        );
    }
    assert_eq!(pushes.borrow().len(), 1, "post-attach push expected");
    assert_eq!(pushes.borrow()[0], (lib_window, initial_spec.clone()));

    // A `syn.library.*` op over the seam's normal Action channel
    // marks dirty → the adapter re-reads and pushes the fresh spec.
    for params in [
        json!({ "view_id": view, "action": "provider.select", "provider": PROVIDER_TAG }),
        json!({ "view_id": view, "action": "browse.refresh" }),
    ] {
        test_app.on_event(
            DriverEvent::Windowed {
                window: lib_window,
                event: WindowLifecycle::Action(Intent::new("lib-op", "syn.library.action", params)),
            },
            &mut driver,
        );
        let before = pushes.borrow().len();
        test_app.on_event(DriverEvent::Tick, &mut driver);
        let attempts = pushes.borrow();
        if before == 2 {
            assert_eq!(attempts.len(), 3);
            assert_eq!(attempts[1], attempts[2]);
        } else {
            assert_eq!(attempts.len(), before);
        }
    }
    let pushes = pushes.borrow();
    assert_eq!(pushes.len(), 4, "initial, failed B, retried B, fresh C");
    let (_w, refreshed) = pushes.last().expect("a pushed refreshed spec");
    assert_ne!(refreshed, &initial_spec);
    // The refreshed spec is the wire projection again — entries the
    // real `LocalFolderProvider` listed now appear in it.
    let spec_json = serde_json::to_string(refreshed).unwrap();
    assert!(
        spec_json.contains("a.wav"),
        "browse entries must reach the pushed spec: {spec_json}"
    );
    drop(pushes);
    let _ = std::fs::remove_dir_all(lib_root.parent().unwrap());
}

/// ALIB-05-MW2 through the real [`SynvelisTestApp`] adapter: two
/// library mounts on separate windows both receive the fresh spec —
/// carrying the shared `job_key` row — once runtime job events mark
/// the library dirty, and the non-spawning window's pushed spec
/// supplies working cancel addressing.
#[cfg(feature = "uitest")]
#[allow(clippy::too_many_lines)] // sequential two-mount scenario
#[test]
fn uitest_adapter_pushes_job_projection_to_all_library_mounts() {
    use std::cell::RefCell;
    use std::rc::Rc;

    use ruviform_ui_test::TestApp;
    use synvelis_app::uitest::SynvelisTestApp;

    let gate = Gate::new();
    let (mut app, dir) = app_with_import_gate(
        "uitest-mw2",
        gate.clone(),
        vec![
            FakeProvider::new(1, true, true, true).with_asset_bytes(b"uitest-mw2-a"),
            FakeProvider::new(2, true, true, true).with_asset_bytes(b"uitest-mw2-b"),
        ],
    );
    let view_a = open_view(&mut app);
    let view_b = open_view(&mut app);
    for (view, provider) in [
        (view_a.as_str(), PROVIDER_TAG),
        (view_b.as_str(), PROVIDER_TAG_B),
    ] {
        action(
            &mut app,
            view,
            json!({ "action": "provider.select", "provider": provider }),
        );
        action(&mut app, view, json!({ "action": "browse.refresh" }));
    }
    let spec_a: ViewSpec =
        serde_json::from_value(proj(&mut app, &view_a)["spec"].clone()).expect("spec a");
    let spec_b: ViewSpec =
        serde_json::from_value(proj(&mut app, &view_b)["spec"].clone()).expect("spec b");
    let screen_state = app.main_screen_cell();
    let vcs_screens = app.vcs_screen_cell();
    let autx_screens = app.automation_screen_cell();
    let shell = NativeShell::new(app, Duration::from_millis(16)).expect("compose shell");
    let mut driver = FakeDriver::new();
    let win_a = driver
        .create_window(&WindowSpec::default())
        .expect("window a");
    let win_b = driver
        .create_window(&WindowSpec::default())
        .expect("window b");

    let pushes: Rc<RefCell<Vec<(WindowId, Value)>>> = Rc::new(RefCell::new(Vec::new()));
    let recorder = Rc::clone(&pushes);
    let mounts = vec![
        PendingMount {
            window: win_a,
            view_id: view_a.clone(),
            targets: Vec::new(),
            spec_kind: MountSpec::Library(instance_of(&view_a), Box::new(spec_a)),
            attached: false,
        },
        PendingMount {
            window: win_b,
            view_id: view_b.clone(),
            targets: Vec::new(),
            spec_kind: MountSpec::Library(instance_of(&view_b), Box::new(spec_b)),
            attached: false,
        },
    ];
    let mut test_app = SynvelisTestApp::new(
        shell,
        mounts,
        screen_state,
        vcs_screens,
        autx_screens,
        Box::new(move |window, spec| {
            recorder
                .borrow_mut()
                .push((window, serde_json::to_value(&spec).expect("spec json")));
            Ok(())
        }),
    );
    // Drive every event through `FakeDriver::pump` — the same path
    // the real run loop uses — so Ready bookkeeping delivers posted
    // events instead of backlogging them.
    let drive = |test_app: &mut SynvelisTestApp, driver: &mut FakeDriver, ev: DriverEvent| {
        driver.inject(ev);
        driver.pump(&mut |e, d| test_app.on_event(e, d));
    };
    for window in [win_a, win_b] {
        for event in [WindowLifecycle::Created, WindowLifecycle::Ready] {
            drive(
                &mut test_app,
                &mut driver,
                DriverEvent::Windowed { window, event },
            );
        }
    }
    assert_eq!(pushes.borrow().len(), 2, "post-attach push per mount");

    // Submit on window A — the runtime owns the worker; its job
    // events mark the library dirty on the next Tick and the adapter
    // pushes the fresh spec to every attached library mount.
    let import_id = 61_u64;
    let key = import_key(import_id);
    drive(
        &mut test_app,
        &mut driver,
        DriverEvent::Windowed {
            window: win_a,
            event: WindowLifecycle::Action(Intent::new(
                "submit-a",
                "syn.library.action",
                json!({
                    "view_id": view_a,
                    "action": "import.submit",
                    "import_id": import_id,
                    "locator": "loc-a",
                    "allow_full_object": true,
                }),
            )),
        },
    );

    let latest = |window: WindowId| -> Option<Value> {
        pushes
            .borrow()
            .iter()
            .rev()
            .find(|(w, _)| *w == window)
            .map(|(_, spec)| spec.clone())
    };
    bounded_wait(
        "both mounts pushed the running job spec",
        || {
            for _ in 0..8 {
                drive(&mut test_app, &mut driver, DriverEvent::Tick);
            }
            let row_a = spec_job_opt(&latest(win_a)?, &key)?.0;
            let row_b = spec_job_opt(&latest(win_b)?, &key)?.0;
            (row_a == row_b && row_a["state"] == "running").then_some(())
        },
        || "job spec never reached both mounts".to_string(),
    );

    // Cancel through window B's own pushed spec — the mounted control's
    // `job_key` addressing survives on the non-spawning window.
    let (_row, params) = spec_job(&latest(win_b).expect("window B spec"), &key);
    let params = params.expect("live job renders cancel params");
    drive(
        &mut test_app,
        &mut driver,
        DriverEvent::Windowed {
            window: win_b,
            event: WindowLifecycle::Action(library_intent(
                &view_b,
                "cancel-b",
                &format!("library.job.cancel.{key}"),
                "import.cancel",
                &params,
            )),
        },
    );
    assert!(result_ok(&driver, win_b, "cancel-b"));

    // The terminal event pushes done/cancelled to both mounts.
    bounded_wait(
        "both mounts pushed the terminal job spec",
        || {
            for _ in 0..8 {
                drive(&mut test_app, &mut driver, DriverEvent::Tick);
            }
            let row_a = spec_job_opt(&latest(win_a)?, &key)?.0;
            let row_b = spec_job_opt(&latest(win_b)?, &key)?.0;
            (row_a == row_b
                && row_a["state"] == "done"
                && row_a["terminal"] == "cancelled resumable=true")
                .then_some(())
        },
        || "terminal spec never reached both mounts".to_string(),
    );

    gate.open();
    let _ = std::fs::remove_dir_all(dir);
}

// ---------------------------------------------------------------------------
// ALIB-05-MW1 — two windows, concurrent gated imports, CAS/recovery
// (LIB-IMPORT-07 multiple windows, synvelis#89)
// ---------------------------------------------------------------------------

/// `syn.library.jobs` `jobs` array read through `window`'s intent
/// channel — the reconcile-first cross-window ledger projection.
fn jobs_on(
    shell: &mut NativeShell,
    driver: &mut FakeDriver,
    window: WindowId,
    id: &str,
) -> Vec<Value> {
    let (ok, data) = dispatch_op(shell, driver, window, id, "syn.library.jobs", json!({}));
    assert!(ok, "syn.library.jobs must answer on {id}");
    data.expect("jobs data")["jobs"]
        .as_array()
        .expect("jobs array")
        .clone()
}

/// The ledger entry for `key` inside a [`jobs_on`] payload.
fn ledger_entry(jobs: &[Value], key: &str) -> Value {
    jobs.iter()
        .find(|j| j["job_key"].as_str() == Some(key))
        .cloned()
        .unwrap_or_else(|| panic!("no ledger entry for {key}"))
}

/// `wait_job` for the shell lane — polls the reconcile-first
/// `syn.library.jobs` surface until `key` reaches `done`.
fn wait_job_on(
    shell: &mut NativeShell,
    driver: &mut FakeDriver,
    window: WindowId,
    ledger: &Arc<Mutex<LibraryJobLedger>>,
    key: &str,
) -> Value {
    let key = key.to_string();
    bounded_wait(
        &format!("job {key} done"),
        || {
            jobs_on(shell, driver, window, "wait-jobs")
                .iter()
                .find(|j| j["job_key"].as_str() == Some(key.as_str()))
                .filter(|j| j["state"].as_str() == Some("done"))
                .cloned()
        },
        || raw_job_timeout_diagnostic(ledger, &key, "done"),
    )
}

/// `ProviderId::new(2)` tagged form — the second fake provider each
/// window's view selects so the two imports carry distinct content.
const PROVIDER_TAG_B: &str = "provider-00000000000000000000000000000002";

/// First-submitted import's caller-chosen id — deliberately *larger*
/// than the second job's: pre-fix `reservation_floor` counted the
/// sibling manifest's `import_id`, so the smaller id submitted after
/// a durable sibling manifest died `job-state` (synvelis#1001). The
/// id is the idempotency key, not a generator reservation — sibling
/// staging state must never gate it.
const IMPORT_EARLY: u64 = 8;

/// Two `AssetLibrary` views on separate `NativeShell`+`FakeDriver`
/// windows share one project. Two distinct gated imports both reach
/// `commit-pending`; the next reconcile commits the lower-keyed one
/// and types the other `stale-revision` — one atomic pass, no
/// duplicate or corrupt commit. The origin window's `import.rebase` +
/// `import.retry` then converges, and both windows keep reading the
/// identical `syn.library.jobs` ledger throughout.
#[allow(clippy::too_many_lines)] // sequential two-window scenario
#[test]
fn two_windows_concurrent_imports_commit_one_and_stale_the_other() {
    let gate = Gate::new();
    // Distinct bytes per provider — identical content would share one
    // content-addressed blob destination and race `CreateNew` at
    // publish instead of exercising the commit CAS under test.
    let (mut app, dir) = app_with_import_gate(
        "mw1-cas",
        gate.clone(),
        vec![
            FakeProvider::new(1, true, true, true)
                .with_asset_bytes(b"mw1-asset-bytes-for-window-a"),
            FakeProvider::new(2, true, true, true)
                .with_asset_bytes(b"mw1-asset-bytes-for-window-b"),
        ],
    );
    let view_a = open_view(&mut app);
    let view_b = open_view(&mut app);
    let rev0 = app.workspace().session().revision().0;
    // The raw ledger handle survives the app sealing into the shell —
    // reads through it never reconcile, so both `commit-pending`
    // entries stay observable before any commit lands.
    let ledger = shared_job_ledger(&app);
    let (mut shell, mut driver) = shell_harness(app);
    let _main = ready_window(&mut shell, &mut driver);
    let w2 = second_window(&mut shell, &mut driver);
    let w3 = second_window(&mut shell, &mut driver);

    // One AssetLibrary view per window — the two-window contract.
    shell
        .attach_view(&mut driver, w2, &view_a, &[])
        .expect("attach view A");
    shell
        .attach_view(&mut driver, w3, &view_b, &[])
        .expect("attach view B");
    assert_eq!(shell.view_window(&view_a), Some(w2));
    assert_eq!(shell.view_window(&view_b), Some(w3));

    // Each view selects its own provider through its own window's
    // intent channel — the same op surface a mounted control drives.
    for (window, view, provider, tag) in [
        (w2, view_a.as_str(), PROVIDER_TAG, "a"),
        (w3, view_b.as_str(), PROVIDER_TAG_B, "b"),
    ] {
        for (op_id, action) in [
            (
                "provider-select",
                json!({ "action": "provider.select", "provider": provider }),
            ),
            ("browse-refresh", json!({ "action": "browse.refresh" })),
        ] {
            let mut params = action;
            params["view_id"] = json!(view);
            let (ok, _) = dispatch_op(
                &mut shell,
                &mut driver,
                window,
                &format!("{tag}-{op_id}"),
                "syn.library.action",
                params,
            );
            assert!(ok, "{tag}-{op_id} must answer ok");
        }
    }

    // Two distinct imports pinned to the same live revision — the CAS
    // collision under test. Distinct providers/locators and distinct
    // bytes keep the blob destinations apart so both reach
    // `commit-pending`; the ledger keys order by import id, so the
    // smaller id commits and the larger goes stale in one reconcile.
    //
    // Submit order is the deterministic synvelis#1001 race-1
    // interleaving: the first job's manifest must be durable before
    // the second submits, because pre-fix `reservation_floor` counted
    // the sibling's `import_id` — the second job's smaller
    // caller-chosen id then died `job-state`. Post-fix the floor
    // constrains generator draws only and never gates `import_id`, so
    // this ordering is harmless; the jobs still overlap fully because
    // the first is parked inside the publish gate while the second
    // runs its pipeline. Band order follows dispatch order, so the
    // second job's scratch draws land in the high band either way.
    let import_early = IMPORT_EARLY;
    let import_late = 7_u64;
    let key_early = import_key(import_early);
    let key_late = import_key(import_late);
    let (ok, _) = dispatch_op(
        &mut shell,
        &mut driver,
        w2,
        "submit-early",
        "syn.library.action",
        json!({
            "view_id": view_a.as_str(),
            "action": "import.submit",
            "import_id": import_early,
            "locator": "loc-a",
            "expected_project_revision": rev0,
            "allow_full_object": true,
        }),
    );
    assert!(ok, "submit-early must answer ok");
    // The early import's reservation is durable once its manifest
    // lands on disk — only then is the late job's floor scan
    // guaranteed to observe the sibling state the race needs.
    let manifest_early = dir
        .join("staging")
        .join(format!("import-{import_early:032x}"))
        .join("import-manifest.json");
    bounded_wait(
        "import-early durable manifest",
        || manifest_early.exists().then_some(()),
        || format!("manifest {} never appeared", manifest_early.display()),
    );
    let (ok, _) = dispatch_op(
        &mut shell,
        &mut driver,
        w3,
        "submit-late",
        "syn.library.action",
        json!({
            "view_id": view_b.as_str(),
            "action": "import.submit",
            "import_id": import_late,
            "locator": "loc-b",
            "expected_project_revision": rev0,
            "allow_full_object": true,
        }),
    );
    assert!(ok, "submit-late must answer ok");

    // Release the publish gate — both workers run to their park
    // boundary. The raw-ledger wait never reconciles, so both
    // `commit-pending` entries are observed before any commit lands.
    gate.open();
    for key in [&key_early, &key_late] {
        let diag_key = key.clone();
        bounded_wait(
            &format!("job {key} commit-pending"),
            || {
                raw_job(&ledger, key.as_str())
                    .filter(|j| j["pending_commit"].as_bool() == Some(true))
            },
            || raw_job_timeout_diagnostic(&ledger, &diag_key, "pending_commit"),
        );
    }

    // The first reconcile — dispatched on w2 — commits the lower-keyed
    // import (id 7) and types id 8 `stale-revision` in the same pass.
    let jobs_first = jobs_on(&mut shell, &mut driver, w2, "jobs-first");
    assert_eq!(jobs_first.len(), 2, "jobs: {jobs_first:?}");
    let done_early = ledger_entry(&jobs_first, &key_early);
    let done_late = ledger_entry(&jobs_first, &key_late);
    assert_eq!(done_early["state"], "done", "{done_early}");
    assert_eq!(done_late["state"], "done", "{done_late}");
    assert_eq!(
        done_late["terminal"]["kind"], "committed-live",
        "{done_late}"
    );
    assert_eq!(
        done_early["terminal"]["kind"], "stale-revision",
        "{done_early}"
    );
    // The CAS facts: 7 committed at rev0+1; 8 was rejected against the
    // moved live revision — expected/actual carried verbatim.
    assert_eq!(done_late["terminal"]["revision"].as_u64(), Some(rev0 + 1));
    assert_eq!(done_late["terminal"]["reused"].as_bool(), Some(false));
    assert_eq!(done_early["terminal"]["expected"].as_u64(), Some(rev0));
    assert_eq!(done_early["terminal"]["actual"].as_u64(), Some(rev0 + 1));

    // Both windows read the identical ledger — one source of truth,
    // never a per-window copy.
    let jobs_w3 = jobs_on(&mut shell, &mut driver, w3, "jobs-w3");
    assert_eq!(jobs_first, jobs_w3, "windows must read identical jobs");

    // Per-view surfaces: each spawning view materializes its own
    // terminal — committed-live on B, stale-revision on A.
    let proj_a = proj_shell(&mut shell, &mut driver, w2, &view_a);
    assert_eq!(proj_a["state"]["import"]["state"], "stale-revision");
    assert_eq!(proj_a["state"]["import"]["expected"].as_u64(), Some(rev0));
    assert_eq!(proj_a["state"]["import"]["actual"].as_u64(), Some(rev0 + 1));
    let proj_b = proj_shell(&mut shell, &mut driver, w3, &view_b);
    assert_eq!(proj_b["state"]["import"]["state"], "committed-live");

    // The origin window rebases the stale intent to live and retries
    // through the same op surface — `import.rebase` is synchronous,
    // `import.retry` re-enters the job lane under the same key.
    let (ok, _) = dispatch_op(
        &mut shell,
        &mut driver,
        w2,
        "rebase-early",
        "syn.library.action",
        json!({
            "view_id": view_a,
            "action": "import.rebase",
            "import_id": import_early,
            "expected_project_revision": rev0 + 1,
        }),
    );
    assert!(ok, "import.rebase must answer ok");
    let proj_a = proj_shell(&mut shell, &mut driver, w2, &view_a);
    assert!(
        proj_a["state"]["fault"].is_null(),
        "rebase must not record a fault: {proj_a}"
    );

    let (ok, _) = dispatch_op(
        &mut shell,
        &mut driver,
        w2,
        "retry-early",
        "syn.library.action",
        json!({ "view_id": view_a, "action": "import.retry" }),
    );
    assert!(ok, "import.retry must answer ok");
    let retried = wait_job_on(&mut shell, &mut driver, w2, &ledger, &key_early);
    assert_eq!(retried["terminal"]["kind"], "committed-live", "{retried}");
    assert_eq!(retried["terminal"]["revision"].as_u64(), Some(rev0 + 2));
    assert_eq!(retried["terminal"]["reused"].as_bool(), Some(false));

    // Post-retry both windows still read one identical ledger; the
    // two committed-live receipts are distinct commits at consecutive
    // revisions — no duplicate or corrupt commit remains.
    let jobs_final_a = jobs_on(&mut shell, &mut driver, w2, "jobs-final-a");
    let jobs_final_b = jobs_on(&mut shell, &mut driver, w3, "jobs-final-b");
    assert_eq!(jobs_final_a, jobs_final_b);
    assert_eq!(jobs_final_a.len(), 2, "jobs: {jobs_final_a:?}");
    let final_early = ledger_entry(&jobs_final_a, &key_early);
    let final_late = ledger_entry(&jobs_final_a, &key_late);
    assert_eq!(final_early["terminal"]["kind"], "committed-live");
    assert_eq!(final_late["terminal"]["kind"], "committed-live");
    assert_eq!(final_early["terminal"]["revision"].as_u64(), Some(rev0 + 2));
    assert_eq!(final_late["terminal"]["revision"].as_u64(), Some(rev0 + 1));
    assert_ne!(
        final_early["terminal"]["asset_id"],
        final_late["terminal"]["asset_id"]
    );
    assert_ne!(
        final_early["terminal"]["source_id"],
        final_late["terminal"]["source_id"]
    );

    // The durable manifest truth agrees: both imports applied exactly
    // once, the rebased one carrying the post-commit expectation.
    let (ok, data) = dispatch_op(
        &mut shell,
        &mut driver,
        w2,
        "imports",
        "syn.library.imports",
        json!({}),
    );
    assert!(ok, "syn.library.imports must answer");
    let imports = data.expect("imports data")["imports"]
        .as_array()
        .expect("imports array")
        .clone();
    assert_eq!(imports.len(), 2, "imports: {imports:?}");
    for row in &imports {
        assert_eq!(row["applied"].as_bool(), Some(true), "{row}");
        assert_eq!(row["stage"].as_str(), Some("committed"), "{row}");
    }
    let rebased = imports
        .iter()
        .find(|r| r["import_id"] == json!(format!("import-{import_early:032x}")))
        .expect("rebased import manifest row");
    assert_eq!(
        rebased["expected_project_revision"].as_u64(),
        Some(rev0 + 1),
        "rebase must persist the new expectation: {rebased}"
    );

    let _ = std::fs::remove_dir_all(dir);
}

/// Two `AssetLibrary` views on separate windows import byte-identical
/// assets through different providers — one content-addressed blob
/// destination. [`GatePublisher`] parks both publishes after their
/// `stat → NotFound`, so both `CreateNew`s race the same destination:
/// exactly one publishes, the loser re-observes the winner's verified
/// bytes and converges to `Reused` — the synvelis#1001 same-digest
/// residual race that used to die `recoverable{publish-failed}`. Both
/// still reach `commit-pending`; the ledger CAS types one
/// `stale-revision`, and rebase+retry converges it — one durable
/// manifest records `created`, the other `reused`.
#[allow(clippy::too_many_lines)] // sequential two-window scenario
#[test]
fn two_windows_same_digest_imports_converge_to_reuse() {
    let gate = Gate::new();
    // Identical bytes per provider — one content-addressed blob
    // destination, so the gated publishes race `CreateNew` instead of
    // the commit CAS the MW1 test exercises.
    let (mut app, dir) = app_with_import_gate(
        "mw1-same-digest",
        gate.clone(),
        vec![
            FakeProvider::new(1, true, true, true)
                .with_asset_bytes(b"mw1-shared-bytes-for-both-windows"),
            FakeProvider::new(2, true, true, true)
                .with_asset_bytes(b"mw1-shared-bytes-for-both-windows"),
        ],
    );
    let view_a = open_view(&mut app);
    let view_b = open_view(&mut app);
    let rev0 = app.workspace().session().revision().0;
    let ledger = shared_job_ledger(&app);
    let (mut shell, mut driver) = shell_harness(app);
    let _main = ready_window(&mut shell, &mut driver);
    let w2 = second_window(&mut shell, &mut driver);
    let w3 = second_window(&mut shell, &mut driver);

    shell
        .attach_view(&mut driver, w2, &view_a, &[])
        .expect("attach view A");
    shell
        .attach_view(&mut driver, w3, &view_b, &[])
        .expect("attach view B");
    assert_eq!(shell.view_window(&view_a), Some(w2));
    assert_eq!(shell.view_window(&view_b), Some(w3));

    for (window, view, provider, tag) in [
        (w2, view_a.as_str(), PROVIDER_TAG, "a"),
        (w3, view_b.as_str(), PROVIDER_TAG_B, "b"),
    ] {
        for (op_id, action) in [
            (
                "provider-select",
                json!({ "action": "provider.select", "provider": provider }),
            ),
            ("browse-refresh", json!({ "action": "browse.refresh" })),
        ] {
            let mut params = action;
            params["view_id"] = json!(view);
            let (ok, _) = dispatch_op(
                &mut shell,
                &mut driver,
                window,
                &format!("{tag}-{op_id}"),
                "syn.library.action",
                params,
            );
            assert!(ok, "{tag}-{op_id} must answer ok");
        }
    }

    // Concurrent submits — small caller-chosen ids must not be gated
    // by sibling staging state (synvelis#1001 race 1).
    let import_a = 7_u64;
    let import_b = 8_u64;
    let key_a = import_key(import_a);
    let key_b = import_key(import_b);
    let (ok, _) = dispatch_op(
        &mut shell,
        &mut driver,
        w2,
        "submit-a",
        "syn.library.action",
        json!({
            "view_id": view_a.as_str(),
            "action": "import.submit",
            "import_id": import_a,
            "locator": "loc-a",
            "expected_project_revision": rev0,
            "allow_full_object": true,
        }),
    );
    assert!(ok, "submit-a must answer ok");
    let (ok, _) = dispatch_op(
        &mut shell,
        &mut driver,
        w3,
        "submit-b",
        "syn.library.action",
        json!({
            "view_id": view_b.as_str(),
            "action": "import.submit",
            "import_id": import_b,
            "locator": "loc-b",
            "expected_project_revision": rev0,
            "allow_full_object": true,
        }),
    );
    assert!(ok, "submit-b must answer ok");

    // Release both publishes together — the `CreateNew` race fires on
    // the shared destination. Pre-fix the loser died
    // `recoverable{publish-failed}` here; post-fix it re-observes and
    // reuses, so both park at `commit-pending`.
    gate.open();
    for key in [&key_a, &key_b] {
        let diag_key = key.clone();
        bounded_wait(
            &format!("job {key} commit-pending"),
            || {
                raw_job(&ledger, key.as_str())
                    .filter(|j| j["pending_commit"].as_bool() == Some(true))
            },
            || raw_job_timeout_diagnostic(&ledger, &diag_key, "pending_commit"),
        );
    }

    // One reconcile commits the lower-keyed import and types the
    // other `stale-revision` — the CAS contract is unchanged by the
    // publish convergence.
    let jobs_first = jobs_on(&mut shell, &mut driver, w2, "jobs-first");
    assert_eq!(jobs_first.len(), 2, "jobs: {jobs_first:?}");
    let done_a = ledger_entry(&jobs_first, &key_a);
    let done_b = ledger_entry(&jobs_first, &key_b);
    assert_eq!(done_a["terminal"]["kind"], "committed-live", "{done_a}");
    assert_eq!(done_b["terminal"]["kind"], "stale-revision", "{done_b}");
    assert_eq!(done_a["terminal"]["revision"].as_u64(), Some(rev0 + 1));
    assert_eq!(done_b["terminal"]["expected"].as_u64(), Some(rev0));
    assert_eq!(done_b["terminal"]["actual"].as_u64(), Some(rev0 + 1));

    // Rebase + retry converges the stale import — the reused blob
    // commits cleanly at the moved revision.
    let (ok, _) = dispatch_op(
        &mut shell,
        &mut driver,
        w3,
        "rebase-b",
        "syn.library.action",
        json!({
            "view_id": view_b,
            "action": "import.rebase",
            "import_id": import_b,
            "expected_project_revision": rev0 + 1,
        }),
    );
    assert!(ok, "import.rebase must answer ok");
    let (ok, _) = dispatch_op(
        &mut shell,
        &mut driver,
        w3,
        "retry-b",
        "syn.library.action",
        json!({ "view_id": view_b, "action": "import.retry" }),
    );
    assert!(ok, "import.retry must answer ok");
    let retried = wait_job_on(&mut shell, &mut driver, w3, &ledger, &key_b);
    assert_eq!(retried["terminal"]["kind"], "committed-live", "{retried}");
    assert_eq!(retried["terminal"]["revision"].as_u64(), Some(rev0 + 2));

    // Durable truth: both manifests recorded one measured digest, one
    // `created` and one `reused` materialization — the race resolved
    // to content-addressed reuse, never a second blob or a failure.
    let mut materialized = Vec::new();
    let mut digests = Vec::new();
    for import_id in [import_a, import_b] {
        let manifest_path = dir
            .join("staging")
            .join(format!("import-{import_id:032x}"))
            .join("import-manifest.json");
        let manifest: Value = serde_json::from_str(
            &std::fs::read_to_string(&manifest_path)
                .unwrap_or_else(|e| panic!("read {}: {e}", manifest_path.display())),
        )
        .expect("manifest json");
        materialized.push(manifest["materialized"].as_str().map(str::to_string));
        digests.push(manifest["content_digest"].clone());
    }
    materialized.sort();
    assert_eq!(
        materialized,
        vec![Some("created".to_string()), Some("reused".to_string())],
        "one import must create the blob, the other reuse it"
    );
    assert_eq!(digests[0], digests[1], "same bytes must measure one digest");

    let _ = std::fs::remove_dir_all(dir);
}

// ---------------------------------------------------------------------------
// ALIB-05-MW2 — job projection into every attached window's spec
// (synvelis#89)
// ---------------------------------------------------------------------------

/// Two `AssetLibrary` views on separate windows share the app-owned
/// ledger *through the spec itself*: a job submitted on window A
/// appears — keyed by `job_key`, with a `job_key`-addressed cancel
/// affordance — in the fresh spec BOTH mounted windows receive once
/// the runtime job events mark the library dirty. The non-spawning
/// view's own browse/import surfaces stay view-local; only the jobs
/// projection is shared.
#[allow(clippy::too_many_lines)] // sequential two-window scenario
#[test]
fn two_windows_observe_same_job_and_cancel_cross_view() {
    let gate = Gate::new();
    let (mut app, dir) = app_with_import_gate(
        "mw2-projection",
        gate.clone(),
        vec![
            FakeProvider::new(1, true, true, true)
                .with_asset_bytes(b"mw2-asset-bytes-for-window-a")
                .with_page(page(
                    vec![entry("a.wav", "loc-a", synvelis_library::EntryKind::Asset)],
                    synvelis_library::Coverage::Complete,
                    None,
                )),
            FakeProvider::new(2, true, true, true)
                .with_asset_bytes(b"mw2-asset-bytes-for-window-b")
                .with_page(page(
                    vec![entry("b.wav", "loc-b", synvelis_library::EntryKind::Asset)],
                    synvelis_library::Coverage::Complete,
                    None,
                )),
        ],
    );
    let view_a = open_view(&mut app);
    let view_b = open_view(&mut app);
    // Each view selects its own provider and browses before sealing —
    // the view-local state the job projection must not cross.
    for (view, provider) in [
        (view_a.as_str(), PROVIDER_TAG),
        (view_b.as_str(), PROVIDER_TAG_B),
    ] {
        action(
            &mut app,
            view,
            json!({ "action": "provider.select", "provider": provider }),
        );
        action(&mut app, view, json!({ "action": "browse.refresh" }));
    }
    let spec_a: ViewSpec =
        serde_json::from_value(proj(&mut app, &view_a)["spec"].clone()).expect("spec a");
    let spec_b: ViewSpec =
        serde_json::from_value(proj(&mut app, &view_b)["spec"].clone()).expect("spec b");
    let ledger = shared_job_ledger(&app);
    let (mut shell, mut driver) = shell_harness(app);
    let _main = ready_window(&mut shell, &mut driver);
    let w2 = second_window(&mut shell, &mut driver);
    let w3 = second_window(&mut shell, &mut driver);
    shell
        .attach_view(&mut driver, w2, &view_a, &[])
        .expect("attach view A");
    shell
        .attach_view(&mut driver, w3, &view_b, &[])
        .expect("attach view B");
    assert_eq!(shell.view_window(&view_a), Some(w2));
    assert_eq!(shell.view_window(&view_b), Some(w3));

    // The applied spec each mount holds — captured after browse, so
    // the first job-driven refresh below is attributable to the
    // ledger projection alone.
    let mut applied_a = spec_a;
    let mut applied_b = spec_b;
    let _ = shell.take_library_dirty();

    // Submit on window A — the runtime owns the worker and its job
    // events buffer until the next Tick drains them.
    let import_id = 51_u64;
    let key = import_key(import_id);
    let (ok, _) = dispatch_op(
        &mut shell,
        &mut driver,
        w2,
        "submit-a",
        "syn.library.action",
        json!({
            "view_id": view_a.as_str(),
            "action": "import.submit",
            "import_id": import_id,
            "locator": "loc-a",
            "allow_full_object": true,
        }),
    );
    assert!(ok, "submit must answer ok");
    let _ = shell.take_library_dirty(); // the action dispatch's own mark

    // Parked mid-publish — progress events are buffered in the runtime.
    let diag_key = key.clone();
    bounded_wait(
        &format!("job {key} materializing"),
        || raw_job(&ledger, key.as_str()).filter(|j| j["stage"].as_str() == Some("materializing")),
        || raw_job_timeout_diagnostic(&ledger, &diag_key, "materializing"),
    );

    // Tick drains the buffered job events → dirty → the run loop's
    // per-mount re-read pushes a fresh spec to BOTH windows.
    inject(&mut shell, &mut driver, DriverEvent::Tick);
    assert!(
        shell.take_library_dirty(),
        "runtime job events must mark the library dirty"
    );
    let push_a = refresh_library_mount(&mut shell, &mut driver, &view_a, &mut applied_a)
        .expect("window A must receive the job spec");
    let push_b = refresh_library_mount(&mut shell, &mut driver, &view_b, &mut applied_b)
        .expect("window B must receive the job spec");

    // Both windows project the SAME ledger row — `job_key`-addressed —
    // while their browse surfaces stay view-local.
    let spec_json_a = serde_json::to_value(&push_a).expect("spec a json");
    let spec_json_b = serde_json::to_value(&push_b).expect("spec b json");
    let (row_a, cancel_a) = spec_job(&spec_json_a, &key);
    let (row_b, cancel_b) = spec_job(&spec_json_b, &key);
    assert_eq!(
        row_a, row_b,
        "both windows must project the identical job row"
    );
    assert_eq!(row_a["kind"], "import-submit");
    assert_eq!(row_a["state"], "running");
    assert_eq!(row_a["stage"], "materializing");
    let cancel_a = cancel_a.expect("live job renders cancel on window A");
    let cancel_b = cancel_b.expect("live job renders cancel on window B");
    assert_eq!(cancel_a, cancel_b);
    assert_eq!(cancel_a, json!({ "job_key": key }));
    let spec_text_a = serde_json::to_string(&spec_json_a).unwrap();
    let spec_text_b = serde_json::to_string(&spec_json_b).unwrap();
    assert!(spec_text_a.contains("loc-a") && !spec_text_a.contains("loc-b"));
    assert!(spec_text_b.contains("loc-b") && !spec_text_b.contains("loc-a"));

    // The non-spawning window's own pushed spec supplies the cancel
    // addressing — a mounted `rvf.ui.command.v1` press lands the same
    // typed cancel the op surface answers.
    send_intent(
        &mut shell,
        &mut driver,
        w3,
        library_intent(
            &view_b,
            "cancel-b",
            &format!("library.job.cancel.{key}"),
            "import.cancel",
            &cancel_b,
        ),
    );
    assert!(
        result_ok(&driver, w3, "cancel-b"),
        "cross-view cancel must answer ok"
    );
    let diag_key = key.clone();
    let done = bounded_wait(
        &format!("job {key} done"),
        || raw_job(&ledger, key.as_str()).filter(|j| j["state"].as_str() == Some("done")),
        || raw_job_timeout_diagnostic(&ledger, &diag_key, "done"),
    );
    assert_eq!(done["terminal"]["kind"], "cancelled", "{done}");
    assert_eq!(done["terminal"]["resumable"], true, "{done}");

    // The terminal event marks dirty again — both windows' next specs
    // project done/cancelled with no cancel affordance left.
    inject(&mut shell, &mut driver, DriverEvent::Tick);
    let _ = shell.take_library_dirty();
    let push_a = refresh_library_mount(&mut shell, &mut driver, &view_a, &mut applied_a)
        .expect("window A must receive the terminal spec");
    let push_b = refresh_library_mount(&mut shell, &mut driver, &view_b, &mut applied_b)
        .expect("window B must receive the terminal spec");
    let (row_a, cancel_a) = spec_job(&serde_json::to_value(&push_a).unwrap(), &key);
    let (row_b, cancel_b) = spec_job(&serde_json::to_value(&push_b).unwrap(), &key);
    assert_eq!(row_a["state"], "done");
    assert_eq!(row_a["terminal"], "cancelled resumable=true");
    assert_eq!(row_a, row_b);
    assert_eq!(cancel_a, None, "done jobs render no cancel affordance");
    assert_eq!(cancel_b, None);

    // View-local surfaces stayed put: B's own import state is idle and
    // its provider selection is its own; A reads the materialized
    // cancel on its import surface.
    let v_a = proj_shell(&mut shell, &mut driver, w2, &view_a);
    let v_b = proj_shell(&mut shell, &mut driver, w3, &view_b);
    assert_eq!(v_a["state"]["import"]["state"], "cancelled");
    assert_eq!(v_b["state"]["import"]["state"], "idle");
    assert_eq!(v_b["state"]["provider"], PROVIDER_TAG_B);
    assert_eq!(v_a["state"]["provider"], PROVIDER_TAG);

    gate.open();
    let _ = std::fs::remove_dir_all(dir);
}

/// An import is one project-owned job even if the dock window that
/// submitted it disappears while publishing. Preview cancellation stays
/// window-scoped; closing this origin must not cancel a committed import.
#[test]
fn project_import_survives_origin_window_close_with_one_receipt_and_job() {
    let gate = Gate::new();
    let (mut app, dir) = app_with_import_gate(
        "project-job-origin-close",
        gate.clone(),
        vec![
            FakeProvider::new(1, true, true, true)
                .with_asset_bytes(b"one project-owned asset")
                .with_page(page(
                    vec![entry(
                        "take.wav",
                        "shared-locator",
                        synvelis_library::EntryKind::Asset,
                    )],
                    synvelis_library::Coverage::Complete,
                    None,
                )),
        ],
    );
    let a = open_view(&mut app);
    let b = open_view(&mut app);
    action(
        &mut app,
        &a,
        json!({"action":"provider.select","provider":PROVIDER_TAG}),
    );
    action(&mut app, &a, json!({"action":"browse.refresh"}));
    let ledger = shared_job_ledger(&app);
    let (mut shell, mut driver) = shell_harness(app);
    let wa = ready_window(&mut shell, &mut driver);
    let wb = second_window(&mut shell, &mut driver);
    shell.attach_view(&mut driver, wa, &a, &[]).unwrap();
    shell.attach_view(&mut driver, wb, &b, &[]).unwrap();
    let submit_params = |id| {
        json!({
            "view_id":a,
            "action":"import.submit",
            "import_id":id,
            "locator":"shared-locator",
            "allow_full_object":true,
        })
    };
    // Project-owned lifetime does not permit a sibling window to
    // impersonate another live view's import origin.
    let (ok, _) = dispatch_op(
        &mut shell,
        &mut driver,
        wb,
        "foreign-origin",
        "syn.library.action",
        submit_params(88_u64),
    );
    assert!(!ok);
    assert!(raw_job(&ledger, import_key(88).as_str()).is_none());
    let key = import_key(89);
    let (ok, _) = dispatch_op(
        &mut shell,
        &mut driver,
        wa,
        "origin-import",
        "syn.library.action",
        submit_params(89),
    );
    assert!(ok);
    let receipts = |window| {
        driver
            .events_for(window)
            .iter()
            .filter(|event| matches!(event, Event::Result { id, .. } if id == "origin-import"))
            .count()
    };
    assert_eq!(receipts(wa), 1);
    assert_eq!(receipts(wb), 0);
    bounded_wait(
        "project import entered publishing before origin closes",
        || raw_job(&ledger, key.as_str()).filter(|j| j["stage"] == "materializing"),
        || raw_job_timeout_diagnostic(&ledger, &key, "materializing"),
    );
    driver.destroy_window(wa).unwrap();
    pump(&mut shell, &mut driver);
    assert!(!driver.windows().contains(&wa));
    assert_eq!(shell.view_window(&b), Some(wb));
    assert!(shell.is_ready(wb));
    gate.open();
    let done = wait_job_on(&mut shell, &mut driver, wb, &ledger, &key);
    assert_eq!(done["terminal"]["kind"], "committed-live", "{done}");
    let jobs = jobs_on(&mut shell, &mut driver, wb, "one-project-job");
    assert_eq!(jobs.iter().filter(|row| row["job_key"] == key).count(), 1);
    assert_eq!(
        proj_shell(&mut shell, &mut driver, wb, &b)["state"]["import"]["state"],
        "idle"
    );
    let _ = std::fs::remove_dir_all(dir);
}
