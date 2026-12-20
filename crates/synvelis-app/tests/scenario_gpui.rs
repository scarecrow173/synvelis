//! SV-GUI-03 slice 5 (synvelis#112 AC5, ruviform#464) — GPUI-simulated
//! adapter(`GpuiGuiTest`/`GpuiObserver`)の scenario lane。
//!
//! `tests/common/scenario.rs` の driver-neutral scenario を
//! `GpuiGuiTest`(`gpui-test` feature)で実行し、Fake adapter と同一
//! 契約が動くこと、能力宣言が `GpuiSimulated` として正直であること、
//! 実行不能項目が Unsupported/NotRun のままであることを検証する。
//! `gpui::TestAppContext` 等の GPUI 型は adapter 内部に閉じ、
//! scenario は contract 型だけを使う。実 Window/実 OS Driver
//! (ruviform#313)・pixel golden(ruviform#314)・製品 Native E2E
//! (synvelis#114)は本 lane の証拠範囲外 — `NotRun`/`Unsupported`
//! のまま記録する。

#![cfg(feature = "gpui-test")]

mod common;

use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::rc::Rc;
use std::time::Duration;

use common::scenario::{
    ActionOutcome, CASE_ARRANGEMENT_SELECT, CASE_FADER_PARITY, CASE_READ_ONLY_INSPECTOR,
    CASE_SECONDARY_SEEK, CASE_SEEK_PARITY, CASE_TAB_CYCLE, CASE_TRANSPORT_PLAY, GestureOutcome,
    KEY_ARRANGEMENT_TABLE, KEY_INSPECTOR_TABLE, KEY_SCREEN_TABS, KEY_SEEK_POSITION,
    KEY_TRANSPORT_PLAY, KEY_TRANSPORT_PLAY_SECONDARY, SCENARIO_MAIN_SCREEN,
    SCENARIO_SECONDARY_SCREEN, TAB_CYCLE_INDICES, TabCycleOutcome, assert_fader_parity,
    assert_honest_capabilities, assert_row_select, assert_seek_parity,
    assert_stale_generation_pin_rejected, assert_tab_cycle, assert_transport_play,
    assert_unclaimed_capabilities_rejected, assert_visual_honesty, command_actions,
    fader_parity_scenario, inspector_table_is_read_only, invoke_scenario, screen_scenario_report,
    screen_state, secondary_seek_parity_scenario, seek_parity_scenario, select_row_scenario,
    tab_cycle_scenario,
};
use ruviform_ui::behavior::{CommandIntent, CommandPhase};
use ruviform_ui::dock::ViewInstanceId;
use ruviform_ui::ipc::Intent;
use ruviform_ui::view::{AttachEpochAllocator, ComponentKey, ViewHost, ViewSpec};
use ruviform_ui::{BackendReport, UiError, WindowDriver, WindowId, WindowSpec};
use ruviform_ui_gpui::{DrawnPlan, GpuiDriver, GpuiGuiTest, SimulatedInput, ViewMount};
use ruviform_ui_test::{
    FakeGuiTest, ScenarioCapability, ScenarioDriver, ScenarioError, ScenarioTarget,
    ScenarioVerdict, SemanticGuiTest, TargetQuery,
};
use serde_json::json;

use synvelis_app::script_editor::ScriptEditorHost;
use synvelis_app::{
    MainScreenState, NativeShell, SynvelisApp, main_screen_spec, main_view_id, main_view_instance,
    main_view_targets, mount_main_view, secondary_screen_spec, secondary_view_instance,
};
use synvelis_workspace::script_editor::{
    AnalyzeRequest, AnalyzeResult, AnalyzerCapabilities, AnalyzerDescriptor, AnalyzerError,
    DiagnosticLevel, ScriptApiModel, ScriptBackendVersion, ScriptEditorAuthority, ScriptLanguageId,
    SourceRevision,
};

/// `spec` を `view` の `ViewHost` に mount し、GPUI test window として
/// 立てる — production の `synvelis-native` composition
/// (`ViewHost` + `create_view_window`)と同じ形。
fn mount_gpui(gui: &mut GpuiGuiTest, view: ViewInstanceId, spec: ViewSpec) -> WindowId {
    let mut host = ViewHost::new(view, AttachEpochAllocator::new().mint());
    host.mount(spec).expect("mount");
    host.drain_events();
    let window = gui
        .observer_mut()
        .driver_mut()
        .create_view_window(&WindowSpec::default(), ViewMount { host, theme: None })
        .expect("create_view_window");
    gui.settle().expect("settle mount");
    window
}

/// The main screen spec on a fresh GPUI test window.
fn mount_main_gpui(gui: &mut GpuiGuiTest, state: &MainScreenState) -> WindowId {
    mount_gpui(gui, main_view_instance(), main_screen_spec(state))
}

/// The secondary transport-deck spec on a fresh GPUI test window.
fn mount_secondary_gpui(gui: &mut GpuiGuiTest, state: &MainScreenState) -> WindowId {
    mount_gpui(gui, secondary_view_instance(), secondary_screen_spec(state))
}

/// GPUI lane の pass 記録 — `ScenarioReport` は adapter 実測の
/// `GpuiSimulated` + `{SemanticAction, SemanticTextEntry, MultiWindow, SimulatedPointerOrKeyboard}` を記録し、
/// semantic pass を実機・pixel pass へ昇格させない。
fn assert_gpui_pass_report(
    gui: &GpuiGuiTest,
    run_id: &str,
    case_id: &str,
    target: &ScenarioTarget,
    observed: serde_json::Value,
) {
    let mut report = screen_scenario_report(gui, run_id, SCENARIO_MAIN_SCREEN, case_id);
    report.targets = vec![target.clone()];
    report.observed = Some(observed);
    report.verdict = ScenarioVerdict::Pass;
    assert_eq!(report.driver, ScenarioDriver::GpuiSimulated);
    assert_eq!(report.verdict.lane_status(), "pass");
    assert_honest_capabilities(&report);
}

