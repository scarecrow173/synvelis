//! Mounted product feedback output controls: actual split callback and
//! actual RF mock sinks. No real hardware or port-grant fixture shortcut.
use super::*;
use ruviform_audio_core::{
    device::{DeviceError, DeviceResult},
    midi_output::{
        MidiOutputEnumerator, MidiOutputInfo, MidiOutputPort, MidiPortCapabilities, MidiPortOrigin,
        mock::{MockBackend as SinkBackend, MockPort as SinkPort},
    },
};
use ruviform_media_core::MidiEvent;
use serde_json::Value;
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};

#[cfg(all(windows, feature = "real-os-scenario"))]
#[path = "output/real_window.rs"]
mod real_window;

struct Catalog {
    inner: SinkBackend,
    calls: Arc<AtomicUsize>,
    fail: Arc<AtomicBool>,
}

impl MidiOutputEnumerator for Catalog {
    fn output_ports(&self) -> DeviceResult<Vec<Box<dyn MidiOutputPort>>> {
        self.calls.fetch_add(1, Ordering::Relaxed);
        if self.fail.swap(false, Ordering::Relaxed) {
            return Err(DeviceError::DeviceNotFound);
        }
        self.inner.output_ports()
    }
}

pub(super) struct Sinks {
    pub(super) a: SinkPort,
    pub(super) b: SinkPort,
    pub(super) calls: Arc<AtomicUsize>,
    fail: Arc<AtomicBool>,
}

pub(super) fn install(app: &mut SynvelisApp) -> Sinks {
    let mut inner = SinkBackend::new();
    let outputs = ["out-a", "out-b"].map(|id| {
        inner.add_port(MidiOutputInfo::new(
            id.into(),
            // Identical name is intentionally not identity.
            "same display name".into(),
            MidiPortOrigin::Virtual,
            MidiPortCapabilities::midi1_unstamped(),
        ))
    });
    let [a, b] = outputs;
    let calls = Arc::new(AtomicUsize::new(0));
    let fail = Arc::new(AtomicBool::new(false));
    assert!(app.install_controller_feedback_outputs(Box::new(Catalog {
        inner,
        calls: calls.clone(),
        fail: fail.clone(),
    })));
    Sinks { a, b, calls, fail }
}

pub(super) fn configured(mut fixture: DomainFixture) -> (DomainFixture, Sinks) {
    configure_feedback(&mut fixture);
    let sinks = install(&mut fixture.app);
    (fixture, sinks)
}

pub(super) fn expected() -> MidiEvent {
    MidiEvent {
        group: MidiGroup::ZERO,
        channel: MidiChannel::new(2).unwrap(),
        kind: MidiKind::ControlChange {
            controller: MidiController::new(75).unwrap(),
            value: MidiValue::from_u7(64),
        },
    }
}

fn unopened(sinks: &Sinks) {
    assert!(!sinks.a.is_open() && !sinks.b.is_open());
    assert_eq!((sinks.a.sent_count(), sinks.b.sent_count()), (0, 0));
}

fn tick(f: &mut Mounted) {
    let _ = f.control.pump_prefetch();
    f.callback.process(BLOCK).unwrap();
    f.dispatch(DriverEvent::Tick);
    f.refresh();
}

fn open_page(f: &mut Mounted) {
    f.press("controller.output.show");
    let view = f.current();
    let Some(ComponentSpec::Split(split)) = component(&view.root, "controller.output") else {
        panic!("same-stage bounded output settings");
    };
    assert_eq!(split.axis, ruviform_ui::dock::Axis::Horizontal);
    assert_eq!(split.ratio.to_bits(), 0.45_f64.to_bits());
    assert_eq!(split.children.len(), 2);
    assert_eq!(split.children[0].key().0, "controller.output.slot-region");
    assert_eq!(
        split.children[1].key().0,
        "controller.output.endpoint-region"
    );
    assert!(component(&split.children[0], "controller.output.sources").is_some());
    assert!(component(&split.children[0], "controller.output.list").is_some());
    assert!(component(&split.children[1], "controller.output.ports").is_some());
}

fn choose_output(f: &mut Mounted, source: ControllerSourceId, endpoint: &str) {
    f.choose("controller.output.sources", &source.to_tagged());
    f.choose("controller.output.ports", endpoint);
}

fn mint(f: &mut Mounted, control: &str) -> (String, Value) {
    f.host
        .invoke(f.host.generation(), &ComponentKey(control.into()))
        .unwrap();
    let intents: Vec<_> = f
        .host
        .drain_events_with_origin()
        .into_iter()
        .filter_map(|queued| {
            let (event, origin) = queued.into_parts();
            let ViewEvent::Intent {
                intent,
                command_id,
                expect_receipt,
            } = event
            else {
                return None;
            };
            assert!(origin.unwrap().matches(&f.host));
            Some((
                command_id.clone(),
                json!({
                    "command_id": command_id,
                    "expect_receipt": expect_receipt,
                    "intent": intent
                }),
            ))
        })
        .collect();
    let [only] = intents.as_slice() else {
        panic!("one mounted command");
    };
    only.clone()
}

