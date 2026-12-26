//! Selected Arrangement Freeze through the actual mounted GPUI command path.

use super::*;
use std::{cell::RefCell, rc::Rc, time::Duration};

use ruviform_ui::{
    DriverEvent, WindowId, WindowSpec,
    behavior::{CommandPhase, ControlInput, InputSource, ValueInput},
    view::ComponentKey,
};
use ruviform_ui_gpui::{DrawnPlan, GpuiGuiTest, ViewMount};
use ruviform_ui_test::{ScenarioTarget, SemanticGuiTest, TargetQuery};
use synvelis_app::{
    MainScreenState, NativeShell, main_screen_spec, main_view_id, main_view_instance,
    main_view_targets, mount_main_view,
};
use synvelis_project::{MASTER_FADER_RAW, ParameterTargetId, ProjectRevision};
use synvelis_workspace::control::AutomationMode;

pub(super) struct Mounted {
    pub(super) gui: GpuiGuiTest,
    pub(super) shell: Rc<RefCell<NativeShell>>,
    pub(super) window: WindowId,
    pub(super) screen: Rc<RefCell<MainScreenState>>,
    applied: MainScreenState,
}

impl Mounted {
    pub(super) fn new(app: SynvelisApp) -> Self {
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
        mounted
    }

    fn settle(&mut self) {
        let shell = Rc::clone(&self.shell);
        self.gui.observer_mut().settle(move |event, driver| {
            shell.borrow_mut().handle(event, driver);
        });
    }