/// gesture outcome の observed payload(intents/phase/表示値)。
fn gesture_observed(outcome: &GestureOutcome) -> serde_json::Value {
    json!({
        "intents": outcome.intents.len(),
        "phase": format!("{:?}", outcome.snapshot.phase),
        "observed_value": outcome.snapshot.observed.as_ref().map(|o| o.value.clone()),
    })
}

/// action outcome の observed payload(action intent 列/phase)。
fn action_observed(outcome: &ActionOutcome) -> serde_json::Value {
    json!({
        "actions": command_actions(&outcome.intents),
        "phase": format!("{:?}", outcome.snapshot.phase),
    })
}

/// `main`+`secondary` の全 scenario を 1 adapter で実行した結果 —
/// Fake/GPUI で呼び出し列が完全に同一であることが parity の前提。
struct ParityOutcomes {
    seek: GestureOutcome,
    fader: GestureOutcome,
    play: ActionOutcome,
    select: ActionOutcome,
    tabs: TabCycleOutcome,
    seek2: GestureOutcome,
    play2: ActionOutcome,
}

/// 両 window に mount 済みの adapter へ同一の scenario 呼び出し列を
/// 実行する driver-neutral suite。
fn run_parity_suite<G: SemanticGuiTest>(
    gui: &mut G,
    main_window: WindowId,
    secondary_window: WindowId,
) -> ParityOutcomes {
    let main_view = main_view_instance();
    let secondary_view = secondary_view_instance();
    ParityOutcomes {
        seek: seek_parity_scenario(gui, main_window, main_view).expect("seek parity"),
        fader: fader_parity_scenario(gui, main_window, main_view).expect("fader parity"),
        play: invoke_scenario(gui, main_window, main_view, KEY_TRANSPORT_PLAY).expect("play"),
        select: select_row_scenario(gui, main_window, main_view, KEY_ARRANGEMENT_TABLE, 0)
            .expect("select"),
        tabs: tab_cycle_scenario(
            gui,
            main_window,
            main_view,
            KEY_SCREEN_TABS,
            &TAB_CYCLE_INDICES,
        )
        .expect("tabs"),
        seek2: secondary_seek_parity_scenario(gui, secondary_window, secondary_view)
            .expect("secondary seek"),
        play2: invoke_scenario(
            gui,
            secondary_window,
            secondary_view,
            KEY_TRANSPORT_PLAY_SECONDARY,
        )
        .expect("secondary play"),
    }
}

/// `main_screen_spec` の全 driver-neutral scenario が GPUI-simulated
/// adapter で pass する — seek/fader gesture parity、transport play
/// invoke、Arrangement row select、4-tab 巡回、Inspector read-only。
/// `ScenarioReport` は adapter 実測の `GpuiSimulated` +
/// `{SemanticAction, SemanticTextEntry, MultiWindow, SimulatedPointerOrKeyboard}` を記録する。
#[test]
fn gpui_main_screen_scenarios_pass_with_declared_capabilities() {
    let state = screen_state();
    let mut gui = GpuiGuiTest::new();
    let window = mount_main_gpui(&mut gui, &state);
    let view = main_view_instance();

    let seek = seek_parity_scenario(&mut gui, window, view).expect("gpui seek");
    assert_seek_parity(&seek);
    assert_gpui_pass_report(
        &gui,
        "run-gpui-seek",
        CASE_SEEK_PARITY,
        &seek.target,
        gesture_observed(&seek),
    );

    let fader = fader_parity_scenario(&mut gui, window, view).expect("gpui fader");
    assert_fader_parity(&fader);
    assert_gpui_pass_report(
        &gui,
        "run-gpui-fader",
        CASE_FADER_PARITY,
        &fader.target,
        gesture_observed(&fader),
    );

    let play = invoke_scenario(&mut gui, window, view, KEY_TRANSPORT_PLAY).expect("gpui play");
    assert_transport_play(&play);
    assert_gpui_pass_report(
        &gui,
        "run-gpui-play",
        CASE_TRANSPORT_PLAY,
        &play.target,
        action_observed(&play),
    );

    assert!(
        inspector_table_is_read_only(&mut gui, window, view).expect("read-only check"),
        "inspector table must reject row selection"
    );
    let read_only = screen_scenario_report(
        &gui,
        "run-gpui-inspector-readonly",
        SCENARIO_MAIN_SCREEN,
        CASE_READ_ONLY_INSPECTOR,
    );
    assert_eq!(read_only.driver, ScenarioDriver::GpuiSimulated);
    assert_eq!(read_only.verdict.lane_status(), "not_run");

    let selected = select_row_scenario(&mut gui, window, view, KEY_ARRANGEMENT_TABLE, 0)
        .expect("gpui arrangement select");
    assert_row_select(&selected, 0);
    assert_gpui_pass_report(
        &gui,
        "run-gpui-arrangement-select",
        CASE_ARRANGEMENT_SELECT,
        &selected.target,
        json!({
            "actions": command_actions(&selected.intents),
            "selected": selected.snapshot.selected,
        }),
    );

    let cycled = tab_cycle_scenario(&mut gui, window, view, KEY_SCREEN_TABS, &TAB_CYCLE_INDICES)
        .expect("gpui tab cycle");
    assert_tab_cycle(&cycled, &TAB_CYCLE_INDICES);
    assert_gpui_pass_report(
        &gui,
        "run-gpui-tab-cycle",
        CASE_TAB_CYCLE,
        &cycled.target,
        json!({
            "actions": command_actions(&cycled.intents),
            "selected": cycled.selected,
        }),
    );
}

