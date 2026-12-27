//! `ViewHost` -> `NativeShell` -> real product service, no native claim.
use super::fixture::{
    assert_pcm, button, first_change, fixture, fixture_with_unedited, inventory, label,
};
use ruviform_ui::{
    DriverEvent, WindowDriver, WindowId, WindowLifecycle, WindowSpec,
    behavior::{CommandReceipt, ReceiptStatus},
    ipc::{Event, Intent},
    view::{ComponentKey, ViewEvent, ViewHost},
};
use ruviform_ui_test::FakeDriver;
use serde_json::{Value, json};
use std::{cell::RefCell, rc::Rc, time::Duration};
use synvelis_app::{
    MainScreenState, NativeShell, SynvelisApp, main_screen_spec, main_view_id, main_view_targets,
    mount_main_view,
};

struct Mounted {
    shell: NativeShell,
    driver: FakeDriver,
    host: ViewHost,
    screen: Rc<RefCell<MainScreenState>>,
    window: WindowId,
}

impl Mounted {
    fn new(app: SynvelisApp) -> Self {
        let screen = app.main_screen_cell();
        let host = mount_main_view(&app.attach_epoch_allocator(), &screen.borrow()).unwrap();
        let mut shell = NativeShell::new(app, Duration::from_millis(16)).unwrap();
        let mut driver = FakeDriver::new();
        let window = driver.create_window(&WindowSpec::default()).unwrap();
        driver.inject(DriverEvent::Windowed {
            window,
            event: WindowLifecycle::Ready,
        });
        driver.pump(&mut |ev, d| shell.handle(ev, d));
        shell
            .attach_view(&mut driver, window, &main_view_id(), &main_view_targets())
            .unwrap();
        let mut mounted = Self {
            shell,
            driver,
            host,
            screen,
            window,
        };
        mounted.refresh();
        mounted
    }

    fn refresh(&mut self) {
        self.host
            .update(
                main_screen_spec(&self.screen.borrow()),
                self.host.generation(),
            )
            .unwrap();
    }

    fn deliver(&mut self, intent: Intent) -> (bool, Value) {
        let id = intent.id.clone();
        self.driver.inject(DriverEvent::Windowed {
            window: self.window,
            event: WindowLifecycle::Action(intent),
        });
        self.driver.pump(&mut |ev, d| self.shell.handle(ev, d));
        let (ok, data, detail) = self
            .driver
            .events_for(self.window)
            .iter()
            .filter_map(|event| match event {
                Event::Result {
                    id: actual,
                    ok,
                    data,
                    error,
                } if actual == &id => Some((
                    *ok,
                    data.clone().unwrap_or(Value::Null),
                    error.as_ref().map(|e| e.message.clone()),
                )),
                _ => None,
            })
            .next_back()
            .expect("actual shell result");
        let status = if ok {
            data.get("status").map_or(ReceiptStatus::Accepted, |raw| {
                serde_json::from_value(raw.clone()).unwrap()
            })
        } else {
            ReceiptStatus::Rejected
        };
        self.host.apply_receipt(&CommandReceipt {
            command_id: id,
            status,
            revision: None,
            detail,
        });
        self.refresh();
        (ok, data)
    }

    fn mint(&mut self) -> Intent {
        let mut minted: Vec<_> = self.host.drain_events().into_iter().filter_map(|event| match event {
            ViewEvent::Intent { intent, command_id, expect_receipt } => Some(Intent::new(
                command_id.clone(), "rvf.ui.command.v1",
                json!({"command_id":command_id,"expect_receipt":expect_receipt,"intent":intent}),
            )),
            _ => None,
        }).collect();
        assert_eq!(minted.len(), 1);
        minted.pop().unwrap()
    }

    fn select(&mut self, row: usize) {
        self.host
            .select_row(
                self.host.generation(),
                &ComponentKey("arrangement.table".into()),
                row,
            )
            .unwrap();
        let intent = self.mint();
        assert!(self.deliver(intent).0);
    }

    fn invoke(&mut self, name: &str) -> (bool, Value, Intent) {
        self.host
            .invoke(self.host.generation(), &ComponentKey(name.into()))
            .unwrap();
        let intent = self.mint();
        let (ok, value) = self.deliver(intent.clone());
        (ok, value, intent)
    }

    fn refusal(&self, id: &str) -> String {
        self.driver
            .events_for(self.window)
            .iter()
            .filter_map(|event| match event {
                Event::Result {
                    id: actual,
                    ok: false,
                    error: Some(error),
                    ..
                } if actual == id => Some(error.message.clone()),
                _ => None,
            })
            .next_back()
            .expect("actual typed refusal")
    }

    fn info(&mut self, id: &str) -> Value {
        let (ok, info) = self.deliver(Intent::new(id, "syn.project.info", json!({})));
        assert!(ok);
        info
    }
}

