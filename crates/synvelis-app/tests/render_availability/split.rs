//! Actual split App routing evidence through the existing Signal Flow projection.

use super::*;
use synvelis_app::{
    SessionRoutingCallback, SessionRoutingControl, compose_split_routing_engine, main_view_id,
};
use synvelis_player::fixture::fixture_sample_f32;

struct SplitFixture {
    app: SynvelisApp,
    control: SessionRoutingControl,
    callback: SessionRoutingCallback,
    revision: ProjectRevision,
    generation: u64,
}

fn split_fixture(root: &Path) -> SplitFixture {
    let app = SynvelisApp::new(BackendReport::available(
        "test",
        "split-render-status".into(),
    ));
    let mut app = seed_fixture(app, root);
    let split = compose_split_routing_engine(&mut app, fixture_config(root), Vec::new())
        .expect("actual split composition");
    let session = app.workspace_mut().session_mut();
    let revision = session
        .apply(
            ProjectOp::SetProjectName {
                name: "split R1".into(),
            },
            session.revision(),
        )
        .unwrap();
    let RoutingActivationState::Published {
        project_revision,
        generation,
    } = split
        .control
        .receipt()
        .expect("actual published receipt")
        .state
    else {
        panic!("split control must publish before any callback");
    };
    assert_eq!(project_revision, revision);
    assert_ne!(split.control.rt_status().active_generation, generation);
    app.ui_pump();
    println!(
        "actual split control published revision {} generation {generation} before any callback",
        revision.0
    );
    SplitFixture {
        app,
        control: split.control,
        callback: split.callback,
        revision,
        generation,
    }
}

fn callback_pcm(
    control: &SessionRoutingControl,
    callback: &mut SessionRoutingCallback,
    start: usize,
) {
    for _ in 0..4 {
        let _ = control.pump_prefetch();
    }
    let output = control
        .device_input()
        .expect("actual published output boundary");
    callback.process(256).expect("actual split callback block");
    let output = callback.rt().output_reader(output).expect("master PCM");
    for channel in 0..2 {
        let samples = output.data.channel(channel).unwrap();
        for (frame, sample) in samples[..256].iter().enumerate() {
            let frame = start + frame;
            let expected = if frame < 480 {
                fixture_sample_f32(channel, frame)
            } else {
                0.0
            };
            assert_eq!(sample.to_bits(), expected.to_bits(), "{channel}/{frame}");
        }
    }
    // Split callbacks publish observation to the control owner. Unlike the
    // legacy driver loop, collecting deferred objects alone doesn't poll
    // activation; use the existing owner operation before presenting it.
    let _ = control.poll_activation();
    let _ = control.collect();
    println!(
        "actual split callback independent PCM at frame {start}; active generation {}; receipt {:?}",
        control.rt_status().active_generation,
        control.receipt().map(|receipt| receipt.state)
    );
}

fn assert_pending(fixture: &SplitFixture) {
    let view = fixture.app.signal_flow_view(&main_view_id());
    assert!(
        view.status.engine_attached,
        "actual published split route must not be called detached"
    );
    assert!(matches!(
        view.status.activation,
        Some(RoutingActivationState::Published {
            project_revision,
            generation,
        }) if project_revision == fixture.revision && generation == fixture.generation
    ));
    assert_eq!(view.status.published_generation, Some(fixture.generation));
    assert_ne!(
        view.status.observed_active_generation,
        Some(fixture.generation)
    );
    assert_eq!(view.status.source_map_revision, Some(fixture.revision));
    let text = projection(&fixture.app.main_screen_cell());
    assert!(text.contains("activation not confirmed"));
    assert!(text.contains("render-unknown (not evaluated)"));
    assert!(!text.contains("active configured revision"));
}

fn assert_active(fixture: &SplitFixture) {
    let view = fixture.app.signal_flow_view(&main_view_id());
    assert!(view.status.engine_attached);
    assert!(matches!(
        view.status.activation,
        Some(RoutingActivationState::Active { project_revision, generation, .. })
            if project_revision == fixture.revision && generation == fixture.generation
    ));
    assert_eq!(
        view.status.observed_active_generation,
        Some(fixture.generation)
    );
    assert_eq!(view.status.source_map_revision, Some(fixture.revision));
    assert_eq!(
        fixture.control.rt_status().active_generation,
        fixture.generation
    );
    let text = projection(&fixture.app.main_screen_cell());
    assert!(text.contains(&format!(
        "active configured revision {}",
        fixture.revision.0
    )));
    assert!(text.contains("render-unknown (not evaluated)"));
    assert!(!text.contains("last-good revision"));
}

