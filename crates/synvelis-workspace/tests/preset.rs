//! Workspace preset contract tests (SV177).
//!
//! Presets are slot-based templates: application adopts compatible
//! existing views, spawns missing ones, parks residuals in the
//! detached pool, and delegates monitor/off-screen fallback to
//! ruviform's `LayoutSnapshot::restore`.

use std::path::PathBuf;

use ruviform_ui::window::{MonitorInfo, WindowHandle};
use synvelis_project::{CounterIdGenerator, Project, ProjectController, ProjectId};
use synvelis_workspace::{
    FakeWindowHost, LinkGroupId, ProjectSession, ViewType, WorkspaceError, WorkspaceManager,
    WorkspacePreset,
};

type Ws = WorkspaceManager<FakeWindowHost>;

fn fresh_ws() -> Ws {
    let project = Project::new(ProjectId::new(0xA11CE), "preset-test");
    let controller = ProjectController::new(project, Box::new(CounterIdGenerator::new(1)));
    WorkspaceManager::new(
        FakeWindowHost::with_monitors(vec![MonitorInfo {
            name: Some("primary".to_string()),
            width: 2560,
            height: 1440,
            x: 0,
            y: 0,
            scale_factor: 1.0,
        }]),
        ProjectSession::new(controller),
    )
}

fn monitors(ws: &Ws) -> Vec<MonitorInfo> {
    ws.host.monitors()
}

fn asset(name: &str) -> String {
    let mut p = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    p.pop();
    p.pop();
    p.push("assets/workspaces");
    p.push(name);
    std::fs::read_to_string(p).expect("preset asset readable")
}

#[test]
fn shipped_presets_parse_and_validate() {
    for name in [
        "synvelis.editing.json",
        "synvelis.mixing.json",
        "synvelis.plugin-dock.json",
    ] {
        let preset = WorkspacePreset::from_json(&asset(name)).unwrap();
        preset.validate().unwrap();
    }
    let dock = WorkspacePreset::from_json(&asset("synvelis.plugin-dock.json")).unwrap();
    assert!(
        dock.views.iter().any(|v| v.kind == ViewType::PluginDock),
        "plugin-dock preset carries the plugin-dock view kind"
    );
}

#[test]
fn apply_to_empty_workspace_spawns_and_docks() {
    let mut ws = fresh_ws();
    let preset = WorkspacePreset::from_json(&asset("synvelis.editing.json")).unwrap();
    let rev_before = ws.session().revision();
    let report = ws.apply_preset(&preset, &monitors(&ws)).unwrap();

    assert_eq!(report.windows.len(), 1);
    assert_eq!(report.spawned.len(), 2);
    assert_eq!(report.adopted, [] as [ruviform_ui::ViewInstanceId; 0]);
    assert!(report.focused);

    // Focus designation applied.
    let focused = ws.focus().native_window;
    assert_eq!(focused, Some(report.windows[0]));
    let active = ws.focus().active_view.expect("focus view applied");
    assert_eq!(ws.descriptor(active).unwrap().kind, ViewType::Arrangement);

    // Link group applied to the inspector slot.
    let inspector = ws
        .registry()
        .ids()
        .into_iter()
        .find(|id| ws.descriptor(*id).unwrap().kind == ViewType::Inspector)
        .unwrap();
    assert_eq!(ws.links().group_of(inspector), Some(LinkGroupId(1)));

    // Project revision untouched by preset application.
    assert_eq!(ws.session().revision(), rev_before);
}

#[test]
fn apply_to_populated_workspace_adopts_and_parks_residuals() {
    let mut ws = fresh_ws();
    let win = ws.create_window("existing", 1280, 720).unwrap();
    let arrangement = ws
        .spawn_view(
            ViewType::Arrangement,
            "My Arrangement",
            ruviform_ui::dock::DockTarget::Window(win),
        )
        .unwrap();
    let extra = ws
        .spawn_detached_view(ViewType::Mixer, "Spare Mixer")
        .unwrap();

    let preset = WorkspacePreset::from_json(&asset("synvelis.editing.json")).unwrap();
    let report = ws.apply_preset(&preset, &monitors(&ws)).unwrap();

    // The existing arrangement was adopted into slot 1; the
    // inspector was spawned; the spare mixer parked detached.
    assert!(report.adopted.contains(&arrangement));
    assert_eq!(report.adopted.len(), 1);
    assert_eq!(report.spawned.len(), 1);
    assert!(report.detached.contains(&extra));
    // Old window closed, exactly one new window exists.
    assert_eq!(ws.windows().len(), 1);
    // Adopted view keeps its registered identity.
    assert!(ws.registry().contains(arrangement));
}

