//! An authored generic Bake is heard only through the existing depth edge.
use super::*;

fn depth_driver(c: &mut ProjectController) -> (ParameterTargetId, ModulationAssignmentId) {
    apply(
        c,
        ProjectOp::AddParameterTarget {
            name: "depth driver".into(),
            owner: ControlOwner::Project,
            role: ParameterRole::Generic,
            time_scope: AutomationTimeScope::ProjectMusical,
            kind: ValueKind::Continuous,
            mapping: ParamMapping::Linear,
            capability: None,
            base: 0.25,
        },
    );
    let target = c
        .live()
        .control
        .targets
        .values()
        .find(|t| t.name == "depth driver")
        .unwrap()
        .id;
    apply(
        c,
        ProjectOp::AddModulationSource {
            owner: ControlOwner::Project,
            kind: SourceKind::StepSeq {
                values: vec![0.0, 1.0],
                step: BeatPoint::new(1, 512).unwrap(),
            },
        },
    );
    let source = *c.live().control.sources.keys().next_back().unwrap();
    apply(
        c,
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
    (
        target,
        *c.live().control.assignments.keys().next_back().unwrap(),
    )
}

fn consume_depth(
    c: &mut ProjectController,
    driver: ParameterTargetId,
    target: ParameterTargetId,
    amount: f64,
) {
    apply(
        c,
        ProjectOp::AddModulationSource {
            owner: ControlOwner::Project,
            kind: SourceKind::Macro { value: 1.0 },
        },
    );
    let source = *c.live().control.sources.keys().next_back().unwrap();
    apply(
        c,
        ProjectOp::AddModulationAssignment {
            source,
            target,
            depth: amount,
            depth_source: Some(driver),
            polarity: Polarity::Bipolar,
            transform: Transform::Identity,
            enabled: true,
        },
    );
}

fn driver_at(frame: usize, edited: bool) -> f32 {
    if !is_high(frame, 48_000) {
        0.25
    } else if edited && !(80..155).contains(&frame) {
        0.5
    } else {
        0.75
    }
}

#[allow(clippy::cast_possible_truncation)] // Independent constant-power law in the product f32 domain.
fn check_single(pcm: &[Vec<f32>], edited: bool) {
    assert_eq!(pcm.len(), 2);
    for (channel, plane) in pcm.iter().enumerate() {
        assert_eq!(plane.len(), 128);
        for (offset, &sample) in plane.iter().enumerate() {
            let frame = 73 + offset;
            let driver = driver_at(frame, edited);
            let fader = 0.5 + 0.5 * driver;
            let pan = 0.25 + 0.25 * driver;
            let angle = (f64::from(pan) * std::f64::consts::FRAC_PI_2) as f32;
            let gain = fader
                * if channel == 0 {
                    angle.cos()
                } else {
                    angle.sin()
                };
            assert_eq!(
                sample.to_bits(),
                (fixture_sample_f32(channel, frame) * gain).to_bits(),
                "depth sample {frame}/{channel}"
            );
        }
    }
}

fn prepared_old_runtime(
    c: &ProjectController,
    root: &Path,
) -> (
    RoutingEngine,
    synvelis_player::routing_engine::PreparedRouting,
) {
    let mut config = engine_config(2);
    config.block_frames = 64;
    let mut engine = RoutingEngine::new(config, RuntimeInstanceId(1), RuntimeClockEpochRef(1));
    let revision = c.live_revision();
    let canonical = |_: SourceId| Some(canonical_format());
    let deps = routing_deps(c.live(), &root.join("media"), &canonical);
    let prepared = engine
        .prepare(&realtime_request(revision), c.live(), revision, deps)
        .unwrap()
        .expect_built();
    (engine, prepared)
}

#[test]
fn baked_generic_depth_uses_actual_fader_pan_shared_clock_and_rebuilds_when_edited() {
    let root = scratch("baked-depth");
    let mut c = controller();
    let source = import_stereo(&mut c, &root, 512);
    let lane = lane(&mut c);
    add_clip(&mut c, lane, source, 0, 512);
    let master = c.live().routing.buses[&c.live().routing.master].strip;
    let fader = ParameterTargetId::new(MASTER_FADER_RAW);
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
            pan: 0.25,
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
    let (driver, assignment) = depth_driver(&mut c);
    consume_depth(&mut c, driver, fader, 0.5);
    consume_depth(&mut c, driver, pan, 0.25);
    let original = c.live().clone();
    let live_before = rt_pcm(&c, &root, 64, 73, 2);
    let wav_before = wav_pcm(&c, &root, "depth-before.wav", 73, 201, 32);
    check_single(&live_before, false);
    check_single(&wav_before, false);
    assert_eq!(live_before, wav_before);

    bake(&mut c, driver, assignment);
    assert_eq!(c.live().control, original.control);
    let baked = c.live().clone();
    let live_bake = rt_pcm(&c, &root, 128, 73, 1);
    let wav_bake = wav_pcm(&c, &root, "depth-after.wav", 73, 201, 64);
    check_single(&live_bake, false);
    check_single(&wav_bake, false);
    assert_eq!(live_bake, live_before);
    assert_eq!(wav_bake, wav_before);

    let old_fingerprint = routing_fingerprint(c.live());
    let (mut engine, old_plan) = prepared_old_runtime(&c, &root);
    apply(
        &mut c,
        ProjectOp::SetModulationAssignment {
            id: assignment,
            depth: Some(0.25),
            enabled: None,
        },
    );
    assert_ne!(routing_fingerprint(c.live()), old_fingerprint);
    assert_eq!(
        engine
            .publish(old_plan, c.live(), c.live_revision())
            .unwrap_err(),
        RoutingFault::StaleProjectSnapshot
    );
    assert!(engine.source_map().is_none());
    let edited_live = rt_pcm(&c, &root, 64, 73, 2);
    let edited_wav = wav_pcm(&c, &root, "depth-edit.wav", 73, 201, 32);
    check_single(&edited_live, true);
    check_single(&edited_wav, true);
    assert_eq!(edited_live, edited_wav);
    assert_ne!(edited_live, live_bake);
    assert!(c.undo().unwrap());
    assert_eq!(c.live(), &baked);
    assert!(c.undo().unwrap());
    assert_eq!(c.live(), &original);
    assert!(c.redo().unwrap());
    assert_eq!(c.live(), &baked);
    assert_reopened_pcm(&mut c, &root, &live_bake, &wav_bake);
    fs::remove_dir_all(root).unwrap();
}

fn check_pdc(pcm: &[Vec<f32>], start: usize, delay: usize) {
    assert_eq!(pcm.len(), 2);
    for (channel, plane) in pcm.iter().enumerate() {
        for (offset, &sample) in plane.iter().enumerate() {
            let Some(frame) = offset.checked_sub(delay).map(|index| start + index) else {
                assert_eq!(sample.abs().to_bits(), 0);
                continue;
            };
            let driver = driver_at(frame, false);
            let dry = fixture_sample_f32(channel, frame);
            let expected = dry * (0.5 + 0.5 * driver) + dry * (0.25 + 0.5 * driver);
            assert_eq!(
                sample.to_bits(),
                expected.to_bits(),
                "depth PDC {frame}/{channel}"
            );
        }
    }
}

#[test]
fn baked_depth_two_different_feedforward_paths_keep_node_local_pcm() {
    let root = scratch("baked-depth-pdc");
    let rate = 48_000;
    let latency = 37;
    let mut f = fixture(&root, rate);
    let c = &mut f.controller;
    for (_, old) in f.authored {
        apply(
            c,
            ProjectOp::SetModulationAssignment {
                id: old,
                depth: None,
                enabled: Some(false),
            },
        );
    }
    let (driver, assignment) = depth_driver(c);
    for (target, _) in f.authored {
        consume_depth(c, driver, target, 0.5);
    }
    let mut runtime = rt(&f, &root, rate, latency, 32);
    let before = runtime.run(16, PumpPolicy::Every(1)).unwrap().pcm;
    assert_eq!(runtime.strip_control_faults(), 0);
    check_pdc(&before, 0, 37);
    let before_wav = wav(&f, &root, rate, latency, 32, "depth-pdc-before.wav");
    check_pdc(&before_wav, 73, 0);

    bake(&mut f.controller, driver, assignment);
    let mut baked_runtime = rt(&f, &root, rate, latency, 64);
    let after = baked_runtime.run(8, PumpPolicy::Every(1)).unwrap().pcm;
    assert_eq!(baked_runtime.strip_control_faults(), 0);
    check_pdc(&after, 0, 37);
    assert_eq!(after, before);
    let after_wav = wav(&f, &root, rate, latency, 64, "depth-pdc-after.wav");
    check_pdc(&after_wav, 73, 0);
    assert_eq!(after_wav, before_wav);
    fs::remove_dir_all(root).unwrap();
}

#[path = "baked_depth/capture.rs"]
mod capture;