/// `MultiWindow` 証拠: main + secondary の 2 window に spec を mount
/// し、両 view で同一 scenario を実行する — `seek2.position` の
/// gesture parity と `transport2.play` の invoke が別 window・別
/// view instance で成立する。
#[test]
fn gpui_two_window_main_and_secondary_scenarios() {
    let state = screen_state();
    let mut gui = GpuiGuiTest::new();
    let main_window = mount_main_gpui(&mut gui, &state);
    let secondary_window = mount_secondary_gpui(&mut gui, &state);
    assert_ne!(main_window, secondary_window);

    let main_seek =
        seek_parity_scenario(&mut gui, main_window, main_view_instance()).expect("gpui main seek");
    assert_seek_parity(&main_seek);
    let secondary_seek =
        secondary_seek_parity_scenario(&mut gui, secondary_window, secondary_view_instance())
            .expect("gpui secondary seek");
    assert_seek_parity(&secondary_seek);
    let secondary_play = invoke_scenario(
        &mut gui,
        secondary_window,
        secondary_view_instance(),
        KEY_TRANSPORT_PLAY_SECONDARY,
    )
    .expect("gpui secondary play");
    assert_transport_play(&secondary_play);

    let mut report = screen_scenario_report(
        &gui,
        "run-gpui-secondary",
        SCENARIO_SECONDARY_SCREEN,
        CASE_SECONDARY_SEEK,
    );
    report.targets = vec![secondary_seek.target, secondary_play.target];
    report.observed = Some(json!({
        "secondary_seek": command_actions(&secondary_seek.intents),
        "secondary_play": command_actions(&secondary_play.intents),
    }));
    report.verdict = ScenarioVerdict::Pass;
    assert_eq!(report.driver, ScenarioDriver::GpuiSimulated);
    assert_honest_capabilities(&report);
}

/// AC5 の parity 証拠: 同一 scenario 呼び出しを Fake / GPUI 両
/// adapter で実行し、発行 intent が一致することを検証する。
/// `driver`/`capabilities` は各 adapter の正直な申告のまま —
/// `GpuiSimulated` の pass は `Fake` の pass と同じ semantic
/// 証拠水準であり、実機・pixel 証拠へ昇格しない。
#[test]
fn gpui_and_fake_run_the_same_scenarios_with_equal_evidence() {
    let state = screen_state();

    // Fake adapter: main + secondary を 2 window に mount。
    let mut fake = FakeGuiTest::new();
    let f_main = fake.open_window();
    fake.mount_view(f_main, main_view_instance(), main_screen_spec(&state))
        .expect("fake main mount");
    let f_secondary = fake.open_window();
    fake.mount_view(
        f_secondary,
        secondary_view_instance(),
        secondary_screen_spec(&state),
    )
    .expect("fake secondary mount");

    // GPUI adapter: 同じ spec・同じ view instance を 2 window に mount。
    let mut gpui = GpuiGuiTest::new();
    let g_main = mount_main_gpui(&mut gpui, &state);
    let g_secondary = mount_secondary_gpui(&mut gpui, &state);

    // 同一の scenario 呼び出し列を両 adapter で実行する。
    let f = run_parity_suite(&mut fake, f_main, f_secondary);
    let g = run_parity_suite(&mut gpui, g_main, g_secondary);

    // Action intent は決定的 — target/action/params が両 adapter で一致。
    for (name, f, g) in [
        ("play", &f.play, &g.play),
        ("select", &f.select, &g.select),
        ("play2", &f.play2, &g.play2),
    ] {
        assert_eq!(
            command_actions(&f.intents),
            command_actions(&g.intents),
            "{name} action intents must match across adapters"
        );
    }
    assert_eq!(
        command_actions(&f.tabs.intents),
        command_actions(&g.tabs.intents),
        "tabs action intents must match across adapters"
    );
    assert_eq!(f.select.snapshot.selected, g.select.snapshot.selected);
    assert_eq!(f.tabs.selected, g.tabs.selected);

    // Gesture の Begin/Preview は dispatch 由来の field を持ち得る
    // ため、parity oracle は Commit intent と settle 後の表示値。
    for (name, f, g) in [
        ("seek", &f.seek, &g.seek),
        ("fader", &f.fader, &g.fader),
        ("seek2", &f.seek2, &g.seek2),
    ] {
        let f_commits: Vec<&CommandIntent> = f
            .intents
            .iter()
            .filter(|m| matches!(m.intent, CommandIntent::Commit { .. }))
            .map(|m| &m.intent)
            .collect();
        let g_commits: Vec<&CommandIntent> = g
            .intents
            .iter()
            .filter(|m| matches!(m.intent, CommandIntent::Commit { .. }))
            .map(|m| &m.intent)
            .collect();
        assert_eq!(f_commits, g_commits, "{name} commit intents must match");
        let f_plain = f.snapshot.committed.as_ref().expect("fake committed").plain;
        let g_plain = g.snapshot.committed.as_ref().expect("gpui committed").plain;
        assert!(
            (f_plain - g_plain).abs() < 1e-12,
            "{name} committed plain values diverge: {f_plain} vs {g_plain}"
        );
    }
}