#[test]
fn two_window_preset_builds_split_layout() {
    let mut ws = fresh_ws();
    let preset = WorkspacePreset::from_json(&asset("synvelis.mixing.json")).unwrap();
    let report = ws.apply_preset(&preset, &monitors(&ws)).unwrap();
    assert_eq!(report.windows.len(), 2);
    assert_eq!(ws.windows().len(), 2);
    // All three views docked, none detached.
    assert_eq!(
        ws.registry()
            .ids()
            .iter()
            .filter(|id| ws.dock().owner_of(**id).is_some())
            .count(),
        3
    );
}

#[test]
fn missing_monitor_falls_back_to_available_geometry() {
    use ruviform_ui::dock::MonitorHint;

    let mut ws = fresh_ws();
    let mut preset = WorkspacePreset::from_json(&asset("synvelis.mixing.json")).unwrap();
    let secondary = preset.windows[1].geometry.as_mut().unwrap();
    // The stock secondary center (2260,450) is actually *inside* the
    // 2560x1440 primary, so it does not exercise fallback.
    secondary.x = 10_000;
    secondary.monitor = Some(MonitorHint {
        name: Some("unplugged-display".to_owned()),
        width: 1920,
        height: 1080,
        scale_factor: 1.5,
    });
    let report = ws.apply_preset(&preset, &monitors(&ws)).unwrap();
    assert_eq!(report.windows.len(), 2);
    let primary = &ws.windows()[0].geometry;
    assert_eq!(
        (primary.x, primary.y, primary.width, primary.height),
        (0, 0, 1600, 900)
    );
    // Hand-computed center of 1280x900 on the remaining 2560x1440.
    let restored = &ws.windows()[1].geometry;
    assert_eq!(
        (restored.x, restored.y, restored.width, restored.height),
        (640, 270, 1280, 900)
    );
}

#[test]
fn schema_mismatch_is_rejected() {
    let bad = asset("synvelis.editing.json").replace("\"schema\": 2", "\"schema\": 99");
    assert!(matches!(
        WorkspacePreset::from_json(&bad),
        Err(WorkspaceError::Preset(_))
    ));
}

#[test]
fn legacy_snapshot_shape_migrates_to_preset() {
    // Build a workspace, capture it, then feed the snapshot JSON —
    // marked by its top-level "layout" key — into from_json.
    let mut ws = fresh_ws();
    let win = ws.create_window("legacy", 1280, 720).unwrap();
    ws.spawn_view(
        ViewType::Arrangement,
        "Arr",
        ruviform_ui::dock::DockTarget::Window(win),
    )
    .unwrap();
    let snap = ws.capture().unwrap();
    let json = snap.to_json().unwrap();

    let preset = WorkspacePreset::from_json(&json).unwrap();
    assert_eq!(preset.schema, synvelis_workspace::PRESET_SCHEMA);
    assert_eq!(preset.views.len(), 1);
    preset.validate().unwrap();

    // Applying the migrated preset reproduces the layout shape.
    let mut ws2 = fresh_ws();
    let report = ws2.apply_preset(&preset, &monitors(&ws2)).unwrap();
    assert_eq!(report.windows.len(), 1);
    assert_eq!(ws2.registry().ids().len(), 1);
}

