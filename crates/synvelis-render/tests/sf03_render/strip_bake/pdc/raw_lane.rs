//! Actual raw reference lane plus separate non-destructive strip Bake.
use super::*;
use synvelis_project::{
    AutomationLaneId, AutomationPoint, AutomationRegion, ConflictPolicy, Interpolation,
    ModulationSourceId,
};

fn write_reference(
    c: &mut ProjectController,
    lane: AutomationLaneId,
    interpolation: Interpolation,
    edited: bool,
    policy: ConflictPolicy,
) {
    let values = if edited { [0.125, 0.5] } else { [0.25, 0.75] };
    apply(
        c,
        ProjectOp::WriteAutomationRegion {
            lane,
            region: AutomationRegion {
                range: Range::try_new(
                    BeatPoint::new(96, 24_000).unwrap(),
                    BeatPoint::new(192, 24_000).unwrap(),
                )
                .unwrap(),
                interpolation,
                points: [96, 128]
                    .into_iter()
                    .zip(values)
                    .map(|(frame, value)| AutomationPoint {
                        pos: BeatPoint::new(frame, 24_000).unwrap(),
                        value,
                    })
                    .collect(),
            },
            policy,
        },
    );
}

fn add_macro(
    c: &mut ProjectController,
    target: ParameterTargetId,
    source: ModulationSourceId,
) -> ModulationAssignmentId {
    apply(
        c,
        ProjectOp::AddModulationAssignment {
            source,
            target,
            depth: 0.25,
            depth_source: None,
            polarity: Polarity::Bipolar,
            transform: Transform::Identity,
            enabled: true,
        },
    );
    *c.live().control.assignments.keys().next_back().unwrap()
}

struct RawFixture {
    controller: ProjectController,
    authored: [(
        ParameterTargetId,
        ModulationAssignmentId,
        AutomationLaneId,
        Interpolation,
    ); 2],
}

fn raw_fixture(root: &Path) -> RawFixture {
    let mut c = controller();
    let source = import_stereo(&mut c, root, 512);
    let lane = lane(&mut c);
    add_clip(&mut c, lane, source, 0, 512);
    let fader = ParameterTargetId::new(MASTER_FADER_RAW);
    let master = c.live().routing.buses[&c.live().routing.master].strip;
    apply(
        &mut c,
        ProjectOp::SetParameterBase {
            target: fader,
            value: 0.5,
        },
    );
    apply(
        &mut c,
        ProjectOp::SetStripPan {
            strip_id: master,
            pan: 0.5,
        },
    );
    let pan = c
        .live()
        .control
        .targets
        .values()
        .find(|target| {
            target.owner == ControlOwner::Strip(master) && target.role == ParameterRole::Pan
        })
        .unwrap()
        .id;
    apply(
        &mut c,
        ProjectOp::AddModulationSource {
            owner: ControlOwner::Project,
            kind: SourceKind::Macro { value: 0.5 },
        },
    );
    let macro_id = *c.live().control.sources.keys().next_back().unwrap();
    let authored = [(fader, Interpolation::Linear), (pan, Interpolation::Step)].map(
        |(target, interpolation)| {
            apply(&mut c, ProjectOp::AddAutomationLane { target });
            let lane = *c.live().control.lanes.keys().next_back().unwrap();
            write_reference(&mut c, lane, interpolation, false, ConflictPolicy::Reject);
            let assignment = add_macro(&mut c, target, macro_id);
            (target, assignment, lane, interpolation)
        },
    );
    RawFixture {
        controller: c,
        authored,
    }
}

fn expected_reference(frame: usize, edited: bool) -> (f64, f64) {
    // Raw lanes chase the latest point beyond the authoring region.
    // Only before the first point does the reference fall back to base.
    if frame < 96 {
        return (0.5, 0.5);
    }
    // Explicit Replace restores the pre-edit chase at the cut end.
    let use_edit = edited && frame < 192 && !(80..155).contains(&frame);
    let [low, high] = if use_edit { [0.125, 0.5] } else { [0.25, 0.75] };
    let fader = if frame < 128 {
        low + (high - low) * f64::from(u32::try_from(frame - 96).unwrap()) / 32.0
    } else if use_edit {
        // Replace preserves the old right boundary at frame 192. The
        // new Linear point at 128 interpolates to that resume anchor.
        high + (0.75 - high) * f64::from(u32::try_from(frame - 128).unwrap()) / 64.0
    } else {
        high
    };
    let pan = if frame < 128 { low } else { high };
    (fader, pan)
}

