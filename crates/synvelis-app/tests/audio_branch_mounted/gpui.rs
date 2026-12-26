//! Actual mounted GPUI input and projection; no real desktop claim.
use super::fixture::{assert_pcm, fixture, fixture_with_unedited, inventory};
use ruviform_ui::{WindowId, WindowSpec, behavior::CommandPhase, view::ComponentKey};
use ruviform_ui_gpui::{DrawnPlan, GpuiGuiTest, ViewMount};
use ruviform_ui_test::{SemanticGuiTest, TargetQuery};
use std::{cell::RefCell, rc::Rc, time::Duration};
use synvelis_app::{
    MainScreenState, NativeShell, main_screen_spec, main_view_id, main_view_instance,
    main_view_targets, mount_main_view,
};

struct Mounted {
    gui: GpuiGuiTest,
    shell: Rc<RefCell<NativeShell>>,
    window: WindowId,
    screen: Rc<RefCell<MainScreenState>>,
    applied: MainScreenState,
}

impl Mounted {
    fn new(app: synvelis_app::SynvelisApp) -> Self {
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
        self.gui
            .observer_mut()
            .settle(move |event, driver| shell.borrow_mut().handle(event, driver));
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

    fn select(&mut self, row: usize) {
        let key = ComponentKey("arrangement.table".into());
        let target = self
            .gui
            .resolve_target(
                &TargetQuery::new(self.window, main_view_instance()).component(key.clone()),
            )
            .unwrap();
        self.gui.select_row(&target, &key, row).unwrap();
        self.refresh();
    }

    fn invoke(&mut self, name: &str) {
        let key = ComponentKey(name.into());
        let target = self
            .gui
            .resolve_target(
                &TargetQuery::new(self.window, main_view_instance()).component(key.clone()),
            )
            .unwrap();
        self.gui.invoke(&target, &key).unwrap();
        self.settle();
        self.settle();
        assert_eq!(
            self.gui.observe(&target, &key).unwrap().phase,
            CommandPhase::Applied
        );
        self.refresh();
    }

    fn drawn_label(&self, name: &str) -> String {
        let component = self
            .gui
            .observer()
            .drawn(self.window)
            .unwrap()
            .components
            .into_iter()
            .find(|entry| entry.key.0 == name)
            .expect("actual painted label");
        let DrawnPlan::Label { text } = component.plan else {
            panic!("not a label")
        };
        text
    }
}

#[test]
fn gpui_arrangement_audio_branch_compare_renders_canonical_readonly_evidence() {
    let f = fixture("gpui");
    let before = inventory(&f.bundle);
    let mut mounted = Mounted::new(f.app);
    mounted.select(0);
    assert!(
        mounted
            .drawn_label("audio-branches.selection")
            .contains(&f.clip.to_tagged())
    );
    let candidate = format!("audio-branches.pin.{}", f.candidate.branch.to_tagged());
    mounted.invoke(&candidate);
    assert!(
        mounted
            .drawn_label("audio-branches.pinned")
            .contains(&f.candidate.branch.to_tagged())
    );
    mounted.invoke("audio-branches.compare");
    assert!(
        mounted
            .drawn_label("audio-branches.result")
            .contains("Signal not measured")
    );
    assert!(
        mounted
            .drawn_label("audio-branches.variant-diff.semantic.equality")
            .contains("different")
    );
    let drawn = mounted.gui.observer().drawn(mounted.window).unwrap();
    let plan = &drawn
        .components
        .iter()
        .find(|entry| entry.key.0 == "audio-branches.first-change")
        .expect("actual drawn read-only field table")
        .plan;
    let DrawnPlan::Table { rows, .. } = plan else {
        panic!("expected configured field table")
    };
    let [row] = rows.as_slice() else {
        panic!("one configured field row")
    };
    assert_eq!(row.len(), 3);
    assert_eq!(row[0].as_deref(), Some("muted"));
    assert!(
        row[1].as_ref().unwrap().contains("false") && row[2].as_ref().unwrap().contains("true"),
        "{row:?}"
    );
    assert!(
        mounted
            .drawn_label("audio-branches.variant-diff.signal.state")
            .contains("unavailable")
    );
    assert!(
        !mounted
            .gui
            .observer()
            .drawn(mounted.window)
            .unwrap()
            .components
            .iter()
            .any(|entry| entry
                .key
                .0
                .starts_with("audio-branches.variant-diff.action."))
    );
    mounted.invoke("audio-branches.clear");
    mounted.select(1);
    assert!(
        mounted
            .drawn_label("audio-branches.selection")
            .contains(&f.foreign_clip.to_tagged())
    );
    assert!(has_drawn(&mounted, "audio-branches.create"));
    assert!(!has_drawn(&mounted, "audio-branches.compare"));
    assert_eq!(
        f.engine.source_map().unwrap().project_revision,
        f.initial_revision
    );
    assert_pcm(&f.engine);
    assert_eq!(inventory(&f.bundle), before);
}

fn has_drawn(mounted: &Mounted, name: &str) -> bool {
    mounted
        .gui
        .observer()
        .drawn(mounted.window)
        .unwrap()
        .components
        .iter()
        .any(|entry| entry.key.0 == name)
}

fn assert_drawn_unknown(mounted: &Mounted) {
    assert_eq!(
        mounted.drawn_label("audio-branches.variant-diff.semantic.equality"),
        "equality: unknown"
    );
    assert_eq!(
        mounted.drawn_label("audio-branches.variant-diff.semantic.completeness"),
        "completeness: partial"
    );
    assert!(
        mounted
            .drawn_label("audio-branches.variant-diff.semantic.issue.0")
            .contains("unresolved-source")
    );
    assert!(
        mounted
            .drawn_label("audio-branches.variant-diff.signal.state")
            .contains("unavailable")
    );
    assert!(!has_drawn(mounted, "audio-branches.first-change"));
}

#[test]
fn gpui_equal_unprobed_audio_is_unknown_and_switch_retires_drawn_evidence() {
    let (f, unedited) = fixture_with_unedited("unknown-gpui");
    let before = inventory(&f.bundle);
    let mut mounted = Mounted::new(f.app);
    let generation = f.engine.control_generation();
    mounted.select(0);
    let equal_key = format!("audio-branches.pin.{}", unedited.branch.to_tagged());
    let changed_key = format!("audio-branches.pin.{}", f.candidate.branch.to_tagged());
    mounted.invoke(&equal_key);
    mounted.invoke("audio-branches.compare");
    assert_drawn_unknown(&mounted);

    mounted.invoke(&changed_key);
    assert!(!has_drawn(&mounted, "audio-branches.result"));
    assert!(!has_drawn(
        &mounted,
        "audio-branches.variant-diff.semantic.equality"
    ));
    mounted.invoke("audio-branches.compare");
    assert_eq!(
        mounted.drawn_label("audio-branches.variant-diff.semantic.equality"),
        "equality: different"
    );
    assert_eq!(
        mounted.drawn_label("audio-branches.variant-diff.semantic.completeness"),
        "completeness: partial"
    );
    let drawn = mounted.gui.observer().drawn(mounted.window).unwrap();
    let plan = &drawn
        .components
        .iter()
        .find(|entry| entry.key.0 == "audio-branches.first-change")
        .unwrap()
        .plan;
    let DrawnPlan::Table { rows, .. } = plan else {
        panic!("actual change table")
    };
    let [row] = rows.as_slice() else {
        panic!("one actual field row")
    };
    assert_eq!(row.len(), 3);
    assert_eq!(row[0].as_deref(), Some("muted"));
    assert_eq!(row[1].as_deref(), Some("false"));
    assert_eq!(row[2].as_deref(), Some("true"));

    mounted.invoke(&equal_key);
    assert!(!has_drawn(&mounted, "audio-branches.result"));
    assert!(!has_drawn(&mounted, "audio-branches.first-change"));
    mounted.invoke("audio-branches.compare");
    assert_drawn_unknown(&mounted);
    assert_eq!(
        f.engine.source_map().unwrap().project_revision,
        f.initial_revision
    );
    assert_eq!(f.engine.control_generation(), generation);
    assert_pcm(&f.engine);
    assert_eq!(inventory(&f.bundle), before);
}

#[path = "adopt_gpui.rs"]
mod adopt;

#[path = "author_gpui.rs"]
mod author;