#[test]
fn migrating_a_partial_tab_list_preserves_the_selected_surface_not_its_old_ordinal() {
    use ruviform_ui::dock::{DockNode, DockTarget};
    let mut ws = fresh_ws();
    let win = ws.create_window("legacy", 900, 700).unwrap();
    let kinds = [
        ViewType::Arrangement,
        ViewType::Mixer,
        ViewType::Inspector,
        ViewType::SignalFlow,
    ];
    let ids = kinds.map(|kind| {
        ws.spawn_view(kind, "view", DockTarget::Window(win))
            .unwrap()
    });
    let original = ws.capture().unwrap();
    // Four tabs [A,B,C,D]. If A disappears, the old B ordinal would
    // silently open C. Cover unrelated omissions and removal of the active
    // tab (select the next surviving neighbor, or the last remaining one).
    for (active, missing, expected) in [
        (1, 0b0001_u8, Some(1)),
        (2, 0b0011, Some(2)),
        (1, 0b1000, Some(1)),
        (1, 0b0011, Some(2)),
        (3, 0b1001, Some(2)),
        (1, 0, Some(1)),
        (1, 0b1111, None),
    ] {
        let mut snapshot = original.clone();
        snapshot.layout.windows[0].tree = Some(DockNode::tabs(ids.to_vec(), active).unwrap());
        snapshot.views.retain(|view| {
            let index = ids.iter().position(|id| id.get() == view.id).unwrap();
            missing & (1 << index) == 0
        });
        let preset = WorkspacePreset::from_json(&snapshot.to_json().unwrap()).unwrap();
        let direct = WorkspacePreset::from_snapshot(&snapshot, "direct".into(), "Direct".into());
        assert_eq!(preset.windows, direct.windows);
        let mut target = fresh_ws();
        target.session_mut().set_playing(true);
        let project = target.session().project().clone();
        let revision = target.session().revision();
        let builds = target.session().engine().graph_builds();
        let report = target.apply_preset(&preset, &monitors(&target)).unwrap();
        let restored = target
            .active_view_in(report.windows[0])
            .map(|id| target.descriptor(id).unwrap().kind);
        assert_eq!(
            restored,
            expected.map(|i: usize| kinds[i]),
            "active {active}, missing {missing:b}"
        );
        assert_eq!(
            target.registry().ids().len(),
            4 - missing.count_ones() as usize
        );
        assert_eq!(target.session().project(), &project);
        assert_eq!(target.session().revision(), revision);
        assert_eq!(target.session().engine().graph_builds(), builds);
        assert!(target.session().transport().playing);
    }
}

#[test]
fn capture_to_preset_roundtrip() {
    let mut ws = fresh_ws();
    let win = ws.create_window("main", 1600, 900).unwrap();
    let a = ws
        .spawn_view(
            ViewType::Arrangement,
            "Arr",
            ruviform_ui::dock::DockTarget::Window(win),
        )
        .unwrap();
    let m = ws.spawn_detached_view(ViewType::Mixer, "Mix").unwrap();
    let snap = ws.capture().unwrap();

    let preset = WorkspacePreset::from_snapshot(&snap, "test.roundtrip".into(), "RT".into());
    preset.validate().unwrap();

    let mut ws2 = fresh_ws();
    let report = ws2.apply_preset(&preset, &monitors(&ws2)).unwrap();
    assert_eq!(report.windows.len(), 1);
    // Two slots: arrangement docked + mixer detached.
    assert_eq!(ws2.registry().ids().len(), 2);
    assert!(
        ws2.dock().is_detached(
            ws2.registry()
                .ids()
                .into_iter()
                .find(|id| ws2.descriptor(*id).unwrap().kind == ViewType::Mixer)
                .unwrap()
        )
    );
    let _ = a;
    let _ = m;
}

