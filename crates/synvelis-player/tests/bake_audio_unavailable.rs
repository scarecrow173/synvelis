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

#[test]
fn authored_bake_refuses_unconnected_audio_in_both_build_modes() {
    let (c, target) = with_baked_generic();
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