/// Target 解決は Fake lane と同一契約 — window/view/component pin、
/// 未知 id の明示 error、generation pin の `StaleGeneration`、
/// detach 後の stale target。
#[test]
fn gpui_target_resolution_and_stale_pins_cover_main_view() {
    let mut gui = GpuiGuiTest::new();
    let window = mount_main_gpui(&mut gui, &screen_state());
    let view = main_view_instance();

    let (target, seek_key) =
        common::scenario::resolve_component(&mut gui, window, view, KEY_SEEK_POSITION)
            .expect("resolve seek target");
    assert_eq!(target.window, window);
    assert_eq!(target.view, view);
    assert_eq!(target.component, Some(seek_key.clone()));

    // 未知 component / view / window は明示 error。
    let err = gui
        .resolve_target(
            &TargetQuery::new(window, view).component(ComponentKey::from("no-such-key")),
        )
        .expect_err("unknown component must fail");
    assert!(matches!(err, ScenarioError::UnknownComponent { .. }));

    let err = gui
        .resolve_target(&TargetQuery::new(
            window,
            ViewInstanceId::new(999).expect("nonzero"),
        ))
        .expect_err("unknown view must fail");
    assert!(matches!(err, ScenarioError::NoSuchView { .. }));

    let err = gui
        .resolve_target(&TargetQuery::new(
            WindowId::new(999).expect("nonzero"),
            view,
        ))
        .expect_err("unknown window must fail");
    assert!(matches!(err, ScenarioError::NoSuchWindow { .. }));

    // generation pin の stale 検証は両 adapter 共通 helper。
    assert_stale_generation_pin_rejected(&mut gui, window, view, KEY_SEEK_POSITION)
        .expect("stale generation pin rejected");

    // detach で generation が進み、pin 済み target は stale
    // (attach epoch も不一致になり得るが、generation が先に fail する)。
    gui.detach_view(window, "test-detach").expect("detach");
    let err = gui
        .observe(&target, &seek_key)
        .expect_err("detached view must stale the target");
    assert!(
        matches!(
            err,
            ScenarioError::StaleGeneration { .. } | ScenarioError::StaleEpoch { .. }
        ),
        "expected stale pin error, got {err:?}"
    );
}

/// 実行不能項目は Unsupported/NotRun のまま記録する — gpui-test が
/// 申告しない capability は pre-flight で `Unsupported`、pixel
/// capture と golden step も `Unsupported` verdict を返し、semantic
/// pass を実機・pixel pass へ昇格させない。
#[test]
fn gpui_unrunnable_items_report_unsupported_not_run_not_pass() {
    let mut gui = GpuiGuiTest::new();
    let window = mount_main_gpui(&mut gui, &screen_state());
    let (target, _) = common::scenario::resolve_component(
        &mut gui,
        window,
        main_view_instance(),
        KEY_INSPECTOR_TABLE,
    )
    .expect("resolve");

    assert_unclaimed_capabilities_rejected(&mut gui);

    let baseline = synvelis_test_support::test_tmp_dir()
        .join(format!("sv112-scenario-golden-gpui-{}", std::process::id()));
    assert_visual_honesty(&mut gui, &target, "gpui-test", &baseline);

    // ScenarioReport: driver=GpuiSimulated・verdict=Unsupported の
    // まま記録し、semantic pass を実機・pixel pass へ昇格しない。
    let report = common::scenario::gated_scenario_report(
        &gui,
        "run-gpui-unsupported",
        SCENARIO_MAIN_SCREEN,
        CASE_READ_ONLY_INSPECTOR,
        BTreeSet::from([
            ScenarioCapability::RealOsPointerOrKeyboard,
            ScenarioCapability::VisualCapture,
        ]),
        ScenarioVerdict::Unsupported,
        "real OS input and pixel capture are not provided by the gpui-test adapter",
    );
    assert_eq!(report.driver, ScenarioDriver::GpuiSimulated);
    assert_eq!(report.verdict, ScenarioVerdict::Unsupported);
    assert_eq!(report.verdict.lane_status(), "unsupported");
    assert!(
        !report
            .capabilities
            .contains(&ScenarioCapability::VisualCapture)
    );
    assert!(
        !report
            .capabilities
            .contains(&ScenarioCapability::RealOsPointerOrKeyboard)
    );
}

// ---------------------------------------------------------------------
// SV274-NR-06 — Script Editor production-path semantic scenario
// ---------------------------------------------------------------------

const SCRIPT_EDITOR_SOURCE: &str = "play()";
const SCRIPT_EDITOR_VISUAL_OP: &str = "syn.script-editor.visual";
const SCENARIO_SCRIPT_EDITOR: &str = "synvelis.script-editor";
const CASE_SCRIPT_EDITOR_PRODUCTION_SEMANTIC: &str = "script-editor-production-semantic";
const CASE_SCRIPT_EDITOR_TYPED_FAILURES: &str = "script-editor-typed-failures";
const KEY_SCRIPT_STATUS: &str = "svscript.editor.status";
const KEY_SCRIPT_SOURCE: &str = "svscript.editor.source";
const KEY_SCRIPT_ANALYZER: &str = "svscript.editor.analyzer";
const KEY_SCRIPT_API_DETAIL: &str = "svscript.editor.api-detail";
const KEY_SCRIPT_API_TABLE: &str = "svscript.api.table";
const KEY_SCRIPT_API_TOGGLE: &str = "svscript.editor.api-toggle";
const KEY_SCRIPT_ANALYZE: &str = "svscript.editor.analyze";

/// 製品 composition と同じ cloned `GpuiDriver` を使う test-local
/// [`ScriptEditorHost`]。この host は test 内に閉じ、production に
/// test 用 auto-open や環境 gate を追加しない。
#[derive(Clone)]
struct GpuiScriptEditorTestHost {
    driver: GpuiDriver,
}

impl ScriptEditorHost for GpuiScriptEditorTestHost {
    fn mount(
        &mut self,
        _driver: &mut dyn WindowDriver,
        spec: &WindowSpec,
        host: ViewHost,
    ) -> Result<WindowId, UiError> {
        self.driver
            .create_view_window(spec, ViewMount { host, theme: None })
    }

    fn update(&mut self, window: WindowId, spec: ViewSpec) -> Result<(), UiError> {
        self.driver.update_view(window, spec)
    }
}