fn verify_canonical_result(state: &MainScreenState) {
    assert!(
        label(state, "audio-branches.result")
            .unwrap()
            .contains("Signal not measured")
    );
    assert!(
        label(state, "audio-branches.variant-diff.semantic.equality")
            .unwrap()
            .contains("different")
    );
    let table = first_change(state).expect("actual canonical field table");
    assert!(table.selection.is_none());
    assert_eq!(table.columns, ["Configured field", "Before", "After"]);
    let [row] = table.rows.as_slice() else {
        panic!("one configured field row")
    };
    let fields: Vec<_> = row
        .iter()
        .map(|cell| cell.as_ref().unwrap().to_string())
        .collect();
    assert_eq!(fields.len(), 3);
    assert_eq!(fields[0], "muted");
    assert!(
        fields[1].contains("false") && fields[2].contains("true"),
        "{fields:?}"
    );
    assert!(
        label(state, "audio-branches.variant-diff.signal.state")
            .unwrap()
            .contains("unavailable")
    );
    assert!(button(state, "variant-diff.action.adopt").is_none());
}

fn verify_undo_history(mounted: &mut Mounted, pin_key: &str) {
    assert!(mounted.invoke(pin_key).0);
    assert!(mounted.invoke("audio-branches.compare").0);
    // The last explicit authoring operation before compare remains the next
    // Undo unit. Compare and refusal have added no hidden history entries.
    assert!(
        mounted
            .deliver(Intent::new("undo-inspect", "syn.project.undo", json!({})))
            .0
    );
    assert_eq!(mounted.info("undone")["name"], "headless");
    assert!(label(&mounted.screen.borrow(), "audio-branches.result").is_none());
    assert!(
        label(&mounted.screen.borrow(), "audio-branches.feedback")
            .unwrap()
            .contains("Stale comparison")
    );
    assert!(button(&mounted.screen.borrow(), "audio-branches.compare").is_none());
    assert!(mounted.invoke(pin_key).0);
    let (_, _, pre_branch_undo) = mounted.invoke("audio-branches.compare");
    let prior_candidate = button(&mounted.screen.borrow(), pin_key).unwrap().label;
    assert!(
        mounted
            .deliver(Intent::new("undo-branch", "syn.project.undo", json!({})))
            .0
    );
    assert!(label(&mounted.screen.borrow(), "audio-branches.result").is_none());
    let revised_candidate = button(&mounted.screen.borrow(), pin_key).unwrap().label;
    assert_ne!(revised_candidate, prior_candidate);
    let mut delayed = pre_branch_undo.params.clone();
    delayed["command_id"] = json!("old-branch-revision");
    assert!(
        !mounted
            .deliver(Intent::new(
                "old-branch-revision",
                "rvf.ui.command.v1",
                delayed
            ))
            .0
    );
    assert!(mounted.refusal("old-branch-revision").contains("stale"));
    assert!(
        mounted
            .deliver(Intent::new("redo-branch", "syn.project.redo", json!({})))
            .0
    );
    assert!(
        mounted
            .deliver(Intent::new("redo-inspect", "syn.project.redo", json!({})))
            .0
    );
    assert_eq!(mounted.info("redone")["name"], "sealed audio branches");
}

#[test]
fn mounted_audio_branch_compare_fixed_pins_readonly_and_stale_refusal() {
    let f = fixture("headless");
    let before = inventory(&f.bundle);
    let mut mounted = Mounted::new(f.app);
    let generation = f.engine.control_generation();
    let info = mounted.info("before");
    assert_eq!(info["revision"], json!(f.initial_revision.0));
    assert!(mounted.screen.borrow().audio_branches.is_none());
    assert!(f.project.clips.contains_key(&f.foreign_clip));
    mounted.select(0);
    assert!(
        label(&mounted.screen.borrow(), "audio-branches.selection")
            .unwrap()
            .contains(&f.clip.to_tagged())
    );
    assert!(
        label(&mounted.screen.borrow(), "audio-branches.adopted")
            .unwrap()
            .contains(&f.adopted.branch.to_tagged())
    );
    assert!(button(&mounted.screen.borrow(), "audio-branches.compare").is_none());
    let pin_key = format!("audio-branches.pin.{}", f.candidate.branch.to_tagged());
    let (ok, receipt, _) = mounted.invoke(&pin_key);
    assert!(ok);
    assert_eq!(receipt["status"], "applied");
    assert_eq!(receipt["pinned"], json!(f.candidate));
    let (ok, receipt, old_compare) = mounted.invoke("audio-branches.compare");
    assert!(ok);
    assert_eq!(receipt["status"], "applied");
    assert_eq!(receipt["left"], json!(f.adopted));
    assert_eq!(receipt["right"], json!(f.candidate));
    verify_canonical_result(&mounted.screen.borrow());

    assert!(mounted.invoke("audio-branches.clear").0);
    mounted.select(1);
    assert!(button(&mounted.screen.borrow(), "audio-branches.create").is_some());
    assert!(button(&mounted.screen.borrow(), "audio-branches.compare").is_none());
    let mut delayed = old_compare.params.clone();
    delayed["command_id"] = json!("retired-compare");
    assert!(
        !mounted
            .deliver(Intent::new("retired-compare", "rvf.ui.command.v1", delayed))
            .0
    );
    mounted.select(0);
    assert!(
        !mounted
            .deliver(Intent::new(
                "direct-local-only",
                "syn.arrangement.audio-branches.action",
                json!({})
            ))
            .0
    );
    assert!(
        mounted
            .refusal("direct-local-only")
            .contains("owning Arrangement window")
    );
    assert!(button(&mounted.screen.borrow(), "audio-branches.compare").is_none());
    assert!(label(&mounted.screen.borrow(), "audio-branches.result").is_none());

    assert_eq!(mounted.info("after"), info);
    assert_eq!(f.engine.control_generation(), generation);
    assert_eq!(
        f.engine.source_map().unwrap().project_revision,
        f.initial_revision
    );
    assert_pcm(&f.engine);
    assert_eq!(inventory(&f.bundle), before);

    // An explicit post-verification Save and reopen exposes the complete
    // live Project (including both original placements, branches and IDs).
    assert!(
        mounted
            .deliver(Intent::new("save-inspect", "syn.project.save", json!({})))
            .0
    );
    let mut reopened = SynvelisApp::new(super::BackendReport::available("test", "headless".into()));
    reopened.project_open(f.bundle.to_str().unwrap()).unwrap();
    assert_eq!(reopened.workspace().session().project(), &f.project);
    verify_undo_history(&mut mounted, &pin_key);
}

