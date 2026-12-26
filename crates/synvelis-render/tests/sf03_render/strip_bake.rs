//! Ordinary routing player and reopened WAV, independent numeric gain oracle.

use std::sync::{Arc, Mutex};

use synvelis_player::fixture::fixture_sample_f32;
use synvelis_project::{
    AutomationTimeScope, BeatPoint, ControlOwner, MASTER_FADER_RAW, ModulationAssignmentId,
    ParamMapping, ParameterRole, ParameterTargetId, Polarity, Range, SessionFrame, SourceKind,
    Transform, ValueKind,
    control::bake::{BakePreviewIntent, prepare_bake},
};

use super::*;

#[path = "strip_bake/controller_mapping.rs"]
mod controller_mapping;

#[path = "strip_bake/random_hold_fractional.rs"]
mod random_hold_fractional;

fn assign_step(
    c: &mut ProjectController,
    target: ParameterTargetId,
    depth: f64,
) -> ModulationAssignmentId {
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
            depth,
            depth_source: None,
            polarity: Polarity::Bipolar,
            transform: Transform::Identity,
            enabled: true,
        },
    );
    *c.live().control.assignments.keys().next_back().unwrap()
}

fn bake(c: &mut ProjectController, target: ParameterTargetId, assignment: ModulationAssignmentId) {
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
    let command = prepare_bake(intent, c, || false)
        .unwrap()
        .into_command(c)
        .unwrap();
    c.apply(command).unwrap();
}

fn rt_pcm(
    c: &ProjectController,
    root: &Path,
    block: usize,
    start: u64,
    blocks: usize,
) -> Vec<Vec<f32>> {
    let mut config = engine_config(2);
    config.block_frames = block;
    let mut engine = RoutingEngine::new(config, RuntimeInstanceId(1), RuntimeClockEpochRef(1));
    let revision = c.live_revision();
    let deps = routing_deps(c.live(), &root.join("media"), &|_| Some(canonical_format()));
    let prepared = engine
        .prepare(&realtime_request(revision), c.live(), revision, deps)
        .unwrap()
        .expect_built();
    engine.publish(prepared, c.live(), revision).unwrap();
    if start != 0 {
        engine.run(1, PumpPolicy::Every(1)).unwrap();
        engine.seek(start);
    }
    let result = engine.run(blocks, PumpPolicy::Every(1)).unwrap();
    assert_eq!(engine.strip_control_faults(), 0);
    result.pcm
}

fn wav_pcm(
    c: &ProjectController,
    root: &Path,
    name: &str,
    start: u64,
    end: u64,
    block: u32,
) -> Vec<Vec<f32>> {
    wav_pcm_channels(c, root, name, start, end, block, 2)
}

fn wav_pcm_channels(
    c: &ProjectController,
    root: &Path,
    name: &str,
    start: u64,
    end: u64,
    block: u32,
    channels: u16,
) -> Vec<Vec<f32>> {
    let snapshot = RenderSnapshot::freeze(c, root.join("media"));
    let mut req = export_request(root.join(name), channels);
    req.range_start = start;
    req.range_end = end;
    req.preroll = start.min(17);
    req.max_block = block;
    let captured: Arc<Mutex<Option<Vec<Vec<f32>>>>> = Arc::new(Mutex::new(None));
    let capture = Arc::clone(&captured);
    let hooks = OutputHooks {
        expect_pcm: Some(Box::new(move |planes: &[Vec<f32>]| {
            *capture.lock().unwrap() = Some(planes.to_vec());
            true
        })),
        ..OutputHooks::default()
    };
    let receipt = completed(export(&snapshot, &req, hooks, &ExportJob::new()));
    assert!(receipt.verified.reopened);
    captured.lock().unwrap().take().unwrap()
}

