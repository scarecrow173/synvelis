//! AUT-F05 (#139): use the public project controller, no edit or RT claims.

use synvelis_project::{
    AutomationPoint, AutomationRegion, AutomationTimeScope, BeatPoint, ClipExtent, ClipId,
    ClipPlacement, ClipPlayback, Command, ConflictPolicy, ControlOwner, CounterIdGenerator, Error,
    Interpolation, LfoShape, ModulationAssignmentId, ModulationSourceId, MusicalDuration,
    MusicalTick, ParamMapping, ParameterRole, ParameterTargetId, PlaybackMapping, Polarity,
    Project, ProjectController, ProjectId, ProjectOp, Range, SessionFrame, SessionRange,
    SourceFrame, SourceKind, SourceRange, TempoEventDto, TimeAnchor, Transform, ValueKind,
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

fn local_fixture(
    note_scope: bool,
    kind: SourceKind,
) -> (ProjectController, ClipId, BakePreviewIntent) {
    let mut c = controller(project());
    let ppqn = i64::from(c.live().ppqn.0);
    // Clip starts 1/4 beat into the project, and is 1/2 beat long.
    assert_eq!(ppqn % 4, 0);
    apply(
        &mut c,
        ProjectOp::AddTrack {
            name: "local".into(),
        },
    );
    let track_id = *c.live().tracks.keys().next_back().unwrap();
    apply(&mut c, ProjectOp::AddLane { track_id });
    let lane_id = *c.live().lanes.keys().next_back().unwrap();
    apply(
        &mut c,
        ProjectOp::RegisterAsset {
            digest: "local".into(),
        },
    );
    let asset_id = *c.live().assets.keys().next_back().unwrap();
    apply(
        &mut c,
        ProjectOp::RegisterSource {
            asset_id,
            content_digest: "local".into(),
        },
    );
    let source_id = *c.live().sources.keys().next_back().unwrap();
    apply(
        &mut c,
        ProjectOp::AddClip {
            lane_id,
            source_id,
            placement: ClipPlacement {
                anchor: TimeAnchor::Musical(MusicalTick::new(ppqn / 4)),
                extent: ClipExtent::Musical(MusicalDuration::new(ppqn / 2).unwrap()),
            },
            playback: ClipPlayback {
                source_region: SourceRange::try_new(
                    SourceFrame::ZERO,
                    SourceFrame::new(1_000_000).unwrap(),
                )
                .unwrap(),
                mapping: PlaybackMapping::Natural,
            },
        },
    );
    let clip = *c.live().clips.keys().next_back().unwrap();
    let (owner, time_scope) = if note_scope {
        // A note's origin differs from the clip origin and the project origin.
        apply(
            &mut c,
            ProjectOp::AddNote {
                clip,
                key: 60,
                start: bp(1, 16),
                len: bp(3, 8),
            },
        );
        (
            ControlOwner::Note(*c.live().notes.keys().next_back().unwrap()),
            AutomationTimeScope::NoteLocal,
        )
    } else {
        (ControlOwner::Clip(clip), AutomationTimeScope::ClipLocal)
    };
    apply(
        &mut c,
        ProjectOp::AddParameterTarget {
            name: "local preview".into(),
            owner,
            role: ParameterRole::Generic,
            time_scope,
            kind: ValueKind::Continuous,
            mapping: ParamMapping::Linear,
            capability: None,
            base: 0.125,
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
    let assignment = assign(&mut c, target, source, 0.5, true);
    let intent = BakePreviewIntent {
        project: c.live().project_id,
        revision: c.live_revision(),
        target,
        assignment,
        frames: span(6_000, 6_004),
        sample_rate: 48_000,
        max_points: 4,
    };
    (c, clip, intent)
}

fn reject_crossing_local_boundary(
    c: &ProjectController,
    intent: BakePreviewIntent,
    start: i64,
    end: i64,
) {
    for window in [span(start - 1, start + 1), span(end - 1, end + 1)] {
        assert!(matches!(
            BakePreviewIntent {
                frames: window,
                ..intent
            }
            .preview(c, || false),
            Err(BakePreviewError::Project(Error::ScopeUnavailable { .. }))
        ));
    }
    // The owner is valid at its left boundary and at the last included frame.
    for frame in [start, end - 1] {
        assert_eq!(
            BakePreviewIntent {
                frames: span(frame, frame + 1),
                ..intent
            }
            .preview(c, || false)
            .unwrap()
            .samples()
            .len(),
            1
        );
    }
}

#[test]
fn clip_local_step_bake_keeps_reference_and_exact_grid_when_the_clip_moves() {
    let (mut c, clip, mut intent) = local_fixture(
        false,
        SourceKind::StepSeq {
            values: vec![0.0, 1.0],
            step: bp(3, 16),
        },
    );
    apply(
        &mut c,
        ProjectOp::AddAutomationLane {
            target: intent.target,
        },
    );
    let lane = *c.live().control.lanes.keys().next_back().unwrap();
    apply(
        &mut c,
        ProjectOp::WriteAutomationRegion {
            lane,
            region: AutomationRegion {
                range: Range::try_new(bp(3, 16), bp(1, 4)).unwrap(),
                interpolation: Interpolation::Step,
                points: vec![AutomationPoint {
                    pos: bp(3, 16),
                    value: 0.25,
                }],
            },
            policy: ConflictPolicy::Reject,
        },
    );
    intent.revision = c.live_revision();
    // At 120 BPM/48 kHz one beat = 24,000 frames. The first step
    // occurs 4,500 frames after the clip starts at frame 6,000,
    // not on the project-global step at 9,000.
    let expected = [
        (0.125_f64, 0.125_f64),
        (0.125, 0.125),
        (0.25, 0.75),
        (0.25, 0.75),
    ]
    .map(|(r, h)| (r.to_bits(), h.to_bits()));
    let check = |c: &ProjectController, intent: BakePreviewIntent, offset: i64| {
        let before = c.live().clone();
        let history = c.history_states().cloned().collect::<Vec<_>>();
        let ids = c.snapshot_id_watermark();
        let start = 10_498 + offset;
        let intent = BakePreviewIntent {
            frames: span(start, start + 4),
            ..intent
        };
        let whole = intent.preview(c, || false).unwrap();
        assert_eq!(references_and_values(&whole), expected);
        assert_eq!(
            whole
                .samples()
                .iter()
                .map(|sample| (sample.frame.value(), sample.beat))
                .collect::<Vec<_>>(),
            (start..start + 4)
                .map(|frame| (frame, bp(frame, 24_000)))
                .collect::<Vec<_>>()
        );
        let first = BakePreviewIntent {
            frames: span(start, start + 2),
            ..intent
        }
        .preview(c, || false)
        .unwrap();
        let last = BakePreviewIntent {
            frames: span(start + 2, start + 4),
            ..intent
        }
        .preview(c, || false)
        .unwrap();
        assert_eq!([first.samples(), last.samples()].concat(), whole.samples());
        reject_crossing_local_boundary(c, intent, 6_000 + offset, 18_000 + offset);
        assert_eq!(c.live(), &before);
        assert_eq!(c.live_revision(), intent.revision);
        assert_eq!(c.history_states().cloned().collect::<Vec<_>>(), history);
        assert_eq!(c.snapshot_id_watermark(), ids);
    };
    check(&c, intent, 0);
    let old_lane = c.live().control.lanes[&lane].clone();
    let ppqn = i64::from(c.live().ppqn.0);
    apply(
        &mut c,
        ProjectOp::MoveClip {
            clip_id: clip,
            anchor: TimeAnchor::Musical(MusicalTick::new(3 * ppqn / 4)),
        },
    );
    assert!(matches!(
        intent.preview(&c, || false),
        Err(BakePreviewError::Project(Error::StaleRevision { .. }))
    ));
    assert_eq!(c.live().control.lanes[&lane], old_lane);
    intent.revision = c.live_revision();
    check(&c, intent, 12_000);
}

#[test]
fn note_local_square_bake_certifies_the_note_origin_and_half_open_domain() {
    let (c, _, intent) = local_fixture(
        true,
        SourceKind::Lfo {
            rate: bp(3, 8),
            shape: LfoShape::Square,
            bipolar: false,
        },
    );
    let intent = BakePreviewIntent {
        frames: span(11_998, 12_002),
        ..intent
    };
    let before = c.live().clone();
    let history = c.history_states().cloned().collect::<Vec<_>>();
    let ids = c.snapshot_id_watermark();
    // Note starts at project beat 5/16 (frame 7,500), then square
    // changes after 3/16 beat. Clip-local and project-global phases
    // each choose a different boundary; neither is the note's grid.
    let preview = intent.preview(&c, || false).unwrap();
    assert_eq!(
        references_and_values(&preview),
        [0.625_f64, 0.625, 0.125, 0.125].map(|v| (0.125_f64.to_bits(), v.to_bits()))
    );
    reject_crossing_local_boundary(&c, intent, 7_500, 16_500);
    assert_eq!(
        intent.audition_uniform_hold_v1(&c, hold_preset(7), || false),
        Err(BakePreviewError::UnsupportedTarget)
    );
    assert_eq!(c.live(), &before);
    assert_eq!(c.live_revision(), intent.revision);
    assert_eq!(c.history_states().cloned().collect::<Vec<_>>(), history);
    assert_eq!(c.snapshot_id_watermark(), ids);
}

#[test]
fn local_authored_hold_retains_the_project_time_grid() {
    let (local, _, intent) = local_fixture(false, authored_random());
    let (global, global_intent) = fixture(project(), authored_random(), 0.125, 0.5);
    // A cell boundary at 6,006 is not the clip's first cell boundary
    // at 6,007. The authored law is project-time, not clip-time.
    let window = span(6_004, 6_008);
    let local = BakePreviewIntent {
        frames: window,
        ..intent
    }
    .preview(&local, || false)
    .unwrap();
    let global = BakePreviewIntent {
        frames: window,
        ..global_intent
    }
    .preview(&global, || false)
    .unwrap();
    let values = references_and_values(&global);
    assert_ne!(values[1], values[2], "fixture must cross an authored cell");
    assert_eq!(values[2], values[3]);
    assert_eq!(references_and_values(&local), values);
}

fn with_depth_driver(kind: ValueKind) -> (ProjectController, BakePreviewIntent, ParameterTargetId) {
    let (mut c, mut intent) = fixture(
        project(),
        SourceKind::StepSeq {
            values: vec![0.0, 1.0],
            step: bp(1, 12_000),
        },
        0.125,
        0.5,
    );
    let source = c.live().control.assignments[&intent.assignment].source;
    apply(
        &mut c,
        ProjectOp::RemoveModulationAssignment {
            id: intent.assignment,
        },
    );
    apply(
        &mut c,
        ProjectOp::AddParameterTarget {
            name: "depth".into(),
            owner: ControlOwner::Project,
            role: ParameterRole::Generic,
            time_scope: AutomationTimeScope::ProjectMusical,
            kind,
            mapping: ParamMapping::Linear,
            capability: None,
            base: 0.375,
        },
    );
    let driver = c
        .live()
        .control
        .targets
        .values()
        .find(|t| t.name == "depth")
        .unwrap()
        .id;
    apply(
        &mut c,
        ProjectOp::AddModulationAssignment {
            source,
            target: intent.target,
            depth: 0.5,
            depth_source: Some(driver),
            polarity: Polarity::Bipolar,
            transform: Transform::Identity,
            enabled: true,
        },
    );
    intent.assignment = *c.live().control.assignments.keys().next_back().unwrap();
    intent.revision = c.live_revision();
    (c, intent, driver)
}

#[test]
fn step_preview_uses_the_resolved_fixed_depth_without_writing_or_smoothing() {
    // Three legal levels: the driver's 0.375 base resolves to 0.5, not 0.375.
    let (c, intent, _) = with_depth_driver(ValueKind::Stepped { steps: 3 });
    let live = c.live().clone();
    let history: Vec<_> = c.history_states().cloned().collect();
    let ids = c.snapshot_id_watermark();
    let samples = |span_| {
        BakePreviewIntent {
            frames: span_,
            ..intent
        }
        .preview(&c, || false)
        .unwrap()
        .samples()
        .iter()
        .map(|s| (s.reference.to_bits(), s.host_normalized.to_bits()))
        .collect::<Vec<_>>()
    };
    let expected = [0.125_f64, 0.125, 0.375, 0.375].map(|v| (0.125_f64.to_bits(), v.to_bits()));
    assert_eq!(samples(span(0, 4)), expected);
    assert_eq!(
        [samples(span(0, 1)), samples(span(1, 4))].concat(),
        expected
    );
    assert_eq!(
        intent.audition_uniform_hold_v1(&c, hold_preset(7), || false),
        Err(BakePreviewError::UnsupportedAssignment)
    );
    assert_eq!(c.live(), &live);
    assert_eq!(c.history_states().cloned().collect::<Vec<_>>(), history);
    assert_eq!(c.snapshot_id_watermark(), ids);
}

#[test]
fn mapped_macros_scale_authored_preview_but_do_not_hide_dynamic_depth() {
    let (mut c, mut intent, driver) = with_depth_driver(ValueKind::Continuous);
    for value in [-0.5, 0.25] {
        let knob = install_source(&mut c, SourceKind::Macro { value });
        assign(&mut c, driver, knob, 0.25, true);
    }
    intent.revision = c.live_revision();
    let before = c.live().clone();
    let history: Vec<_> = c.history_states().cloned().collect();
    let watermark = c.snapshot_id_watermark();
    // 3/8 - 1/8 + 1/16 = 5/16 on a continuous modulation target.
    // The two-frame source step adds 1/2 * 5/16 to the receiver's 1/8.
    let expected = [0.125_f64, 0.125, 0.28125, 0.28125].map(|v| (0.125_f64.to_bits(), v.to_bits()));
    let preview = intent.preview(&c, || false).unwrap();
    assert_eq!(references_and_values(&preview), expected);
    let tail = BakePreviewIntent {
        frames: span(2, 4),
        ..intent
    };
    assert_eq!(
        tail.preview(&c, || false).unwrap().samples(),
        &preview.samples()[2..]
    );
    assert_eq!(
        intent.audition_uniform_hold_v1(&c, hold_preset(7), || false),
        Err(BakePreviewError::UnsupportedAssignment)
    );
    assert_eq!(c.live(), &before);
    assert_eq!(c.history_states().cloned().collect::<Vec<_>>(), history);
    assert_eq!(c.snapshot_id_watermark(), watermark);

    // A third, time-varying link is not made constant by either earlier Macro.
    let clocked = install_source(
        &mut c,
        SourceKind::StepSeq {
            values: vec![0.0, 1.0],
            step: bp(1, 1),
        },
    );
    assign(&mut c, driver, clocked, 0.25, true);
    assert!(matches!(
        intent.preview(&c, || false),
        Err(BakePreviewError::Project(Error::StaleRevision { .. }))
    ));
    intent.revision = c.live_revision();
    assert_eq!(
        intent.preview(&c, || false),
        Err(BakePreviewError::UnsupportedAssignment)
    );
}

#[test]
fn depth_with_authored_automation_or_time_varying_modulation_is_not_a_fixed_value() {
    let (mut c, mut intent, driver) = with_depth_driver(ValueKind::Continuous);
    let incoming = install_source(
        &mut c,
        SourceKind::StepSeq {
            values: vec![0.0, 1.0],
            step: bp(1, 1),
        },
    );
    let link = assign(&mut c, driver, incoming, 0.5, false);
    apply(&mut c, ProjectOp::AddAutomationLane { target: driver });
    let lane = *c.live().control.lanes.keys().next_back().unwrap();
    intent.revision = c.live_revision();
    let preview = intent.preview(&c, || false).unwrap(); // disabled link, empty lane
    assert_eq!(
        preview.samples()[2].host_normalized.to_bits(),
        0.3125_f64.to_bits()
    );
    apply(
        &mut c,
        ProjectOp::SetModulationAssignment {
            id: link,
            depth: None,
            enabled: Some(true),
        },
    );
    assert!(matches!(
        intent.preview(&c, || false),
        Err(BakePreviewError::Project(Error::StaleRevision { .. }))
    ));
    intent.revision = c.live_revision();
    assert_eq!(
        intent.preview(&c, || false),
        Err(BakePreviewError::UnsupportedAssignment)
    );
    apply(
        &mut c,
        ProjectOp::SetModulationAssignment {
            id: link,
            depth: None,
            enabled: Some(false),
        },
    );
    apply(
        &mut c,
        ProjectOp::WriteAutomationRegion {
            lane,
            region: AutomationRegion {
                range: Range::try_new(bp(2, 1), bp(3, 1)).unwrap(),
                interpolation: Interpolation::Step,
                points: vec![AutomationPoint {
                    pos: bp(2, 1),
                    value: 0.75,
                }],
            },
            policy: ConflictPolicy::Reject,
        },
    );
    intent.revision = c.live_revision();
    let live = c.live().clone();
    assert_eq!(
        intent.preview(&c, || false),
        Err(BakePreviewError::UnsupportedAssignment)
    );
    assert_eq!(c.live(), &live);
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
fn square_lfo_bake_preview_checks_half_open_levels_without_editing_or_admitting_audition() {
    // At 120 BPM and four frames/second every frame advances one half beat.
    // A two-beat period gives two high samples followed by two low samples.
    for (bipolar, low) in [(true, 0.25_f64), (false, 0.5)] {
        let (c, intent) = fixture(
            project(),
            SourceKind::Lfo {
                rate: bp(2, 1),
                shape: LfoShape::Square,
                bipolar,
            },
            0.5,
            0.25,
        );
        let intent = BakePreviewIntent {
            sample_rate: 4,
            frames: span(1, 7),
            max_points: 6,
            ..intent
        };
        let before = c.live().clone();
        let history: Vec<_> = c.history_states().cloned().collect();
        let watermark = c.snapshot_id_watermark();
        let preview = intent.preview(&c, || false).unwrap();
        assert_eq!(
            references_and_values(&preview),
            [0.75, low, low, 0.75, 0.75, low].map(|level| (0.5_f64.to_bits(), level.to_bits()))
        );
        for (start, end, expected) in [
            (4, 7, &preview.samples()[3..]),
            (1, 4, &preview.samples()[..3]),
        ] {
            assert_eq!(
                BakePreviewIntent {
                    frames: span(start, end),
                    ..intent
                }
                .preview(&c, || false)
                .unwrap()
                .samples(),
                expected
            );
        }
        assert_eq!(
            intent.audition_uniform_hold_v1(&c, hold_preset(0), || false),
            Err(BakePreviewError::UnsupportedSource)
        );
        assert_eq!(c.live(), &before);
        assert_eq!(c.live_revision(), intent.revision);
        assert_eq!(c.history_states().cloned().collect::<Vec<_>>(), history);
        assert_eq!(c.snapshot_id_watermark(), watermark);
    }
}

#[test]
fn square_lfo_bake_rejects_a_float_cycle_boundary_instead_of_returning_partial_samples() {
    let (c, intent) = fixture(
        project(),
        SourceKind::Lfo {
            rate: bp(1, 10),
            shape: LfoShape::Square,
            bipolar: true,
        },
        0.5,
        0.25,
    );
    // Frame 7200 is exactly beat 3/10 at 48 kHz/120 BPM. The authored square
    // starts its third new cycle here, but binary64 (0.3 / 0.1) is below 3.
    let intent = BakePreviewIntent {
        frames: span(7199, 7201),
        ..intent
    };
    assert_eq!(
        intent.preview(&c, || false),
        Err(BakePreviewError::StepPrecision {
            frame: SessionFrame::new(7200).unwrap(),
        })
    );
}

#[test]
fn bake_declines_unsupported_sources_and_wrong_target_instead_of_falling_back() {
    let (c, intent) = fixture(
        project(),
        SourceKind::Lfo {
            rate: bp(1, 1),
            shape: LfoShape::Sine,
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

fn authored_random() -> SourceKind {
    SourceKind::RandomHoldV1 {
        seed: 0,
        hold_frames: 7_u64.try_into().unwrap(),
        frames_per_second: 48_000_u32.try_into().unwrap(),
    }
}

#[test]
fn authored_hold_persists_replays_and_uses_the_authored_grid() {
    use ruviform_media_core::{MediaTime, TimeBase};
    use synvelis_project::{
        ControlGraph, ControlPosition, DirectoryBundleStore, evaluate_control_at,
    };
    let (mut c, intent) = fixture(project(), authored_random(), 0.0, 1.0);
    let boundary_frames = span(12, 16);
    let twice = BakePreviewIntent {
        frames: boundary_frames,
        sample_rate: 96_000,
        ..intent
    };
    let folded = [
        0x3fd4_50b3_9b93_839e,
        0x3fd4_50b3_9b93_839e,
        0x3fd3_56f9_4c0a_ce30,
        0x3fd3_56f9_4c0a_ce30,
    ];
    let check = |c: &ProjectController| {
        let twice = BakePreviewIntent {
            revision: c.live_revision(),
            ..twice
        };
        let seen = twice.preview(c, || false).unwrap();
        assert_eq!(
            seen.samples()
                .iter()
                .map(|s| s.host_normalized.to_bits())
                .collect::<Vec<_>>(),
            folded
        );
        let p = c.live();
        let plan = ControlGraph::compile(p).unwrap();
        let mut scratch = plan.scratch();
        assert!(matches!(
            plan.eval_rt(p, twice.target, BeatPoint::ZERO, None, &mut scratch),
            Err(Error::ScopeUnavailable { .. })
        ));
        let base = TimeBase::sample_rate(96_000).unwrap();
        // Ask out of order. No mutable RNG, conversion from rounded beats,
        // nearest-frame quantization or block-local restart can pass all four.
        for i in [2_usize, 1, 3, 0] {
            let sample = seen.samples()[i];
            let coord =
                ControlPosition::at(sample.beat, MediaTime::new(sample.frame.value(), base));
            let rich = evaluate_control_at(p, twice.target, coord, None).unwrap();
            assert_eq!(rich.contributions[0].raw.to_bits(), folded[i]);
            assert_eq!(
                plan.eval_rt_at(p, twice.target, coord, None, &mut scratch)
                    .unwrap()
                    .to_bits(),
                folded[i]
            );
        }
    };
    check(&c);
    assert!(c.undo().unwrap()); // one operation removes assignment without removing source
    assert!(c.live().control.assignments.is_empty());
    assert!(c.redo().unwrap());
    check(&c);
    let temp = synvelis_test_support::test_tmp_dir()
        .join(format!("synvelis-136-{}-roundtrip", std::process::id()));
    std::fs::create_dir(&temp).unwrap();
    let mut store = DirectoryBundleStore::create(&temp).unwrap();
    c.save(&mut store).unwrap();
    drop(c);
    drop(store);
    let store = DirectoryBundleStore::open_existing(&temp).unwrap();
    let mut reloaded = controller(project());
    reloaded.load(&store).unwrap();
    check(&reloaded);
    std::fs::remove_dir_all(temp).unwrap();
}

#[test]
fn authored_hold_rejects_invalid_recipe_and_false_old_schema() {
    use synvelis_project::{InMemoryStore, ProjectStore};
    let good = serde_json::to_value(authored_random()).unwrap();
    for key in ["hold_frames", "frames_per_second"] {
        let mut bad = good.clone();
        bad[key] = 0.into();
        assert!(serde_json::from_value::<SourceKind>(bad).is_err());
    }
    let mut unknown = good;
    unknown["source"] = "RandomHoldV2".into();
    assert!(serde_json::from_value::<SourceKind>(unknown).is_err());
    let (mut c, _) = fixture(project(), authored_random(), 0.0, 1.0);
    let mut store = InMemoryStore::new();
    let saved = c.save(&mut store).unwrap();
    let data = store.read_snapshot(&saved.head).unwrap();
    let mut env: serde_json::Value = serde_json::from_slice(&data).unwrap();
    env["schema_version"] = 19.into();
    let mut store = InMemoryStore::new();
    store
        .save("old", c.live_revision(), &serde_json::to_vec(&env).unwrap())
        .unwrap();
    let mut fresh = controller(project());
    let before = fresh.live().clone();
    assert!(
        matches!(fresh.load(&store), Err(Error::Validation(message)) if message.contains("RandomHoldV1"))
    );
    assert_eq!(fresh.live(), &before);
}

#[test]
fn hold_missing_time_preroll_and_overflow_are_not_silent_zeroes() {
    use ruviform_media_core::{MediaTime, TimeBase};
    use synvelis_project::ControlPosition;
    let recipe = authored_random();
    assert!(matches!(
        recipe.value(BeatPoint::ZERO),
        Err(Error::ScopeUnavailable { .. })
    ));
    // A negative half-frame is authored cell -1, not zero or the next cell.
    let negative = ControlPosition::at(
        BeatPoint::ZERO,
        MediaTime::new(-1, TimeBase::sample_rate(96_000).unwrap()),
    );
    assert_eq!(
        recipe.value(negative).unwrap().to_bits(),
        0x3fe3_baef_7e99_170f
    );
    let overflow = ControlPosition::at(
        BeatPoint::ZERO,
        MediaTime::new(i64::MAX, TimeBase::new(1, 1).unwrap()),
    );
    assert_eq!(recipe.value(overflow), Err(Error::Overflow));
}

#[test]
fn v19_macro_migration_preserves_old_project_and_source_bytes() {
    use synvelis_project::{InMemoryStore, ProjectStore};
    let mut historical = project();
    historical.routing.solo_policy = synvelis_project::routing::SoloRoutingPolicy::LegacyStripSet;
    let (mut c, intent) = fixture(historical, SourceKind::Macro { value: 0.375 }, 0.0, 1.0);
    let mut store = InMemoryStore::new();
    let saved = c.save(&mut store).unwrap();
    let mut env: serde_json::Value =
        serde_json::from_slice(&store.read_snapshot(&saved.head).unwrap()).unwrap();
    env["schema_version"] = 19.into();
    let old = serde_json::to_vec(&env).unwrap();
    let mut store = InMemoryStore::new();
    let head = store.save("v19", c.live_revision(), &old).unwrap();
    let mut fresh = controller(project());
    fresh.load(&store).unwrap();
    assert_eq!(fresh.live(), c.live());
    assert_eq!(fresh.live_revision().0, c.live_revision().0 + 1); // unsaved v20 projection
    let intent = BakePreviewIntent {
        revision: fresh.live_revision(),
        ..intent
    };
    let result = fresh
        .live()
        .control
        .sources
        .values()
        .next()
        .unwrap()
        .kind
        .value(BeatPoint::ZERO)
        .unwrap();
    assert_eq!(result.to_bits(), 0.375_f64.to_bits());
    assert_eq!(
        intent.preview(&fresh, || false).unwrap().samples()[0]
            .host_normalized
            .to_bits(),
        result.to_bits()
    );
    assert_eq!(store.read_snapshot(&head).unwrap(), old);
    assert_eq!(store.head().unwrap().as_deref(), Some(head.as_str()));
}

#[path = "aut_f05_bake_preview/bake_apply.rs"]
mod bake_apply;

#[path = "aut_f05_bake_preview/dynamic_depth_capture.rs"]
mod dynamic_depth_capture;

#[path = "aut_f05_bake_preview/smooth_strip_capture.rs"]
mod smooth_strip_capture;

#[path = "aut_f05_bake_preview/clip_gain_bake.rs"]
mod clip_gain_bake;