fn verify_unknown_result(state: &MainScreenState) {
    assert!(
        label(state, "audio-branches.result")
            .unwrap()
            .contains("Compared: unknown; 0 content change(s)")
    );
    assert_eq!(
        label(state, "audio-branches.variant-diff.semantic.equality").as_deref(),
        Some("equality: unknown")
    );
    assert_eq!(
        label(state, "audio-branches.variant-diff.semantic.completeness").as_deref(),
        Some("completeness: partial")
    );
    assert!(
        label(state, "audio-branches.variant-diff.semantic.issue.0")
            .unwrap()
            .contains("unresolved-source")
    );
    assert!(
        label(state, "audio-branches.variant-diff.signal.state")
            .unwrap()
            .contains("unavailable")
    );
    assert!(first_change(state).is_none());
}

fn repin(mounted: &mut Mounted, pin: &synvelis_workspace::variant_diff::BranchPin) {
    let key = format!("audio-branches.pin.{}", pin.branch.to_tagged());
    let (ok, receipt, _) = mounted.invoke(&key);
    assert!(ok);
    assert_eq!(receipt["pinned"], json!(pin));
    let state = mounted.screen.borrow();
    assert!(label(&state, "audio-branches.result").is_none());
    assert!(first_change(&state).is_none());
    assert!(
        label(&state, "audio-branches.pinned")
            .unwrap()
            .contains(&pin.branch.to_tagged())
    );
}

#[test]
fn mounted_unprobed_equal_audio_is_unknown_and_repin_retires_evidence() {
    // Standard mounted VariantPorts deliberately supplies no media
    // probe. The real fixture CAS exists, but cannot be promoted to
    // observed availability. Equal configured content remains Unknown.
    let (f, unedited) = fixture_with_unedited("unknown");
    let before = inventory(&f.bundle);
    let mut mounted = Mounted::new(f.app);
    let info = mounted.info("unknown-before");
    let generation = f.engine.control_generation();
    mounted.select(0);
    repin(&mut mounted, &unedited);
    let (ok, receipt, _) = mounted.invoke("audio-branches.compare");
    assert!(ok);
    assert_eq!(receipt["left"], json!(f.adopted));
    assert_eq!(receipt["right"], json!(unedited));
    verify_unknown_result(&mounted.screen.borrow());

    repin(&mut mounted, &f.candidate);
    let (ok, receipt, _) = mounted.invoke("audio-branches.compare");
    assert!(ok);
    assert_eq!(receipt["right"], json!(f.candidate));
    verify_canonical_result(&mounted.screen.borrow());
    assert_eq!(
        label(
            &mounted.screen.borrow(),
            "audio-branches.variant-diff.semantic.completeness"
        )
        .as_deref(),
        Some("completeness: partial")
    );

    repin(&mut mounted, &unedited);
    let (ok, receipt, _) = mounted.invoke("audio-branches.compare");
    assert!(ok);
    assert_eq!(receipt["right"], json!(unedited));
    verify_unknown_result(&mounted.screen.borrow());

    assert_eq!(mounted.info("unknown-after"), info);
    assert_eq!(f.engine.control_generation(), generation);
    assert_eq!(
        f.engine.source_map().unwrap().project_revision,
        f.initial_revision
    );
    assert_pcm(&f.engine);
    assert_eq!(inventory(&f.bundle), before);
    // An explicit post-comparison Save/reopen observes complete live
    // truth, including all three fixed branches and both placements.
    assert!(
        mounted
            .deliver(Intent::new(
                "inspect-unknown-project",
                "syn.project.save",
                json!({})
            ))
            .0
    );
    let mut reopened = SynvelisApp::new(super::BackendReport::available("test", "headless".into()));
    reopened.project_open(f.bundle.to_str().unwrap()).unwrap();
    assert_eq!(reopened.workspace().session().project(), &f.project);
}

#[path = "adopt_headless.rs"]
mod adopt;

#[path = "author_headless.rs"]
mod author;