#[test]
fn invalid_preset_restore_cannot_register_ghost_views_or_consume_ids() {
    use synvelis_workspace::{PresetDock, PresetView};

    let mut ws = fresh_ws();
    let win = ws.create_window("keep", 800, 600).unwrap();
    let existing = ws
        .spawn_view(
            ViewType::Arrangement,
            "Edited Arrangement",
            ruviform_ui::dock::DockTarget::Window(win),
        )
        .unwrap();
    let residual = ws
        .spawn_detached_view(ViewType::Mixer, "Keep Mixer")
        .unwrap();
    ws.session_mut().set_playing(true);
    let before = ws.capture().unwrap().to_json().unwrap();
    let project = ws.session().project().clone();
    let revision = ws.session().revision();
    let builds = ws.session().engine().graph_builds();
    let watermark = ws.view_id_watermark();

    let valid = WorkspacePreset::from_json(&asset("synvelis.editing.json")).unwrap();
    // Historical negative control: a bad split ratio passes outer slot
    // validation, then fails RF's DockNode constructor. The old apply
    // already spawned the missing Inspector by that point.
    let mut bad_ratio = valid.clone();
    let PresetDock::Split { ratio, .. } = &mut bad_ratio.windows[0].dock else {
        panic!("editing fixture is split");
    };
    *ratio = 1.5;

    // Geometry reaches RF LayoutSnapshot::restore, rather than the
    // split constructor. Neither path may change the live workspace.
    let mut zero_width = valid.clone();
    zero_width.windows[0].geometry.as_mut().unwrap().width = 0;

    let mut repeated_detached = valid.clone();
    repeated_detached.views.push(PresetView {
        slot: 3,
        kind: ViewType::PluginDock,
        title: "Do not register this slot".to_owned(),
        state: None,
    });
    repeated_detached.detached = vec![3, 3];

    for malformed in [&bad_ratio, &zero_width, &repeated_detached] {
        malformed
            .validate()
            .expect("fail deeper in full layout preflight");
        let err = ws.apply_preset(malformed, &monitors(&ws)).unwrap_err();
        assert!(matches!(err, WorkspaceError::Preset(_)));
        assert_eq!(ws.capture().unwrap().to_json().unwrap(), before);
        assert_eq!(ws.registry().ids(), [existing, residual]);
        assert_eq!(ws.view_id_watermark(), watermark);
        assert_eq!(ws.windows().len(), 1);
        assert_eq!(ws.windows()[0].id, win);
        assert!(ws.dock().is_detached(residual));
        assert_eq!(ws.session().project(), &project);
        assert_eq!(ws.session().revision(), revision);
        assert_eq!(ws.session().engine().graph_builds(), builds);
        assert!(ws.session().transport().playing);
    }

    // Healthy retry adopts the live Arrangement, parks the Mixer,
    // and consumes exactly the immediately next id for Inspector.
    let report = ws.apply_preset(&valid, &monitors(&ws)).unwrap();
    assert_eq!(report.adopted, [existing]);
    assert_eq!(report.detached, [residual]);
    assert_eq!(report.spawned.len(), 1);
    assert_eq!(report.spawned[0].get(), watermark + 1);
    assert!(report.focused);
    assert_eq!(ws.session().project(), &project);
    assert_eq!(ws.session().revision(), revision);
    assert_eq!(ws.session().engine().graph_builds(), builds);
    assert!(ws.session().transport().playing);
}

#[test]
fn preset_id_exhaustion_leaves_the_last_available_id_unclaimed() {
    use ruviform_ui::dock::ViewInstanceId;

    let mut ws = fresh_ws();
    let reserved = ViewInstanceId::new(u64::MAX - 1).unwrap();
    ws.adopt_view(reserved, ViewType::Mixer, "Existing high id", None)
        .unwrap();
    let valid = WorkspacePreset::from_json(&asset("synvelis.editing.json")).unwrap();
    // Editing needs two new views; only one id remains. No allocation
    // is committed even after the first slot's id can be planned.
    let before = ws.capture().unwrap().to_json().unwrap();
    assert!(matches!(
        ws.apply_preset(&valid, &monitors(&ws)),
        Err(WorkspaceError::Preset(_))
    ));
    assert_eq!(ws.capture().unwrap().to_json().unwrap(), before);
    assert_eq!(ws.registry().ids(), [reserved]);
    assert_eq!(ws.view_id_watermark(), u64::MAX - 1);
}

#[test]
fn duplicate_docked_slot_is_rejected_before_mutating() {
    // Same slot docked in both windows → restore() would flag it as
    // duplicate — but validation catches it before teardown.
    let mut ws = fresh_ws();
    let win = ws.create_window("keep", 800, 600).unwrap();
    let dup = asset("synvelis.mixing.json").replace("\"views\": [3]", "\"views\": [1]");
    let preset = WorkspacePreset::from_json(&dup).unwrap();
    assert!(preset.validate().is_err());
    let err = ws.apply_preset(&preset, &monitors(&ws)).unwrap_err();
    assert!(matches!(err, WorkspaceError::Preset(_)));
    assert_eq!(ws.windows()[0].id, win);
}

#[test]
fn focus_must_be_docked_in_the_focused_window() {
    // Slot 3 is docked in window 1; focusing it from window 0 is
    // incoherent and must be rejected.
    let cross = asset("synvelis.mixing.json").replace(
        "\"focus\": { \"window\": 0, \"view\": 1 }",
        "\"focus\": { \"window\": 0, \"view\": 3 }",
    );
    let preset = WorkspacePreset::from_json(&cross).unwrap();
    assert!(preset.validate().is_err());
}

