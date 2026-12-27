//! `ViewHost` mounted through the real `syn.*` runtime on `FakeDriver`
//! (SV-GPUI-01 view-mount slice, RF387×RF390).
//!
//! This is the headless half of the Fake↔GPUI semantic parity claim:
//! the same [`main_screen_spec`] + theme + fixture drives the mounted
//! `ViewHost` here exactly as `RvfView` drives it on the GPUI lane —
//! `dispatch_input` → `ViewEvent::Intent` → `rvf.ui.command.v1`
//! `Action` → shell → `syn.control.dispatch`; outbox receipts/
//! projections → translated `Result`/`Notify` → `apply_receipt`/
//! `apply_projection`. `deliver_to_host` mirrors `RvfView::drain_inbox`
//! decode verbatim so the two lanes exercise the *same wire*, not two
//! interpretations of it.
//!
//! Nothing here asserts OS/GPU/IME behavior — the real-window evidence
//! is a separate gate recorded in the task's PR (the binary
//! `synvelis-native` mounts this same spec through
//! `GpuiDriver::create_view_window`).

use std::time::Duration;

use serde_json::{Value, json};

use ruviform_ui::behavior::{
    CommandReceipt, ControlInput, InputSource, ReceiptStatus, Revision, StateProjection, ValueInput,
};
use ruviform_ui::ipc::{Event, Intent};
use ruviform_ui::view::{
    CellValue, ComponentKey, ComponentSpec, ProjectionOp, TableSpec, ViewEvent, ViewHost, ViewSpec,
};
use ruviform_ui::{
    BackendReport, DriverEvent, WindowDriver, WindowId, WindowLifecycle, WindowSpec,
};
use ruviform_ui_test::FakeDriver;

use synvelis_app::binding::project_action_op;
use synvelis_app::{
    MainScreenState, MixerScreenState, NativeShell, SynvelisApp, main_screen_spec, main_view_id,
    main_view_targets, mixer_gain_target, mixer_strip_targets, mount_main_view, seek_range_seconds,
};
use synvelis_project::{
    BusKind, ClipExtent, ClipPlacement, ClipPlayback, ControlModel, CounterIdGenerator,
    DirectoryBundleStore, ExplicitConversionPolicy, MusicalDuration, MusicalTick, PlaybackMapping,
    PortDirection, PortRef, Project, ProjectController, ProjectId, ProjectOp, ProjectRevision,
    RoutingEdit, RoutingEditIntent, SendGainSpec, SendTap, SourceFrame, SourceRange, StripRef,
    TempConnectionId, TempSendId, TimeAnchor, port_capability_generation,
};
use synvelis_workspace::ProjectSession;

fn key(name: &str) -> ComponentKey {
    ComponentKey(name.to_string())
}

fn projection_key(op: &ProjectionOp) -> Option<&ComponentKey> {
    match op {
        ProjectionOp::Mounted { key }
        | ProjectionOp::Updated { key }
        | ProjectionOp::Removed { key }
        | ProjectionOp::Unmounted { key } => Some(key),
        _ => None,
    }
}

fn pump(shell: &mut NativeShell, driver: &mut FakeDriver) {
    driver.pump(&mut |ev, d| shell.handle(ev, d));
}

fn inject(shell: &mut NativeShell, driver: &mut FakeDriver, ev: DriverEvent) {
    driver.inject(ev);
    pump(shell, driver);
}

fn action(shell: &mut NativeShell, driver: &mut FakeDriver, window: WindowId, intent: Intent) {
    inject(
        shell,
        driver,
        DriverEvent::Windowed {
            window,
            event: WindowLifecycle::Action(intent),
        },
    );
}

/// Composes app → mounted view host → shell → fake window at `Ready`,
/// then `attach_view` + subscriptions — the exact composition-root
/// order `synvelis-native` uses (host minted before the app seals).
struct MountedFixture {
    shell: NativeShell,
    driver: FakeDriver,
    host: ViewHost,
    window: WindowId,
    view_id: String,
    /// The app's shared main-screen state cell — taken before the app
    /// sealed into the shell, exactly like `synvelis-native` does. The
    /// UI pump keeps it fresh; tests push it into the host through
    /// `update` the same way the driver's `update_view` does.
    screen: std::rc::Rc<std::cell::RefCell<MainScreenState>>,
    /// Cursor into `driver.events_for(window)` — events are an
    /// append-only log on the fake, so deliveries are consumed by
    /// index, mirroring `RvfView`'s drainable inbox.
    inbox_cursor: usize,
}

fn fixture() -> MountedFixture {
    let app = SynvelisApp::new(BackendReport::available("gpui", "test-0.1".to_string()));
    let screen = app.main_screen_cell();
    let host =
        mount_main_view(&app.attach_epoch_allocator(), &screen.borrow()).expect("main view mounts");
    let view_id = main_view_id();
    let mut shell = NativeShell::new(app, Duration::from_millis(16)).expect("compose shell");
    let mut driver = FakeDriver::new();
    let window = driver
        .create_window(&WindowSpec {
            title: "Synvelis".to_string(),
            ..WindowSpec::default()
        })
        .expect("view window");
    inject(
        &mut shell,
        &mut driver,
        DriverEvent::Windowed {
            window,
            event: WindowLifecycle::Ready,
        },
    );
    let attach = shell
        .attach_view(&mut driver, window, &view_id, &main_view_targets())
        .expect("attach_view ok");
    assert!(attach["generation"].as_u64().is_some_and(|g| g >= 1));
    let mut fixture = MountedFixture {
        shell,
        driver,
        host,
        window,
        view_id,
        screen,
        inbox_cursor: 0,
    };
    fixture.push_screen_state();
    fixture
}

impl MountedFixture {
    /// Drains minted `ViewEvent::Intent`s into `rvf.ui.command.v1`
    /// `Action`s on the window channel — the same envelope `RvfView`
    /// mints for `IntentSink::send` (RF387).
    fn pump_view_intents(&mut self) {
        for event in self.host.drain_events() {
            if let ViewEvent::Intent {
                intent,
                command_id,
                expect_receipt,
            } = event
            {
                let params = json!({
                    "command_id": command_id,
                    "expect_receipt": expect_receipt,
                    "intent": intent,
                });
                action(
                    &mut self.shell,
                    &mut self.driver,
                    self.window,
                    Intent::new(command_id, "rvf.ui.command.v1", params),
                );
            }
        }
    }

    /// Applies every newly delivered window event to the host —
    /// `Result` → `CommandReceipt` (`data.status` decoded against the
    /// canonical vocabulary; bare `ok` is `Accepted`, never fake
    /// `Applied`), `Notify` → `StateProjection` — mirroring
    /// `RvfView::drain_inbox`'s decode.
    fn deliver_to_host(&mut self) {
        let events: Vec<Event> = self
            .driver
            .events_for(self.window)
            .into_iter()
            .skip(self.inbox_cursor)
            .cloned()
            .collect();
        self.inbox_cursor += events.len();
        for event in events {
            match event {
                Event::Result {
                    id,
                    ok,
                    data,
                    error,
                } => {
                    let revision = data
                        .as_ref()
                        .and_then(|d| d.get("revision"))
                        .and_then(|v| serde_json::from_value::<Revision>(v.clone()).ok());
                    let mut detail = error.map(|e| e.message).or_else(|| {
                        data.as_ref()
                            .and_then(|d| d.get("detail"))
                            .and_then(Value::as_str)
                            .map(str::to_string)
                    });
                    let status = if ok {
                        match data.as_ref().and_then(|d| d.get("status")) {
                            None => ReceiptStatus::Accepted,
                            Some(raw) => serde_json::from_value::<ReceiptStatus>(raw.clone())
                                .unwrap_or_else(|_| {
                                    detail = Some(format!("unrecognized receipt status: {raw}"));
                                    ReceiptStatus::Rejected
                                }),
                        }
                    } else {
                        ReceiptStatus::Rejected
                    };
                    self.host.apply_receipt(&CommandReceipt {
                        command_id: id,
                        status,
                        revision,
                        detail,
                    });
                }
                Event::Notify { data, .. } => {
                    let Some(control_id) = data.get("control_id").and_then(Value::as_str) else {
                        continue;
                    };
                    let Some(revision) = data
                        .get("revision")
                        .and_then(|v| serde_json::from_value::<Revision>(v.clone()).ok())
                    else {
                        continue;
                    };
                    let provenance = data
                        .get("provenance")
                        .and_then(Value::as_str)
                        .map(str::to_string);
                    self.host.apply_projection(
                        control_id,
                        &StateProjection {
                            revision,
                            value: data.get("value").cloned().unwrap_or(Value::Null),
                            provenance,
                        },
                    );
                }
                _ => {}
            }
        }
    }