fn refuse(f: &mut Mounted, window: WindowId, id: &str, payload: Value, expected: Option<&str>) {
    f.dispatch(DriverEvent::Windowed {
        window,
        event: WindowLifecycle::Action(Intent::new(id.to_owned(), "rvf.ui.command.v1", payload)),
    });
    let receipt = f
        .driver
        .events_for(window)
        .iter()
        .rev()
        .find_map(|event| {
            let Event::Result {
                id: actual,
                ok,
                error,
                ..
            } = event
            else {
                return None;
            };
            if actual != id {
                return None;
            }
            assert!(!ok, "unqualified output command was applied");
            if let Some(expected) = expected {
                assert!(
                    error.as_ref().is_some_and(|e| e.message.contains(expected)),
                    "{error:?}"
                );
            }
            CommandReceipt::from_result(event)
        })
        .expect("actual mounted refusal receipt");
    f.host.apply_receipt(&receipt);
    f.refresh();
}

fn output_rows(view: &ViewSpec) -> Vec<Vec<String>> {
    let Some(ComponentSpec::Table(table)) = component(&view.root, "controller.output.ports") else {
        panic!("current output endpoint table");
    };
    table
        .rows
        .iter()
        .map(|row| {
            row.iter()
                .map(|cell| match cell {
                    Some(CellValue::Text(text)) => text.clone(),
                    _ => panic!("expected endpoint metadata"),
                })
                .collect()
        })
        .collect()
}

fn authored(f: &Mounted) -> Vec<Vec<String>> {
    f.map_rows()
        .into_iter()
        .map(|row| row[..7].to_vec())
        .collect()
}

#[test]
fn mounted_feedback_output_explicit_consent_opens_only_selected_sink_and_never_persists_grants() {
    let (domain, sinks) = configured(DomainFixture::with_bundle(AutomationMode::Off));
    let project = domain.app.workspace().session().project().clone();
    let root = domain.root.0.clone();
    let mut f = Mounted::new(domain);
    let rev = f.map_revision();
    let before = authored(&f);
    assert_eq!(sinks.calls.load(Ordering::Relaxed), 0);
    open_page(&mut f);
    tick(&mut f);
    assert_eq!(sinks.calls.load(Ordering::Relaxed), 0);
    f.press("controller.output.list");
    assert_eq!(sinks.calls.load(Ordering::Relaxed), 1);
    let ports = output_rows(&f.current());
    assert_eq!(ports.len(), 2);
    assert_eq!(ports[0][1], ports[1][1]);
    let source = f.a;
    choose_output(&mut f, source, "out-a");
    tick(&mut f);
    unopened(&sinks);
    f.press("controller.output.cancel-choice");
    unopened(&sinks);
    choose_output(&mut f, source, "out-b");
    assert!(label(&f.current(), "controller.output.review").contains("out-b"));
    unopened(&sinks);
    f.press("controller.output.connect");
    assert!(!sinks.a.is_open() && sinks.b.is_open() && !sinks.b.is_closed());
    tick(&mut f);
    tick(&mut f);
    assert_eq!(sinks.a.sent_count(), 0);
    assert_eq!(sinks.b.sent_events(), vec![expected()]);
    assert!(f.pa.is_open() && f.pb.is_open() && !f.pa.is_closed() && !f.pb.is_closed());
    assert_eq!(f.map_revision(), rev);

    // Opening or canceling refresh review does not re-enumerate or close.
    f.press("controller.output.list");
    assert!(label(&f.current(), "controller.output.refresh-review").contains("1 existing"));
    f.press("controller.output.cancel-refresh");
    assert_eq!(sinks.calls.load(Ordering::Relaxed), 1);
    assert!(!sinks.b.is_closed());

    f.press("controller.output.back");
    assert_eq!(authored(&f), before);
    f.press("project.save");
    let mut reopened = app();
    let fresh = install(&mut reopened);
    reopened.project_open(root.to_str().unwrap()).unwrap();
    assert_eq!(reopened.workspace().session().project(), &project);
    assert_eq!(revision(&reopened).0, rev);
    assert!(reopened.controller_output_info(source).is_none());
    assert_eq!(
        reopened.controller_slot_status(source),
        ControllerSlotStatus::Unbound
    );
    reopened.ui_pump();
    assert_eq!(fresh.calls.load(Ordering::Relaxed), 0);
    unopened(&fresh);

    open_page(&mut f);
    assert_eq!(sinks.calls.load(Ordering::Relaxed), 1);
    f.choose("controller.output.sources", &source.to_tagged());
    f.press("controller.output.disconnect");
    tick(&mut f);
    assert!(sinks.b.is_closed());
    assert_eq!(sinks.b.sent_events(), vec![expected()]);
    assert!(!sinks.a.is_open() && !f.pa.is_closed() && !f.pb.is_closed());
    f.press("controller.output.back");
    assert_eq!(f.map_revision(), rev);
    assert_eq!(authored(&f), before);
    // The most recent undo remains the authored feedback edit, not any
    // of the output permissions. Redo restores that original row only.
    f.press("project.undo");
    assert_eq!(row_for(&authored(&f), &f.ma.to_tagged())[6], "—");
    f.press("project.redo");
    assert_eq!(authored(&f), before);
}