/// `SynvelisApp` + `NativeShell` + `GpuiDriver` fixture。既定の
/// `GpuiGuiTest::settle` は no-op handler で driver event を製品 shell へ
/// 配送しないため、ここでは production と同じ `NativeShell::handle`
/// 配送を行う `settle_shell` を使う。
struct ScriptEditorGpuiFixture {
    gui: GpuiGuiTest,
    shell: Rc<RefCell<NativeShell>>,
    main: WindowId,
    seq: u64,
}

impl ScriptEditorGpuiFixture {
    fn new(authority: Option<ScriptEditorAuthority>) -> Self {
        let mut app = SynvelisApp::new(BackendReport::available(
            "gpui-test",
            "sv274-nr06".to_owned(),
        ));
        if let Some(authority) = authority {
            app = app.with_script_editor_authority(authority);
        }
        let screen = app.main_screen_cell();
        let main_host = mount_main_view(&app.attach_epoch_allocator(), &screen.borrow()).unwrap();
        let mut shell = NativeShell::new(app, Duration::from_millis(16)).expect("compose shell");
        let mut gui = GpuiGuiTest::new();
        shell.install_script_editor_host(GpuiScriptEditorTestHost {
            driver: gui.observer().driver().clone(),
        });
        let main = gui
            .observer_mut()
            .driver_mut()
            .create_view_window(
                &WindowSpec::default(),
                ViewMount {
                    host: main_host,
                    theme: None,
                },
            )
            .expect("native main view");
        let shell = Rc::new(RefCell::new(shell));
        let mut fixture = Self {
            gui,
            shell,
            main,
            seq: 0,
        };
        fixture.settle_shell();
        fixture.settle_shell();
        assert!(
            fixture.shell.borrow().is_ready(main),
            "main window must reach Ready through the GPUI driver"
        );
        fixture
            .shell
            .borrow_mut()
            .attach_view(
                fixture.gui.observer_mut().driver_mut(),
                main,
                &main_view_id(),
                &main_view_targets(),
            )
            .expect("attach native main view");
        fixture.settle_action();
        fixture
    }

    fn settle_shell(&mut self) {
        let shell = Rc::clone(&self.shell);
        self.gui.observer_mut().settle(move |event, driver| {
            shell.borrow_mut().handle(event, driver);
        });
    }

    fn send_widget_input(&mut self, window: WindowId, view: ViewInstanceId, input: SimulatedInput) {
        let target = self
            .gui
            .resolve_target(&TargetQuery::new(window, view))
            .unwrap();
        let ui = self.gui.observer_mut();
        let frame = ui.inspect_frame(&target).unwrap();
        let input_label = format!("{input:?}");
        ui.simulate(&frame, input)
            .unwrap_or_else(|error| panic!("Script Editor input {input_label}: {error}"));
        self.settle_action();
    }

    fn open_script_from_toolbar(&mut self) -> (WindowId, ViewInstanceId) {
        let mut before: BTreeSet<_> = self.gui.windows().into_iter().collect();
        self.send_widget_input(
            self.main,
            main_view_instance(),
            SimulatedInput::Click(ComponentKey::from("script.open")),
        );
        self.settle_action();
        let added: Vec<_> = self
            .gui
            .windows()
            .into_iter()
            .filter(|w| before.insert(*w))
            .collect();
        let [window] = added.as_slice() else {
            panic!("expected one editor, got {added:?}");
        };
        let main = self.gui.observer().observe(self.main).unwrap();
        let opener = main
            .components
            .iter()
            .find(|c| c.key.0 == "script.open")
            .unwrap();
        assert_eq!(opener.snapshot.phase, CommandPhase::Applied);
        let view = self.gui.observer().observe(*window).unwrap().view;
        assert_eq!(
            self.shell
                .borrow()
                .view_window(&format!("view-{}", view.get())),
            Some(*window)
        );
        (*window, view)
    }

    /// 製品 op を driver の typed intent ingress（mounted view と同じ
    /// `WindowLifecycle::Action` channel）から送る。`SynvelisApp` 内部関数の
    /// 直接呼び出しは使わない。
    fn send_op(&mut self, op: &str, params: serde_json::Value) -> String {
        self.seq += 1;
        let id = format!("sv274-gpui-op-{}", self.seq);
        self.gui
            .observer()
            .driver()
            .intent_sink(self.main)
            .send(Intent::new(id.clone(), op, params));
        // 1 turn 目は op 配送と editor window 予約、2 turn 目は open と
        // Created/Ready 配送、3 turn 目は attach result と spec/event の
        // 後続処理を適用する。
        for _ in 0..3 {
            self.settle_shell();
        }
        id
    }

    fn open_script_editor(&mut self) -> (String, WindowId, ViewInstanceId) {
        let before: BTreeSet<WindowId> = self.gui.windows().into_iter().collect();
        self.send_op(
            SCRIPT_EDITOR_VISUAL_OP,
            json!({
                "action": "open",
                "name": "fixture",
                "language": "luau",
                "text": SCRIPT_EDITOR_SOURCE,
                "cursor": 4,
            }),
        );
        let mut created = self
            .gui
            .windows()
            .into_iter()
            .filter(|window| !before.contains(window));
        let window = created
            .next()
            .expect("script editor open must reserve a GPUI window");
        assert!(created.next().is_none(), "exactly one editor window");
        let observation = self
            .gui
            .observer()
            .observe(window)
            .expect("script editor window hosts a view");
        let view = observation.view;
        let view_id = format!("view-{}", view.get());
        assert_eq!(
            self.shell.borrow().view_window(&view_id),
            Some(window),
            "production attach bookkeeping must bind the adopted ScriptEditor view"
        );
        assert!(self.shell.borrow().is_ready(window));
        (view_id, window, view)
    }

    fn settle_action(&mut self) {
        // 1 turn 目は view が mint した command intent を shell へ配送し、
        // 2 turn 目は op result と refresh 済み `ViewSpec` を mounted GPUI
        // view へ適用する。
        self.settle_shell();
        self.settle_shell();
    }

