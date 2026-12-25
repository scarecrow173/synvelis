//! Exact one-level project depth capture, preserving preview refusals.
use super::*;
use synvelis_project::{
    MASTER_FADER_RAW,
    control::bake::{BakeApplyError, prepare_bake},
};

fn depth_fixture(
    kind: SourceKind,
) -> (
    ProjectController,
    BakePreviewIntent,
    ParameterTargetId,
    ModulationAssignmentId,
) {
    let mut c = controller(project());
    apply(
        &mut c,
        ProjectOp::AddParameterTarget {
            name: "dynamic depth".into(),
            owner: ControlOwner::Project,
            role: ParameterRole::Generic,
            time_scope: AutomationTimeScope::ProjectMusical,
            kind: ValueKind::Continuous,
            mapping: ParamMapping::Linear,
            capability: None,
            base: 0.25,
        },
    );
    let driver = c
        .live()
        .control
        .targets
        .values()
        .find(|t| t.name == "dynamic depth")
        .unwrap()
        .id;
    let source = install_source(&mut c, kind);
    let driver_assignment = assign(&mut c, driver, source, 0.5, true);
    let target = ParameterTargetId::new(MASTER_FADER_RAW);
    apply(&mut c, ProjectOp::SetParameterBase { target, value: 0.5 });
    let source = install_source(&mut c, SourceKind::Macro { value: 1.0 });
    apply(
        &mut c,
        ProjectOp::AddModulationAssignment {
            source,
            target,
            depth: 0.5,
            depth_source: Some(driver),
            polarity: Polarity::Bipolar,
            transform: Transform::Identity,
            enabled: true,
        },
    );
    let intent = BakePreviewIntent {
        project: c.live().project_id,
        revision: c.live_revision(),
        target,
        assignment: *c.live().control.assignments.keys().last().unwrap(),
        frames: span(2, 8),
        sample_rate: 48_000,
        max_points: 6,
    };
    (c, intent, driver, driver_assignment)
}

fn step() -> SourceKind {
    SourceKind::StepSeq {
        values: vec![0.0, 1.0],
        step: bp(1, 8192),
    }
}

fn independent_samples() -> Vec<(u64, u64)> {
    (2..8)
        .map(|frame| {
            let driver = if (frame * 8192 / 24_000) % 2 == 1 {
                0.75_f64
            } else {
                0.25_f64
            };
            (0.5_f64.to_bits(), (0.5 + 0.5 * driver).to_bits())
        })
        .collect()
}

#[test]
fn internal_strip_capture_uses_real_depth_and_accepts_a_retained_driver_bake() {
    let (mut c, mut intent, driver, driver_assignment) = depth_fixture(step());
    let original = c.live().clone();
    let expected = independent_samples();
    let preview = intent.preview(&c, || false).unwrap();
    assert_eq!(references_and_values(&preview), expected);
    assert_eq!(c.live(), &original);
    assert_eq!(
        intent.audition_uniform_hold_v1(&c, hold_preset(7), || false),
        Err(BakePreviewError::UnsupportedAssignment)
    );

    let driver_intent = BakePreviewIntent {
        target: driver,
        assignment: driver_assignment,
        frames: span(3, 6),
        max_points: 3,
        ..intent
    };
    let command = prepare_bake(driver_intent, &c, || false)
        .unwrap()
        .into_command(&c)
        .unwrap();
    c.apply(command).unwrap();
    intent.revision = c.live_revision();
    assert_eq!(
        references_and_values(&intent.preview(&c, || false).unwrap()),
        expected
    );
    let pre_target = c.live().clone();
    let command = prepare_bake(intent, &c, || false)
        .unwrap()
        .into_command(&c)
        .unwrap();
    c.apply(command).unwrap();
    assert_eq!(c.live_revision().0, intent.revision.0 + 1);
    assert_eq!(c.live().control, original.control);
    assert_eq!(
        c.live().baked_automation[&driver],
        pre_target.baked_automation[&driver]
    );
    assert_eq!(
        c.live().baked_automation[&intent.target]
            .region()
            .points
            .iter()
            .map(|point| point.value.to_bits())
            .collect::<Vec<_>>(),
        expected.iter().map(|(_, bits)| *bits).collect::<Vec<_>>()
    );
    let after = c.live().clone();
    assert!(c.undo().unwrap());
    assert_eq!(c.live(), &pre_target);
    assert!(c.redo().unwrap());
    assert_eq!(c.live(), &after);
}