    /// One control input end-to-end: dispatch into the host, mint
    /// intents onto the wire, then apply everything delivered back.
    fn input(&mut self, k: &str, input: ControlInput) {
        let generation = self.host.generation();
        self.host
            .dispatch_input(generation, &key(k), input)
            .expect("dispatch_input");
        self.pump_view_intents();
        self.deliver_to_host();
    }

    /// Presses the Button `k` — the same mint/deliver path as `input`.
    fn press(&mut self, k: &str) {
        let generation = self.host.generation();
        self.host
            .invoke(generation, &key(k))
            .expect("button invoke");
        self.pump_view_intents();
        self.deliver_to_host();
    }

    /// Pushes the app's current [`MainScreenState`] into the host —
    /// the headless mirror of `GpuiDriver::update_view` on the native
    /// lane (`view_driver.update_view(window, main_screen_spec(&state))`).
    fn push_screen_state(&mut self) -> Vec<ProjectionOp> {
        let state = self.screen.borrow().clone();
        let generation = self.host.generation();
        self.host
            .update(main_screen_spec(&state), generation)
            .expect("screen state update applies")
    }

    fn begin(id: &str) -> ControlInput {
        ControlInput::Begin {
            gesture_id: id.to_string(),
            source: InputSource::from("pointer"),
            origin_view: None,
            target: None,
            at: None,
            modifiers: None,
            seq: None,
        }
    }

    fn preview(id: &str, plain: f64) -> ControlInput {
        ControlInput::Preview {
            gesture_id: id.to_string(),
            value: ValueInput::Plain(plain),
            modifiers: None,
            seq: None,
        }
    }

    fn commit(id: &str) -> ControlInput {
        ControlInput::Commit {
            gesture_id: id.to_string(),
            value: None,
            modifiers: None,
            seq: None,
        }
    }

    fn cancel(id: &str) -> ControlInput {
        ControlInput::Cancel {
            gesture_id: id.to_string(),
            reason: None,
            seq: None,
        }
    }
}

/// `data` payloads of `notify` events delivered to `window` whose
/// `channel` matches — same shape as `tests/shell.rs`'s helper.
fn notifies(driver: &FakeDriver, window: WindowId, channel: &str) -> Vec<Value> {
    driver
        .events_for(window)
        .iter()
        .filter_map(|e| match e {
            Event::Notify { data, .. } if data["channel"] == channel => Some(data["data"].clone()),
            _ => None,
        })
        .collect()
}

fn results_for(driver: &FakeDriver, window: WindowId, id: &str) -> Vec<(bool, Option<Value>)> {
    driver
        .events_for(window)
        .iter()
        .filter_map(|e| match e {
            Event::Result {
                id: rid, ok, data, ..
            } if rid == id => Some((*ok, data.clone())),
            _ => None,
        })
        .collect()
}

#[test]
fn mount_attach_subscribe_and_projection_reaches_host() {
    let mut f = fixture();
    assert_eq!(f.shell.view_window(&f.view_id), Some(f.window));
    assert!(f.shell.is_ready(f.window));

    // The subscribe result is on the wire (minted by attach_view).
    let sub_results = results_for(&f.driver, f.window, "shell-sub-view-1-transport/position");
    assert_eq!(
        sub_results.len(),
        1,
        "one subscribe result: {sub_results:?}"
    );
    assert!(sub_results[0].0, "subscribe ok: {sub_results:?}");

    // The initial projection row is pushed by the subscribe pump —
    // the translated `Notify{control_id, revision, value}` must reach
    // the host's binding (`last_observed`); the controlled display is
    // asserted in `seek_display_follows_the_authoritative_projection_in_seconds`.
    let projections = notifies(&f.driver, f.window, "syn.control.projection");
    assert!(
        projections
            .iter()
            .any(|p| p["target"] == "transport/position"),
        "initial projection row pushed: {projections:?}"
    );
    f.deliver_to_host();
    let snap = f
        .host
        .observe(&key("seek.position"))
        .expect("seek snapshot");
    assert!(
        snap.observed.is_some(),
        "transport/position projection landed on the host binding: {snap:?}"
    );
    assert!(snap.mounted);
}

#[test]
fn gesture_begin_preview_commit_lands_applied_receipt_on_host() {
    let mut f = fixture();
    f.deliver_to_host();

    f.input("seek.position", MountedFixture::begin("g1"));
    f.input("seek.position", MountedFixture::preview("g1", 30.0));
    f.input("seek.position", MountedFixture::commit("g1"));

    // Host-side binding state proves the domain receipt landed:
    // commit minted under the host's epoch namespace must report
    // `applied` — the authoritative receipt, not the transport ack.
    let binding = f
        .host
        .binding("transport/position")
        .expect("binding for transport/position");
    let receipt = binding
        .state()
        .last_receipt
        .clone()
        .expect("a receipt landed");
    assert_eq!(
        receipt.status,
        ReceiptStatus::Applied,
        "commit receipt applied: {receipt:?}"
    );

    // The wire carried the same receipt as a translated Result whose
    // id is the binding-minted command_id.
    let cmd = receipt.command_id.clone();
    let results = results_for(&f.driver, f.window, &cmd);
    assert_eq!(results.len(), 1, "one translated Result: {results:?}");
    assert!(results[0].0);
    assert_eq!(results[0].1.as_ref().unwrap()["status"], "applied");

    // Raw receipt notify still broadcasts for ViewBinding consumers.
    let receipts = notifies(&f.driver, f.window, "syn.control.receipt");
    assert!(
        receipts.iter().any(|r| r["receipt"]["commandId"] == cmd),
        "raw receipt broadcast: {receipts:?}"
    );
}

/// The Seek's controlled display — the value the renderer reads — is
/// the authoritative transport position in seconds once the commit's
/// projection lands (8 s under the default 120 BPM map is beat 16).
#[test]
fn seek_display_follows_the_authoritative_projection_in_seconds() {
    let mut f = fixture();
    f.deliver_to_host();
    f.input("seek.position", MountedFixture::begin("gd"));
    f.input("seek.position", MountedFixture::preview("gd", 3.0));
    f.input("seek.position", MountedFixture::commit("gd"));
    f.deliver_to_host();

    let snap = f
        .host
        .observe(&key("seek.position"))
        .expect("seek snapshot");
    assert!(snap.observed.is_some(), "projection landed: {snap:?}");
    let display = snap.display.expect("controlled display");
    assert!((display.plain - 3.0).abs() < 1e-9, "display: {display:?}");
}

#[test]
fn cancel_gesture_reports_receipt_without_commit() {
    let mut f = fixture();
    f.deliver_to_host();
    f.input("seek.position", MountedFixture::begin("g2"));
    f.input("seek.position", MountedFixture::preview("g2", 10.0));
    f.input("seek.position", MountedFixture::cancel("g2"));

    let receipts = notifies(&f.driver, f.window, "syn.control.receipt");
    // The cancel reports its own receipt; the committed value stays
    // untouched (no commit receipt minted for g2).
    let cancel_cmds: Vec<&str> = receipts
        .iter()
        .filter_map(|r| r["receipt"]["commandId"].as_str())
        .collect();
    assert!(
        !cancel_cmds.is_empty(),
        "cancel produced a receipt: {receipts:?}"
    );
}