    fn invoke_script(
        &mut self,
        window: WindowId,
        view: ViewInstanceId,
        component: &str,
    ) -> ActionOutcome {
        let (target, key) =
            common::scenario::resolve_component(&mut self.gui, window, view, component)
                .expect("resolve script component");
        self.gui.invoke(&target, &key).expect("invoke");
        self.settle_action();
        let intents = self.gui.drain_intents();
        let snapshot = self.gui.observe(&target, &key).expect("observe invoked");
        ActionOutcome {
            target,
            intents,
            snapshot,
        }
    }

    fn select_script_row(
        &mut self,
        window: WindowId,
        view: ViewInstanceId,
        component: &str,
        row: usize,
    ) -> ActionOutcome {
        let (target, key) =
            common::scenario::resolve_component(&mut self.gui, window, view, component)
                .expect("resolve script table");
        self.gui.select_row(&target, &key, row).expect("select row");
        self.settle_action();
        let intents = self.gui.drain_intents();
        let snapshot = self.gui.observe(&target, &key).expect("observe selected");
        ActionOutcome {
            target,
            intents,
            snapshot,
        }
    }
}

fn script_authority(
    analyze: impl Fn(&AnalyzeRequest) -> Result<(AnalyzeResult, AnalyzerDescriptor), AnalyzerError>
    + 'static,
) -> ScriptEditorAuthority {
    let snapshot = serde_json::from_str(include_str!(
        "../../synvelis-script/tests/fixtures/registry_snapshot.json"
    ))
    .expect("registry fixture");
    let surface = serde_json::from_value(json!({
        "schema_version": 1,
        "entries": [{
            "name": "play",
            "capability": { "id": "synvelis.transport.play", "version": { "major": 1, "minor": 0 } },
            "visibility": "public",
        }],
    }))
    .expect("surface fixture");
    ScriptEditorAuthority::new(
        &ScriptApiModel::build(&snapshot, &surface).expect("api model"),
        analyze,
    )
    .expect("script editor authority")
}

fn analyzed(revision: SourceRevision) -> (AnalyzeResult, AnalyzerDescriptor) {
    let language = ScriptLanguageId::luau();
    (
        AnalyzeResult {
            source_revision: revision,
            diagnostics: vec![],
            completions: Some(vec![]),
        },
        AnalyzerDescriptor {
            analyzer_id: "fixture".to_owned(),
            language: language.clone(),
            version: ScriptBackendVersion {
                impl_version: "1".to_owned(),
                contract_version: 1,
            },
            capabilities: AnalyzerCapabilities {
                diagnostics: DiagnosticLevel::SyntaxAndType,
                completion: true,
                max_source_bytes: 0,
                supported_languages: vec![language],
            },
        },
    )
}

fn successful_authority() -> ScriptEditorAuthority {
    script_authority(|request| Ok(analyzed(request.source.revision)))
}

fn drawn_plan(gui: &GpuiGuiTest, window: WindowId, key_name: &str) -> DrawnPlan {
    let key = ComponentKey(key_name.to_owned());
    gui.observer()
        .drawn(window)
        .expect("mounted script editor drawing plan")
        .components
        .into_iter()
        .find(|component| component.key == key)
        .unwrap_or_else(|| panic!("missing drawn component {key_name}"))
        .plan
}

fn drawn_label(gui: &GpuiGuiTest, window: WindowId, key_name: &str) -> String {
    match drawn_plan(gui, window, key_name) {
        DrawnPlan::Label { text } => text,
        other => panic!("{key_name} must be a label plan: {other:?}"),
    }
}

fn drawn_table_rows(
    gui: &GpuiGuiTest,
    window: WindowId,
    key_name: &str,
) -> Vec<Vec<Option<String>>> {
    match drawn_plan(gui, window, key_name) {
        DrawnPlan::Table { rows, .. } => rows,
        other => panic!("{key_name} must be a table plan: {other:?}"),
    }
}

fn has_drawn_component(gui: &GpuiGuiTest, window: WindowId, key_name: &str) -> bool {
    let key = ComponentKey(key_name.to_owned());
    gui.observer()
        .drawn(window)
        .expect("mounted script editor drawing plan")
        .components
        .iter()
        .any(|component| component.key == key)
}

fn assert_single_action(
    outcome: &ActionOutcome,
    target: &str,
    action: &str,
    params: Option<serde_json::Value>,
) {
    assert_eq!(
        command_actions(&outcome.intents),
        vec![(target.to_owned(), action.to_owned(), params)],
        "exactly one semantic action intent"
    );
    assert!(outcome.snapshot.mounted);
    assert_eq!(outcome.snapshot.phase, CommandPhase::Applied);
}