#[test]
fn dynamic_depth_capture_preserves_cancel_budget_stale_and_forged_sample_admission() {
    let (mut c, intent, _, driver_assignment) = depth_fixture(step());
    let (foreign, _, _, _) = depth_fixture(step());
    let before = c.live().clone();
    let history: Vec<_> = c.history_states().cloned().collect();
    let watermark = c.snapshot_id_watermark();
    assert_eq!(
        prepare_bake(intent, &c, || false)
            .unwrap()
            .into_command(&foreign)
            .unwrap_err(),
        BakeApplyError::RetiredApproval
    );
    let mut polls = 0;
    assert_eq!(
        prepare_bake(intent, &c, || {
            polls += 1;
            polls == 3
        })
        .unwrap_err(),
        BakeApplyError::Preview(BakePreviewError::Cancelled)
    );
    assert_eq!(
        prepare_bake(
            BakePreviewIntent {
                max_points: 5,
                ..intent
            },
            &c,
            || false
        )
        .unwrap_err(),
        BakeApplyError::Preview(BakePreviewError::PointBudget {
            required: 6,
            limit: 5
        })
    );
    let prepared = prepare_bake(intent, &c, || false).unwrap();
    let mut forged = serde_json::to_value(prepared.baked()).unwrap();
    forged["region"]["points"][0]["value"] = serde_json::json!(0.125);
    assert!(
        c.apply(Command {
            expected_revision: intent.revision,
            op: ProjectOp::InstallBakedAutomation {
                target: intent.target,
                region: serde_json::from_value(forged).unwrap()
            },
        })
        .is_err()
    );
    assert_eq!(c.live(), &before);
    assert_eq!(c.history_states().cloned().collect::<Vec<_>>(), history);
    assert_eq!(c.snapshot_id_watermark(), watermark);

    apply(
        &mut c,
        ProjectOp::SetModulationAssignment {
            id: driver_assignment,
            depth: Some(0.25),
            enabled: None,
        },
    );
    let edited = c.live().clone();
    let revision = c.live_revision();
    assert!(matches!(
        intent.preview(&c, || false),
        Err(BakePreviewError::Project(Error::StaleRevision { .. }))
    ));
    assert_eq!(
        prepared.into_command(&c).unwrap_err(),
        BakeApplyError::RetiredApproval
    );
    assert_eq!(c.live(), &edited);
    assert_eq!(c.live_revision(), revision);
}

#[test]
fn exact_grid_rejects_the_driver_float_boundary_even_when_receiver_macro_is_exact() {
    for kind in [
        SourceKind::StepSeq {
            values: vec![0.0, 1.0],
            step: bp(1, 10),
        },
        SourceKind::Lfo {
            rate: bp(1, 10),
            shape: LfoShape::Square,
            bipolar: true,
        },
    ] {
        let (c, intent, _, _) = depth_fixture(kind);
        let intent = BakePreviewIntent {
            frames: span(7199, 7201),
            max_points: 2,
            ..intent
        };
        let before = c.live().clone();
        let history: Vec<_> = c.history_states().cloned().collect();
        // Exactly 3/10 beat; the receiver's constant Macro alone cannot reveal
        // a binary64 discontinuity error in the driver's contribution.
        let expected = BakePreviewError::StepPrecision {
            frame: SessionFrame::new(7200).unwrap(),
        };
        assert_eq!(intent.preview(&c, || false), Err(expected.clone()));
        assert_eq!(
            prepare_bake(intent, &c, || false).unwrap_err(),
            BakeApplyError::Preview(expected)
        );
        assert_eq!(c.live(), &before);
        assert_eq!(c.history_states().cloned().collect::<Vec<_>>(), history);
    }
}