    pub(super) fn refresh(&mut self) {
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

    pub(super) fn tick(&mut self) {
        self.shell
            .borrow_mut()
            .handle(DriverEvent::Tick, self.gui.observer_mut().driver_mut());
        self.refresh();
    }

    pub(super) fn target(&mut self, name: &str) -> (ScenarioTarget, ComponentKey) {
        let key = ComponentKey(name.into());
        let target = self
            .gui
            .resolve_target(
                &TargetQuery::new(self.window, main_view_instance()).component(key.clone()),
            )
            .unwrap();
        (target, key)
    }

    pub(super) fn choose_row(&mut self, row: usize) {
        let (target, key) = self.target("arrangement.table");
        self.gui.select_row(&target, &key, row).unwrap();
        self.refresh();
    }

    pub(super) fn tab(&mut self, index: usize) {
        let (target, key) = self.target("screen.tabs");
        self.gui.select_tab(&target, &key, index).unwrap();
        self.refresh();
    }

    pub(super) fn invoke(&mut self, name: &str) -> CommandPhase {
        let (target, key) = self.target(name);
        self.gui.invoke(&target, &key).unwrap();
        self.settle();
        self.settle();
        let phase = self.gui.observe(&target, &key).unwrap().phase;
        self.refresh();
        phase
    }

    pub(super) fn has(&self, name: &str) -> bool {
        self.gui
            .observer()
            .drawn(self.window)
            .unwrap()
            .components
            .iter()
            .any(|component| component.key == ComponentKey(name.into()))
    }

    pub(super) fn submit(&mut self, prefix: &str, text: &str) -> CommandPhase {
        let found: Vec<_> = self
            .gui
            .observer()
            .drawn(self.window)
            .unwrap()
            .components
            .iter()
            .filter(|component| component.key.0.starts_with(prefix))
            .map(|component| component.key.0.clone())
            .collect();
        let [name] = found.as_slice() else {
            panic!("Expected one mounted input for {prefix}: {found:?}")
        };
        let (target, key) = self.target(name);
        self.gui.submit_text(&target, &key, text).unwrap();
        self.settle();
        self.settle();
        let phase = self.gui.observe(&target, &key).unwrap().phase;
        self.refresh();
        phase
    }

    pub(super) fn select_row(&mut self, name: &str, row: usize) {
        let (target, key) = self.target(name);
        self.gui.select_row(&target, &key, row).unwrap();
        self.refresh();
    }

    fn fader(&mut self, value: f64) {
        self.tab(2);
        let (target, key) = self.target("fader.gain");
        let gesture_id = format!("freeze-fader-{value}");
        for input in [
            ControlInput::Begin {
                gesture_id: gesture_id.clone(),
                source: InputSource::from("pointer"),
                origin_view: None,
                target: None,
                at: None,
                modifiers: None,
                seq: None,
            },
            ControlInput::Preview {
                gesture_id: gesture_id.clone(),
                value: ValueInput::Plain(value),
                modifiers: None,
                seq: None,
            },
            ControlInput::Commit {
                gesture_id,
                value: None,
                modifiers: None,
                seq: None,
            },
        ] {
            self.gui.dispatch_input(&target, &key, input).unwrap();
            self.settle();
        }
        self.settle();
        assert!(matches!(
            self.gui.observe(&target, &key).unwrap().phase,
            CommandPhase::Applied | CommandPhase::Observed
        ));
        self.refresh();
        self.tab(0);
    }

    pub(super) fn label(&self, name: &str) -> String {
        let key = ComponentKey(name.into());
        let plan = self
            .gui
            .observer()
            .drawn(self.window)
            .unwrap()
            .components
            .into_iter()
            .find(|component| component.key == key)
            .unwrap_or_else(|| panic!("missing drawn label {name}"))
            .plan;
        match plan {
            DrawnPlan::Label { text } => text,
            other => panic!("expected label {name}: {other:?}"),
        }
    }
}

fn assert_audio(engine: &SessionRoutingEngine, gain: f32) {
    engine.with_probe_bridge(|bridge| bridge.engine_mut().seek(0));
    let pcm = engine.run(1, PumpPolicy::Every(1)).unwrap().pcm;
    assert_eq!(pcm.len(), 2);
    for (channel, plane) in pcm.iter().enumerate() {
        assert_eq!(plane.len(), 64);
        for (frame, sample) in plane.iter().enumerate() {
            let expected = if frame < 16 {
                fixture_sample_f32(channel, frame) * gain
            } else {
                0.0
            };
            assert_eq!(sample.to_bits(), expected.to_bits(), "{channel}/{frame}");
        }
    }
}

fn assert_binding(
    engine: &SessionRoutingEngine,
    revision: ProjectRevision,
    content: PlaybackContentRef,
) {
    let map = engine.source_map().expect("actual published graph");
    assert_eq!(map.project_revision, revision);
    assert_eq!(map.playback_bindings.len(), 1);
    assert_eq!(map.playback_bindings[0].content, content);
}

#[test]
#[allow(clippy::too_many_lines)] // One production mounted Freeze/refusal/recovery/Undo lifecycle.
fn selected_track_freeze_gpui_uses_actual_binding_pcm_and_refusal() {
    let (root, bundle, mut app) = selected_bundle("mounted Freeze");
    let media = bundle.join("media");
    let bytes = wav_pcm16(2, 48_000, 32);
    let (original, source) = register_fixture_source(&mut app, &media, &bytes);
    let (track, clip, _) = plain_track(app.workspace_mut().session_mut(), "Freeze me", source);
    let master = ParameterTargetId::new(MASTER_FADER_RAW);
    app.workspace_mut()
        .session_mut()
        .control_with(|control, project| control.set_mode(project, master, AutomationMode::Off))
        .unwrap();
    let actual = engine(media.clone());
    app.attach_routing_engine(actual.clone());
    op(
        app.workspace_mut().session_mut(),
        ProjectOp::SetProjectName {
            name: "original".into(),
        },
    );
    let before = app.workspace().session().revision();
    assert_audio(&actual, 1.0);

    let mut mounted = Mounted::new(app);
    assert!(mounted.label("track-freeze.track").contains("Select"));
    mounted.choose_row(0);
    assert_eq!(mounted.label("track-freeze.track"), "Track: Freeze me");
    assert_eq!(mounted.label("track-freeze.state"), "Original");
    assert_eq!(mounted.invoke("track-freeze.apply"), CommandPhase::Applied);
    let frozen_revision = ProjectRevision(before.0 + 1);
    assert_binding(
        &actual,
        frozen_revision,
        PlaybackContentRef::FrozenTrack(track),
    );
    assert!(
        mounted
            .label("track-freeze.state")
            .contains("verified derivative")
    );
    assert_audio(&actual, 1.0);
    mounted.tick();
    assert!(
        mounted
            .label("track-freeze.runtime")
            .contains("Active generation")
    );

    // Original disappears while the derivative remains complete. The next
    // real mounted post-fader commit brings that diagnostic into the actual
    // preparation, without editing the frozen binding.
    let offline = root.0.join("offline-original.wav");
    fs::rename(&original, &offline).unwrap();
    mounted.fader(0.5);
    let half_revision = ProjectRevision(frozen_revision.0 + 1);
    assert_binding(
        &actual,
        half_revision,
        PlaybackContentRef::FrozenTrack(track),
    );
    assert!(matches!(actual.frozen_readiness().get(&track),
        Some(FrozenReadiness::Verified(evidence)) if evidence.missing_originals == [source]));
    assert_audio(&actual, 0.5);
    mounted.tick();
    assert!(
        mounted
            .label("track-freeze.state")
            .contains("original offline")
    );
    let prior_map = actual.source_map().unwrap();
    let prior_receipt = actual.receipt().unwrap();
    assert_eq!(
        mounted.invoke("track-freeze.release"),
        CommandPhase::Rejected
    );
    assert!(
        mounted
            .label("track-freeze.feedback")
            .contains("original offline")
    );
    assert_eq!(actual.source_map().unwrap(), prior_map);
    assert_eq!(actual.receipt().unwrap(), prior_receipt);

    fs::rename(&offline, &original).unwrap();
    assert_eq!(fs::read(&original).unwrap(), bytes);
    let derived: Vec<_> = fs::read_dir(media.join("blobs/sha256"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|p| *p != original)
        .collect();
    let [derived] = derived.as_slice() else {
        panic!("one actual derived WAV")
    };
    let absent_derived = root.0.join("offline-derived.wav");
    fs::rename(derived, &absent_derived).unwrap();
    mounted.fader(0.75);
    mounted.tick();
    assert!(actual.last_prepare_error().is_some());
    assert!(mounted.label("track-freeze.state").contains("unavailable"));
    assert!(mounted.label("track-freeze.runtime").contains("Last-good"));
    // Recovery is explicit and restores the exact original; a missing
    // derivative must not prevent release after the original is restored.
    assert_eq!(
        mounted.invoke("track-freeze.release"),
        CommandPhase::Applied
    );
    let released = ProjectRevision(half_revision.0 + 2);
    assert_binding(&actual, released, PlaybackContentRef::Clip(clip));
    assert_audio(&actual, 0.75);
    mounted.tick();
    assert_eq!(mounted.label("track-freeze.state"), "Original");

    fs::rename(&absent_derived, derived).unwrap();
    // The existing generic project-history op reports a bare transport ack;
    // the actual graph revision, binding and PCM below prove the change.
    assert_eq!(mounted.invoke("project.undo"), CommandPhase::Accepted);
    assert_binding(
        &actual,
        ProjectRevision(released.0 + 1),
        PlaybackContentRef::FrozenTrack(track),
    );
    assert_audio(&actual, 0.75);
    mounted.tick();
    assert!(
        mounted
            .label("track-freeze.state")
            .contains("verified derivative")
    );
    assert_eq!(mounted.invoke("project.redo"), CommandPhase::Accepted);
    assert_binding(
        &actual,
        ProjectRevision(released.0 + 2),
        PlaybackContentRef::Clip(clip),
    );
    assert_audio(&actual, 0.75);
    mounted.tick();
    assert_eq!(mounted.label("track-freeze.state"), "Original");
    assert_eq!(fs::read(&original).unwrap(), bytes);
}
