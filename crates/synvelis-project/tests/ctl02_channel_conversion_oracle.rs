//! CTL-02 channel conversion oracle: persisted connection の layout/map
//! 不変条件を central oracle、routing transaction、direct op、save/load
//! の各境界で fail-closed に固定する。

use synvelis_project::*;

const V5_SNAPSHOT: &[u8] = include_bytes!("fixtures/alib02-v5-legacy.json");
const V5_PROJECT_ID: &str = "project-00000000000000000000000000000086";
const V5_REVISION: u64 = 22;

fn controller() -> ProjectController {
    ProjectController::new(
        Project::new(ProjectId::new(0), "p"),
        Box::new(CounterIdGenerator::new(1)),
    )
}

fn controller_from_project(project: Project) -> ProjectController {
    let watermark = project.id_watermark;
    ProjectController::new(project, Box::new(CounterIdGenerator::new(watermark)))
}

fn cmd(c: &ProjectController, op: ProjectOp) -> Command<ProjectOp> {
    Command {
        expected_revision: c.live_revision(),
        op,
    }
}

fn add_track(c: &mut ProjectController, name: &str) -> TrackId {
    let command = cmd(c, ProjectOp::AddTrack { name: name.into() });
    c.apply(command).unwrap();
    *c.live().tracks.keys().next_back().unwrap()
}

fn add_track_strip(c: &mut ProjectController, track: TrackId) -> StripId {
    let command = cmd(c, ProjectOp::AddTrackStrip { track_id: track });
    c.apply(command).unwrap();
    c.live().routing.strip_of_track(track).unwrap().id
}

fn add_bus(c: &mut ProjectController, kind: BusKind, name: &str) -> BusId {
    let command = cmd(
        c,
        ProjectOp::AddBus {
            kind,
            name: name.into(),
        },
    );
    c.apply(command).unwrap();
    c.live()
        .routing
        .buses
        .values()
        .find(|b| b.name == name)
        .unwrap()
        .id
}

fn master_strip(p: &Project) -> StripId {
    p.routing.buses[&p.routing.master].strip
}

fn strip_port(p: &Project, strip: StripId, direction: PortDirection) -> SemanticPortId {
    p.routing.strips[&strip]
        .port_ids
        .iter()
        .find(|id| {
            p.routing.ports[id].direction == direction && p.routing.ports[id].role == PortRole::Main
        })
        .copied()
        .unwrap()
}

fn strip_main(strip: StripId, direction: PortDirection) -> PortRef {
    PortRef::StripMain {
        strip: StripRef::Existing(strip),
        direction,
    }
}

struct RoutingFixture {
    controller: ProjectController,
    source_strip: StripId,
    destination_strip: StripId,
    source: SemanticPortId,
    destination: SemanticPortId,
}

/// 1ch source → 2ch destination の新規 connection だけが mismatch に
/// なる fixture を作る。既存の strip→master edge は両端を 1ch に揃え、
/// fixture 自体は現行 oracle を通る状態にする。
fn mono_to_stereo_fixture() -> RoutingFixture {
    let mut seed = controller();
    let track = add_track(&mut seed, "mono source");
    let source_strip = add_track_strip(&mut seed, track);
    let bus = add_bus(&mut seed, BusKind::Group, "stereo destination");
    let destination_strip = seed.live().routing.buses[&bus].strip;

    let mut project = seed.live().clone();
    let source = strip_port(&project, source_strip, PortDirection::Output);
    let master_input = strip_port(&project, master_strip(&project), PortDirection::Input);
    project.routing.ports.get_mut(&source).unwrap().channels = 1;
    project
        .routing
        .ports
        .get_mut(&master_input)
        .unwrap()
        .channels = 1;
    project.validate_references().unwrap();

    let controller = controller_from_project(project);
    let destination = strip_port(controller.live(), destination_strip, PortDirection::Input);
    RoutingFixture {
        controller,
        source_strip,
        destination_strip,
        source,
        destination,
    }
}

fn stereo_fixture() -> RoutingFixture {
    let mut seed = controller();
    let track = add_track(&mut seed, "stereo source");
    let source_strip = add_track_strip(&mut seed, track);
    let bus = add_bus(&mut seed, BusKind::Group, "stereo destination");
    let destination_strip = seed.live().routing.buses[&bus].strip;
    let project = seed.live().clone();
    let controller = controller_from_project(project);
    let source = strip_port(controller.live(), source_strip, PortDirection::Output);
    let destination = strip_port(controller.live(), destination_strip, PortDirection::Input);
    RoutingFixture {
        controller,
        source_strip,
        destination_strip,
        source,
        destination,
    }
}

