//! Actual `RandomHoldV1` direct strip capture on its absolute authored grid.
use super::*;
use ruviform_media_core::{MediaTime, TimeBase};
use synvelis_project::{
    Command, ControlGraph, ControlPosition, ModulationSourceId,
    control::random_hold_recipe::{RandomHoldRecipe, SetRandomHoldRecipe},
};

// V1 seed 0/1, Shared, epoch zero. The first three published vectors are
// also independently fixed by ruviform-dsp sample_hold tests. Seed1 cell1
// is from the documented V1 integer counter domains and 53-bit denominator,
// computed independently, never by the product evaluator in this oracle.
const CELL_BITS: [[u64; 2]; 2] = [
    [0x3fd4_50b3_9b93_839e, 0x3fd3_56f9_4c0a_ce30],
    [0x3fd1_66bc_de79_72c0, 0x3fa1_e8d6_bee5_8760],
];

fn recipe(seed: u64) -> RandomHoldRecipe {
    RandomHoldRecipe {
        seed,
        hold_frames: 128_u64.try_into().unwrap(),
        frames_per_second: 48_000_u32.try_into().unwrap(),
    }
}

fn assignment(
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

struct Fixture {
    controller: ProjectController,
    hold: ModulationSourceId,
    authored: [(ParameterTargetId, ModulationAssignmentId); 2],
}

fn random_fixture(root: &Path) -> Fixture {
    let mut c = controller();
    let source = import_stereo(&mut c, root, 512);
    let lane = lane(&mut c);
    add_clip(&mut c, lane, source, 0, 512);
    // Tick 4 = frame 100 at 120 BPM. The sample/hold boundary must remain
    // frame 128 even though the project-musical coordinate rate changes.
    apply(
        &mut c,
        ProjectOp::AddTempoEvent {
            tick: 4,
            bpm_milli: 90_000,
        },
    );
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
        .find(|t| t.owner == ControlOwner::Strip(master) && t.role == ParameterRole::Pan)
        .unwrap()
        .id;
    apply(
        &mut c,
        ProjectOp::AddModulationSource {
            owner: ControlOwner::Project,
            kind: recipe(0).into(),
        },
    );
    let hold = *c.live().control.sources.keys().next_back().unwrap();
    let authored = [
        (fader, assignment(&mut c, fader, hold)),
        (pan, assignment(&mut c, pan, hold)),
    ];
    Fixture {
        controller: c,
        hold,
        authored,
    }
}

fn expected_normalized(frame: usize, edited: bool) -> f64 {
    let cell = usize::from(frame >= 128);
    let seed = usize::from(edited && !(80..155).contains(&frame));
    0.5 + 0.25 * f64::from_bits(CELL_BITS[seed][cell])
}

#[allow(clippy::cast_possible_truncation)] // Independent normalized-f64 to actual f32 PCM strip law.
fn check_random_pcm(pcm: &[Vec<f32>], edited: bool) {
    assert_eq!(pcm.len(), 2);
    for (ch, plane) in pcm.iter().enumerate() {
        assert_eq!(plane.len(), 128);
        for (offset, &sample) in plane.iter().enumerate() {
            let frame = 73 + offset;
            let value = expected_normalized(frame, edited);
            let angle = (value * std::f64::consts::FRAC_PI_2) as f32;
            let pan = if ch == 0 { angle.cos() } else { angle.sin() };
            assert_eq!(
                sample.to_bits(),
                (fixture_sample_f32(ch, frame) * (value as f32 * pan)).to_bits(),
                "authored hold frame {frame}/{ch}"
            );
        }
    }
}

fn check_capture_preview(
    c: &ProjectController,
    target: ParameterTargetId,
    assignment: ModulationAssignmentId,
) {
    let intent = BakePreviewIntent {
        project: c.live().project_id,
        revision: c.live_revision(),
        target,
        assignment,
        frames: Range::try_new(
            SessionFrame::new(80).unwrap(),
            SessionFrame::new(155).unwrap(),
        )
        .unwrap(),
        sample_rate: 48_000,
        max_points: 75,
    };
    let preview = intent.preview(c, || false).unwrap();
    let plan = ControlGraph::compile(c.live()).unwrap();
    let target = plan.bind_project_musical(target).unwrap();
    let mut scratch = plan.scratch();
    let base = TimeBase::new(1, 48_000).unwrap();
    for point in preview.samples() {
        let pos = ControlPosition::at(point.beat, MediaTime::new(point.frame.value(), base));
        let expected = expected_normalized(usize::try_from(point.frame.value()).unwrap(), false);
        assert_eq!(point.host_normalized.to_bits(), expected.to_bits());
        assert_eq!(
            plan.eval_bound_musical_rt_at(target, pos, &mut scratch)
                .unwrap()
                .to_bits(),
            expected.to_bits()
        );
    }
    assert_ne!(
        preview.samples()[47].host_normalized.to_bits(),
        preview.samples()[48].host_normalized.to_bits()
    );
}

#[test]
fn authored_random_hold_strip_bake_is_absolute_across_tempo_and_capture_edit() {
    let root = scratch("random-hold-bake");
    let mut fixture = random_fixture(&root);
    let c = &mut fixture.controller;
    let original = c.live().clone();
    let live_before = rt_pcm(c, &root, 64, 73, 2);
    let wav_before = wav_pcm(c, &root, "hold-original.wav", 73, 201, 32);
    let pdc_before = super::smooth_bake::pdc_capture_wav(c, &root, "hold-pdc-original.wav", 32);
    check_random_pcm(&live_before, false);
    check_random_pcm(&wav_before, false);
    check_random_pcm(&pdc_before, false);
    assert_eq!(live_before, wav_before);
    assert_eq!(wav_before, pdc_before);
    for (target, link) in fixture.authored {
        check_capture_preview(c, target, link);
        bake(c, target, link);
    }
    let baked = c.live().clone();
    assert_eq!(baked.control, original.control);
    let live = rt_pcm(c, &root, 128, 73, 1);
    let wav = wav_pcm(c, &root, "hold-baked.wav", 73, 201, 64);
    let pdc = super::smooth_bake::pdc_capture_wav(c, &root, "hold-pdc-baked.wav", 64);
    check_random_pcm(&live, false);
    check_random_pcm(&wav, false);
    check_random_pcm(&pdc, false);
    assert_eq!(live, live_before);
    assert_eq!(wav, wav_before);
    assert_eq!(pdc, pdc_before);
    c.apply(Command {
        expected_revision: c.live_revision(),
        op: SetRandomHoldRecipe {
            source: fixture.hold,
            recipe: recipe(1),
        },
    })
    .unwrap();
    let edited = c.live().clone();
    assert_eq!(edited.control.assignments, original.control.assignments);
    assert_eq!(edited.baked_automation, baked.baked_automation);
    let live = rt_pcm(c, &root, 64, 73, 2);
    let wav = wav_pcm(c, &root, "hold-edited.wav", 73, 201, 32);
    check_random_pcm(&live, true);
    check_random_pcm(&wav, true);
    assert_eq!(live, wav);
    assert_ne!(live, live_before);
    assert!(c.undo().unwrap());
    assert_eq!(c.live(), &baked);
    assert!(c.undo().unwrap());
    assert!(c.undo().unwrap());
    assert_eq!(c.live(), &original);
    for _ in 0..3 {
        assert!(c.redo().unwrap());
    }
    assert_eq!(c.live(), &edited);
    assert_reopened_pcm(c, &root, &live, &wav);
    fs::remove_dir_all(root).unwrap();
}