fn fail_split(fixture: &mut SplitFixture) -> ProjectRevision {
    let configured = insert_missing_processor(&mut fixture.app, "Missing split fixture");
    assert!(matches!(
        fixture.control.receipt().unwrap().state,
        RoutingActivationState::Failed {
            fault: RoutingFault::PluginUnavailable,
            last_good_generation: Some(generation),
        } if generation == fixture.generation
    ));
    callback_pcm(&fixture.control, &mut fixture.callback, 256);
    fixture.app.ui_pump();
    configured
}

#[test]
fn split_route_published_active_and_last_good_are_not_unattached() {
    let tmp = FixtureDir::new();
    let mut fixture = split_fixture(&tmp.0);
    let screen = fixture.app.main_screen_cell();
    assert_pending(&fixture);
    fixture.app.ui_pump();
    let pending = projection(&screen);
    assert!(pending.contains("activation not confirmed"), "{pending}");

    callback_pcm(&fixture.control, &mut fixture.callback, 0);
    fixture.app.ui_pump();
    // Read the original mounted cell before a fresh hand-out can publish
    // the project again and mask a lost split refresh on the UI-pump path.
    let active = projection(&screen);
    assert!(active.contains("active configured revision"), "{active}");
    assert_active(&fixture);

    let configured = fail_split(&mut fixture);
    let session = fixture.app.workspace().session();
    let project = serde_json::to_value(session.project()).unwrap();
    let history = session.controller().history_states().count();
    let builds = session.engine().graph_builds();
    let receipt = fixture.control.receipt().unwrap();
    let map = fixture.control.source_map().unwrap();
    let view = fixture.app.signal_flow_view(&main_view_id());
    assert!(view.status.engine_attached);
    assert!(matches!(
        view.status.activation,
        Some(RoutingActivationState::Failed {
            fault: RoutingFault::PluginUnavailable,
            last_good_generation: Some(generation),
        }) if generation == fixture.generation
    ));
    assert_eq!(
        view.status.observed_active_generation,
        Some(fixture.generation)
    );
    assert_eq!(view.status.source_map_revision, Some(fixture.revision));
    let text = projection(&screen);
    assert!(text.contains(&format!("Configured revision {}", configured.0)));
    assert!(
        text.contains(&format!(
            "last-good revision {} active (generation {}); configured build: PluginUnavailable",
            fixture.revision.0, fixture.generation
        )),
        "{text}"
    );
    assert!(text.contains("Missing split fixture"));
    assert!(text.contains("Plugin binding unresolved; project remains editable"));
    assert!(text.contains("render-unknown (not evaluated)"));
    assert!(!text.contains("active configured revision"));
    assert_eq!(
        fixture.control.rt_status().active_generation,
        fixture.generation
    );
    let current = fixture.app.workspace().session();
    assert_eq!(current.revision(), configured);
    assert_eq!(serde_json::to_value(current.project()).unwrap(), project);
    assert_eq!(current.controller().history_states().count(), history);
    assert_eq!(current.engine().graph_builds(), builds);
    assert_eq!(fixture.control.receipt().unwrap(), receipt);
    assert_eq!(fixture.control.source_map().unwrap(), map);
}

#[cfg(feature = "gpui-test")]
mod mounted {
    use super::*;
    use std::{rc::Rc, time::Duration};

    use ruviform_ui::{DriverEvent, WindowId, WindowSpec, view::ComponentKey};
    use ruviform_ui_gpui::{DrawnPlan, GpuiGuiTest, ViewMount};
    use ruviform_ui_test::{SemanticGuiTest, TargetQuery};
    use synvelis_app::{NativeShell, main_view_instance, main_view_targets, mount_main_view};

    struct Mounted {
        gui: GpuiGuiTest,
        shell: Rc<RefCell<NativeShell>>,
        window: WindowId,
        screen: Rc<RefCell<MainScreenState>>,
        applied: MainScreenState,
    }