fn assert_pcm(got: &[Vec<f32>], start: usize, len: usize) {
    assert_eq!(got.len(), 2);
    for (channel, plane) in got.iter().enumerate() {
        assert_eq!(plane.len(), len);
        for (i, &sample) in plane.iter().enumerate() {
            let frame = start + i;
            // 120 BPM at 48k, step width 1/512 beat. Select cells at
            // exact rational boundaries with integer arithmetic.
            let high = (frame * 512 / 24_000) % 2 == 1;
            let gain = if high { 0.75_f32 } else { 0.5_f32 };
            let angle = if high {
                std::f32::consts::FRAC_PI_4
            } else {
                std::f32::consts::FRAC_PI_2 * 0.25
            };
            let pan = if channel == 0 {
                angle.cos()
            } else {
                angle.sin()
            };
            let expected = fixture_sample_f32(channel, frame) * (gain * pan);
            assert_eq!(sample.to_bits(), expected.to_bits(), "at {frame}/{channel}");
        }
    }
}

#[test]
fn strip_bake_live_wav_before_after_and_seek_use_same_project_frame_grid() {
    let root = scratch("strip-bake");
    let mut c = controller();
    let source = import_stereo(&mut c, &root, 512);
    let lane = lane(&mut c);
    add_clip(&mut c, lane, source, 0, 512);
    let fader = ParameterTargetId::new(MASTER_FADER_RAW);
    let master_strip = c.live().routing.buses[&c.live().routing.master].strip;
    apply(
        &mut c,
        ProjectOp::SetParameterBase {
            target: fader,
            value: 0.5,
        },
    );
    apply(
        &mut c,
        ProjectOp::AddParameterTarget {
            name: "pan".into(),
            owner: ControlOwner::Strip(master_strip),
            role: ParameterRole::Pan,
            time_scope: AutomationTimeScope::ProjectMusical,
            kind: ValueKind::Continuous,
            mapping: ParamMapping::Linear,
            capability: None,
            base: 0.5,
        },
    );
    let pan = c
        .live()
        .control
        .targets
        .values()
        .find(|t| t.owner == ControlOwner::Strip(master_strip) && t.role == ParameterRole::Pan)
        .unwrap()
        .id;
    apply(
        &mut c,
        ProjectOp::SetParameterBase {
            target: pan,
            value: 0.25,
        },
    );
    let old_fingerprint = routing_fingerprint(c.live());
    let fader_source = assign_step(&mut c, fader, 0.25);
    let pan_source = assign_step(&mut c, pan, 0.25);
    assert_ne!(routing_fingerprint(c.live()), old_fingerprint);
    let original = c.live().clone();
    let live = rt_pcm(&c, &root, 64, 73, 2);
    assert_pcm(&live, 73, 128);
    let offline = wav_pcm(&c, &root, "before.wav", 73, 201, 32);
    assert_pcm(&offline, 73, 128);
    assert_eq!(live, offline);
    // Explicit mono sink maps graph channel 0; stereo Pan law upstream
    // still applies. The already independent stereo oracle proves the value.
    let mono = wav_pcm_channels(&c, &root, "before-mono.wav", 73, 201, 32, 1);
    assert_eq!(mono, vec![offline[0].clone()]);
    bake(&mut c, fader, fader_source);
    bake(&mut c, pan, pan_source);
    assert_eq!(c.live().control, original.control);
    assert_ne!(
        routing_fingerprint(c.live()),
        routing_fingerprint(&original)
    );
    let after = c.live().clone();
    let rebaked_live = rt_pcm(&c, &root, 128, 73, 1);
    let rebaked_wav = wav_pcm(&c, &root, "after.wav", 73, 201, 64);
    assert_pcm(&rebaked_live, 73, 128);
    assert_pcm(&rebaked_wav, 73, 128);
    assert_eq!(rebaked_live, live);
    assert_eq!(rebaked_wav, offline);
    let rebaked_mono = wav_pcm_channels(&c, &root, "after-mono.wav", 73, 201, 64, 1);
    assert_eq!(rebaked_mono, mono);
    assert!(c.undo().unwrap());
    assert!(c.undo().unwrap());
    assert_eq!(c.live(), &original);
    assert!(c.redo().unwrap());
    assert!(c.redo().unwrap());
    assert_eq!(c.live(), &after);
    assert_reopened_pcm(&mut c, &root, &live, &offline);
    fs::remove_dir_all(root).unwrap();
}