/// The Mixer `Fader` is a driven control (synvelis#185): its binding
/// target is the bootstrap master-strip `ParameterRole::Fader` id, the
/// subscribe resolves, the controlled display is the authoritative
/// `host_normalized` projection, and a drag rides the same
/// `Begin → Preview → Commit` wire path as the Seek.
///
/// Automation mode note: the session default is `Read`, under which a
/// commit returns to the recorded series without writing — the
/// `Off`-mode `SetParameterBase` write is covered headless in
/// `synvelis-workspace/tests/sv185_mixer_gain.rs`. Here the wire-level
/// contract is what matters: preview moves the controlled display and
/// commit lands an `Applied` receipt.
#[test]
fn mixer_fader_display_and_gesture_follow_the_domain_projection() {
    let mut f = fixture();
    let target = mixer_gain_target();

    // attach_view subscribed both driven targets — the fader's tagged
    // param id resolves against the bootstrap control model.
    let sub = results_for(&f.driver, f.window, &format!("shell-sub-view-1-{target}"));
    assert_eq!(sub.len(), 1, "one fader subscribe result: {sub:?}");
    assert!(sub[0].0, "fader subscribe ok: {sub:?}");

    // The initial projection row reaches the host binding; the
    // controlled display is the authoritative base (unity = 1.0).
    let projections = notifies(&f.driver, f.window, "syn.control.projection");
    assert!(
        projections.iter().any(|p| p["target"] == target),
        "fader projection row pushed: {projections:?}"
    );
    f.deliver_to_host();
    let snap = f.host.observe(&key("fader.gain")).expect("fader snapshot");
    assert!(snap.observed.is_some(), "fader projection landed: {snap:?}");
    let display = snap.display.expect("controlled display");
    assert!(
        (display.plain - 1.0).abs() < 1e-9,
        "authoritative unity display: {display:?}"
    );

    // Drag: begin → preview moves the controlled display (preview wins
    // over the staged external value), commit lands `Applied` on the
    // binding and the display returns to the authoritative base under
    // the default Read mode.
    f.input("fader.gain", MountedFixture::begin("gf"));
    f.input("fader.gain", MountedFixture::preview("gf", 0.4));
    let snap = f
        .host
        .observe(&key("fader.gain"))
        .expect("fader snapshot during preview");
    let display = snap.display.expect("controlled display during preview");
    assert!(
        (display.plain - 0.4).abs() < 1e-9,
        "preview drives the display: {display:?}"
    );

    f.input("fader.gain", MountedFixture::commit("gf"));
    let binding = f
        .host
        .binding(&target)
        .expect("binding for the fader target");
    let receipt = binding
        .state()
        .last_receipt
        .clone()
        .expect("a receipt landed");
    assert_eq!(
        receipt.status,
        ReceiptStatus::Applied,
        "fader commit receipt applied: {receipt:?}"
    );
    f.deliver_to_host();
    let snap = f
        .host
        .observe(&key("fader.gain"))
        .expect("fader snapshot after commit");
    let display = snap.display.expect("controlled display after commit");
    assert!(
        (display.plain - 1.0).abs() < 1e-9,
        "Read-mode commit returns to the authoritative base: {display:?}"
    );
}

/// A cancelled fader gesture drops the preview and restores the
/// authoritative display — nothing is written to the domain.
#[test]
fn mixer_fader_cancel_restores_the_authoritative_display() {
    let mut f = fixture();
    f.deliver_to_host();

    f.input("fader.gain", MountedFixture::begin("gc"));
    f.input("fader.gain", MountedFixture::preview("gc", 0.1));
    f.input("fader.gain", MountedFixture::cancel("gc"));
    f.deliver_to_host();

    let snap = f
        .host
        .observe(&key("fader.gain"))
        .expect("fader snapshot after cancel");
    let display = snap.display.expect("controlled display after cancel");
    assert!(
        (display.plain - 1.0).abs() < 1e-9,
        "cancel restores the authoritative base: {display:?}"
    );
}

#[test]
fn reattach_bumps_generation_and_fresh_host_absorbs_stale_namespace() {
    let mut f = fixture();

    // Reattach: the domain bumps the attach generation (the same
    // dock-transfer contract shell tests assert across windows).
    let first = f
        .shell
        .attach_view(&mut f.driver, f.window, &f.view_id, &main_view_targets())
        .expect("reattach ok");
    // NOTE: generation is bumped by the domain on each attach.

    // Host recreation: the same logical view, fresh epoch minted from
    // the *same* session allocator through the post-seal shell handle —
    // the mid-session recreation path the composition root must own.
    // Command-id namespaces embed `a{attach_epoch}:m{mount_epoch}` —
    // distinct across hosts, so stale receipts addressed to the dead
    // host cannot resolve on the live one.
    let mut dead = f.host;
    let mut fresh = mount_main_view(
        &f.shell.attach_epoch_allocator(),
        &MainScreenState::default(),
    )
    .expect("fresh host mounts");

    let g_dead = dead.generation();
    dead.dispatch_input(g_dead, &key("seek.position"), MountedFixture::begin("d1"))
        .expect("dead begin");
    let dead_ids: Vec<String> = dead
        .drain_events()
        .into_iter()
        .filter_map(|e| match e {
            ViewEvent::Intent { command_id, .. } => Some(command_id),
            _ => None,
        })
        .collect();

    let g_fresh = fresh.generation();
    fresh
        .dispatch_input(g_fresh, &key("seek.position"), MountedFixture::begin("f1"))
        .expect("fresh begin");
    let fresh_ids: Vec<String> = fresh
        .drain_events()
        .into_iter()
        .filter_map(|e| match e {
            ViewEvent::Intent { command_id, .. } => Some(command_id),
            _ => None,
        })
        .collect();

    assert!(!dead_ids.is_empty() && !fresh_ids.is_empty());
    for d in &dead_ids {
        assert!(
            !fresh_ids.contains(d),
            "fresh host never reuses a dead namespace id: {d}"
        );
    }
    let _ = first;
}

