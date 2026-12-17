//! AUT-F05 (#139): use the public project controller, no edit or RT claims.

use synvelis_project::{
    AutomationPoint, AutomationRegion, AutomationTimeScope, BeatPoint, Command, ConflictPolicy,
    ControlOwner, CounterIdGenerator, Error, Interpolation, LfoShape, ModulationAssignmentId,
    ModulationSourceId, ParamMapping, ParameterRole, ParameterTargetId, Polarity, Project,
    ProjectController, ProjectId, ProjectOp, Range, SessionFrame, SessionRange, SourceKind,
    TempoEventDto, Transform, ValueKind,
    control::bake::{BakePreviewError, BakePreviewIntent, MAX_BAKE_PREVIEW_POINTS},
    is_issuable_raw,
};

fn apply(controller: &mut ProjectController, op: ProjectOp) {
    controller
        .apply(Command {
            expected_revision: controller.live_revision(),
            op,
        })
        .unwrap();
}

fn install_source(controller: &mut ProjectController, kind: SourceKind) -> ModulationSourceId {
    apply(
        controller,
        ProjectOp::AddModulationSource {
            owner: ControlOwner::Project,
            kind,
        },
    );
    *controller.live().control.sources.keys().last().unwrap()
}

fn assign(
    controller: &mut ProjectController,
    target: ParameterTargetId,
    source: ModulationSourceId,
    depth: f64,
    enabled: bool,
) -> ModulationAssignmentId {
    apply(
        controller,
        ProjectOp::AddModulationAssignment {
            source,
            target,
            depth,
            depth_source: None,
            polarity: Polarity::Bipolar,
            transform: Transform::Identity,
            enabled,
        },
    );
    *controller.live().control.assignments.keys().last().unwrap()
}

fn controller(project: Project) -> ProjectController {
    ProjectController::new(project, Box::new(CounterIdGenerator::new(1)))
}

fn fixture(
    project: Project,
    kind: SourceKind,
    base: f64,
    depth: f64,
) -> (ProjectController, BakePreviewIntent) {
    let mut c = controller(project);
    apply(
        &mut c,
        ProjectOp::AddParameterTarget {
            name: "bake fixture".into(),
            owner: ControlOwner::Project,
            role: ParameterRole::Generic,
            time_scope: AutomationTimeScope::ProjectMusical,
            kind: ValueKind::Continuous,
            mapping: ParamMapping::Linear,
            capability: None,
            base,
        },
    );
    let target = *c
        .live()
        .control
        .targets
        .keys()
        .rfind(|id| is_issuable_raw(id.raw()))
        .unwrap();
    let source = install_source(&mut c, kind);
    let assignment = assign(&mut c, target, source, depth, true);
    let intent = BakePreviewIntent {
        project: c.live().project_id,
        revision: c.live_revision(),
        target,
        assignment,
        frames: span(0, 4),
        sample_rate: 48_000,
        max_points: 4,
    };
    (c, intent)
}

fn project() -> Project {
    Project::new(ProjectId::new(1), "AUT-F05 preview")
}

fn span(start: i64, end: i64) -> SessionRange {
    Range::try_new(
        SessionFrame::new(start).unwrap(),
        SessionFrame::new(end).unwrap(),
    )
    .unwrap()
}

fn bp(num: i64, den: u32) -> BeatPoint {
    BeatPoint::new(num, den).unwrap()
}

fn references_and_values(
    preview: &synvelis_project::control::bake::BakePreview,
) -> Vec<(u64, u64)> {
    preview
        .samples()
        .iter()
        .map(|point| (point.reference.to_bits(), point.host_normalized.to_bits()))
        .collect()
}