fn assert_reopened_pcm(
    c: &mut ProjectController,
    root: &Path,
    live: &[Vec<f32>],
    offline: &[Vec<f32>],
) {
    let bundle = root.join("bundle");
    let mut store = synvelis_project::DirectoryBundleStore::create(&bundle).unwrap();
    c.save(&mut store).unwrap();
    drop(store);
    let store = synvelis_project::DirectoryBundleStore::open_existing(bundle).unwrap();
    let mut reopened = controller();
    reopened.load(&store).unwrap();
    assert_eq!(reopened.live(), c.live());
    assert_eq!(rt_pcm(&reopened, root, 64, 73, 2), live);
    assert_eq!(
        wav_pcm(&reopened, root, "reopened.wav", 73, 201, 32),
        offline
    );
}

#[test]
fn advanced_master_mute_remains_authoritative_over_baked_dynamic_gain() {
    use synvelis_project::{ExplicitConversionPolicy, RoutingEdit, RoutingEditIntent, StripRef};
    let root = scratch("strip-bake-muted");
    let mut c = controller();
    let source = import_stereo(&mut c, &root, 512);
    let lane = lane(&mut c);
    add_clip(&mut c, lane, source, 0, 512);
    let fader = ParameterTargetId::new(MASTER_FADER_RAW);
    let master_strip = c.live().routing.buses[&c.live().routing.master].strip;
    let track = c.live().lanes[&lane].track_id;
    let track_strip = c.live().routing.strip_of_track(track).unwrap().id;
    apply(
        &mut c,
        ProjectOp::SetParameterBase {
            target: fader,
            value: 0.5,
        },
    );
    let assignment = assign_step(&mut c, fader, 0.25);
    bake(&mut c, fader, assignment);
    let capability_generation = port_capability_generation(c.live());
    apply(
        &mut c,
        ProjectOp::Routing {
            intent: RoutingEditIntent {
                operation_id: "enable-safe-path".into(),
                expected_port_capability_generation: capability_generation,
                edits: vec![RoutingEdit::SetSoloSafe {
                    strip: StripRef::Existing(track_strip),
                    solo_safe: true,
                }],
                approved_conversion: ExplicitConversionPolicy::None,
            },
        },
    );
    apply(
        &mut c,
        ProjectOp::SetStripMute {
            strip_id: master_strip,
            muted: true,
        },
    );
    assert!(c.live().routing.has_advanced_solo_policy());
    let live = rt_pcm(&c, &root, 64, 73, 2);
    let offline = wav_pcm(&c, &root, "muted.wav", 73, 201, 32);
    for pcm in [&live, &offline] {
        assert_eq!(pcm.len(), 2);
        assert!(
            pcm.iter().all(|plane| plane.len() == 128
                && plane.iter().all(|sample| sample.abs().to_bits() == 0))
        );
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn real_processing_latency_on_master_insert_compensates_after_authored_fader() {
    let root = scratch("strip-bake-latency");
    let mut c = controller();
    let source = import_stereo(&mut c, &root, 512);
    let lane = lane(&mut c);
    add_clip(&mut c, lane, source, 0, 512);
    let fader = ParameterTargetId::new(MASTER_FADER_RAW);
    apply(
        &mut c,
        ProjectOp::SetParameterBase {
            target: fader,
            value: 0.5,
        },
    );
    let assignment = assign_step(&mut c, fader, 0.25);
    let snapshot = RenderSnapshot::freeze(&c, root.join("media"));
    let mut req = export_request(root.join("pdc.wav"), 2);
    req.range_start = 73;
    req.range_end = 201;
    req.preroll = 17;
    req.max_block = 32;
    // This is real applied/declared processing latency, not a Delay effect.
    req.inserts
        .push(synvelis_render::spec::Insert::OnePole { a: 0.0, latency: 8 });
    let (receipt, before) = export_readback(&snapshot, &req, None);
    assert_eq!(receipt.capability.total_latency, 8);
    assert_eq!(receipt.render.frames_emitted, 128);
    assert_single_fader_pcm(&before, 73, 128, 48_000);
    bake(&mut c, fader, assignment);
    req.destination = root.join("pdc-baked.wav");
    req.max_block = 64;
    let (receipt, after) =
        export_readback(&RenderSnapshot::freeze(&c, root.join("media")), &req, None);
    assert_eq!(receipt.capability.total_latency, 8);
    assert_eq!(after, before);
    fs::remove_dir_all(root).unwrap();
}

fn export_readback(
    snapshot: &RenderSnapshot,
    req: &ExportRequest,
    host: Option<&mut dyn synvelis_player::ProcessorHost>,
) -> (synvelis_render::ExportReceipt, Vec<Vec<f32>>) {
    let pcm = Arc::new(Mutex::new(None));
    let capture = Arc::clone(&pcm);
    let hooks = OutputHooks {
        expect_pcm: Some(Box::new(move |planes: &[Vec<f32>]| {
            *capture.lock().unwrap() = Some(planes.to_vec());
            true
        })),
        ..OutputHooks::default()
    };
    let job = ExportJob::new();
    let outcome = match host {
        Some(host) => export_with_host(snapshot, req, hooks, &job, host),
        None => export(snapshot, req, hooks, &job),
    };
    let receipt = completed(outcome);
    assert!(receipt.verified.reopened);
    let found = pcm.lock().unwrap().take().unwrap();
    (receipt, found)
}

fn is_high(frame: usize, rate: u32) -> bool {
    ((frame * 1024) / usize::try_from(rate).unwrap()) % 2 == 1
}

fn assert_single_fader_pcm(pcm: &[Vec<f32>], start: usize, len: usize, rate: u32) {
    assert_eq!(pcm.len(), 2);
    for (channel, plane) in pcm.iter().enumerate() {
        assert_eq!(plane.len(), len);
        for (i, sample) in plane.iter().enumerate() {
            let frame = start + i;
            let gain = if is_high(frame, rate) {
                0.75_f32
            } else {
                0.5_f32
            };
            assert_eq!(
                sample.to_bits(),
                (fixture_sample_f32(channel, frame) * gain).to_bits()
            );
        }
    }
}

#[test]
fn authored_delay_effect_is_not_mistaken_for_pdc_and_keeps_its_audible_tail() {
    let root = scratch("strip-delay-effect");
    let mut c = controller();
    let source = import_stereo(&mut c, &root, 512);
    let lane = lane(&mut c);
    add_clip(&mut c, lane, source, 0, 512);
    let fader = ParameterTargetId::new(MASTER_FADER_RAW);
    apply(
        &mut c,
        ProjectOp::SetParameterBase {
            target: fader,
            value: 0.5,
        },
    );
    assign_step(&mut c, fader, 0.25);
    let mut req = export_request(root.join("effect.wav"), 2);
    req.inserts
        .push(synvelis_render::spec::Insert::Delay { frames: 8 });
    req.tail = Some(TailPolicy::Known(8));
    let snapshot = RenderSnapshot::freeze(&c, root.join("media"));
    let pcm = Arc::new(Mutex::new(None));
    let capture = Arc::clone(&pcm);
    let hooks = OutputHooks {
        expect_pcm: Some(Box::new(move |planes: &[Vec<f32>]| {
            *capture.lock().unwrap() = Some(planes.to_vec());
            true
        })),
        ..OutputHooks::default()
    };
    let receipt = completed(export(&snapshot, &req, hooks, &ExportJob::new()));
    assert_eq!(receipt.capability.total_latency, 0);
    assert_eq!(receipt.render.frames_emitted, 520);
    let found = pcm.lock().unwrap().take().unwrap();
    assert_eq!(found.len(), 2);
    for (channel, plane) in found.iter().enumerate() {
        assert_eq!(plane.len(), 520);
        for (output_frame, sample) in plane.iter().enumerate() {
            if let Some(frame) = output_frame.checked_sub(8) {
                let gain = if (frame * 512 / 24_000) % 2 == 1 {
                    0.75_f32
                } else {
                    0.5_f32
                };
                assert_eq!(
                    sample.to_bits(),
                    (fixture_sample_f32(channel, frame) * gain).to_bits()
                );
            } else {
                assert_eq!(sample.abs().to_bits(), 0);
            }
        }
    }
    fs::remove_dir_all(root).unwrap();
}

#[path = "strip_bake/pdc.rs"]
mod pdc;

#[path = "strip_bake/clip_gain.rs"]
mod clip_gain;
