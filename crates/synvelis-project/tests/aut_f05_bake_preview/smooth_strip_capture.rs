//! Same-grid smooth direct-strip Bake — exact prepared values, not interpolation.
use super::*;
use ruviform_media_core::{MediaTime, TimeBase};
use synvelis_project::{
    ControlGraph, ControlPosition, MASTER_FADER_RAW,
    control::bake::{BakeApplyError, prepare_bake},
};

fn smooth_fixture(
    shape: LfoShape,
    bipolar: bool,
) -> (ProjectController, BakePreviewIntent, ModulationSourceId) {
    let mut c = controller(project());
    let target = ParameterTargetId::new(MASTER_FADER_RAW);
    apply(&mut c, ProjectOp::SetParameterBase { target, value: 0.5 });
    let source = install_source(
        &mut c,
        SourceKind::Lfo {
            rate: bp(2, 375),
            shape,
            bipolar,
        },
    ); // At 120 BPM, 48 kHz: exactly 128 samples per cycle.
    let assignment = assign(&mut c, target, source, 0.25, true);
    let intent = BakePreviewIntent {
        project: c.live().project_id,
        revision: c.live_revision(),
        target,
        assignment,
        frames: span(0, 129),
        sample_rate: 48_000,
        max_points: 129,
    };
    (c, intent, source)
}

#[allow(clippy::cast_possible_truncation)] // Independent product f32 sample-domain comparison.
fn expected(frame: i64, shape: LfoShape, bipolar: bool) -> f32 {
    let phase = f64::from(u32::try_from(frame.rem_euclid(128)).unwrap()) / 128.0;
    let raw = match shape {
        LfoShape::Sine => (std::f64::consts::TAU * phase).sin(),
        LfoShape::Triangle => 4.0 * (phase - (phase + 0.5).floor()).abs() - 1.0,
        LfoShape::Square => panic!("not a smooth source"),
    };
    let value = if bipolar { raw } else { raw.midpoint(1.0) };
    (0.5 + 0.25 * value) as f32
}

#[test]
#[allow(clippy::cast_possible_truncation)] // Match the actual f32 strip gain domain, independently from proof bits.
fn smooth_direct_fader_preview_matches_prepared_bits_and_integer_phase_oracle() {
    for (shape, bipolar) in [(LfoShape::Sine, false), (LfoShape::Triangle, true)] {
        let (mut c, intent, _) = smooth_fixture(shape, bipolar);
        let before = c.live().clone();
        let preview = intent.preview(&c, || false).unwrap();
        let plan = ControlGraph::compile(c.live()).unwrap();
        let target = plan.bind_project_musical(intent.target).unwrap();
        let mut scratch = plan.scratch();
        let time_base = TimeBase::new(1, 48_000).unwrap();
        for sample in preview.samples() {
            let pos =
                ControlPosition::at(sample.beat, MediaTime::new(sample.frame.value(), time_base));
            let evaluated = plan
                .eval_bound_musical_rt_at(target, pos, &mut scratch)
                .unwrap();
            assert_eq!(evaluated.to_bits(), sample.host_normalized.to_bits());
            assert_eq!(
                (sample.host_normalized as f32).to_bits(),
                expected(sample.frame.value(), shape, bipolar).to_bits()
            );
        }
        assert_ne!(
            preview.samples()[0].host_normalized.to_bits(),
            preview.samples()[32].host_normalized.to_bits()
        );
        assert_eq!(
            (preview.samples()[0].host_normalized as f32).to_bits(),
            (preview.samples()[128].host_normalized as f32).to_bits()
        );
        assert_eq!(
            intent.audition_uniform_hold_v1(&c, hold_preset(0), || false),
            Err(BakePreviewError::UnsupportedSource)
        );
        assert_eq!(
            prepare_bake(intent, &c, || true).unwrap_err(),
            BakeApplyError::Preview(BakePreviewError::Cancelled)
        );
        assert_eq!(
            prepare_bake(
                BakePreviewIntent {
                    max_points: 128,
                    ..intent
                },
                &c,
                || false
            )
            .unwrap_err(),
            BakeApplyError::Preview(BakePreviewError::PointBudget {
                required: 129,
                limit: 128
            })
        );
        assert_eq!(c.live(), &before);
        let prepared = prepare_bake(intent, &c, || false).unwrap();
        let forged = {
            let mut value = serde_json::to_value(prepared.baked()).unwrap();
            value["region"]["points"][0]["value"] = serde_json::json!(0.125);
            serde_json::from_value(value).unwrap()
        };
        assert!(
            c.apply(Command {
                expected_revision: intent.revision,
                op: ProjectOp::InstallBakedAutomation {
                    target: intent.target,
                    region: forged
                }
            })
            .is_err()
        );
        assert_eq!(c.live(), &before);
        let cmd = prepared.into_command(&c).unwrap();
        c.apply(cmd).unwrap();
        assert_eq!(c.live_revision().0, intent.revision.0 + 1);
        assert_eq!(c.live().control, before.control);
        let points = &c.live().baked_automation[&intent.target].region().points;
        assert_eq!(points.len(), 129);
        assert_eq!(
            points.iter().map(|p| p.value.to_bits()).collect::<Vec<_>>(),
            preview
                .samples()
                .iter()
                .map(|p| p.host_normalized.to_bits())
                .collect::<Vec<_>>()
        );
    }
}

#[test]
fn smooth_strip_capture_does_not_extend_to_depth_or_legacy_generic_target() {
    let (mut c, mut intent, source) = smooth_fixture(LfoShape::Sine, false);
    apply(
        &mut c,
        ProjectOp::RemoveModulationAssignment {
            id: intent.assignment,
        },
    );
    apply(
        &mut c,
        ProjectOp::AddParameterTarget {
            name: "smooth depth".into(),
            owner: ControlOwner::Project,
            role: ParameterRole::Generic,
            time_scope: AutomationTimeScope::ProjectMusical,
            kind: ValueKind::Continuous,
            mapping: ParamMapping::Linear,
            capability: None,
            base: 0.5,
        },
    );
    let driver = c
        .live()
        .control
        .targets
        .values()
        .find(|t| t.name == "smooth depth")
        .unwrap()
        .id;
    apply(
        &mut c,
        ProjectOp::AddModulationAssignment {
            source,
            target: intent.target,
            depth: 0.25,
            depth_source: Some(driver),
            polarity: Polarity::Bipolar,
            transform: Transform::Identity,
            enabled: true,
        },
    );
    intent.assignment = *c.live().control.assignments.keys().last().unwrap();
    intent.revision = c.live_revision();
    let before = c.live().clone();
    assert_eq!(
        intent.preview(&c, || false),
        Err(BakePreviewError::UnsupportedSource)
    );
    assert_eq!(c.live(), &before);

    let (other, generic) = fixture(
        project(),
        SourceKind::Lfo {
            rate: bp(2, 375),
            shape: LfoShape::Triangle,
            bipolar: true,
        },
        0.5,
        0.25,
    );
    assert_eq!(
        generic.preview(&other, || false),
        Err(BakePreviewError::UnsupportedSource)
    );
}