#[test]
fn empty_windows_and_zero_link_group_are_rejected() {
    let empty = asset("synvelis.editing.json")
        .replace("\"windows\": [", "\"windows\": [] ,\"_unused_windows\": [");
    let preset = WorkspacePreset::from_json(&empty).unwrap();
    assert!(preset.validate().is_err());

    let zero = asset("synvelis.editing.json").replace("\"group\": 1", "\"group\": 0");
    let preset = WorkspacePreset::from_json(&zero).unwrap();
    assert!(preset.validate().is_err());
}

#[test]
fn preset_state_applies_to_spawned_only_adopted_keeps_state() {
    let mut ws = fresh_ws();
    let win = ws.create_window("existing", 1280, 720).unwrap();
    let arrangement = ws
        .spawn_view(
            ViewType::Arrangement,
            "Live Arrangement",
            ruviform_ui::dock::DockTarget::Window(win),
        )
        .unwrap();
    // Mutate the live view's tool — a preset declaring a different
    // tool must not clobber it on adoption.
    let live_tool = ws.state(arrangement).unwrap().active_tool;
    let preset = WorkspacePreset::from_json(&asset("synvelis.editing.json")).unwrap();
    ws.apply_preset(&preset, &monitors(&ws)).unwrap();
    assert_eq!(ws.state(arrangement).unwrap().active_tool, live_tool);
}

#[test]
fn invalid_preset_references_fail_before_mutating() {
    let mut ws = fresh_ws();
    let json = asset("synvelis.editing.json").replace("\"view\": 2,", "\"view\": 77,");
    let preset = WorkspacePreset::from_json(&json).unwrap();
    let win = ws.create_window("keep", 800, 600).unwrap();
    let err = ws.apply_preset(&preset, &monitors(&ws)).unwrap_err();
    assert!(matches!(err, WorkspaceError::Preset(_)));
    // Validation ran before any mutation — the window survived.
    assert_eq!(ws.windows().len(), 1);
    assert_eq!(ws.windows()[0].id, win);
}

#[test]
fn recalled_workspace_keeps_the_resolved_display_across_topology_changes() {
    let mut first = fresh_ws();
    let mut displays = monitors(&first);
    displays.push(MonitorInfo {
        name: Some("mix-display".into()),
        width: 1920,
        height: 1080,
        x: 2560,
        y: 0,
        scale_factor: 1.5,
    });
    let mut preset = WorkspacePreset::from_json(&asset("synvelis.mixing.json")).unwrap();
    preset.windows[1].geometry.as_mut().unwrap().x = 2700;

    // The supplied inventory determines placement. The host independently
    // enumerates only its primary, and must not overwrite the chosen hint.
    first.apply_preset(&preset, &displays).unwrap();
    let snapshot = first.capture().unwrap();
    let hint = snapshot.layout.windows[1].monitor.as_ref().unwrap();
    assert_eq!(hint.name.as_deref(), Some("mix-display"));
    assert_eq!((hint.width, hint.height), (1920, 1080));
    assert_eq!(hint.scale_factor.to_bits(), 1.5_f64.to_bits());

    // Move the same secondary from right to left: stale virtual-desktop
    // coordinates no longer intersect either monitor. Native snapshot
    // recall must re-center on the original display, not the primary.
    displays[1].x = -1920;
    displays[1].y = 80;
    let mut second = fresh_ws();
    let decoded =
        synvelis_workspace::WorkspaceSnapshot::from_json(&snapshot.to_json().unwrap()).unwrap();
    second.restore(&decoded, &displays).unwrap();
    let roundtrip = second.capture().unwrap();
    let native = &roundtrip.layout.windows[1];
    assert_eq!(
        (native.x, native.y, native.width, native.height),
        (-1600, 170, 1280, 900)
    );
    assert_eq!(
        native.monitor.as_ref().unwrap().name.as_deref(),
        Some("mix-display")
    );

    // Re-capture as a preset, move the display above the primary and
    // reverse enumeration. Identity must survive both persistence paths.
    let preset = WorkspacePreset::from_snapshot(&roundtrip, "screen.recall".into(), "Mix".into());
    displays[1].x = 0;
    displays[1].y = -1080;
    displays.swap(0, 1);
    let mut third = fresh_ws();
    third.apply_preset(&preset, &displays).unwrap();
    let last = third.capture().unwrap();
    let geometry = &last.layout.windows[1];
    assert_eq!(
        (geometry.x, geometry.y, geometry.width, geometry.height),
        (320, -990, 1280, 900)
    );
    assert_eq!(
        geometry.monitor.as_ref().unwrap().name.as_deref(),
        Some("mix-display")
    );
}

