//! Real App and caller-driven routing engine beneath the read-only GUI
//! diagnostic. This does not verify an OS window, plugin ABI, or render artifact.

use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

use ruviform_ui::{
    BackendReport,
    view::{CellValue, ComponentSpec},
};
use synvelis_app::{
    MainScreenState, SessionEngineConfig, SessionRoutingEngine, SynvelisApp, main_screen_spec,
};
use synvelis_player::{driver::PumpPolicy, fixture::write_fixture, import::ImportRequest};
use synvelis_project::{
    ClipExtent, ClipPlacement, ClipPlayback, MediaDuration, MediaTimeValue, PlaybackMapping,
    PluginRef, ProcessorBinding, ProjectOp, ProjectRevision, RoutingActivationState, RoutingFault,
    SourceFrame, SourceRange, TimeAnchor,
};

struct FixtureDir(PathBuf);

impl FixtureDir {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = synvelis_test_support::test_tmp_dir().join(format!(
            "synvelis-render-availability-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for FixtureDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn fixture(root: &Path) -> (SynvelisApp, SessionRoutingEngine) {
    let app = SynvelisApp::new(BackendReport::available("test", "render-status".to_owned()));
    fixture_with_app(app, root)
}

fn seed_fixture(mut app: SynvelisApp, root: &Path) -> SynvelisApp {
    let source = {
        let wav = root.join("tiny.wav");
        write_fixture(&wav, 2, 48_000, 4_800).unwrap();
        let controller = app.workspace_mut().session_mut().controller_mut();
        synvelis_player::import::import_local(
            controller,
            &ImportRequest {
                path: wav,
                staging_root: root.join("staging"),
                media_root: root.join("media"),
                resume: None,
            },
        )
        .unwrap()
        .commit
        .source_id
    };
    let session = app.workspace_mut().session_mut();
    session
        .apply(ProjectOp::AddTrack { name: "t".into() }, session.revision())
        .unwrap();
    let track_id = *session.project().tracks.keys().next_back().unwrap();
    session
        .apply(ProjectOp::AddTrackStrip { track_id }, session.revision())
        .unwrap();
    session
        .apply(ProjectOp::AddLane { track_id }, session.revision())
        .unwrap();
    let lane_id = session.project().tracks[&track_id].lane_ids[0];
    session
        .apply(
            ProjectOp::AddClip {
                lane_id,
                source_id: source,
                placement: ClipPlacement {
                    anchor: TimeAnchor::Absolute(MediaTimeValue::new(0, 1, 48_000).unwrap()),
                    extent: ClipExtent::Absolute(MediaDuration::new(480, 1, 48_000).unwrap()),
                },
                playback: ClipPlayback {
                    source_region: SourceRange::try_new(
                        SourceFrame::new(0).unwrap(),
                        SourceFrame::new(480).unwrap(),
                    )
                    .unwrap(),
                    mapping: PlaybackMapping::Natural,
                },
            },
            session.revision(),
        )
        .unwrap();
    app
}

fn fixture_config(root: &Path) -> SessionEngineConfig {
    SessionEngineConfig {
        media_root: root.join("media"),
        engine: synvelis_player::lowering::EngineConfig {
            sample_rate: 48_000,
            channels: 2,
            block_frames: 256,
        },
        prefetch: ruviform_media_reader::PrefetchConfig {
            block_frames: 256,
            block_count: 8,
            channels: 2,
            sample_rate: 48_000,
        },
        budget: synvelis_project::BuildBudget {
            max_nodes: 4_096,
            max_connections: 16_384,
            max_frames: 512,
        },
        mode: synvelis_project::BuildMode::Realtime,
        runtime_instance: synvelis_project::RuntimeInstanceId(1),
        device_clock_epoch: synvelis_project::RuntimeClockEpochRef(1),
        engine_config_generation: 1,
    }
}

fn fixture_with_app(app: SynvelisApp, root: &Path) -> (SynvelisApp, SessionRoutingEngine) {
    let mut app = seed_fixture(app, root);
    let engine = SessionRoutingEngine::new(fixture_config(root));
    app.attach_routing_engine(engine.clone());
    let session = app.workspace_mut().session_mut();
    session
        .apply(
            ProjectOp::SetProjectName { name: "R1".into() },
            session.revision(),
        )
        .unwrap();
    (app, engine)
}

fn fail_next_configured_build(
    app: &mut SynvelisApp,
    engine: &SessionRoutingEngine,
) -> (ProjectRevision, ProjectRevision, u64) {
    fail_build_with_name(app, engine, "Missing fixture")
}

fn fail_build_with_name(
    app: &mut SynvelisApp,
    engine: &SessionRoutingEngine,
    processor: &str,
) -> (ProjectRevision, ProjectRevision, u64) {
    engine.run(1, PumpPolicy::Every(1)).unwrap();
    let RoutingActivationState::Active {
        project_revision: last_good,
        generation,
        ..
    } = engine.receipt().unwrap().state
    else {
        panic!("product routing must have actually activated R1");
    };
    let configured = insert_missing_processor(app, processor);
    assert!(matches!(
        engine.receipt().unwrap().state,
        RoutingActivationState::Failed {
            fault: RoutingFault::PluginUnavailable,
            last_good_generation: Some(good),
        } if good == generation
    ));
    engine.run(1, PumpPolicy::Every(1)).unwrap();
    assert_eq!(engine.rt_status().active_generation, generation);
    (configured, last_good, generation)
}

fn insert_missing_processor(app: &mut SynvelisApp, processor: &str) -> ProjectRevision {
    let session = app.workspace_mut().session_mut();
    let track = *session.project().tracks.keys().next_back().unwrap();
    let strip_id = session.project().routing.strip_of_track(track).unwrap().id;
    let configured = session
        .apply(
            ProjectOp::InsertProcessor {
                strip_id,
                index: 0,
                name: processor.to_owned(),
                binding: ProcessorBinding::Unresolved {
                    descriptor: "test.gain".into(),
                },
                sidechain_input: false,
            },
            session.revision(),
        )
        .unwrap();
    assert_eq!(configured, session.revision());
    configured
}

#[test]
fn older_activation_after_failed_build_keeps_configured_fault_and_proves_only_last_good() {
    let tmp = FixtureDir::new();
    let (mut app, engine) = fixture(&tmp.0);
    let screen = app.main_screen_cell();
    let RoutingActivationState::Published {
        project_revision: earlier,
        generation,
    } = engine.receipt().unwrap().state
    else {
        panic!("first revision should be published, not active");
    };

    let configured = insert_missing_processor(&mut app, "Later missing processor");
    let failed = engine.receipt().unwrap();
    assert_eq!(
        failed.build_key.as_ref().unwrap().project_revision,
        configured
    );
    assert_eq!(
        failed.state,
        RoutingActivationState::Failed {
            fault: RoutingFault::PluginUnavailable,
            last_good_generation: None,
        }
    );
    // The first and only graph has not run. The later failed request
    // cannot be called active, nor can the earlier graph be called last-good.
    app.ui_pump();
    assert!(!projection(&screen).contains("last-good revision"));
    assert_ne!(engine.rt_status().active_generation, generation);

    engine.run(1, PumpPolicy::Every(1)).unwrap();
    let observed = engine.receipt().unwrap();
    assert_eq!(engine.rt_status().active_generation, generation);
    assert_eq!(observed.request_id, failed.request_id);
    assert_eq!(observed.build_key, failed.build_key);
    assert_eq!(
        observed.state,
        RoutingActivationState::Failed {
            fault: RoutingFault::PluginUnavailable,
            last_good_generation: Some(generation),
        }
    );
    assert_eq!(observed.last_good_generation, Some(generation));
    assert_eq!(observed.observed_active_generation, Some(generation));
    assert_eq!(observed.frames_observed, failed.frames_observed);
    app.ui_pump();
    let readout = projection(&screen);
    assert!(readout.contains(&format!("Configured revision {}", configured.0)));
    assert!(readout.contains(&format!(
        "last-good revision {} active (generation {generation}); configured build: PluginUnavailable",
        earlier.0
    )));
    assert!(readout.contains("Later missing processor"));
    assert!(!readout.contains("active configured revision"));
}

fn render_panel(spec: &ComponentSpec) -> Option<&ComponentSpec> {
    match spec {
        ComponentSpec::Panel(panel) if panel.key.0 == "signal_flow.render" => Some(spec),
        ComponentSpec::Panel(panel) => panel.children.iter().find_map(render_panel),
        ComponentSpec::Tabs(tabs) => tabs.tabs.iter().find_map(|tab| render_panel(&tab.child)),
        _ => None,
    }
}

fn projection(screen: &RefCell<MainScreenState>) -> String {
    let spec = main_screen_spec(&screen.borrow());
    let panel = render_panel(&spec.root).expect("production Signal Flow mounted spec");
    serde_json::to_string(panel).unwrap()
}

#[test]
fn published_plan_is_not_active_and_unprobed_artifact_is_not_missing() {
    let tmp = FixtureDir::new();
    let (mut app, engine) = fixture(&tmp.0);
    let screen = app.main_screen_cell();
    assert!(matches!(
        engine.receipt().unwrap().state,
        RoutingActivationState::Published { .. }
    ));
    let pending = projection(&screen);
    assert!(pending.contains("activation not confirmed"));
    assert!(pending.contains("render-unknown (not evaluated)"));
    assert!(!pending.contains("render-missing"));
    assert!(!pending.contains("active configured revision"));
    assert!(!pending.contains("last-good revision"));

    engine.run(1, PumpPolicy::Every(1)).unwrap();
    app.ui_pump();
    // Read the cell handed to the product mount before the callback. Fetching
    // it from the app again would hide a missing live-refresh hook.
    let active = projection(&screen);
    assert!(active.contains("active configured revision"));
    assert!(active.contains("exact replay not established"));
    assert!(!active.contains("last-good revision"));
}

#[test]
fn failed_build_keeps_unresolved_plugin_visible_and_distinct_from_last_good() {
    let tmp = FixtureDir::new();
    let (mut app, engine) = fixture(&tmp.0);
    let screen = app.main_screen_cell();
    let (configured, last_good, generation) = fail_next_configured_build(&mut app, &engine);
    app.ui_pump();
    let before = app.workspace().session();
    let project = serde_json::to_value(before.project()).unwrap();
    let builds = before.engine().graph_builds();
    let readout = projection(&screen);
    assert!(readout.contains(&format!("Configured revision {}", configured.0)));
    assert!(readout.contains(&format!(
        "last-good revision {} active (generation {generation})",
        last_good.0
    )));
    assert!(readout.contains("Missing fixture"));
    assert!(readout.contains("Plugin binding unresolved; project remains editable"));
    assert!(readout.contains("render-unknown (not evaluated)"));
    assert!(!readout.contains("active configured revision"));
    assert_eq!(app.workspace().session().revision(), configured);
    assert_eq!(app.workspace().session().engine().graph_builds(), builds);
    assert_eq!(engine.rt_status().active_generation, generation);
    assert_eq!(
        serde_json::to_value(app.workspace().session().project()).unwrap(),
        project
    );
}

#[test]
fn equivalent_revision_does_not_invent_a_current_or_failed_active_plan() {
    let tmp = FixtureDir::new();
    let (mut app, engine) = fixture(&tmp.0);
    engine.run(1, PumpPolicy::Every(1)).unwrap();
    let screen = app.main_screen_cell();
    let session = app.workspace_mut().session_mut();
    let configured = session
        .apply(
            ProjectOp::SetProjectName {
                name: "equivalent".into(),
            },
            session.revision(),
        )
        .unwrap();
    assert!(
        engine.source_map().unwrap().project_revision.0 < configured.0,
        "semantic name change leaves the earlier proven runtime generation"
    );
    app.ui_pump();
    let readout = projection(&screen);
    assert!(readout.contains(&format!("Configured revision {}", configured.0)));
    assert!(readout.contains("activation unverified for configured revision"));
    assert!(!readout.contains("active configured revision"));
    assert!(!readout.contains("last-good revision"));
}

fn saved_bundle(root: &Path, processor: &str) -> (SynvelisApp, SessionRoutingEngine, PathBuf) {
    let bundle = root.join("bundle");
    let mut app = SynvelisApp::new(BackendReport::available("test", "render-status".to_owned()));
    app.project_new(bundle.to_str().unwrap(), Some("render availability"))
        .unwrap();
    let (mut app, engine) = fixture_with_app(app, &bundle);
    fail_build_with_name(&mut app, &engine, processor);
    app.project_save().unwrap();
    (app, engine, bundle)
}

#[test]
fn same_id_and_revision_bundle_switch_refreshes_rows_and_drops_previous_runtime_evidence() {
    let first_root = FixtureDir::new();
    let second_root = FixtureDir::new();
    let (mut app, first_engine, first_path) = saved_bundle(&first_root.0, "Bundle A processor");
    let (second, second_engine, second_path) = saved_bundle(&second_root.0, "Bundle B processor");
    assert_ne!(first_path, second_path);
    let session = app.workspace().session();
    let scope = (session.project().project_id, session.revision());
    let session = second.workspace().session();
    assert_eq!(scope, (session.project().project_id, session.revision()));
    drop(second_engine);
    drop(second);

    let screen = app.main_screen_cell();
    let old = projection(&screen);
    assert!(old.contains("Bundle A processor"));
    assert!(old.contains("last-good revision"));
    assert!(!old.contains("Bundle B processor"));

    let missing = first_root.0.join("missing-bundle");
    assert!(app.project_open(missing.to_str().unwrap()).is_err());
    assert_eq!(projection(&screen), old);
    app.ui_pump();
    assert_eq!(projection(&screen), old);

    app.project_open(second_path.to_str().unwrap()).unwrap();
    let session = app.workspace().session();
    assert_eq!(scope, (session.project().project_id, session.revision()));
    app.ui_pump();
    let replaced = projection(&screen);
    assert!(replaced.contains("Bundle B processor"));
    assert!(!replaced.contains("Bundle A processor"));
    assert!(replaced.contains("activation unverified for configured revision"));
    assert!(replaced.contains("render-unknown (not evaluated)"));
    assert!(!replaced.contains("last-good revision"));
    assert!(!replaced.contains("active configured revision"));
    assert!(matches!(
        first_engine.receipt().unwrap().state,
        RoutingActivationState::Failed {
            last_good_generation: Some(_),
            ..
        }
    ));
}

fn authored_resolved_binding() -> ProcessorBinding {
    // Authored identity, not evidence that this machine loaded its ABI.
    ProcessorBinding::Resolved(PluginRef {
        descriptor: "fixture.authored-known".into(),
        version: "1.0".into(),
        capability_revision: 1,
    })
}

fn explicitly_missing_binding() -> ProcessorBinding {
    ProcessorBinding::Unresolved {
        descriptor: "fixture.missing".into(),
    }
}

fn append_processors(
    app: &mut SynvelisApp,
    entries: impl IntoIterator<Item = (String, ProcessorBinding)>,
) -> ProjectRevision {
    let session = app.workspace_mut().session_mut();
    let track = *session.project().tracks.keys().next_back().unwrap();
    let strip_id = session.project().routing.strip_of_track(track).unwrap().id;
    let ops = entries
        .into_iter()
        .map(|(name, binding)| ProjectOp::InsertProcessor {
            strip_id,
            // Chain order is deliberately reversed relative to creation
            // (stable processor ID) order.
            index: 0,
            name,
            binding,
            sidechain_input: false,
        })
        .collect();
    session
        .apply(ProjectOp::Composite { ops }, session.revision())
        .unwrap()
}

fn unresolved_names(screen: &RefCell<MainScreenState>) -> Vec<String> {
    let spec = main_screen_spec(&screen.borrow());
    let Some(ComponentSpec::Panel(panel)) = render_panel(&spec.root) else {
        panic!("production Signal Flow render panel missing");
    };
    panel
        .children
        .iter()
        .find_map(|child| match child {
            ComponentSpec::Table(table) if table.key.0 == "signal_flow.render.unresolved" => Some(
                table
                    .rows
                    .iter()
                    .map(|row| match &row[1] {
                        Some(CellValue::Text(name)) => name.clone(),
                        _ => panic!("missing unresolved processor name"),
                    })
                    .collect(),
            ),
            _ => None,
        })
        .unwrap_or_default()
}

#[test]
fn resolved_prefix_cannot_hide_later_missing_binding_or_last_good_diagnostic() {
    let tmp = FixtureDir::new();
    let (mut app, engine) = fixture(&tmp.0);
    let screen = app.main_screen_cell();
    engine.run(1, PumpPolicy::Every(1)).unwrap();
    let RoutingActivationState::Active {
        project_revision: last_good,
        generation,
        ..
    } = engine.receipt().unwrap().state
    else {
        panic!("expected actually active preceding routing revision");
    };

    let entries = (0..32)
        .map(|i| (format!("Resolved {i:02}"), authored_resolved_binding()))
        .chain(std::iter::once((
            "Missing after resolved prefix".to_owned(),
            explicitly_missing_binding(),
        )));
    let configured = append_processors(&mut app, entries);
    assert_eq!(
        app.workspace().session().project().routing.processors.len(),
        33
    );

    engine.run(1, PumpPolicy::Every(1)).unwrap();
    assert_eq!(engine.rt_status().active_generation, generation);
    app.ui_pump();
    assert_eq!(
        unresolved_names(&screen),
        ["Missing after resolved prefix".to_owned()]
    );
    let readout = projection(&screen);
    assert!(readout.contains(&format!("Configured revision {}", configured.0)));
    assert!(readout.contains(&format!(
        "last-good revision {} active (generation {generation})",
        last_good.0
    )));
    assert!(!readout.contains("active configured revision"));
    assert!(readout.contains("render-unknown (not evaluated)"));
    assert!(!readout.contains("additional unresolved plugin bindings not shown"));
}

fn missing_names(range: std::ops::Range<u32>) -> Vec<String> {
    range.map(|i| format!("Missing {i:02}")).collect()
}

fn rebind_named_processor(app: &mut SynvelisApp, name: &str) {
    let session = app.workspace_mut().session_mut();
    let processor_id = *session
        .project()
        .routing
        .processors
        .iter()
        .find(|(_, processor)| processor.name == name)
        .unwrap()
        .0;
    session
        .apply(
            ProjectOp::SetProcessorBinding {
                processor_id,
                binding: authored_resolved_binding(),
            },
            session.revision(),
        )
        .unwrap();
}

#[test]
fn unresolved_display_cap_has_exact_count_and_refreshes_on_rebind() {
    let tmp = FixtureDir::new();
    let (mut app, _engine) = fixture(&tmp.0);
    let screen = app.main_screen_cell();

    append_processors(
        &mut app,
        missing_names(0..32)
            .into_iter()
            .map(|name| (name, explicitly_missing_binding())),
    );
    app.ui_pump();
    assert_eq!(unresolved_names(&screen), missing_names(0..32));
    assert!(!projection(&screen).contains("additional unresolved plugin bindings not shown"));

    append_processors(
        &mut app,
        missing_names(32..34)
            .into_iter()
            .map(|name| (name, explicitly_missing_binding())),
    );
    app.ui_pump();
    assert_eq!(unresolved_names(&screen), missing_names(0..32));
    assert!(projection(&screen).contains("2 additional unresolved plugin bindings not shown"));

    rebind_named_processor(&mut app, "Missing 00");
    app.ui_pump();
    assert_eq!(unresolved_names(&screen), missing_names(1..33));
    assert!(projection(&screen).contains("1 additional unresolved plugin bindings not shown"));

    rebind_named_processor(&mut app, "Missing 01");
    app.ui_pump();
    assert_eq!(unresolved_names(&screen), missing_names(2..34));
    assert!(!projection(&screen).contains("additional unresolved plugin bindings not shown"));
}

#[path = "render_availability/split.rs"]
mod split;