#[test]
fn mounted_feedback_rejects_stale_foreign_and_input_shaped_commands_and_refresh_failure_is_truthful()
 {
    let (domain, sinks) = configured(DomainFixture::new(AutomationMode::Off));
    let mut f = Mounted::new(domain);
    let rev = f.map_revision();
    let (a, b, main, sibling) = (f.a, f.b, f.main, f.sibling);
    open_page(&mut f);
    f.press("controller.output.list");
    choose_output(&mut f, a, "out-a");
    let (id, old) = mint(&mut f, "controller.output.connect");
    f.choose("controller.output.sources", &b.to_tagged());
    refuse(&mut f, main, &id, old, Some("changed"));
    unopened(&sinks);

    choose_output(&mut f, a, "out-a");
    let (id, foreign) = mint(&mut f, "controller.output.connect");
    refuse(&mut f, sibling, &id, foreign, None);
    unopened(&sinks);
    let (id, mut wrong) = mint(&mut f, "controller.output.connect");
    wrong["intent"]["control_id"] = json!("controller.input.connect");
    refuse(&mut f, main, &id, wrong, None);
    unopened(&sinks);

    // Explicit re-list with equal display metadata invalidates the old
    // opaque choice and its previous mounted command.
    let (id, pre_refresh) = mint(&mut f, "controller.output.connect");
    f.press("controller.output.list");
    assert_eq!(sinks.calls.load(Ordering::Relaxed), 2);
    refuse(&mut f, main, &id, pre_refresh, Some("changed"));
    unopened(&sinks);
    choose_output(&mut f, a, "out-a");
    f.press("controller.output.connect");
    tick(&mut f);
    assert_eq!(sinks.a.sent_events(), vec![expected()]);
    assert_eq!(sinks.b.sent_count(), 0);
    f.press("controller.output.list");
    assert!(!sinks.a.is_closed());
    assert_eq!(sinks.calls.load(Ordering::Relaxed), 2);
    sinks.fail.store(true, Ordering::Relaxed);
    let (id, confirmed) = mint(&mut f, "controller.output.confirm-refresh");
    refuse(&mut f, main, &id, confirmed, Some("DeviceNotFound"));
    assert_eq!(sinks.calls.load(Ordering::Relaxed), 3);
    assert!(sinks.a.is_closed());
    assert!(!sinks.b.is_open());
    assert_eq!(output_rows(&f.current()), Vec::<Vec<String>>::new());
    assert!(component(&f.current().root, "controller.output.connect").is_none());
    tick(&mut f);
    assert_eq!(sinks.a.sent_events(), vec![expected()]);
    assert!(!f.pa.is_closed() && !f.pb.is_closed());
    assert_eq!(f.map_revision(), rev);
}

#[test]
fn mounted_feedback_without_observed_stopped_clock_cannot_invoke_connect() {
    let (mut domain, sinks) = configured(DomainFixture::new(AutomationMode::Off));
    let new = compose_split_routing_engine(&mut domain.app, config(&domain.root.0, 7), Vec::new())
        .unwrap();
    domain.control = new.control;
    domain.callback = new.callback;
    assert!(domain.app.controller_observed_clock().is_none());
    let source = domain.a;
    let mut f = Mounted::new(domain);
    open_page(&mut f);
    f.press("controller.output.list");
    choose_output(&mut f, source, "out-a");
    assert!(
        label(&f.current(), "controller.output.blocked")
            .contains("No current qualified stopped clock")
    );
    assert!(component(&f.current().root, "controller.output.connect").is_none());
    assert!(
        f.host
            .invoke(
                f.host.generation(),
                &ComponentKey("controller.output.connect".into())
            )
            .is_err()
    );
    assert!(
        !f.host
            .drain_events_with_origin()
            .into_iter()
            .any(|queued| matches!(queued.into_parts().0, ViewEvent::Intent { .. }))
    );
    unopened(&sinks);
}