fn dynamic_refused(c: &ProjectController, intent: BakePreviewIntent) {
    let intent = BakePreviewIntent {
        revision: c.live_revision(),
        ..intent
    };
    let before = c.live().clone();
    assert_eq!(
        intent.preview(c, || false),
        Err(BakePreviewError::UnsupportedAssignment)
    );
    assert_eq!(
        prepare_bake(intent, c, || false).unwrap_err(),
        BakeApplyError::Preview(BakePreviewError::UnsupportedAssignment)
    );
    assert_eq!(c.live(), &before);
}

#[test]
fn dynamic_strip_capture_does_not_extend_to_other_consumers_or_nested_input_or_raw_lanes() {
    let (mut c, intent, driver, _) = depth_fixture(step());
    let extra = install_source(&mut c, SourceKind::Macro { value: 0.125 });
    assign(&mut c, driver, extra, 0.25, true);
    dynamic_refused(&c, intent);
    assert!(c.undo().unwrap());

    apply(&mut c, ProjectOp::AddAutomationLane { target: driver });
    let lane = *c.live().control.lanes.keys().last().unwrap();
    apply(
        &mut c,
        ProjectOp::WriteAutomationRegion {
            lane,
            region: AutomationRegion {
                range: Range::try_new(bp(0, 1), bp(1, 1)).unwrap(),
                interpolation: Interpolation::Step,
                points: vec![AutomationPoint {
                    pos: bp(0, 1),
                    value: 0.0,
                }],
            },
            policy: ConflictPolicy::Reject,
        },
    );
    dynamic_refused(&c, intent);
    assert!(c.undo().unwrap());

    apply(
        &mut c,
        ProjectOp::AddParameterTarget {
            name: "other consumer".into(),
            owner: ControlOwner::Project,
            role: ParameterRole::Generic,
            time_scope: AutomationTimeScope::ProjectMusical,
            kind: ValueKind::Continuous,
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
        .find(|t| t.name == "other consumer")
        .unwrap()
        .id;
    let source = install_source(&mut c, SourceKind::Macro { value: 0.5 });
    apply(
        &mut c,
        ProjectOp::AddModulationAssignment {
            source,
            target: other,
            depth: 0.5,
            depth_source: Some(driver),
            polarity: Polarity::Bipolar,
            transform: Transform::Identity,
            enabled: true,
        },
    );
    dynamic_refused(&c, intent);
}

#[test]
fn strip_capture_keeps_nested_dynamic_driver_unsupported() {
    let (mut c, intent, driver, original_assignment) = depth_fixture(step());
    apply(
        &mut c,
        ProjectOp::RemoveModulationAssignment {
            id: original_assignment,
        },
    );
    apply(
        &mut c,
        ProjectOp::AddParameterTarget {
            name: "nested depth".into(),
            owner: ControlOwner::Project,
            role: ParameterRole::Generic,
            time_scope: AutomationTimeScope::ProjectMusical,
            kind: ValueKind::Continuous,
            mapping: ParamMapping::Linear,
            capability: None,
            base: 0.5,
        },
    );
    let nested = c
        .live()
        .control
        .targets
        .values()
        .find(|target| target.name == "nested depth")
        .unwrap()
        .id;
    let source = install_source(&mut c, step());
    apply(
        &mut c,
        ProjectOp::AddModulationAssignment {
            source,
            target: driver,
            depth: 0.5,
            depth_source: Some(nested),
            polarity: Polarity::Bipolar,
            transform: Transform::Identity,
            enabled: true,
        },
    );
    dynamic_refused(&c, intent);
}