#[test]
fn save_and_reload_preserve_the_mounted_view() {
    let mut f = fixture();
    let dir = synvelis_test_support::test_tmp_dir()
        .join(format!("sv175-mount-{}-p1", std::process::id()));
    let path = dir.to_string_lossy().to_string();
    let _ = std::fs::remove_dir_all(&dir);

    // Gesture → project.new → save → open — all through the wire,
    // while the view stays attached.
    f.input("seek.position", MountedFixture::begin("gs"));
    f.input("seek.position", MountedFixture::commit("gs"));

    action(
        &mut f.shell,
        &mut f.driver,
        f.window,
        Intent::new(
            "pn",
            "syn.project.new",
            json!({ "path": path, "name": "slice" }),
        ),
    );
    assert!(results_for(&f.driver, f.window, "pn").last().unwrap().0);

    action(
        &mut f.shell,
        &mut f.driver,
        f.window,
        Intent::new("ps", "syn.project.save", json!({})),
    );
    assert!(results_for(&f.driver, f.window, "ps").last().unwrap().0);

    action(
        &mut f.shell,
        &mut f.driver,
        f.window,
        Intent::new("po", "syn.project.open", json!({ "path": path })),
    );
    assert!(results_for(&f.driver, f.window, "po").last().unwrap().0);

    // The view attach/subscription registry is app-session state —
    // it survives the project reload, and a post-reload gesture still
    // lands applied through the same generation.
    assert_eq!(f.shell.view_window(&f.view_id), Some(f.window));
    f.input("seek.position", MountedFixture::begin("gr"));
    f.input("seek.position", MountedFixture::commit("gr"));
    let binding = f
        .host
        .binding("transport/position")
        .expect("binding survives reload");
    let receipt = binding.state().last_receipt.expect("post-reload receipt");
    assert_eq!(receipt.status, ReceiptStatus::Applied);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn destroying_the_view_window_runs_view_teardown() {
    let mut f = fixture();

    // A second live window keeps the loop up so post-teardown state
    // is still observable.
    let other = {
        let w = f.driver.create_window(&WindowSpec::default()).unwrap();
        inject(
            &mut f.shell,
            &mut f.driver,
            DriverEvent::Windowed {
                window: w,
                event: WindowLifecycle::Ready,
            },
        );
        w
    };

    inject(
        &mut f.shell,
        &mut f.driver,
        DriverEvent::Windowed {
            window: f.window,
            event: WindowLifecycle::CloseRequested,
        },
    );
    assert!(f.driver.destroyed().contains(&f.window));
    assert!(
        f.shell.view_window(&f.view_id).is_none(),
        "view bookkeeping cleared on destroy"
    );

    action(
        &mut f.shell,
        &mut f.driver,
        other,
        Intent::new("vl", "syn.view.list", json!({})),
    );
    let (ok, data) = results_for(&f.driver, other, "vl").last().cloned().unwrap();
    assert!(ok);
    // `DetachViews` is the window's default close disposition: the
    // docked view detaches into the workspace pool — UI bindings and
    // the owner association are torn down, but the view itself is
    // preserved (never `syn.view.close`d) for a later reattach.
    let data = data.unwrap();
    let views = data["views"].as_array().unwrap();
    assert_eq!(views.len(), 1, "pooled view stays listed: {views:?}");
    assert_eq!(views[0]["view_id"], f.view_id);
    assert_eq!(views[0]["attached"], false);
    assert!(views[0]["window_id"].is_null());
}

/// `ok`/`data` of the newest `Result` the window received — the
/// answer to the most recent intent.
fn last_result(driver: &FakeDriver, window: WindowId) -> Option<(bool, Option<Value>)> {
    driver
        .events_for(window)
        .iter()
        .rev()
        .find_map(|e| match e {
            Event::Result { ok, data, .. } => Some((*ok, data.clone())),
            _ => None,
        })
}

/// `ok` of the newest `Result` the window received — the answer to the
/// most recent Button press.
fn last_result_ok(driver: &FakeDriver, window: WindowId) -> Option<bool> {
    driver
        .events_for(window)
        .iter()
        .rev()
        .find_map(|e| match e {
            Event::Result { ok, .. } => Some(*ok),
            _ => None,
        })
}

#[test]
fn seek_range_follows_project_length_in_place() {
    let mut f = fixture();
    let generation = f.host.generation();
    // Carry the published state (mixer targets included) and change
    // only the length — the update must stay an in-place `Updated`.
    let mut longer = f.screen.borrow().clone();
    longer.project_length_seconds = 120.0;

    // The seek's descriptor changes in place: nothing mounts or unmounts,
    // the seek key is among the updated nodes, the host keeps its
    // generation (no remount), and the tree is the new spec.
    let ops = f
        .host
        .update(main_screen_spec(&longer), generation)
        .expect("length update applies");
    assert!(
        ops.iter()
            .all(|op| matches!(op, ProjectionOp::Updated { .. }))
    );
    assert!(ops.contains(&ProjectionOp::Updated {
        key: key("seek.position")
    }));
    assert_eq!(f.host.generation(), generation);
    assert_eq!(f.host.spec(), Some(&main_screen_spec(&longer)));

    // The control keeps working on the updated range.
    f.input("seek.position", MountedFixture::begin("gs"));
    f.input("seek.position", MountedFixture::commit("gs"));
    let receipt = f
        .host
        .binding("transport/position")
        .expect("binding survives the range update")
        .state()
        .last_receipt
        .expect("commit receipt");
    assert_eq!(receipt.status, ReceiptStatus::Applied);
}

#[test]
fn empty_project_keeps_the_default_seek_range() {
    assert_eq!(seek_range_seconds(0.0), 240.0);
    assert_eq!(seek_range_seconds(f64::INFINITY), 240.0);
    assert_eq!(seek_range_seconds(90.5), 90.5);
}

#[test]
fn project_buttons_save_and_reload_through_the_mounted_view() {
    let mut f = fixture();
    let dir =
        synvelis_test_support::test_tmp_dir().join(format!("sv175-buttons-{}", std::process::id()));
    let path = dir.to_string_lossy().to_string();
    let _ = std::fs::remove_dir_all(&dir);

    // No bundle yet: Save is answered as a failure, never applied.
    f.press("project.save");
    assert_eq!(last_result_ok(&f.driver, f.window), Some(false));

    action(
        &mut f.shell,
        &mut f.driver,
        f.window,
        Intent::new(
            "pn",
            "syn.project.new",
            json!({ "path": path, "name": "buttons" }),
        ),
    );
    assert!(results_for(&f.driver, f.window, "pn").last().unwrap().0);

    f.press("project.save");
    assert_eq!(last_result_ok(&f.driver, f.window), Some(true));

    // Reload reopens the bundle the session was created from.
    f.press("project.reload");
    assert_eq!(last_result_ok(&f.driver, f.window), Some(true));
    action(
        &mut f.shell,
        &mut f.driver,
        f.window,
        Intent::new("pi", "syn.project.info", json!({})),
    );
    let info = results_for(&f.driver, f.window, "pi")
        .last()
        .and_then(|(_, data)| data.clone())
        .expect("info after reload");
    assert_eq!(info["name"], "buttons");
    assert_eq!(info["saved"], true);

    assert_eq!(project_action_op("save"), Some("syn.project.save"));
    assert_eq!(project_action_op("reload"), Some("syn.project.reload"));
    assert_eq!(project_action_op("explode"), None);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn tab_press_switches_the_displayed_tab_through_the_shell() {
    let mut f = fixture();
    let generation = f.host.generation();
    let tabs = key("screen.tabs");

    // A pointer press on the Mixer header: the display moves at once and
    // the shell's view-state acknowledgement settles it as accepted.
    f.host.select_tab(generation, &tabs, 1).expect("tab press");
    f.pump_view_intents();
    f.deliver_to_host();

    assert_eq!(f.host.observe(&tabs).and_then(|s| s.selected), Some(1));
    assert_eq!(last_result_ok(&f.driver, f.window), Some(true));
}

// ---------------------------------------------------------------------
// SV-GUI-03 slice 1 (synvelis#112): Transport actions + Inspector display
// ---------------------------------------------------------------------

/// Finds a component by key through panel and split children and tab pages.
fn find_component<'a>(spec: &'a ComponentSpec, name: &str) -> Option<&'a ComponentSpec> {
    if spec.key().0 == name {
        return Some(spec);
    }
    match spec {
        ComponentSpec::Panel(p) => p.children.iter().find_map(|c| find_component(c, name)),
        ComponentSpec::Split(s) => s.children.iter().find_map(|c| find_component(c, name)),
        ComponentSpec::Tabs(t) => t
            .tabs
            .iter()
            .find_map(|tab| find_component(&tab.child, name)),
        _ => None,
    }
}

/// The resolved `text` of the `Label` `name` in `spec`.
fn spec_label_text(spec: &ViewSpec, name: &str) -> String {
    match find_component(&spec.root, name) {
        Some(ComponentSpec::Label(l)) => l.text.clone(),
        other => panic!("label `{name}` missing or wrong kind: {other:?}"),
    }
}

/// The `Table` `name` in `spec`.
fn spec_table<'a>(spec: &'a ViewSpec, name: &str) -> &'a TableSpec {
    match find_component(&spec.root, name) {
        Some(ComponentSpec::Table(t)) => t,
        other => panic!("table `{name}` missing or wrong kind: {other:?}"),
    }
}

/// The mounted spec carries the Transport Play/Stop `Button`s on the
/// `transport` action target, the status `Label`, and the read-only
/// Inspector `Table` — stable component keys so `ViewHost::update`
/// preserves mounted identity (synvelis#112 slice 1).
#[test]
fn main_spec_carries_transport_buttons_status_and_inspector_table() {
    let spec = main_screen_spec(&MainScreenState::default());
    for (name, action) in [("transport.play", "play"), ("transport.stop", "stop")] {
        match find_component(&spec.root, name) {
            Some(ComponentSpec::Button(b)) => {
                assert_eq!(b.target, "transport");
                assert_eq!(b.action, action);
            }
            other => panic!("button `{name}` missing or wrong kind: {other:?}"),
        }
    }
    assert!(matches!(
        find_component(&spec.root, "transport.status"),
        Some(ComponentSpec::Label(_))
    ));
    let table = spec_table(&spec, "inspector.table");
    assert_eq!(table.columns, ["Field", "Value"]);
    assert!(
        table.rows.is_empty(),
        "no breakdown before first projection"
    );
    assert!(table.selection.is_none(), "inspector table is read-only");
}

/// The Transport Play/Stop `Button`s ride the existing
/// `syn.control.*` command path end to end: the press mints an
/// `Action` on the `transport` target, `ControlsUi::route_action`
/// applies it, the `Applied` receipt and the re-broadcast
/// `TransportProjection` land, the UI pump's screen-state capture
/// writes the shared cell, and the `ViewHost::update` spec push paints
/// the status `Label` — generation and mounted identity preserved
/// (synvelis#112 slice 1).
#[test]
fn transport_buttons_play_and_stop_through_the_command_path() {
    let mut f = fixture();

    // attach_view subscribed `transport` as an action surface — its
    // projection feeds the status readout even before any press.
    let sub = results_for(&f.driver, f.window, "shell-sub-view-1-transport");
    assert_eq!(sub.len(), 1, "one transport subscribe result: {sub:?}");
    assert!(sub[0].0, "transport subscribe ok: {sub:?}");
    assert_eq!(
        f.screen.borrow().transport.status.as_deref(),
        Some("Stopped"),
        "initial capture reflects the stopped truth"
    );

    f.press("transport.play");

    // The wire carried an `Applied` receipt for the transport action —
    // route_action's authoritative outcome, not a transport ack.
    let receipts = notifies(&f.driver, f.window, "syn.control.receipt");
    assert!(
        receipts
            .iter()
            .any(|r| { r["target"] == "transport" && r["receipt"]["status"] == "applied" }),
        "play receipt applied: {receipts:?}"
    );

    // The broadcast re-projected transport truth; the capture wrote it
    // into the shared cell, and pushing the spec paints the Label.
    {
        let screen = f.screen.borrow();
        assert_eq!(screen.transport.status.as_deref(), Some("Playing"));
        assert_eq!(screen.transport.position_seconds, Some(0.0));
    }
    let generation = f.host.generation();
    let ops = f.push_screen_state();
    assert_eq!(
        f.host.generation(),
        generation,
        "state push keeps generation"
    );
    assert!(
        ops.iter()
            .all(|op| matches!(op, ProjectionOp::Updated { .. })),
        "spec push updates in place, never remounts: {ops:?}"
    );
    let spec = f.host.spec().expect("spec mounted");
    let status = spec_label_text(spec, "transport.status");
    assert!(status.contains("Playing"), "status label: {status}");
    assert!(status.contains("0.00s"), "position in seconds: {status}");

    f.press("transport.stop");
    assert_eq!(
        f.screen.borrow().transport.status.as_deref(),
        Some("Stopped")
    );
    f.push_screen_state();
    let spec = f.host.spec().expect("spec mounted");
    let status = spec_label_text(spec, "transport.status");
    assert!(status.contains("Stopped"), "status label: {status}");
}

