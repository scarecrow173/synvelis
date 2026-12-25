//! Actual smooth Fader/Pan PCM on the captured 48 kHz musical grid.
use super::*;
use synvelis_project::LfoShape;

fn smooth_assignment(
    c: &mut ProjectController,
    target: ParameterTargetId,
    shape: LfoShape,
    bipolar: bool,
) -> ModulationAssignmentId {
    apply(
        c,
        ProjectOp::AddModulationSource {
            owner: ControlOwner::Project,
            kind: SourceKind::Lfo {
                rate: BeatPoint::new(2, 375).unwrap(),
                shape,
                bipolar,
            },
        },
    );
    let source = *c.live().control.sources.keys().next_back().unwrap();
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

#[allow(clippy::cast_possible_truncation)] // Independent shaped f32 gain from the exact 128-sample phase.
fn check_smooth(pcm: &[Vec<f32>], edited: bool) {
    assert_eq!(pcm.len(), 2);
    for (channel, plane) in pcm.iter().enumerate() {
        assert_eq!(plane.len(), 128);
        for (offset, &sample) in plane.iter().enumerate() {
            let frame = 73 + offset;
            let phase = f64::from(u32::try_from(frame % 128).unwrap()) / 128.0;
            let sine = (std::f64::consts::TAU * phase).sin().midpoint(1.0);
            let triangle = 4.0 * (phase - (phase + 0.5).floor()).abs() - 1.0;
            let depth = if edited && !(80..155).contains(&frame) {
                0.125
            } else {
                0.25
            };
            let fader = (0.5 + depth * sine) as f32;
            let angle = ((0.5 + depth * triangle) * std::f64::consts::FRAC_PI_2) as f32;
            let gain = fader
                * if channel == 0 {
                    angle.cos()
                } else {
                    angle.sin()
                };
            assert_eq!(
                sample.to_bits(),
                (fixture_sample_f32(channel, frame) * gain).to_bits(),
                "smooth frame {frame}/{channel}"
            );
        }
    }
}

pub(super) fn pdc_capture_wav(
    c: &ProjectController,
    root: &Path,
    name: &str,
    block: u32,
) -> Vec<Vec<f32>> {
    let mut req = export_request(root.join(name), 2);
    req.range_start = 73;
    req.range_end = 201;
    req.preroll = 17;
    req.max_block = block;
    req.inserts
        .push(synvelis_render::spec::Insert::OnePole { a: 0.0, latency: 8 });
    let (receipt, pcm) =
        export_readback(&RenderSnapshot::freeze(c, root.join("media")), &req, None);
    assert_eq!(receipt.capability.total_latency, 8);
    assert_eq!(receipt.render.frames_emitted, 128);
    pcm
}

#[test]
fn smooth_direct_fader_pan_bake_preserves_exact_live_wav_and_compensated_frame_grid() {
    let root = scratch("smooth-bake");
    let mut c = controller();
    let source = import_stereo(&mut c, &root, 512);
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
    let fader_assignment = smooth_assignment(&mut c, fader, LfoShape::Sine, false);
    let pan_assignment = smooth_assignment(&mut c, pan, LfoShape::Triangle, true);
    let before = c.live().clone();
    let live_before = rt_pcm(&c, &root, 64, 73, 2);
    let wav_before = wav_pcm(&c, &root, "smooth-original.wav", 73, 201, 32);
    let pdc_before = pdc_capture_wav(&c, &root, "smooth-pdc-original.wav", 32);
    check_smooth(&live_before, false);
    check_smooth(&wav_before, false);
    check_smooth(&pdc_before, false);
    assert_eq!(live_before, wav_before);
    assert_eq!(wav_before, pdc_before);

    bake(&mut c, fader, fader_assignment);
    bake(&mut c, pan, pan_assignment);
    assert_eq!(c.live().control, before.control);
    let baked = c.live().clone();
    let live = rt_pcm(&c, &root, 128, 73, 1);
    let wav = wav_pcm(&c, &root, "smooth-baked.wav", 73, 201, 64);
    let pdc = pdc_capture_wav(&c, &root, "smooth-pdc-baked.wav", 64);
    check_smooth(&live, false);
    check_smooth(&wav, false);
    check_smooth(&pdc, false);
    assert_eq!(live, live_before);
    assert_eq!(wav, wav_before);
    assert_eq!(pdc, pdc_before);

    for id in [fader_assignment, pan_assignment] {
        apply(
            &mut c,
            ProjectOp::SetModulationAssignment {
                id,
                depth: Some(0.125),
                enabled: None,
            },
        );
    }
    assert_eq!(c.live().baked_automation, baked.baked_automation);
    let edited = c.live().clone();
    let live = rt_pcm(&c, &root, 64, 73, 2);
    let wav = wav_pcm(&c, &root, "smooth-source-edit.wav", 73, 201, 32);
    check_smooth(&live, true);
    check_smooth(&wav, true);
    assert_eq!(live, wav);
    assert_ne!(live, live_before);
    assert!(c.undo().unwrap());
    assert!(c.undo().unwrap());
    assert_eq!(c.live(), &baked);
    assert!(c.undo().unwrap());
    assert!(c.undo().unwrap());
    assert_eq!(c.live(), &before);
    for _ in 0..4 {
        assert!(c.redo().unwrap());
    }
    assert_eq!(c.live(), &edited);
    assert_reopened_pcm(&mut c, &root, &live, &wav);
    fs::remove_dir_all(root).unwrap();
}