/// NR-06 core: 製品 open op → adopted `ViewType::ScriptEditor` mount
/// → GPUI semantic row select/API toggle/Analyze → spec refresh。この証拠は
/// `GpuiSimulated` semantic evidence に留め、real OS、pixel、IME、focus、
/// 編集 widget 受入へ昇格しない。
#[test]
fn gpui_script_editor_production_path_semantic_scenario() {
    let mut fixture = ScriptEditorGpuiFixture::new(Some(successful_authority()));
    let (_view_id, window, view) = fixture.open_script_editor();

    assert!(
        drawn_label(&fixture.gui, window, KEY_SCRIPT_STATUS).contains("analyzer idle"),
        "initial status projection must come from the mounted spec"
    );
    assert!(
        fixture
            .gui
            .observer()
            .observe(window)
            .unwrap()
            .components
            .iter()
            .any(|component| component.key.0 == KEY_SCRIPT_SOURCE),
        "mounted editable source"
    );
    let api_rows = drawn_table_rows(&fixture.gui, window, KEY_SCRIPT_API_TABLE);
    assert_eq!(api_rows.len(), 1);
    assert_eq!(api_rows[0][0].as_deref(), Some("play"));
    assert_eq!(api_rows[0][1].as_deref(), Some("invocable"));

    let selected = fixture.select_script_row(window, view, KEY_SCRIPT_API_TABLE, 0);
    assert_single_action(
        &selected,
        "svscript.api",
        "select",
        Some(json!({ "row": 0 })),
    );
    assert_eq!(selected.snapshot.selected, Some(0));
    assert!(
        drawn_label(&fixture.gui, window, KEY_SCRIPT_API_DETAIL).starts_with("play — invocable"),
        "selection projection must refresh the detail label"
    );

    let hidden = fixture.invoke_script(window, view, KEY_SCRIPT_API_TOGGLE);
    assert_single_action(&hidden, "svscript.editor", "toggle-api", None);
    assert!(
        !has_drawn_component(&fixture.gui, window, KEY_SCRIPT_API_TABLE),
        "toggle-api must refresh the mounted spec and hide the API table"
    );

    let shown = fixture.invoke_script(window, view, KEY_SCRIPT_API_TOGGLE);
    assert_single_action(&shown, "svscript.editor", "toggle-api", None);
    assert!(has_drawn_component(
        &fixture.gui,
        window,
        KEY_SCRIPT_API_TABLE
    ));

    let analyzed_outcome = fixture.invoke_script(window, view, KEY_SCRIPT_ANALYZE);
    assert_single_action(&analyzed_outcome, "svscript.editor", "analyze", None);
    let analyzer = drawn_label(&fixture.gui, window, KEY_SCRIPT_ANALYZER);
    assert!(
        analyzer.contains("ready") && analyzer.contains("fixture 1"),
        "Analyze must refresh analyzer status through the product op path: {analyzer}"
    );

    let mut report = screen_scenario_report(
        &fixture.gui,
        "run-sv274-nr06-gpui-production",
        SCENARIO_SCRIPT_EDITOR,
        CASE_SCRIPT_EDITOR_PRODUCTION_SEMANTIC,
    );
    report.targets = vec![
        selected.target.clone(),
        hidden.target.clone(),
        analyzed_outcome.target.clone(),
    ];
    report.observed = Some(json!({
        "open": "syn.script-editor.visual/open through GpuiDriver::intent_sink",
        "mount": "adopted ViewType::ScriptEditor on create_view_window",
        "actions": [
            command_actions(&selected.intents),
            command_actions(&hidden.intents),
            command_actions(&analyzed_outcome.intents),
        ],
        "status": drawn_label(&fixture.gui, window, KEY_SCRIPT_STATUS),
        "source_editor": KEY_SCRIPT_SOURCE,
        "api_first_row": api_rows[0],
        "selected_api_row": selected.snapshot.selected,
        "select_receipt_phase": format!("{:?}", selected.snapshot.phase),
    }));
    report.verdict = ScenarioVerdict::Pass;
    assert_eq!(report.driver, ScenarioDriver::GpuiSimulated);
    assert_eq!(report.verdict.lane_status(), "pass");
    assert_honest_capabilities(&report);
}

#[test]
fn gpui_script_editor_draft_commits_only_through_owner_and_matching_revision() {
    let mut fixture = ScriptEditorGpuiFixture::new(Some(successful_authority()));
    let (view_id, window, view) = fixture.open_script_editor();
    fixture
        .gui
        .observer_mut()
        .driver_mut()
        .focus(window, true)
        .unwrap();
    fixture.settle_action();
    let target = fixture
        .gui
        .resolve_target(&TargetQuery::new(window, view))
        .unwrap();
    let click = SimulatedInput::Click(ComponentKey::from(KEY_SCRIPT_SOURCE));

    let mut send = |input| {
        let ui = fixture.gui.observer_mut();
        let frame = ui.inspect_frame(&target).unwrap();
        ui.simulate(&frame, input).unwrap();
        fixture.settle_action();
    };
    send(click);
    send(SimulatedInput::Key("ctrl-a".to_owned()));
    send(SimulatedInput::Key("backspace".to_owned()));
    send(SimulatedInput::Character('x'));
    send(SimulatedInput::Key("enter".to_owned()));
    send(SimulatedInput::Character('y'));
    send(SimulatedInput::Key("ctrl-z".to_owned()));
    send(SimulatedInput::Key("ctrl-y".to_owned()));
    assert!(
        fixture.gui.drain_intents().is_empty(),
        "typing/undo/redo never submit"
    );

    let ui = fixture.gui.observer_mut();
    let frame = ui.inspect_frame(&target).unwrap();
    ui.simulate(&frame, SimulatedInput::Key("ctrl-enter".to_owned()))
        .unwrap();
    fixture.settle_action();
    let intents = fixture.gui.drain_intents();
    assert_eq!(intents.len(), 1);
    let CommandIntent::Action {
        target: command_target,
        action,
        params: Some(payload),
        ..
    } = &intents[0].intent
    else {
        panic!("expected a versioned text commit action");
    };
    assert_eq!(command_target, "svscript.editor");
    assert_eq!(action, "commit-source");
    assert_eq!(payload["text"], "x\ny");
    assert_eq!(payload["document_id"], view_id);
    assert!(drawn_label(&fixture.gui, window, KEY_SCRIPT_STATUS).contains("rev 1"));
    let source = fixture
        .gui
        .observer()
        .observe(window)
        .unwrap()
        .components
        .into_iter()
        .find(|component| component.key.0 == KEY_SCRIPT_SOURCE)
        .unwrap();
    assert_eq!(source.snapshot.phase, CommandPhase::Applied);

    // Replaying the prior product op with modified source must not advance
    // the document. This accompanies the optimistic GUI test above.
    let mut stale = payload.clone();
    stale["text"] = json!("q\nr");
    fixture.send_op(
        "syn.script-editor.action",
        json!({
            "view_id":view_id,"target":"svscript.editor","action":"commit-source","params":stale
        }),
    );
    assert!(drawn_label(&fixture.gui, window, KEY_SCRIPT_STATUS).contains("rev 1"));
}

