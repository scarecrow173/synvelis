//! Unconnected target kinds must not claim supported strip audio.

use synvelis_player::{
    lowering::EngineConfig,
    routing_lower::{SemanticLowerError, SemanticOutput, lower_semantic, lower_semantic_offline},
};
use synvelis_project::{
    AutomationTimeScope, BuildBudget, BuildMode, Command, ControlOwner, CounterIdGenerator,
    LOWERING_POLICY_VERSION, ParamMapping, ParameterRole, ParameterTargetId, Polarity, Project,
    ProjectController, ProjectId, ProjectOp, Range, RoutingBuildKey, RoutingFault,
    RuntimeClockEpochRef, RuntimeInstanceId, SessionFrame, SourceKind, Transform,
    control::bake::{BakePreviewIntent, prepare_bake},
    port_capability_generation, routing_fingerprint,
};

fn apply(c: &mut ProjectController, op: ProjectOp) {
    c.apply(Command {
        expected_revision: c.live_revision(),
        op,
    })
    .unwrap();
}

fn with_baked_generic() -> (ProjectController, ParameterTargetId) {
    let mut c = ProjectController::new(
        Project::new(ProjectId::new(31), "baked"),
        Box::new(CounterIdGenerator::new(1)),
    );
    apply(
        &mut c,
        ProjectOp::AddParameterTarget {
            name: "unconnected generic control".into(),
            owner: ControlOwner::Project,
            role: ParameterRole::Generic,
            time_scope: AutomationTimeScope::ProjectMusical,
            kind: synvelis_project::ValueKind::Continuous,
            mapping: ParamMapping::Linear,
            capability: None,
            base: 0.5,
        },
    );
    let target = c
        .live()
        .control
        .targets
        .values()
        .find(|target| target.owner == ControlOwner::Project)
        .unwrap()
        .id;
    apply(
        &mut c,
        ProjectOp::AddModulationSource {
            owner: ControlOwner::Project,
            kind: SourceKind::Macro { value: -0.5 },
        },
    );
    let source = *c.live().control.sources.keys().next_back().unwrap();
    apply(
        &mut c,
        ProjectOp::AddModulationAssignment {
            source,
            target,
            depth: 0.5,
            depth_source: None,
            polarity: Polarity::Bipolar,
            transform: Transform::Identity,
            enabled: true,
        },
    );
    let assignment = *c.live().control.assignments.keys().next_back().unwrap();
    let intent = BakePreviewIntent {
        project: c.live().project_id,
        revision: c.live_revision(),
        target,
        assignment,
        frames: Range::try_new(SessionFrame::ZERO, SessionFrame::new(3).unwrap()).unwrap(),
        sample_rate: 48_000,
        max_points: 3,
    };
    let command = prepare_bake(intent, &c, || false)
        .unwrap()
        .into_command(&c)
        .unwrap();
    c.apply(command).unwrap();
    (c, target)
}

fn assert_baked_refusal(c: &ProjectController, target: ParameterTargetId) {
    let p = c.live();
    let engine = EngineConfig {
        sample_rate: 48_000,
        channels: 2,
        block_frames: 64,
    };
    let mut key = RoutingBuildKey {
        project_id: p.project_id,
        project_revision: c.live_revision(),
        routing_fingerprint: routing_fingerprint(p),
        capability_generation: port_capability_generation(p),
        engine_config_generation: 1,
        source_format_generation: 1,
        lowering_policy_version: LOWERING_POLICY_VERSION,
        build_mode: BuildMode::Realtime,
        device_clock_epoch: RuntimeClockEpochRef(1),
        runtime_instance: RuntimeInstanceId(1),
    };
    let budget = BuildBudget {
        max_nodes: 64,
        max_connections: 128,
        max_frames: 64,
    };
    let blocked = lower_semantic(p, &|_| None, &engine, &key, 1, &budget).unwrap_err();
    assert_eq!(
        blocked,
        SemanticLowerError::BakedAutomationUnavailable { target }
    );
    assert_eq!(blocked.fault(), RoutingFault::UnsupportedFormatOrTimeMap);
    key.build_mode = BuildMode::Offline;
    let blocked = lower_semantic_offline(
        p,
        &|_| None,
        &engine,
        &key,
        1,
        &budget,
        SemanticOutput::default(),
    )
    .unwrap_err();
    assert_eq!(
        blocked,
        SemanticLowerError::BakedAutomationUnavailable { target }
    );
}