fn conversion_intent(
    fixture: &RoutingFixture,
    channel_map: Option<ExplicitChannelMap>,
    approved_conversion: ExplicitConversionPolicy,
) -> RoutingEditIntent {
    RoutingEditIntent {
        operation_id: "ctl02-channel-oracle".into(),
        expected_port_capability_generation: port_capability_generation(fixture.controller.live()),
        edits: vec![RoutingEdit::CreateConnection {
            temp_id: TempConnectionId(1),
            source: strip_main(fixture.source_strip, PortDirection::Output),
            destination: strip_main(fixture.destination_strip, PortDirection::Input),
            kind: ConnectionKind::Main,
            channel_map,
        }],
        approved_conversion,
    }
}

fn connection_between(
    project: &Project,
    source: SemanticPortId,
    destination: SemanticPortId,
) -> RoutingConnectionId {
    project
        .routing
        .connections
        .values()
        .find(|connection| connection.source == source && connection.destination == destination)
        .unwrap()
        .id
}

fn fold_map() -> ExplicitChannelMap {
    ExplicitChannelMap {
        entries: vec![0, 0],
    }
}

fn commit_valid_mismatch_connection(fixture: &mut RoutingFixture) -> RoutingConnectionId {
    let intent = conversion_intent(
        fixture,
        Some(fold_map()),
        ExplicitConversionPolicy::Approved,
    );
    let command = cmd(&fixture.controller, ProjectOp::Routing { intent });
    fixture.controller.apply(command).unwrap();
    connection_between(
        fixture.controller.live(),
        fixture.source,
        fixture.destination,
    )
}

fn malformed_cases() -> Vec<(&'static str, Option<ExplicitChannelMap>, &'static str)> {
    vec![
        ("mismatch without a map", None, "no explicit channel map"),
        (
            "empty map",
            Some(ExplicitChannelMap { entries: vec![] }),
            "channel map is empty",
        ),
        (
            "destination length mismatch",
            Some(ExplicitChannelMap { entries: vec![0] }),
            "covers 1 entries",
        ),
        (
            "source index out of range",
            Some(ExplicitChannelMap {
                entries: vec![0, 1],
            }),
            "entry 1 reads source channel 1; source channels: 1",
        ),
    ]
}

struct ObservedState {
    bytes: Vec<u8>,
    revision: ProjectRevision,
    history: usize,
}

fn observe(c: &ProjectController) -> ObservedState {
    ObservedState {
        bytes: serde_json::to_vec(c.live()).unwrap(),
        revision: c.live_revision(),
        history: c.history_states().count(),
    }
}

fn assert_unchanged(c: &ProjectController, before: &ObservedState) {
    assert_eq!(
        serde_json::to_vec(c.live()).unwrap(),
        before.bytes,
        "project exact bytes changed"
    );
    assert_eq!(c.live_revision(), before.revision, "revision changed");
    assert_eq!(
        c.history_states().count(),
        before.history,
        "undo/redo history shape changed"
    );
}

fn assert_channel_validation(err: &Error, expected: &str, case: &str) {
    assert!(
        matches!(err, Error::Validation(_)),
        "{case}: expected validation error, got {err:?}"
    );
    let message = err.to_string();
    assert!(
        message.contains(expected),
        "{case}: missing `{expected}` in `{message}`"
    );
    assert!(
        message.contains("source channels: 1"),
        "{case}: missing source channel count in `{message}`"
    );
    assert!(
        message.contains("destination channels: 2"),
        "{case}: missing destination channel count in `{message}`"
    );
}

fn save_envelope_at_schema(
    project: &Project,
    revision: ProjectRevision,
    schema_version: u32,
) -> InMemoryStore {
    let envelope = SnapshotEnvelope {
        schema_version,
        project_id: project.project_id,
        revision,
        project: project.clone(),
    };
    let bytes = serde_json::to_vec(&envelope).unwrap();
    let mut store = InMemoryStore::new();
    store
        .save(&project.project_id.to_tagged(), revision, &bytes)
        .unwrap();
    store
}

