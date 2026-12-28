//! Stop between native turns to exercise refusal at each boundary without
//! adding production fault switches or creating a second Dock workspace.
use super::*;
use ruviform_ui::{BackendReport, DriverEvent, WindowLifecycle};
use ruviform_ui_gpui::GpuiObserver;
use serde_json::json;

#[derive(Clone, Copy)]
enum Fault {
    StaleMainPin,
    StaleOwnerGeneration,
    ExpiredBeforeReady,
}

fn settle(ui: &mut GpuiObserver, port: &Port, ready: &mut BTreeMap<WindowId, bool>) {
    let events = Rc::new(std::cell::RefCell::new(Vec::new()));
    let observed = events.clone();
    ui.settle(move |event, _| {
        if let DriverEvent::Windowed { window, event } = event {
            observed.borrow_mut().push((window, event));
        }
    });
    for (window, event) in events.take() {
        let name = match event {
            WindowLifecycle::Ready => {
                ready.insert(window, true);
                "ready"
            }
            WindowLifecycle::Destroyed => {
                ready.remove(&window);
                "destroyed"
            }
            _ => continue,
        };
        let service = port.0.borrow().service.upgrade().unwrap();
        service
            .borrow_mut()
            .app_mut()
            .op_window_lifecycle(&json!({
                "event":name, "window_id":window.to_string()
            }))
            .unwrap();
    }
}

fn inject(
    fault: Fault,
    port: &Port,
    ui: &mut GpuiObserver,
    deck: DeckMove,
    pin: ViewMountPin,
    ready: &mut BTreeMap<WindowId, bool>,
) -> WindowId {
    let main = deck.main;
    if matches!(fault, Fault::StaleMainPin) {
        port.0
            .borrow_mut()
            .mounts
            .get_mut(&main)
            .unwrap()
            .pin
            .generation += 1;
    }
    let detach = deck.source == main;
    let action = if detach {
        DeckAction::Detach
    } else {
        DeckAction::Redock
    };
    port.start(deck, Some((action, "first".into()))).unwrap();
    let target = {
        let mut state = port.0.borrow_mut();
        state.mounts.get_mut(&main).unwrap().pin = pin;
        let transfer = state.transfer.as_mut().unwrap();
        let Phase::Waiting(waiting) = &mut transfer.phase else {
            panic!("must await Ready")
        };
        match fault {
            Fault::ExpiredBeforeReady => waiting.started -= DEADLINE,
            Fault::StaleOwnerGeneration if detach => transfer.deck.deck_generation += 1,
            Fault::StaleOwnerGeneration => transfer.deck.main_generation += 1,
            Fault::StaleMainPin => {}
        }
        transfer.receipt.operation().target()
    };
    if !matches!(fault, Fault::ExpiredBeforeReady) {
        settle(ui, port, ready);
        assert_eq!(ready.get(&target), Some(&true));
    }
    port.advance(ready, ui.driver_mut());
    settle(ui, port, ready);
    {
        let state = port.0.borrow();
        if let Some(transfer) = &state.transfer {
            let Phase::Completed(Err(failure)) = &transfer.phase else {
                panic!("expected refusal")
            };
            assert_eq!(failure.cleanup_window(), detach.then_some(target));
            assert!(failure.cleanup_error.is_none());
            assert!(
                matches!(
                    (fault, &failure.cause),
                    (Fault::StaleMainPin, Error::Driver(_))
                        | (Fault::StaleOwnerGeneration, Error::LayoutChanged)
                ),
                "{failure:?}"
            );
        } else {
            assert!(matches!(fault, Fault::ExpiredBeforeReady));
        }
    }
    assert!(port.finish(ui.driver_mut()).is_none());
    settle(ui, port, ready);
    target
}

fn owners(app: &SynvelisApp, main: WindowId, source: WindowId) -> DeckMove {
    DeckMove {
        main,
        source,
        main_generation: app.ui.controls.view_state(&main_view_id()).unwrap().1,
        deck_generation: app.ui.controls.view_state(&secondary_view_id()).unwrap().1,
    }
}