#[allow(clippy::cast_possible_truncation)] // Independent integer-frame reference oracle converted to f32 strip gain.
fn check_raw_pcm(pcm: &[Vec<f32>], edited: bool) {
    assert_eq!(pcm.len(), 2);
    for (channel, plane) in pcm.iter().enumerate() {
        assert_eq!(plane.len(), 128);
        for (offset, &sample) in plane.iter().enumerate() {
            let frame = 73 + offset;
            let (reference, pan_ref) = expected_reference(frame, edited);
            let gain = (reference + 0.125) as f32;
            let angle = ((pan_ref + 0.125) * std::f64::consts::FRAC_PI_2) as f32;
            let pan = if channel == 0 {
                angle.cos()
            } else {
                angle.sin()
            };
            assert_eq!(
                sample.to_bits(),
                (fixture_sample_f32(channel, frame) * (gain * pan)).to_bits(),
                "raw lane frame {frame}/{channel}"
            );
        }
    }
}

#[test]
fn direct_strip_raw_reference_linear_step_bake_preserves_points_and_actual_pcm_across_replace() {
    let root = scratch("raw-reference-bake");
    let mut fixture = raw_fixture(&root);
    let c = &mut fixture.controller;
    let original = c.live().clone();
    let live_before = rt_pcm(c, &root, 64, 73, 2);
    let wav_before = wav_pcm(c, &root, "raw-lane-original.wav", 73, 201, 32);
    let pdc_before = super::smooth_bake::pdc_capture_wav(c, &root, "raw-lane-pdc-original.wav", 32);
    check_raw_pcm(&live_before, false);
    check_raw_pcm(&wav_before, false);
    check_raw_pcm(&pdc_before, false);
    assert_eq!(live_before, wav_before);
    assert_eq!(wav_before, pdc_before);
    for (target, assignment, _, _) in fixture.authored {
        bake(c, target, assignment);
    }
    let baked = c.live().clone();
    assert_eq!(baked.control, original.control);
    let live = rt_pcm(c, &root, 128, 73, 1);
    let wav = wav_pcm(c, &root, "raw-lane-baked.wav", 73, 201, 64);
    let pdc = super::smooth_bake::pdc_capture_wav(c, &root, "raw-lane-pdc-baked.wav", 64);
    assert_eq!(live, live_before);
    assert_eq!(wav, wav_before);
    assert_eq!(pdc, pdc_before);
    for (_, _, lane, interpolation) in fixture.authored {
        write_reference(c, lane, interpolation, true, ConflictPolicy::Replace);
    }
    let edited = c.live().clone();
    assert_eq!(edited.control.assignments, original.control.assignments);
    assert_eq!(edited.control.sources, original.control.sources);
    assert_ne!(edited.control.lanes, baked.control.lanes);
    assert_eq!(edited.baked_automation, baked.baked_automation);
    let live = rt_pcm(c, &root, 64, 73, 2);
    let wav = wav_pcm(c, &root, "raw-lane-edited.wav", 73, 201, 32);
    let pdc = super::smooth_bake::pdc_capture_wav(c, &root, "raw-lane-pdc-edited.wav", 32);
    check_raw_pcm(&live, true);
    check_raw_pcm(&wav, true);
    check_raw_pcm(&pdc, true);
    assert_eq!(live, wav);
    assert_eq!(wav, pdc);
    assert_ne!(live, live_before);
    assert!(c.undo().unwrap());
    assert!(c.undo().unwrap());
    assert_eq!(c.live(), &baked);
    assert!(c.undo().unwrap());
    assert!(c.undo().unwrap());
    assert_eq!(c.live(), &original);
    for _ in 0..4 {
        assert!(c.redo().unwrap());
    }
    assert_eq!(c.live(), &edited);
    assert_reopened_pcm(c, &root, &live, &wav);
    fs::remove_dir_all(root).unwrap();
}