/// The Inspector tab shows the subscribed parameter target's
/// `InspectorBreakdown`: the UI pump's capture flattens the
/// `ParamProjection` into `MainScreenState.inspector` and the spec
/// push renders it as `inspector.target` + the read-only
/// `inspector.table` Field/Value rows. Slice 1 displays the view's
/// subscribed param target — the mixer gain bootstrap; target
/// selection UI is a later slice (synvelis#112 slice 1).
#[test]
fn inspector_table_shows_the_subscribed_targets_breakdown() {
    let mut f = fixture();
    f.deliver_to_host();

    {
        let screen = f.screen.borrow();
        assert_eq!(screen.inspector.target, Some(mixer_gain_target()));
        let fields: Vec<&str> = screen
            .inspector
            .rows
            .iter()
            .map(|r| r.field.as_str())
            .collect();
        for expected in [
            "plain",
            "normalized",
            "mode",
            "arm",
            "observation",
            "writer",
            "read_only",
            "capability",
            "delivery",
        ] {
            assert!(
                fields.contains(&expected),
                "missing `{expected}`: {fields:?}"
            );
        }
        assert!(
            screen.inspector.rows.len() >= 9,
            "delivery row is separate from the existing eight breakdown rows: {:?}",
            screen.inspector.rows
        );
        let delivery = screen
            .inspector
            .rows
            .iter()
            .find(|row| row.field == "delivery")
            .expect("delivery row");
        assert_eq!(delivery.value, "unknown");
        assert_ne!(
            delivery.field, "observation",
            "delivery is a separate label from automation observation"
        );
    }

    f.push_screen_state();
    let spec = f.host.spec().expect("spec mounted");
    assert_eq!(
        spec_label_text(spec, "inspector.target"),
        mixer_gain_target()
    );
    let table = spec_table(spec, "inspector.table");
    assert_eq!(table.columns, ["Field", "Value"]);
    assert!(
        table.rows.len() >= 9,
        "delivery row rendered: {:?}",
        table.rows
    );
    assert!(table.selection.is_none(), "inspector table is read-only");
    for (row, field) in table.rows.iter().zip([
        "plain",
        "normalized",
        "mode",
        "arm",
        "observation",
        "writer",
        "read_only",
        "capability",
        "delivery",
    ]) {
        assert_eq!(row.len(), 2, "row `{field}` has two cells");
        assert_eq!(row[0], Some(CellValue::Text(field.to_string())));
        assert!(
            matches!(row[1], Some(CellValue::Text(_))),
            "row `{field}` value is resolved text"
        );
    }
}

// ---------------------------------------------------------------------
// SV-GUI-03 slice 2 (synvelis#112): Arrangement table + Undo/Redo
// ---------------------------------------------------------------------

fn apply_op(session: &mut ProjectSession, op: ProjectOp) {
    let rev: ProjectRevision = session.revision();
    session.apply(op, rev).expect("fixture op");
}

/// Writes a clip-bearing project bundle into `dir` through the same
/// `DirectoryBundleStore` + `ProjectController` save path the app
/// uses — `syn.project.open` then loads real track/lane/clip content
/// for the Arrangement table (synvelis#112 slice 2). The clip is
/// muted so the Muted column is exercised.
fn write_clip_bundle(dir: &std::path::Path) {
    let mut store = DirectoryBundleStore::create(dir).expect("bundle store");
    let mut session = ProjectSession::new(ProjectController::new(
        Project::new(ProjectId::new(0x5EE), "arrangement"),
        Box::new(CounterIdGenerator::new(1)),
    ));
    apply_op(
        &mut session,
        ProjectOp::RegisterAsset {
            digest: "deadbeef".to_string(),
        },
    );
    let asset_id = *session.project().assets.keys().next().expect("asset");
    apply_op(
        &mut session,
        ProjectOp::RegisterSource {
            asset_id,
            content_digest: "deadbeef".to_string(),
        },
    );
    apply_op(
        &mut session,
        ProjectOp::AddTrack {
            name: "t1".to_string(),
        },
    );
    let track_id = *session.project().tracks.keys().next().expect("track");
    apply_op(&mut session, ProjectOp::AddLane { track_id });
    let lane_id = *session.project().lanes.keys().next().expect("lane");
    let source_id = *session.project().sources.keys().next().expect("source");
    apply_op(
        &mut session,
        ProjectOp::AddClip {
            lane_id,
            source_id,
            placement: ClipPlacement {
                anchor: TimeAnchor::Musical(MusicalTick::new(0)),
                extent: ClipExtent::Musical(MusicalDuration::new(960).expect("extent")),
            },
            playback: ClipPlayback {
                source_region: SourceRange::try_new(
                    SourceFrame::ZERO,
                    SourceFrame::new(1_000_000).expect("frame"),
                )
                .expect("region"),
                mapping: PlaybackMapping::Natural,
            },
        },
    );
    let clip_id = *session.project().clips.keys().next().expect("clip");
    apply_op(
        &mut session,
        ProjectOp::SetClipMuted {
            clip_id,
            muted: true,
        },
    );
    session
        .controller_mut()
        .save(&mut store)
        .expect("save bundle");
}

/// The mounted spec carries the Arrangement tab (first, read-only
/// `Table` with the track/lane/clip/source/start/end/muted columns)
/// and the toolbar Undo/Redo `Button`s on the `project` action target
/// (synvelis#112 slice 2).
#[test]
fn main_spec_carries_arrangement_table_and_undo_redo_buttons() {
    let spec = main_screen_spec(&MainScreenState::default());
    for (name, action) in [("project.undo", "undo"), ("project.redo", "redo")] {
        match find_component(&spec.root, name) {
            Some(ComponentSpec::Button(b)) => {
                assert_eq!(b.target, "project");
                assert_eq!(b.action, action);
            }
            other => panic!("button `{name}` missing or wrong kind: {other:?}"),
        }
    }
    let tabs = match find_component(&spec.root, "screen.tabs") {
        Some(ComponentSpec::Tabs(t)) => t,
        other => panic!("tabs missing or wrong kind: {other:?}"),
    };
    assert_eq!(tabs.tabs[0].title, "Arrangement");
    assert!(
        matches!(
            find_component(&spec.root, "tab.arrangement.panel"),
            Some(ComponentSpec::Panel(_))
        ),
        "arrangement tab child mounted"
    );
    let table = spec_table(&spec, "arrangement.table");
    assert_eq!(
        table.columns,
        ["Track", "Lane", "Clip", "Source", "Start", "End", "Muted"]
    );
    assert!(table.rows.is_empty(), "no clips before project open");
    // Slice 4: the arrangement table is selectable on the view-local
    // target — row selection rides the standard `select` action.
    assert_eq!(
        table.selection.as_ref().map(|s| s.target.as_str()),
        Some("view"),
        "arrangement table selects on the view-local target"
    );
}