#[test]
fn authored_bake_refuses_unconnected_audio_in_both_build_modes() {
    let (c, target) = with_baked_generic();
    assert_baked_refusal(&c, target);
}

fn add_depth_consumer(
    c: &mut ProjectController,
    depth: ParameterTargetId,
    target: ParameterTargetId,
    kind: SourceKind,
) -> synvelis_project::ModulationAssignmentId {
    apply(
        c,
        ProjectOp::AddModulationSource {
            owner: ControlOwner::Project,
            kind,
        },
    );
    let source = *c.live().control.sources.keys().next_back().unwrap();
    apply(
        c,
        ProjectOp::AddModulationAssignment {
            source,
            target,
            depth: 0.5,
            depth_source: Some(depth),
            polarity: Polarity::Bipolar,
            transform: Transform::Identity,
            enabled: true,
        },
    );
    *c.live().control.assignments.keys().next_back().unwrap()
}

#[test]
fn baked_depth_refuses_disabled_consumer_and_any_unknown_enabled_consumer() {
    let (mut c, driver) = with_baked_generic();
    let fader = ParameterTargetId::new(synvelis_project::MASTER_FADER_RAW);
    let consumer = add_depth_consumer(&mut c, driver, fader, SourceKind::Macro { value: 1.0 });
    // Direct pre-fader lowering is deliberately still a narrower
    // certification; ordinary exact audio is tested in both real paths.
    let project = c.live();
    let key = RoutingBuildKey {
        project_id: project.project_id,
        project_revision: c.live_revision(),
        routing_fingerprint: routing_fingerprint(project),
        capability_generation: port_capability_generation(project),
        engine_config_generation: 1,
        source_format_generation: 1,
        lowering_policy_version: LOWERING_POLICY_VERSION,
        build_mode: BuildMode::Offline,
        device_clock_epoch: RuntimeClockEpochRef(1),
        runtime_instance: RuntimeInstanceId(1),
    };
    let engine = EngineConfig {
        sample_rate: 48_000,
        channels: 2,
        block_frames: 64,
    };
    let budget = BuildBudget {
        max_nodes: 64,
        max_connections: 128,
        max_frames: 64,
    };
    let result = synvelis_player::routing_lower::lower_track_pre_fader(
        project,
        synvelis_project::TrackId::new(1),
        &|_| None,
        &engine,
        &key,
        1,
        &budget,
    );
    assert!(
        matches!(result, Err(synvelis_player::routing_lower::TrackPreFaderError::Graph(
        SemanticLowerError::BakedAutomationUnavailable { target }
    )) if target == driver)
    );

    apply(
        &mut c,
        ProjectOp::SetModulationAssignment {
            id: consumer,
            depth: None,
            enabled: Some(false),
        },
    );
    assert_baked_refusal(&c, driver);
    assert!(c.undo().unwrap());

    // A single usable route cannot hide another enabled ambiguous consumer.
    add_depth_consumer(
        &mut c,
        driver,
        fader,
        SourceKind::Lfo {
            rate: synvelis_project::BeatPoint::new(1, 512).unwrap(),
            shape: synvelis_project::LfoShape::Sine,
            bipolar: false,
        },
    );
    assert_baked_refusal(&c, driver);
    assert!(c.undo().unwrap());

    apply(
        &mut c,
        ProjectOp::AddParameterTarget {
            name: "unconnected downstream generic".into(),
            owner: ControlOwner::Project,
            role: ParameterRole::Generic,
            time_scope: AutomationTimeScope::ProjectMusical,
            kind: synvelis_project::ValueKind::Continuous,
            mapping: ParamMapping::Linear,
            capability: None,
            base: 0.25,
        },
    );
    let other = c
        .live()
        .control
        .targets
        .values()
        .find(|t| t.name == "unconnected downstream generic")
        .unwrap()
        .id;
    add_depth_consumer(&mut c, driver, other, SourceKind::Macro { value: 1.0 });
    assert_baked_refusal(&c, driver);
}