#[test]
fn central_oracle_rejects_every_malformed_persisted_conversion_shape() {
    for (case, malformed_map, expected) in malformed_cases() {
        let mut fixture = mono_to_stereo_fixture();
        let connection = commit_valid_mismatch_connection(&mut fixture);
        let mut project = fixture.controller.live().clone();
        project
            .routing
            .connections
            .get_mut(&connection)
            .unwrap()
            .channel_map = malformed_map;

        let oracle_error = project.validate_references().unwrap_err();
        assert_channel_validation(&oracle_error, expected, case);
        assert!(
            oracle_error.to_string().contains(&connection.to_string()),
            "{case}: central error lacks the connection id"
        );

        // production write path でも同じ central oracle に到達し、無効な
        // initial project を直すための無関係な編集すら commit させない。
        let mut controller = controller_from_project(project);
        let before = observe(&controller);
        let command = cmd(
            &controller,
            ProjectOp::SetProjectName {
                name: "must not commit".into(),
            },
        );
        let write_error = controller.apply(command).unwrap_err();
        assert_channel_validation(&write_error, expected, case);
        assert_unchanged(&controller, &before);
    }
}

#[test]
fn central_oracle_applies_conversion_shape_to_disabled_connections() {
    let mut fixture = mono_to_stereo_fixture();
    let connection = commit_valid_mismatch_connection(&mut fixture);
    let mut project = fixture.controller.live().clone();
    let connection_state = project.routing.connections.get_mut(&connection).unwrap();
    connection_state.enabled = false;
    connection_state.channel_map = None;

    let err = project.validate_references().unwrap_err();
    assert_channel_validation(&err, "no explicit channel map", "disabled mismatch");
    assert!(
        err.to_string().contains(&connection.to_string()),
        "disabled mismatch: central error lacks the connection id"
    );
}

#[test]
fn central_oracle_accepts_fold_and_same_layout_swap_shapes() {
    let mut mismatch = mono_to_stereo_fixture();
    let folded = commit_valid_mismatch_connection(&mut mismatch);
    mismatch.controller.live().validate_references().unwrap();
    assert_eq!(
        mismatch.controller.live().routing.connections[&folded]
            .channel_map
            .as_ref()
            .unwrap()
            .entries,
        vec![0, 0],
        "duplicate entries in a fold map remain legal"
    );

    let mut stereo = stereo_fixture();
    let command = cmd(
        &stereo.controller,
        ProjectOp::AddConnection {
            source: stereo.source,
            destination: stereo.destination,
            kind: ConnectionKind::Main,
            channel_map: Some(ExplicitChannelMap {
                entries: vec![1, 0],
            }),
        },
    );
    stereo.controller.apply(command).unwrap();
    stereo.controller.live().validate_references().unwrap();
    let swap = connection_between(stereo.controller.live(), stereo.source, stereo.destination);
    assert_eq!(
        stereo.controller.live().routing.connections[&swap]
            .channel_map
            .as_ref()
            .unwrap()
            .entries,
        vec![1, 0],
        "same-layout explicit swap is not malformed"
    );
}

#[test]
fn routing_transaction_preserves_consent_classification_and_reject_atomicity() {
    for (case, approved, map, expected_code) in [
        (
            "mismatch without a map",
            ExplicitConversionPolicy::Approved,
            None,
            "routing-requires-decision",
        ),
        (
            "unapproved explicit map",
            ExplicitConversionPolicy::None,
            Some(fold_map()),
            "routing-requires-decision",
        ),
        (
            "malformed approved map",
            ExplicitConversionPolicy::Approved,
            Some(ExplicitChannelMap {
                entries: vec![0, 1],
            }),
            "routing-unsupported-map",
        ),
    ] {
        let mut fixture = mono_to_stereo_fixture();
        let before = observe(&fixture.controller);
        let intent = conversion_intent(&fixture, map, approved);
        let command = cmd(&fixture.controller, ProjectOp::Routing { intent });
        let err = fixture.controller.apply(command).unwrap_err();
        assert!(
            err.to_string().contains(expected_code),
            "{case}: missing `{expected_code}` in `{err}`"
        );
        assert_unchanged(&fixture.controller, &before);
    }
}

#[test]
fn direct_add_connection_rejects_malformed_conversion_atomically() {
    for (case, malformed_map, expected) in malformed_cases() {
        let mut fixture = mono_to_stereo_fixture();
        let before = observe(&fixture.controller);
        let command = cmd(
            &fixture.controller,
            ProjectOp::AddConnection {
                source: fixture.source,
                destination: fixture.destination,
                kind: ConnectionKind::Main,
                channel_map: malformed_map,
            },
        );
        let err = fixture.controller.apply(command).unwrap_err();
        assert_channel_validation(&err, expected, case);
        assert_unchanged(&fixture.controller, &before);
    }
}