#[test]
fn bake_macro_uses_existing_reference_base_and_automation_without_writing() {
    let (mut c, mut intent) = fixture(project(), SourceKind::Macro { value: 0.25 }, 0.25, 0.5);
    apply(
        &mut c,
        ProjectOp::AddAutomationLane {
            target: intent.target,
        },
    );
    let lane = *c.live().control.lanes.keys().last().unwrap();
    apply(
        &mut c,
        ProjectOp::WriteAutomationRegion {
            lane,
            // At 120 BPM and 48 kHz, frame 1 maps exactly to 1/24000 beat.
            region: AutomationRegion {
                range: Range::try_new(bp(1, 24_000), bp(1, 12_000)).unwrap(),
                interpolation: Interpolation::Step,
                points: vec![AutomationPoint {
                    pos: bp(1, 24_000),
                    value: 0.5,
                }],
            },
            policy: ConflictPolicy::Reject,
        },
    );
    intent.revision = c.live_revision();
    let live = c.live().clone();
    let history: Vec<_> = c.history_states().cloned().collect();
    let id_watermark = c.snapshot_id_watermark();
    let preview = intent.preview(&c, || false).unwrap();
    assert_eq!(*preview.intent(), intent);
    assert_eq!(
        references_and_values(&preview),
        [
            (0.25f64.to_bits(), 0.375f64.to_bits()),
            (0.5f64.to_bits(), 0.625f64.to_bits()),
            (0.5f64.to_bits(), 0.625f64.to_bits()),
            (0.5f64.to_bits(), 0.625f64.to_bits()),
        ],
    );
    assert_eq!(
        preview
            .samples()
            .iter()
            .map(|sample| (sample.frame.value(), sample.beat))
            .collect::<Vec<_>>(),
        [
            (0, bp(0, 1)),
            (1, bp(1, 24_000)),
            (2, bp(1, 12_000)),
            (3, bp(1, 8_000))
        ],
    );
    assert_eq!(intent.preview(&c, || false).unwrap(), preview);
    assert_eq!(c.live(), &live);
    assert_eq!(c.live_revision(), intent.revision);
    assert_eq!(c.history_states().cloned().collect::<Vec<_>>(), history);
    assert_eq!(c.snapshot_id_watermark(), id_watermark);
}

#[test]
fn bake_step_has_half_open_edges_without_smoothing() {
    let kind = SourceKind::StepSeq {
        values: vec![0.0, 1.0],
        step: bp(1, 12_000),
    };
    let (c, intent) = fixture(project(), kind, 0.0, 1.0);
    let preview = intent.preview(&c, || false).unwrap();
    let shape: Vec<_> = preview
        .samples()
        .iter()
        .map(|sample| sample.host_normalized.to_bits())
        .collect();
    assert_eq!(shape, [0.0f64, 0.0, 1.0, 1.0].map(f64::to_bits));
    let continuation = BakePreviewIntent {
        frames: span(4, 5),
        ..intent
    };
    assert_eq!(
        references_and_values(&continuation.preview(&c, || false).unwrap()),
        [(0.0f64.to_bits(), 0.0f64.to_bits())],
    );
}

#[test]
fn bake_step_declines_a_canonical_float_boundary_mismatch() {
    let kind = SourceKind::StepSeq {
        values: vec![0.0, 1.0],
        step: bp(1, 10),
    };
    let (c, intent) = fixture(project(), kind, 0.0, 1.0);
    let intent = BakePreviewIntent {
        frames: span(7199, 7201),
        ..intent
    };
    // Frame 7200 is exactly 3/10 beat; in binary64 floor(0.3/0.1) is 2,
    // but the exact index is 3. No smoothed or truncated preview is returned.
    assert_eq!(
        intent.preview(&c, || false),
        Err(BakePreviewError::StepPrecision {
            frame: SessionFrame::new(7200).unwrap(),
        }),
    );
}

#[test]
fn bake_samples_the_pinned_session_grid_across_a_tempo_change() {
    let mut p = project();
    p.tempo_map.tempo_events.push(TempoEventDto {
        tick: 960,
        bpm_milli: 60_000,
    });
    let (c, intent) = fixture(p, SourceKind::Macro { value: 0.5 }, 0.0, 1.0);
    let intent = BakePreviewIntent {
        frames: span(23_999, 24_002),
        ..intent
    };
    assert_eq!(
        intent
            .preview(&c, || false)
            .unwrap()
            .samples()
            .iter()
            .map(|sample| sample.beat)
            .collect::<Vec<_>>(),
        [bp(23_999, 24_000), bp(1, 1), bp(48_001, 48_000)],
    );
    // Identical rate-independent beat instants on a 96 kHz frame grid.
    let double_rate = BakePreviewIntent {
        frames: span(48_000, 48_003),
        sample_rate: 96_000,
        ..intent
    };
    assert_eq!(
        double_rate.preview(&c, || false).unwrap().samples()[2].beat,
        bp(48_001, 48_000),
    );
}