#[test]
fn toolbar_opens_isolated_luau_drafts_and_displays_production_type_diagnostics() {
    let authority = synvelis_app::composition::compose_script_editor_authority().unwrap();
    let mut fixture = ScriptEditorGpuiFixture::new(Some(authority));
    let (first, first_view) = fixture.open_script_from_toolbar();
    let (second, second_view) = fixture.open_script_from_toolbar();
    assert_ne!(first_view, second_view);
    assert_ne!(first, second);

    fixture
        .gui
        .observer_mut()
        .driver_mut()
        .focus(second, true)
        .unwrap();
    fixture.settle_action();
    fixture.send_widget_input(
        second,
        second_view,
        SimulatedInput::Click(ComponentKey::from(KEY_SCRIPT_SOURCE)),
    );
    for ch in "local answer: number = \"text\"".chars() {
        fixture.send_widget_input(second, second_view, SimulatedInput::Character(ch));
    }
    fixture.send_widget_input(
        second,
        second_view,
        SimulatedInput::Key("ctrl-enter".to_owned()),
    );
    assert!(drawn_label(&fixture.gui, second, KEY_SCRIPT_STATUS).contains("rev 1"));
    assert!(drawn_label(&fixture.gui, first, KEY_SCRIPT_STATUS).contains("rev 0"));
    fixture.send_widget_input(
        second,
        second_view,
        SimulatedInput::Click(ComponentKey::from(KEY_SCRIPT_ANALYZE)),
    );

    assert!(drawn_label(&fixture.gui, second, KEY_SCRIPT_ANALYZER).contains("ready"));
    let diagnostics = drawn_table_rows(&fixture.gui, second, "svscript.diagnostics.table");
    assert!(
        diagnostics
            .iter()
            .any(|row| row[1].as_deref() == Some("type")),
        "{diagnostics:?}"
    );
    let first_diagnostics = drawn_table_rows(&fixture.gui, first, "svscript.diagnostics.table");
    assert_eq!(first_diagnostics, [] as [Vec<Option<String>>; 0]);
}

/// 同じ GPUI semantic lane で typed failure vocabulary を検証する。
/// `unavailable` は analyzer 不在（runtime 起動失敗ではない）、revision
/// drift は `stale`、analyzer capability 不足は `unsupported` を意味する。
#[test]
fn gpui_script_editor_typed_failure_projection() {
    let mut unavailable = ScriptEditorGpuiFixture::new(None);
    let (_view, window, view_id) = unavailable.open_script_editor();
    assert!(
        drawn_label(&unavailable.gui, window, KEY_SCRIPT_ANALYZER).contains("unavailable"),
        "absent authority must be typed unavailable before Analyze"
    );
    let outcome = unavailable.invoke_script(window, view_id, KEY_SCRIPT_ANALYZE);
    assert_eq!(
        command_actions(&outcome.intents),
        vec![("svscript.editor".to_owned(), "analyze".to_owned(), None,)]
    );
    assert!(
        drawn_label(&unavailable.gui, window, KEY_SCRIPT_ANALYZER).contains("unavailable"),
        "absent authority must stay distinct from runtime startup"
    );

    let stale_returned = Cell::new(false);
    let authority = script_authority(move |request| {
        if stale_returned.replace(true) {
            Err(AnalyzerError::Unsupported {
                capability: "completion".to_owned(),
            })
        } else {
            Ok(analyzed(SourceRevision(request.source.revision.0 + 1)))
        }
    });
    let mut fixture = ScriptEditorGpuiFixture::new(Some(authority));
    let (_view, window, view) = fixture.open_script_editor();

    let stale = fixture.invoke_script(window, view, KEY_SCRIPT_ANALYZE);
    assert_eq!(
        command_actions(&stale.intents),
        vec![("svscript.editor".to_owned(), "analyze".to_owned(), None,)]
    );
    assert!(
        drawn_label(&fixture.gui, window, KEY_SCRIPT_ANALYZER).contains("stale"),
        "revision drift must project as stale"
    );

    let unsupported = fixture.invoke_script(window, view, KEY_SCRIPT_ANALYZE);
    assert_eq!(
        command_actions(&unsupported.intents),
        vec![("svscript.editor".to_owned(), "analyze".to_owned(), None,)]
    );
    let analyzer = drawn_label(&fixture.gui, window, KEY_SCRIPT_ANALYZER);
    assert!(
        analyzer.contains("unsupported") && analyzer.contains("completion"),
        "capability failure must project as unsupported/completion: {analyzer}"
    );

    let mut report = screen_scenario_report(
        &fixture.gui,
        "run-sv274-nr06-gpui-typed-failures",
        SCENARIO_SCRIPT_EDITOR,
        CASE_SCRIPT_EDITOR_TYPED_FAILURES,
    );
    report.targets = vec![stale.target, unsupported.target];
    report.observed = Some(json!({
        "unavailable": "analyzer authority absent — runtime startup is not implicated",
        "stale": "analyzer result revision drift",
        "unsupported": "completion capability not advertised",
    }));
    report.verdict = ScenarioVerdict::Pass;
    assert_eq!(report.driver, ScenarioDriver::GpuiSimulated);
    assert_honest_capabilities(&report);
}

#[test]
fn gpui_project_inputs_emit_only_their_own_text() {
    let mut gui = GpuiGuiTest::new();
    let window = mount_main_gpui(&mut gui, &screen_state());
    common::scenario::assert_bundle_inputs(&mut gui, window);
}