#[test]
fn direct_set_connection_channel_map_rejects_malformed_conversion_atomically() {
    for (case, malformed_map, expected) in malformed_cases() {
        let mut fixture = mono_to_stereo_fixture();
        let connection = commit_valid_mismatch_connection(&mut fixture);
        let before = observe(&fixture.controller);
        let command = cmd(
            &fixture.controller,
            ProjectOp::SetConnectionChannelMap {
                connection_id: connection,
                channel_map: malformed_map,
            },
        );
        let err = fixture.controller.apply(command).unwrap_err();
        assert_channel_validation(&err, expected, case);
        assert!(
            err.to_string().contains(&connection.to_string()),
            "{case}: direct op error lacks the connection id"
        );
        assert_unchanged(&fixture.controller, &before);
    }
}

#[test]
fn approved_valid_map_round_trips_save_load_without_loss_or_reordering() {
    let mut fixture = mono_to_stereo_fixture();
    let connection = commit_valid_mismatch_connection(&mut fixture);
    let before_bytes = serde_json::to_vec(fixture.controller.live()).unwrap();
    let before_revision = fixture.controller.live_revision();

    let mut store = InMemoryStore::new();
    fixture.controller.save(&mut store).unwrap();
    let mut loaded = controller();
    loaded.load(&store).unwrap();

    assert_eq!(serde_json::to_vec(loaded.live()).unwrap(), before_bytes);
    assert_eq!(loaded.live_revision(), before_revision);
    assert_eq!(
        loaded.live().routing.connections[&connection]
            .channel_map
            .as_ref()
            .unwrap()
            .entries,
        vec![0, 0]
    );
}

#[test]
fn load_rejects_malformed_current_snapshots_without_repair_or_live_state_loss() {
    for (case, malformed_map, expected) in malformed_cases() {
        let mut fixture = mono_to_stereo_fixture();
        let connection = commit_valid_mismatch_connection(&mut fixture);
        let mut project = fixture.controller.live().clone();
        project
            .routing
            .connections
            .get_mut(&connection)
            .unwrap()
            .channel_map = malformed_map.clone();
        let store = save_envelope_at_schema(&project, ProjectRevision(42), SCHEMA_VERSION);

        let mut live = mono_to_stereo_fixture().controller;
        let before = observe(&live);
        let err = live.load(&store).unwrap_err();
        assert_channel_validation(&err, expected, case);
        assert_unchanged(&live, &before);

        let head = store.head().unwrap().unwrap();
        let stored: SnapshotEnvelope =
            serde_json::from_slice(&store.read_snapshot(&head).unwrap()).unwrap();
        assert_eq!(
            stored.project.routing.connections[&connection].channel_map, malformed_map,
            "{case}: load repaired or rewrote the malformed snapshot"
        );
    }
}

#[test]
fn failed_channel_map_edit_does_not_push_an_undo_step() {
    let mut fixture = mono_to_stereo_fixture();
    let connection = commit_valid_mismatch_connection(&mut fixture);
    let success_bytes = serde_json::to_vec(fixture.controller.live()).unwrap();
    let success_revision = fixture.controller.live_revision();

    let command = cmd(
        &fixture.controller,
        ProjectOp::SetConnectionChannelMap {
            connection_id: connection,
            channel_map: None,
        },
    );
    fixture.controller.apply(command).unwrap_err();
    assert_eq!(
        serde_json::to_vec(fixture.controller.live()).unwrap(),
        success_bytes
    );
    assert_eq!(fixture.controller.live_revision(), success_revision);

    // 失敗 op が undo stack に乗っていたら、最初の undo は成功 op を
    // 取り消さず同じ状態を返す。実際には成功した connection 追加だけが
    // 1 回で取り消され、redo で exact bytes が復元されることを確認する。
    assert!(fixture.controller.undo().unwrap());
    assert!(
        !fixture
            .controller
            .live()
            .routing
            .connections
            .contains_key(&connection),
        "undo must remove the successful connection, not a phantom failed edit"
    );
    assert!(fixture.controller.redo().unwrap());
    assert_eq!(
        serde_json::to_vec(fixture.controller.live()).unwrap(),
        success_bytes
    );
}

#[test]
fn migration_does_not_invent_channel_conversion_maps() {
    let mut store = InMemoryStore::new();
    store
        .save(V5_PROJECT_ID, ProjectRevision(V5_REVISION), V5_SNAPSHOT)
        .unwrap();
    let mut loaded = controller();
    loaded.load(&store).unwrap();

    assert!(
        !loaded.live().routing.connections.is_empty(),
        "the v5 migration fixture must produce its default routes"
    );
    assert!(
        loaded
            .live()
            .routing
            .connections
            .values()
            .all(|connection| connection.channel_map.is_none()),
        "migration must not fabricate identity/fold/swap conversion maps"
    );
}