#[test]
fn bake_rejects_stale_wrong_project_budget_and_cancel_without_partial_results() {
    let (mut c, intent) = fixture(project(), SourceKind::Macro { value: 0.25 }, 0.25, 0.5);
    let live = c.live().clone();
    let history: Vec<_> = c.history_states().cloned().collect();
    let id_watermark = c.snapshot_id_watermark();
    let wrong_project = BakePreviewIntent {
        project: ProjectId::new(2),
        ..intent
    };
    assert_eq!(
        wrong_project.preview(&c, || false),
        Err(BakePreviewError::WrongProject)
    );
    let empty = BakePreviewIntent {
        frames: span(2, 2),
        ..intent
    };
    assert_eq!(
        empty.preview(&c, || false),
        Err(BakePreviewError::EmptyRange)
    );
    let budget = BakePreviewIntent {
        max_points: 3,
        ..intent
    };
    assert_eq!(
        budget.preview(&c, || panic!("reject before evaluating")),
        Err(BakePreviewError::PointBudget {
            required: 4,
            limit: 3
        }),
    );
    let large = BakePreviewIntent {
        frames: span(0, i64::MAX),
        max_points: usize::MAX,
        ..intent
    };
    assert_eq!(
        large.preview(&c, || panic!("reject before evaluating")),
        Err(BakePreviewError::PointBudget {
            required: u64::try_from(i64::MAX).unwrap(),
            limit: MAX_BAKE_PREVIEW_POINTS
        }),
    );
    let invalid_rate = BakePreviewIntent {
        sample_rate: 0,
        ..intent
    };
    assert!(matches!(
        invalid_rate.preview(&c, || false),
        Err(BakePreviewError::Project(Error::Validation(_)))
    ));
    let mut polls = 0;
    assert_eq!(
        intent.preview(&c, || {
            polls += 1;
            polls == 3
        }),
        Err(BakePreviewError::Cancelled),
    );
    assert_eq!(polls, 3);
    assert_eq!(c.live(), &live);
    assert_eq!(c.history_states().cloned().collect::<Vec<_>>(), history);
    assert_eq!(c.snapshot_id_watermark(), id_watermark);
    assert_eq!(c.live_revision(), intent.revision);
    apply(
        &mut c,
        ProjectOp::SetModulationAssignment {
            id: intent.assignment,
            depth: Some(0.75),
            enabled: None,
        },
    );
    // Undo recovers the exact content but advances the revision; old preview must still fail.
    assert!(c.undo().unwrap());
    assert_eq!(c.live(), &live);
    assert_eq!(
        intent.preview(&c, || false),
        Err(BakePreviewError::Project(Error::StaleRevision {
            expected: intent.revision.0,
            actual: c.live_revision().0,
        })),
    );
}

#[test]
fn bake_never_silently_drops_other_enabled_assignments() {
    let (mut c, mut intent) = fixture(project(), SourceKind::Macro { value: 0.25 }, 0.25, 0.5);
    let source = install_source(&mut c, SourceKind::Macro { value: 1.0 });
    let extra = assign(&mut c, intent.target, source, 0.5, false);
    intent.revision = c.live_revision();
    assert_eq!(
        references_and_values(&intent.preview(&c, || false).unwrap()),
        [(0.25f64.to_bits(), 0.375f64.to_bits()); 4],
    );
    apply(
        &mut c,
        ProjectOp::SetModulationAssignment {
            id: extra,
            depth: None,
            enabled: Some(true),
        },
    );
    intent.revision = c.live_revision();
    assert_eq!(
        intent.preview(&c, || false),
        Err(BakePreviewError::UnsupportedAssignment),
    );
}

#[test]
fn bake_declines_unsupported_sources_and_wrong_target_instead_of_falling_back() {
    let (c, intent) = fixture(
        project(),
        SourceKind::Lfo {
            rate: bp(1, 1),
            shape: LfoShape::Square,
            bipolar: true,
        },
        0.25,
        0.5,
    );
    assert_eq!(
        intent.preview(&c, || false),
        Err(BakePreviewError::UnsupportedSource)
    );
    let master = synvelis_project::ParameterTargetId::new(synvelis_project::MASTER_FADER_RAW);
    let unsupported = BakePreviewIntent {
        target: master,
        ..intent
    };
    // Invalid assignment scope must not quietly produce the master reference.
    assert_eq!(
        unsupported.preview(&c, || false),
        Err(BakePreviewError::UnsupportedAssignment)
    );
}

fn hold_preset(seed: u64) -> synvelis_project::control::bake::UniformHoldPresetV1 {
    synvelis_project::control::bake::UniformHoldPresetV1 {
        seed,
        hold_frames: std::num::NonZeroU64::new(7).unwrap(),
    }
}