fn reject_redock(
    fault: Fault,
    port: &Port,
    ui: &mut GpuiObserver,
    ready: &mut BTreeMap<WindowId, bool>,
    pair: DockPublishedPair,
) {
    let DockPublishedSource::Occupied(main) = pair.source else {
        panic!("detach must preserve main")
    };
    let deck = port.inspect(|app, _, _| owners(app, main.window, pair.target.window));
    let snapshot = || {
        port.inspect(|app, pending, published| {
            assert!(pending.is_none());
            assert_eq!(published.unwrap().operation, pair.operation);
            let layout = app.workspace.dock();
            assert!(!layout.is_transferring(secondary_view_instance()));
            assert_eq!(
                layout.owner_of(secondary_view_instance()),
                Some(deck.source)
            );
            assert_eq!(layout.owner_of(main_view_instance()), Some(deck.main));
            (
                app.op_view_list(),
                layout.tree(deck.main).cloned(),
                layout.tree(deck.source).cloned(),
            )
        })
    };
    let before = snapshot();
    assert_eq!(inject(fault, port, ui, deck, main, ready), deck.main);
    assert_eq!(snapshot(), before);
    assert_eq!(ui.driver().windows().len(), 2);
    for (pin, suffix) in [(main, ":project.save"), (pair.target, ":transport2.play")] {
        let host = ui.observe(pin.window).unwrap();
        assert_eq!(
            pin,
            ViewMountPin::new(pin.window, host.view, host.attach_epoch, host.generation)
        );
        assert!(
            ui.drawn(pin.window)
                .unwrap()
                .components
                .iter()
                .any(|c| c.key.0.ends_with(suffix))
        );
    }
    port.start(deck, Some((DeckAction::Redock, "retry-back".into())))
        .unwrap();
    port.advance(ready, ui.driver_mut());
    settle(ui, port, ready);
    let returned = port.finish(ui.driver_mut()).unwrap().pair;
    assert_eq!(returned.report.to, deck.main);
    assert!(matches!(returned.source, DockPublishedSource::Empty(_)));
}

fn reject_then_retry(fault: Fault) {
    let mut app = SynvelisApp::new(BackendReport::available("gpui", "pair rollback".into()));
    let mut ui = GpuiObserver::new();
    let host = crate::mount_main_view(
        &app.attach_epoch_allocator(),
        &app.main_screen_cell().borrow(),
    )
    .unwrap();
    let identity = (host.view_id(), host.attach_epoch(), host.generation());
    let main = ui
        .driver_mut()
        .create_mounted_window(&WindowSpec::default(), host)
        .unwrap();
    ui.settle(|_, _| {});
    let window = main.to_string();
    app.op_window_adopt(&json!({"window_id":window})).unwrap();
    for view in [main_view_id(), secondary_view_id()] {
        app.op_view_attach(&json!({"window_id":window, "view_id":view}))
            .unwrap();
    }
    let deck = owners(&app, main, main);
    let layout = app.workspace.dock().tree(main).unwrap().clone();
    let registry = app.op_view_list();
    let port = Port::default();
    let pin = ViewMountPin::new(main, identity.0, identity.1, identity.2);
    port.install(ui.driver().clone(), pin);
    let original = port
        .0
        .borrow_mut()
        .refresh(&mut app, main, 0, None)
        .unwrap();
    port.0.borrow_mut().staged = Some(original);
    let _service = port.bind(crate::AppService::new(app));
    port.submit_staged(main, None).unwrap();
    ui.settle(|_, _| {});
    let old_key = ui
        .drawn(main)
        .unwrap()
        .components
        .into_iter()
        .find(|c| c.key.0.ends_with(":transport2.play"))
        .unwrap()
        .key;
    let mut ready = BTreeMap::from([(main, true)]);
    let lost = inject(fault, &port, &mut ui, deck, pin, &mut ready);
    port.inspect(|app, pending, published| {
        assert!(pending.is_none() && published.is_none());
        assert_eq!(app.op_view_list(), registry);
        assert_eq!(app.workspace.windows().len(), 1);
        assert_eq!(app.workspace.dock().tree(main), Some(&layout));
        assert!(
            !app.workspace
                .dock()
                .is_transferring(secondary_view_instance())
        );
        assert_eq!(
            app.workspace.dock().owner_of(secondary_view_instance()),
            Some(main)
        );
    });
    let host = ui.observe(main).unwrap();
    assert_eq!(
        pin,
        ViewMountPin::new(main, host.view, host.attach_epoch, host.generation)
    );
    assert!(
        ui.drawn(main)
            .unwrap()
            .components
            .iter()
            .any(|c| c.key == old_key)
    );
    assert!(ui.observe(lost).is_none());
    assert_eq!(ui.driver().windows(), [main]);
    port.start(deck, Some((DeckAction::Detach, "retry".into())))
        .unwrap();
    settle(&mut ui, &port, &mut ready);
    port.advance(&ready, ui.driver_mut());
    settle(&mut ui, &port, &mut ready);
    let pair = port.finish(ui.driver_mut()).unwrap().pair;
    assert_ne!(pair.report.to, lost);
    assert_eq!(pair.report.from, Some(main));
    assert_eq!(pair.report.view, secondary_view_instance());
    if !matches!(fault, Fault::ExpiredBeforeReady) {
        reject_redock(fault, &port, &mut ui, &mut ready, pair);
    }
}

#[test]
fn stale_host_generation_fails_stage_before_authority_commit() {
    reject_then_retry(Fault::StaleMainPin);
}

#[test]
fn owner_generation_mismatch_rejects_commit_after_private_stage() {
    reject_then_retry(Fault::StaleOwnerGeneration);
}

#[test]
fn deadline_before_ready_cancels_the_reservation() {
    reject_then_retry(Fault::ExpiredBeforeReady);
}