    impl Mounted {
        fn new(app: SynvelisApp) -> Self {
            let screen = app.main_screen_cell();
            let applied = screen.borrow().clone();
            let host = mount_main_view(&app.attach_epoch_allocator(), &applied).unwrap();
            let shell = Rc::new(RefCell::new(
                NativeShell::new(app, Duration::from_millis(16)).unwrap(),
            ));
            let mut gui = GpuiGuiTest::new();
            let window = gui
                .observer_mut()
                .driver_mut()
                .create_view_window(&WindowSpec::default(), ViewMount { host, theme: None })
                .unwrap();
            let mut mounted = Self {
                gui,
                shell,
                window,
                screen,
                applied,
            };
            mounted.settle();
            mounted.settle();
            assert!(mounted.shell.borrow().is_ready(window));
            mounted
                .shell
                .borrow_mut()
                .attach_view(
                    mounted.gui.observer_mut().driver_mut(),
                    window,
                    &main_view_id(),
                    &main_view_targets(),
                )
                .unwrap();
            mounted.refresh();
            let key = ComponentKey("screen.tabs".into());
            let target = mounted
                .gui
                .resolve_target(
                    &TargetQuery::new(window, main_view_instance()).component(key.clone()),
                )
                .unwrap();
            mounted.gui.select_tab(&target, &key, 4).unwrap();
            mounted.refresh();
            mounted
        }

        fn settle(&mut self) {
            let shell = Rc::clone(&self.shell);
            self.gui.observer_mut().settle(move |event, driver| {
                shell.borrow_mut().handle(event, driver);
            });
        }

        fn refresh(&mut self) {
            self.settle();
            let state = self.screen.borrow().clone();
            if state != self.applied {
                self.gui
                    .observer_mut()
                    .driver_mut()
                    .update_view(self.window, main_screen_spec(&state))
                    .unwrap();
                self.applied = state;
            }
            self.settle();
        }

        fn tick(&mut self) {
            self.shell
                .borrow_mut()
                .handle(DriverEvent::Tick, self.gui.observer_mut().driver_mut());
            self.refresh();
        }

        fn drawn(&self, name: &str) -> DrawnPlan {
            let key = ComponentKey(name.into());
            self.gui
                .observer()
                .drawn(self.window)
                .unwrap()
                .components
                .into_iter()
                .find(|component| component.key == key)
                .unwrap_or_else(|| panic!("mounted Signal Flow must draw {name}"))
                .plan
        }

        fn label(&self, key: &str) -> String {
            match self.drawn(key) {
                DrawnPlan::Label { text } => text,
                other => panic!("expected drawn label {key}: {other:?}"),
            }
        }

        fn assert_artifact_unknown(&self) {
            let text = self.label("signal_flow.render.artifact");
            assert!(text.contains("render-unknown (not evaluated)"));
            assert!(text.contains("exact replay not established"));
        }
    }

    #[test]
    fn actual_split_signal_flow_mount_shows_published_active_and_last_good() {
        let tmp = FixtureDir::new();
        let SplitFixture {
            app,
            control,
            mut callback,
            revision,
            ..
        } = split_fixture(&tmp.0);
        let mut mounted = Mounted::new(app);
        assert!(
            mounted
                .label("signal_flow.render.runtime")
                .contains("activation not confirmed")
        );
        mounted.assert_artifact_unknown();
        callback_pcm(&control, &mut callback, 0);
        mounted.tick();
        assert!(
            mounted
                .label("signal_flow.render.runtime")
                .contains(&format!("active configured revision {}", revision.0))
        );
        mounted.assert_artifact_unknown();
        drop(mounted);

        let second = FixtureDir::new();
        let mut fixture = split_fixture(&second.0);
        callback_pcm(&fixture.control, &mut fixture.callback, 0);
        let configured = fail_split(&mut fixture);
        let last_good = fixture.revision;
        let mounted = Mounted::new(fixture.app);
        assert_eq!(
            mounted.label("signal_flow.render.configured"),
            format!("Configured revision {}", configured.0)
        );
        let text = mounted.label("signal_flow.render.runtime");
        assert!(text.contains(&format!("last-good revision {} active", last_good.0)));
        assert!(text.contains("PluginUnavailable"));
        assert!(!text.contains("active configured revision"));
        mounted.assert_artifact_unknown();
        let DrawnPlan::Table { rows, .. } = mounted.drawn("signal_flow.render.unresolved") else {
            panic!("actual unresolved binding table");
        };
        let cells: Vec<_> = rows.iter().flatten().filter_map(Option::as_deref).collect();
        assert!(cells.contains(&"Missing split fixture"));
        assert!(cells.contains(&"Plugin binding unresolved; project remains editable"));
    }
}