#[test]
fn hold_audition_uses_absolute_frames_across_partitions_and_distinct_seeds() {
    let (c, intent) = fixture(project(), SourceKind::Macro { value: 0.75 }, 0.0, 1.0);
    let intent = BakePreviewIntent {
        frames: span(5, 9),
        ..intent
    };
    let recipe = hold_preset(0);
    let preview = intent
        .audition_uniform_hold_v1(&c, recipe, || false)
        .unwrap();
    let samples = preview.samples();
    assert_eq!(preview.preset(), recipe);
    assert_eq!(preview.intent(), &intent);
    let bits: Vec<_> = samples
        .iter()
        .map(|s| s.host_normalized.to_bits())
        .collect();
    // Independent V1 bit vectors: shared stream, epoch zero, cells 0 and 1.
    let cell0 = 0x3fd4_50b3_9b93_839e;
    let cell1 = 0x3fd3_56f9_4c0a_ce30;
    assert_eq!(bits, [cell0, cell0, cell1, cell1]);
    // Request the second half first: neither seek nor chunk order is a reset.
    for (a, b, expected) in [(7, 9, &samples[2..]), (5, 7, &samples[..2])] {
        let intent = BakePreviewIntent {
            frames: span(a, b),
            ..intent
        };
        assert_eq!(
            intent
                .audition_uniform_hold_v1(&c, recipe, || false)
                .unwrap()
                .samples(),
            expected
        );
    }
    assert_eq!(
        intent
            .audition_uniform_hold_v1(&c, hold_preset(1), || false)
            .unwrap()
            .samples()[0]
            .host_normalized
            .to_bits(),
        0x3fd1_66bc_de79_72c0
    );
    let rate = BakePreviewIntent {
        sample_rate: 96_000,
        ..intent
    };
    let other_grid = rate.audition_uniform_hold_v1(&c, recipe, || false).unwrap();
    assert_ne!(other_grid.samples()[0].beat, samples[0].beat);
    assert_eq!(other_grid.samples()[0].host_normalized.to_bits(), cell0);
}

#[test]
fn hold_audition_replaces_only_the_candidate_signal_without_editing() {
    let (mut c, mut intent) = fixture(project(), SourceKind::Macro { value: -0.5 }, 0.25, 0.5);
    apply(
        &mut c,
        ProjectOp::AddAutomationLane {
            target: intent.target,
        },
    );
    let lane = *c.live().control.lanes.keys().last().unwrap();
    apply(
        &mut c,
        ProjectOp::WriteAutomationRegion {
            lane,
            region: AutomationRegion {
                range: Range::try_new(bp(1, 24_000), bp(1, 12_000)).unwrap(),
                interpolation: Interpolation::Step,
                points: vec![AutomationPoint {
                    pos: bp(1, 24_000),
                    value: 1.0,
                }],
            },
            policy: ConflictPolicy::Reject,
        },
    );
    intent.revision = c.live_revision();
    let live = c.live().clone();
    let history: Vec<_> = c.history_states().cloned().collect();
    let ids = c.snapshot_id_watermark();
    let before = intent.preview(&c, || false).unwrap();
    let candidate = intent
        .audition_uniform_hold_v1(&c, hold_preset(0), || false)
        .unwrap();
    let raw = f64::from_bits(0x3fd4_50b3_9b93_839e);
    for (i, sample) in candidate.samples().iter().enumerate() {
        let reference = if i == 0 { 0.25_f64 } else { 1.0_f64 };
        assert_eq!(sample.reference.to_bits(), reference.to_bits());
        assert_eq!(
            sample.host_normalized.to_bits(),
            (reference + 0.5 * raw).min(1.0).to_bits()
        );
    }
    assert_ne!(before.samples(), candidate.samples());
    assert_eq!(intent.preview(&c, || false).unwrap(), before);
    assert_eq!(c.live(), &live);
    assert_eq!(c.history_states().cloned().collect::<Vec<_>>(), history);
    assert_eq!(c.snapshot_id_watermark(), ids);
}

#[test]
fn hold_audition_returns_no_series_for_cancelled_disabled_or_stale_intents() {
    let (mut c, mut intent) = fixture(project(), SourceKind::Macro { value: 0.0 }, 0.0, 1.0);
    let mut polls = 0;
    assert_eq!(
        intent.audition_uniform_hold_v1(&c, hold_preset(0), || {
            polls += 1;
            polls == 3
        }),
        Err(BakePreviewError::Cancelled)
    );
    apply(
        &mut c,
        ProjectOp::SetModulationAssignment {
            id: intent.assignment,
            depth: None,
            enabled: Some(false),
        },
    );
    assert!(matches!(
        intent.audition_uniform_hold_v1(&c, hold_preset(0), || false),
        Err(BakePreviewError::Project(Error::StaleRevision { .. }))
    ));
    intent.revision = c.live_revision();
    assert_eq!(
        intent.audition_uniform_hold_v1(&c, hold_preset(0), || false),
        Err(BakePreviewError::UnsupportedAssignment)
    );
}