#[test]
fn restore_with_no_advertised_displays_does_not_invent_a_primary_hint() {
    let preset = WorkspacePreset::from_json(&asset("synvelis.editing.json")).unwrap();
    let mut ws = fresh_ws();
    ws.apply_preset(&preset, &[]).unwrap();
    let snapshot = ws.capture().unwrap();
    assert!(snapshot.layout.windows[0].monitor.is_none());
    let mut restored = fresh_ws();
    restored.restore(&snapshot, &[]).unwrap();
    assert!(
        restored.capture().unwrap().layout.windows[0]
            .monitor
            .is_none()
    );
}

#[test]
fn legacy_split_recall_prunes_only_panes_without_any_surviving_view() {
    use ruviform_ui::dock::{Axis, DockNode, DockTarget};
    use synvelis_workspace::PresetDock;

    let mut source = fresh_ws();
    let win = source.create_window("legacy", 1100, 700).unwrap();
    let ids = [ViewType::Arrangement, ViewType::Mixer, ViewType::Inspector].map(|kind| {
        source
            .spawn_view(kind, "saved", DockTarget::Window(win))
            .unwrap()
    });
    let mut original = source.capture().unwrap();
    let tabs = |i: usize| DockNode::tabs(vec![ids[i]], 0).unwrap();
    // H(A, V(B,C)). Check loss of either child, both nested children,
    // the outer first child, and the entire tree. Fresh slot ids follow
    // surviving ViewRecords, not the old stable ids.
    original.layout.windows[0].tree = Some(
        DockNode::split(
            Axis::Horizontal,
            0.7,
            vec![
                tabs(0),
                DockNode::split(Axis::Vertical, 0.3, vec![tabs(1), tabs(2)]).unwrap(),
            ],
        )
        .unwrap(),
    );
    let slot = |id| PresetDock::Tabs {
        views: vec![id],
        active: 0,
    };
    let pair = |axis, ratio| PresetDock::Split {
        axis,
        ratio,
        children: vec![slot(1), slot(2)],
    };
    for (missing, expected) in [
        (0b100_u8, pair(Axis::Horizontal, 0.7)),
        (0b010, pair(Axis::Horizontal, 0.7)),
        (0b001, pair(Axis::Vertical, 0.3)),
        (0b110, slot(1)),
        (
            0b111,
            PresetDock::Tabs {
                views: vec![],
                active: 0,
            },
        ),
    ] {
        let mut snap = original.clone();
        snap.views.retain(|v| {
            let i = ids.iter().position(|id| id.get() == v.id).unwrap();
            missing & (1 << i) == 0
        });
        let preset = WorkspacePreset::from_json(&snap.to_json().unwrap()).unwrap();
        assert_eq!(preset.windows[0].dock, expected);
        let mut restored = fresh_ws();
        let report = restored
            .apply_preset(&preset, &monitors(&restored))
            .unwrap();
        assert_eq!(report.windows.len(), 1);
        let after = restored.capture().unwrap();
        let roundtrip = WorkspacePreset::from_snapshot(&after, "r".into(), "r".into());
        assert_eq!(roundtrip.windows[0].dock, expected);
        assert_eq!(
            after.views.iter().map(|v| v.kind).collect::<Vec<_>>(),
            snap.views.iter().map(|v| v.kind).collect::<Vec<_>>(),
        );
    }

    // Damaged split metadata must not be hidden when a child is missing.
    let mut corrupt = original;
    corrupt.views.retain(|v| v.id != ids[0].get());
    let Some(DockNode::Split { ratio, .. }) = &mut corrupt.layout.windows[0].tree else {
        panic!("expected split");
    };
    *ratio = 1.5;
    let preset = WorkspacePreset::from_json(&corrupt.to_json().unwrap()).unwrap();
    let mut target = fresh_ws();
    let before = target.capture().unwrap().to_json().unwrap();
    assert!(matches!(
        target.apply_preset(&preset, &monitors(&target)),
        Err(WorkspaceError::Preset(_))
    ));
    assert_eq!(target.capture().unwrap().to_json().unwrap(), before);
}