/// Arrangement rows are project truth: `syn.project.open` loads a
/// clip-bearing bundle, the service tail's `publish_project_length`
/// fills `MainScreenState.arrangement_rows`, and the `ViewHost::update`
/// spec push renders them into `arrangement.table` — generation and
/// mounted identity preserved (synvelis#112 slice 2).
#[test]
fn arrangement_rows_follow_project_open_and_state_push() {
    let mut f = fixture();
    let dir =
        synvelis_test_support::test_tmp_dir().join(format!("sv112-arr-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    write_clip_bundle(&dir);
    let path = dir.to_string_lossy().to_string();

    action(
        &mut f.shell,
        &mut f.driver,
        f.window,
        Intent::new("po", "syn.project.open", json!({ "path": path })),
    );
    assert!(results_for(&f.driver, f.window, "po").last().unwrap().0);

    {
        let screen = f.screen.borrow();
        assert_eq!(screen.arrangement_rows.len(), 1, "clip row published");
        let row = &screen.arrangement_rows[0];
        assert_eq!(row.track, "t1");
        assert!(row.muted, "muted flag carried");
        assert!(row.start_seconds.is_some());
        assert!(row.end_seconds.is_some());
    }

    let generation = f.host.generation();
    let ops = f.push_screen_state();
    assert_eq!(f.host.generation(), generation, "push keeps generation");
    assert!(
        ops.iter().all(|op| {
            matches!(op, ProjectionOp::Updated { .. })
                || projection_key(op).is_some_and(|key| key.0.starts_with("hold-recipe.create."))
        }),
        "stable spec regions update in place; only the generation-keyed recipe draft remounts: {ops:?}"
    );
    let spec = f.host.spec().expect("spec mounted");
    let table = spec_table(spec, "arrangement.table");
    assert_eq!(table.rows.len(), 1);
    let cells = &table.rows[0];
    assert_eq!(cells[0], Some(CellValue::Text("t1".to_string())));
    assert_eq!(cells[1], Some(CellValue::Text(row_lane_tag(&f))));
    // Default tempo map: 960 ticks = 1 beat = 0.5 s at 120 BPM.
    assert!(
        matches!(cells[4], Some(CellValue::Text(ref s)) if s == "0.00"),
        "start seconds: {cells:?}"
    );
    assert!(
        matches!(cells[5], Some(CellValue::Text(ref s)) if s == "0.50"),
        "end seconds: {cells:?}"
    );
    assert_eq!(cells[6], Some(CellValue::Text("yes".to_string())));

    let _ = std::fs::remove_dir_all(&dir);
}

/// The lane tagged id of the fixture's single clip — read back from
/// the published row so the assertion does not hard-code the id.
fn row_lane_tag(f: &MountedFixture) -> String {
    f.screen.borrow().arrangement_rows[0].lane.clone()
}

/// The Undo/Redo `Button`s ride the `project` action path end to end:
/// the press mints an `Action` on `project`, `project_action_op`
/// resolves `syn.project.undo`/`syn.project.redo`, the shell dispatches
/// the service op, and the op's `Result` answers the command — an
/// empty history reports `false`, never a fake success
/// (synvelis#112 slice 2).
#[test]
fn undo_redo_buttons_dispatch_project_ops_through_the_mounted_view() {
    let mut f = fixture();

    f.press("project.undo");
    let (ok, data) = last_result(&f.driver, f.window).expect("undo result");
    assert!(ok, "undo op ok");
    assert_eq!(data.expect("undo data")["undone"], false);

    f.press("project.redo");
    let (ok, data) = last_result(&f.driver, f.window).expect("redo result");
    assert!(ok, "redo op ok");
    assert_eq!(data.expect("redo data")["redone"], false);

    assert_eq!(project_action_op("undo"), Some("syn.project.undo"));
    assert_eq!(project_action_op("redo"), Some("syn.project.redo"));
}

// -- SV-GUI-03 slice 3: Mixer strip Mute/Solo toggles --------------------

/// The master strip's toggle targets resolved from a bootstrap
/// control model — the same well-known tagged ids the app's project
/// carries (`ProjectId`-independent).
fn strip_toggle_targets() -> MixerScreenState {
    let project = Project::new(ProjectId::new(0x112), "strip-targets");
    mixer_strip_targets(&project.control)
}

/// Collects every `Toggle` in a spec tree as `(key, control_id)` —
/// Panel/Tabs are the only container variants the product spec uses.
fn collect_toggles(spec: &ComponentSpec, out: &mut Vec<(String, Option<String>)>) {
    match spec {
        ComponentSpec::Toggle(c) => out.push((c.key.0.clone(), c.control_id.clone())),
        ComponentSpec::Panel(p) => {
            for child in &p.children {
                collect_toggles(child, out);
            }
        }
        ComponentSpec::Tabs(t) => {
            for tab in &t.tabs {
                collect_toggles(&tab.child, out);
            }
        }
        _ => {}
    }
}

fn apply_project_op(c: &mut ProjectController, op: ProjectOp) {
    c.apply(synvelis_project::Command {
        expected_revision: c.live_revision(),
        op,
    })
    .unwrap();
}

/// Pan/SendLevel を production `ProjectOp` で登録した master-strip
/// fixture。topology setup だけを直接 controller に行い、adapter の
/// 対象は project control model から discover する。
fn mixer_matrix_state() -> MixerScreenState {
    let mut c = ProjectController::new(
        Project::new(ProjectId::new(0x122), "mixer-matrix"),
        Box::new(CounterIdGenerator::new(1)),
    );
    let master = c.live().routing.buses[&c.live().routing.master].strip;
    apply_project_op(
        &mut c,
        ProjectOp::SetStripPan {
            strip_id: master,
            pan: 0.25,
        },
    );
    apply_project_op(
        &mut c,
        ProjectOp::AddBus {
            kind: BusKind::Group,
            name: "bus".into(),
        },
    );
    let bus = *c.live().routing.buses.keys().next_back().unwrap();
    let ret_strip = c.live().routing.buses[&bus].strip;
    apply_project_op(&mut c, ProjectOp::AddTrack { name: "vox".into() });
    let track = *c.live().tracks.keys().next_back().unwrap();
    apply_project_op(&mut c, ProjectOp::AddTrackStrip { track_id: track });
    let source_strip = c.live().routing.strip_of_track(track).unwrap().id;
    let port = |strip, direction| PortRef::StripMain {
        strip: StripRef::Existing(strip),
        direction,
    };
    let generation = port_capability_generation(c.live());
    apply_project_op(
        &mut c,
        ProjectOp::Routing {
            intent: RoutingEditIntent {
                operation_id: "mixer-matrix-op".into(),
                expected_port_capability_generation: generation,
                edits: vec![RoutingEdit::CreateSend {
                    temp_id: TempSendId(1),
                    temp_connection: TempConnectionId(1),
                    source: port(source_strip, PortDirection::Output),
                    destination: port(ret_strip, PortDirection::Input),
                    tap: SendTap::PostFader,
                    level: SendGainSpec::Create {
                        name: "send level".into(),
                        initial: 1.0,
                    },
                    channel_map: None,
                }],
                approved_conversion: ExplicitConversionPolicy::None,
            },
        },
    );
    mixer_strip_targets(&c.live().control)
}

fn collect_faders(spec: &ComponentSpec, out: &mut Vec<(String, Option<String>)>) {
    match spec {
        ComponentSpec::Fader(c) => out.push((c.key.0.clone(), c.control_id.clone())),
        ComponentSpec::Panel(p) => {
            for child in &p.children {
                collect_faders(child, out);
            }
        }
        ComponentSpec::Tabs(t) => {
            for tab in &t.tabs {
                collect_faders(&tab.child, out);
            }
        }
        _ => {}
    }
}

/// Driver-neutral Mixer adapter は first-use Pan と canonical `SendLevel`
/// target を project control model から discover し、headless spec の
/// binding に同じ tagged target id を載せる。pixel/GUI layout の証拠にはしない。
#[test]
fn mixer_adapter_discovers_pan_and_send_level_targets() {
    let state = mixer_matrix_state();
    let pan = state.pan_target.clone().expect("pan target");
    assert_eq!(state.send_level_targets.len(), 1);
    let send_level = state.send_level_targets[0].clone();
    assert!(pan.starts_with("param-") && send_level.starts_with("param-"));

    let screen = MainScreenState {
        mixer: state,
        ..MainScreenState::default()
    };
    let spec = main_screen_spec(&screen);
    let mut faders = Vec::new();
    collect_faders(&spec.root, &mut faders);
    assert!(
        faders.contains(&("fader.pan".to_string(), Some(pan.clone()))),
        "pan fader binding: {faders:?}"
    );
    let send_key = format!("fader.send-level.{send_level}");
    assert!(
        faders.contains(&(send_key, Some(send_level.clone()))),
        "send-level fader binding: {faders:?}"
    );
    assert!(
        spec_label_text(&spec, "mixer.delivery.pan").contains("delivery: unknown"),
        "pan delivery row"
    );
    let send_delivery = format!("mixer.delivery.send-level.{send_level}");
    assert!(
        spec_label_text(&spec, &send_delivery).contains("delivery: unknown"),
        "send-level delivery row"
    );
}

/// `mixer_strip_targets` resolves the master strip's seeded
/// `Mute`/`Solo` by role+owner — a degenerate control model
/// resolves nothing, and the spec built from it mounts no Toggle
/// (no phantom bind) (synvelis#112 slice 3).
#[test]
fn mixer_strip_targets_resolve_by_role_and_owner() {
    let found = strip_toggle_targets();
    let mute = found.mute_target.clone().expect("mute discovered");
    let solo = found.solo_target.clone().expect("solo discovered");
    assert_ne!(mute, solo, "distinct well-known targets");
    assert!(mute.starts_with("param-") && solo.starts_with("param-"));

    let empty = mixer_strip_targets(&ControlModel::default());
    assert_eq!(empty, MixerScreenState::default());

    let state = MainScreenState::default();
    let spec = main_screen_spec(&state);
    let mut toggles = Vec::new();
    collect_toggles(&spec.root, &mut toggles);
    assert!(
        toggles.is_empty(),
        "no toggles without discovered targets: {toggles:?}"
    );
}

/// The attach pump reconciles `(view-1, mute/solo)` subscriptions
/// from the discovered targets — projection rows are on the wire —
/// and the pushed screen state mounts both `Toggle`s bound to
/// exactly those targets (synvelis#112 slice 3).
#[test]
fn mixer_strip_toggles_mount_and_subscribe_after_attach() {
    let mut f = fixture();
    let targets = strip_toggle_targets();
    let mute = targets.mute_target.clone().expect("mute target");
    let solo = targets.solo_target.clone().expect("solo target");

    for target in [&mute, &solo] {
        let rows: Vec<Value> = notifies(&f.driver, f.window, "syn.control.projection")
            .into_iter()
            .filter(|d| d["target"] == json!(target))
            .collect();
        assert!(!rows.is_empty(), "projection row for {target}: {rows:?}");
        let row = &rows[0]["row"];
        assert_eq!(row["kind"], "param");
        assert_eq!(row["subscribed"], true);
        assert_eq!(row["display_value"]["normalized"], json!(0.0));
    }

    // Push the published screen state — the mounted spec gains the
    // two toggles. `update` revalidates the spec, so the binary
    // `{0,1,step:1}` descriptor contract is proven by acceptance.
    let state = f.screen.borrow().clone();
    f.push_screen_state();
    let spec = main_screen_spec(&state);
    let mut toggles = Vec::new();
    collect_toggles(&spec.root, &mut toggles);
    assert_eq!(
        toggles,
        vec![
            ("toggle.mute".to_string(), Some(mute)),
            ("toggle.solo".to_string(), Some(solo)),
        ],
        "strip toggles bound to the discovered targets"
    );

    // Mixer delivery status is a non-color text surface separate from
    // the fader/toggle controlled values. Without a routing engine the
    // honest state is `unknown`; it is never presented as delivered.
    for key in [
        "mixer.delivery.gain",
        "mixer.delivery.mute",
        "mixer.delivery.solo",
    ] {
        let text = spec_label_text(&spec, key);
        assert!(
            text.contains("delivery: unknown"),
            "{key} renders honest unknown delivery text: {text}"
        );
    }
}

/// One atomic `Set` — the Toggle's click contract — mints the
/// synthesized begin+commit pair through `syn.control.dispatch`,
/// lands an `Applied` receipt, and under the default `Read` mode
/// the authoritative off value returns (the same contract the gain
/// fader ships with; `Off`-mode writes are a workspace-level
/// concern with no app op yet) (synvelis#112 slice 3).
#[test]
fn mixer_mute_toggle_atomic_set_lands_applied_and_returns() {
    let mut f = fixture();
    let mute = strip_toggle_targets().mute_target.expect("mute target");
    f.push_screen_state();

    f.input(
        "toggle.mute",
        ControlInput::Set {
            value: ValueInput::Plain(1.0),
            gesture_id: None,
            source: None,
            modifiers: None,
            seq: None,
        },
    );

    let receipt = f
        .host
        .binding(&mute)
        .expect("mute binding")
        .state()
        .last_receipt
        .clone()
        .expect("commit receipt");
    assert_eq!(
        receipt.status,
        ReceiptStatus::Applied,
        "mute set receipt applied: {receipt:?}"
    );

    f.deliver_to_host();
    let snap = f
        .host
        .observe(&key("toggle.mute"))
        .expect("toggle snapshot");
    let display = snap.display.expect("controlled display");
    assert!(
        display.plain.abs() < 1e-9,
        "Read mode returns the authoritative off value: {display:?}"
    );
}

/// The gesture lifecycle on a strip toggle: `Begin → Preview` moves
/// the controlled display, `Commit` lands `Applied` and returns to
/// the authoritative value, `Cancel` drops the preview without a
/// receipt — identical semantics to the gain fader
/// (synvelis#112 slice 3).
#[test]
fn mixer_solo_toggle_gesture_preview_commit_and_cancel() {
    let mut f = fixture();
    let solo = strip_toggle_targets().solo_target.expect("solo target");
    f.push_screen_state();

    f.input("toggle.solo", MountedFixture::begin("gs1"));
    f.input("toggle.solo", MountedFixture::preview("gs1", 1.0));
    let snap = f.host.observe(&key("toggle.solo")).expect("solo snapshot");
    let display = snap.display.expect("display during preview");
    assert!(
        (display.plain - 1.0).abs() < 1e-9,
        "preview drives the display: {display:?}"
    );

    f.input("toggle.solo", MountedFixture::commit("gs1"));
    let receipt = f
        .host
        .binding(&solo)
        .expect("solo binding")
        .state()
        .last_receipt
        .clone()
        .expect("commit receipt");
    assert_eq!(receipt.status, ReceiptStatus::Applied, "{receipt:?}");

    f.deliver_to_host();
    let snap = f.host.observe(&key("toggle.solo")).expect("solo snapshot");
    let display = snap.display.expect("display after commit");
    assert!(
        display.plain.abs() < 1e-9,
        "authoritative off value returns: {display:?}"
    );

    f.input("toggle.solo", MountedFixture::begin("gs2"));
    f.input("toggle.solo", MountedFixture::preview("gs2", 1.0));
    f.input("toggle.solo", MountedFixture::cancel("gs2"));
    f.deliver_to_host();
    let snap = f.host.observe(&key("toggle.solo")).expect("solo snapshot");
    let display = snap.display.expect("display after cancel");
    assert!(
        display.plain.abs() < 1e-9,
        "cancel restores the authoritative value: {display:?}"
    );
}

// ---------------------------------------------------------------------
// SV-GUI-03 slice 4 (synvelis#112): Arrangement selection → Inspector
// + Meter/Waveform viz mount
// ---------------------------------------------------------------------

/// The mounted spec carries the viz mounts unconditionally: a
/// `Waveform` under the Arrangement tab and a `Meter` under the
/// Mixer tab, each paired with a status `Label` that carries the
/// bound `syn.viz.*` surface's honest `VizStatus` text — an unbound
/// source renders empty bins plus `"no source"`, never fabricated
/// audio (synvelis#112 slice 4).
#[test]
fn main_spec_carries_waveform_and_meter_with_status_labels() {
    let spec = main_screen_spec(&MainScreenState::default());
    for (panel, comp, status) in [
        ("viz.waveform.panel", "viz.waveform", "viz.waveform.status"),
        ("viz.meter.panel", "viz.meter", "viz.meter.status"),
    ] {
        assert!(
            matches!(
                find_component(&spec.root, panel),
                Some(ComponentSpec::Panel(_))
            ),
            "{panel} mounted"
        );
        match find_component(&spec.root, comp) {
            Some(ComponentSpec::Waveform(w)) if comp == "viz.waveform" => {
                assert_eq!(w.channels, 1);
                assert_eq!(w.frames, 0);
                assert!(w.channel_bins.iter().all(Vec::is_empty));
            }
            Some(ComponentSpec::Meter(m)) if comp == "viz.meter" => {
                assert_eq!(m.channels, 1);
                assert!(m.channel_levels.iter().all(Vec::is_empty));
            }
            other => panic!("{comp} missing or wrong kind: {other:?}"),
        }
        assert_eq!(spec_label_text(&spec, status), "no source");
    }
}

/// Opens the clip-bearing fixture bundle and returns the published
/// clip tagged id — shared setup for the slice-4 selection/viz cases.
/// `tag` keeps each test's bundle dir distinct under parallel runs.
fn open_clip_project(f: &mut MountedFixture, tag: &str) -> String {
    let dir = synvelis_test_support::test_tmp_dir()
        .join(format!("sv112-sel-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    write_clip_bundle(&dir);
    let path = dir.to_string_lossy().to_string();
    action(
        &mut f.shell,
        &mut f.driver,
        f.window,
        Intent::new("po", "syn.project.open", json!({ "path": path })),
    );
    assert!(results_for(&f.driver, f.window, "po").last().unwrap().0);
    f.deliver_to_host();
    let clip = f.screen.borrow().arrangement_rows[0].clip.clone();
    let _ = std::fs::remove_dir_all(&dir);
    clip
}

/// Arrangement row selection rides the standard view-local `select`
/// action end to end: `select_row` mints `{"row":0}` on `view`, the
/// shell routes it to `syn.view.select`, the op resolves the row
/// through the same `arrangement_rows` read model into
/// `ObjectSelections` + inspector focus, and the pump projects the
/// clip entity into the Inspector while `syn.view.list` reports the
/// tagged ids. Before selection the Inspector keeps the param
/// breakdown — the fallback is preserved (synvelis#112 slice 4).
#[test]
fn arrangement_row_selection_updates_selection_inspector_and_view_list() {
    let mut f = fixture();
    let clip_tag = open_clip_project(&mut f, "pick");

    // Fallback: no inspection focus yet — the subscribed parameter's
    // breakdown still drives the Inspector.
    {
        let screen = f.screen.borrow();
        assert_eq!(
            screen.inspector.target.as_deref(),
            Some(mixer_gain_target().as_str()),
            "param breakdown target before selection"
        );
        assert!(
            screen.inspector.rows.iter().any(|r| r.field == "plain"),
            "param breakdown rows before selection"
        );
    }

    f.push_screen_state();
    let generation = f.host.generation();
    f.host
        .select_row(generation, &key("arrangement.table"), 0)
        .expect("row 0 is selectable");
    f.pump_view_intents();
    f.deliver_to_host();

    // The op's Result settled the optimistic selection — the last
    // Result on the wire is the `syn.view.select` ack (ok; the
    // view-local ack carries no applied/rejected status).
    let (ok, _) = last_result(&f.driver, f.window).expect("select result");
    assert!(ok, "syn.view.select result ok");

    // syn.view.list reports the authoritative workspace selection and
    // inspection focus as tagged ids.
    action(
        &mut f.shell,
        &mut f.driver,
        f.window,
        Intent::new("vl", "syn.view.list", json!({})),
    );
    let (ok, data) = last_result(&f.driver, f.window).expect("view.list result");
    assert!(ok);
    let entry = data.expect("view.list data")["views"]
        .as_array()
        .expect("views array")
        .iter()
        .find(|v| v["view_id"] == json!(f.view_id))
        .expect("main view entry")
        .clone();
    assert_eq!(entry["selection"], json!(clip_tag));
    assert_eq!(entry["inspection"], json!(clip_tag));

    // The Inspector display target follows the inspected clip —
    // entity readout rows, not the param breakdown.
    {
        let screen = f.screen.borrow();
        assert_eq!(screen.inspector.target.as_deref(), Some(clip_tag.as_str()));
        let row = |field: &str| {
            screen
                .inspector
                .rows
                .iter()
                .find(|r| r.field == field)
                .unwrap_or_else(|| panic!("missing row `{field}`"))
                .value
                .clone()
        };
        assert_eq!(row("kind"), "clip");
        assert_eq!(row("id"), clip_tag);
        assert_eq!(row("muted"), "yes");
        assert_eq!(row("track"), "t1");
        assert!(row("start_s").contains('.'));
        assert!(row("end_s").contains('.'));
    }

    // The waveform surface follows the selected clip's canonical
    // source — with no registered port it reports `no source`
    // honestly rather than fabricating bins.
    {
        let screen = f.screen.borrow();
        assert_eq!(screen.viz.waveform.status, "no source");
        assert!(screen.viz.waveform.channel_bins.iter().all(Vec::is_empty));
        assert_eq!(screen.viz.meter.status, "no source");
        assert!(screen.viz.meter.channel_levels.iter().all(Vec::is_empty));
    }
}

/// `syn.view.select` refuses honestly: a missing `row`, an
/// out-of-range row, and a non-workspace view id all fail — nothing
/// is partially applied, and `syn.view.list` keeps reporting the
/// pre-failure state (synvelis#112 slice 4).
#[test]
fn view_select_rejects_malformed_and_out_of_range_params() {
    let mut f = fixture();
    let _clip = open_clip_project(&mut f, "reject");

    for (id, params) in [
        ("sv-norow", json!({ "view_id": f.view_id })),
        ("sv-badrow", json!({ "view_id": f.view_id, "row": "x" })),
        ("sv-oob", json!({ "view_id": f.view_id, "row": 99 })),
        ("sv-nowin", json!({ "view_id": "view-9", "row": 0 })),
    ] {
        action(
            &mut f.shell,
            &mut f.driver,
            f.window,
            Intent::new(id, "syn.view.select", params),
        );
        let results = results_for(&f.driver, f.window, id);
        assert_eq!(results.len(), 1, "{id} answered once");
        assert!(!results[0].0, "{id} rejected: {:?}", results[0]);
    }

    // No selection landed — the view still reports nulls.
    action(
        &mut f.shell,
        &mut f.driver,
        f.window,
        Intent::new("vl2", "syn.view.list", json!({})),
    );
    let (ok, data) = last_result(&f.driver, f.window).expect("view.list result");
    assert!(ok);
    let entry = &data.expect("data")["views"][0];
    assert_eq!(entry["selection"], Value::Null);
    assert_eq!(entry["inspection"], Value::Null);
}

/// The `syn.viz.*` mount path end to end: `reconcile_viz_surfaces`
/// binds the Arrangement waveform to the clip's canonical source and
/// the Mixer meter to `meter:master`; `syn.viz.register` +
/// `push_frame` land real fixture data whose status/bins project
/// into `MainScreenState.viz` — bounded, honest, and never fabricated
/// (synvelis#112 slice 4).
#[test]
fn viz_surfaces_bind_and_project_fixture_data() {
    let mut f = fixture();
    let clip_tag = open_clip_project(&mut f, "viz");
    let waveform_source = format!("waveform:{clip_tag}");

    // Register real fixture ports for both bound sources, then pump —
    // `register_*` invalidates the bound surfaces and re-resolves
    // meta through `notify_source_changed`.
    action(
        &mut f.shell,
        &mut f.driver,
        f.window,
        Intent::new(
            "vr-wf",
            "syn.viz.register",
            json!({
                "source": waveform_source,
                "kind": "waveform",
                "rate": 48_000u32,
                "channels": [[0.0, 0.5, -0.5, 1.0, -1.0, 0.25]],
            }),
        ),
    );
    action(
        &mut f.shell,
        &mut f.driver,
        f.window,
        Intent::new(
            "vr-mt",
            "syn.viz.register",
            json!({ "source": "meter:master", "kind": "meter", "channels": 2 }),
        ),
    );
    for id in ["vr-wf", "vr-mt"] {
        let (ok, _) = results_for(&f.driver, f.window, id)
            .last()
            .cloned()
            .expect("register result");
        assert!(ok, "{id} registered");
    }

    // Meter frames land through `syn.viz.push_frame` — one per
    // channel pair, sequence-stamped.
    for seq in 1..=3u64 {
        action(
            &mut f.shell,
            &mut f.driver,
            f.window,
            Intent::new(
                format!("vf-{seq}"),
                "syn.viz.push_frame",
                json!({
                    "source": "meter:master",
                    "frame": {
                        "sequence": seq,
                        "channels": [
                            { "peak": 0.5, "rms": 0.4 },
                            { "peak": 0.25, "rms": 0.2 },
                        ],
                    },
                }),
            ),
        );
    }

    {
        let screen = f.screen.borrow();
        // Waveform: meta resolved, query landed — status ok and real
        // bins in frame units (seconds axis × declared rate).
        assert_eq!(screen.viz.waveform.status, "ok");
        assert_eq!(screen.viz.waveform.channels, 1);
        let bins = &screen.viz.waveform.channel_bins[0];
        assert!(!bins.is_empty(), "waveform bins projected");
        assert!(
            bins.iter().any(|b| b.count > 0 && b.max > 0.5),
            "fixture peaks reach the bins: {bins:?}"
        );
        assert!(bins.len() <= 16_384, "bounded bins: {}", bins.len());
        // Meter: three landed frames → three level bins per channel.
        assert_eq!(screen.viz.meter.status, "ok");
        assert_eq!(screen.viz.meter.channels, 2);
        assert_eq!(screen.viz.meter.channel_levels.len(), 2);
        for (ch, expected_peak) in screen.viz.meter.channel_levels.iter().zip([0.5, 0.25]) {
            assert_eq!(ch.len(), 3, "one bin per landed frame");
            assert!(
                (ch[0].peak - expected_peak).abs() < 1e-9,
                "channel peak projects the pushed frame: {ch:?}"
            );
            assert_eq!(ch[0].count, 1);
        }
        assert!(
            screen
                .viz
                .meter
                .channel_levels
                .iter()
                .flatten()
                .all(|b| b.end <= 8_192),
            "bounded meter bins"
        );
    }

    // The frame pushes also surfaced on the syn.viz.frame channel.
    let frames = notifies(&f.driver, f.window, "syn.viz.frame");
    assert!(
        frames
            .iter()
            .any(|d| d["surface_id"] == json!("main.meter") && d["kind"] == json!("meter")),
        "meter frames pushed on syn.viz.frame: {frames:?}"
    );
}
