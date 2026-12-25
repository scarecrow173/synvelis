//! Distinct low-level delay paths converge at the real PDC merge. The
//! expected fader values are derived from integer project frame cells.

use synvelis_player::{StaticProcessorHost, fixture::fixture_sample_f32};
use synvelis_project::{LaneId, ProcessorId, StripId};
use synvelis_render::processor::OnePoleProc;

use super::*;

struct Fixture {
    controller: ProjectController,
    processor: ProcessorId,
    authored: [(ParameterTargetId, ModulationAssignmentId); 2],
}

fn add_rate_clip(c: &mut ProjectController, lane: LaneId, source: SourceId, rate: u32) {
    apply(
        c,
        ProjectOp::AddClip {
            lane_id: lane,
            source_id: source,
            placement: media_placement(0, 2048, rate),
            playback: natural_playback(0, 2048),
        },
    );
}

fn fader(c: &ProjectController, strip: StripId) -> ParameterTargetId {
    c.live()
        .control
        .targets
        .values()
        .find(|target| {
            target.owner == ControlOwner::Strip(strip) && target.role == ParameterRole::Fader
        })
        .unwrap()
        .id
}

fn fixture(root: &Path, rate: u32) -> Fixture {
    let mut c = controller();
    let wav = root.join("two-path.wav");
    write_fixture(&wav, 2, rate, 2048).unwrap();
    let source = import_local(
        &mut c,
        &ImportRequest {
            path: wav,
            staging_root: root.join("staging"),
            media_root: root.join("media"),
            resume: None,
        },
    )
    .unwrap()
    .commit
    .source_id;
    let a = lane(&mut c);
    let b = lane(&mut c);
    add_rate_clip(&mut c, a, source, rate);
    add_rate_clip(&mut c, b, source, rate);
    let a = c
        .live()
        .routing
        .strip_of_track(c.live().lanes[&a].track_id)
        .unwrap()
        .id;
    let b = c
        .live()
        .routing
        .strip_of_track(c.live().lanes[&b].track_id)
        .unwrap()
        .id;
    apply(
        &mut c,
        ProjectOp::InsertProcessor {
            strip_id: a,
            index: 0,
            name: "declared and applied latency".into(),
            binding: synvelis_project::ProcessorBinding::Unresolved {
                descriptor: "test.onepole.delay".into(),
            },
            sidechain_input: false,
        },
    );
    let processor = *c.live().routing.processors.keys().next().unwrap();
    let a_fader = fader(&c, a);
    let b_fader = fader(&c, b);
    apply(
        &mut c,
        ProjectOp::SetParameterBase {
            target: a_fader,
            value: 0.5,
        },
    );
    apply(
        &mut c,
        ProjectOp::SetParameterBase {
            target: b_fader,
            value: 0.25,
        },
    );
    let a_assignment = assign_step(&mut c, a_fader, 0.25);
    let b_assignment = assign_step(&mut c, b_fader, 0.25);
    Fixture {
        controller: c,
        processor,
        authored: [(a_fader, a_assignment), (b_fader, b_assignment)],
    }
}

fn host(processor: ProcessorId, latency: u32) -> StaticProcessorHost {
    let mut host = StaticProcessorHost::new();
    // Real existing processing latency, not a synthetic capability-only
    // stub and not an audible delay effect.
    host.insert(processor, Box::new(OnePoleProc::new(0.0, latency, 2)));
    host
}

fn rt(fixture: &Fixture, root: &Path, rate: u32, latency: u32, block: usize) -> RoutingEngine {
    let config = EngineConfig {
        sample_rate: rate,
        channels: 2,
        block_frames: block,
    };
    let mut engine = RoutingEngine::new(config, RuntimeInstanceId(1), RuntimeClockEpochRef(1));
    publish_latency(&mut engine, fixture, root, rate, latency, 1);
    engine
}

fn publish_latency(
    engine: &mut RoutingEngine,
    fixture: &Fixture,
    root: &Path,
    rate: u32,
    latency: u32,
    request_id: u64,
) {
    engine.set_processor_host(Box::new(host(fixture.processor, latency)));
    let c = &fixture.controller;
    let canonical = |_: SourceId| {
        Some(AudioFormat {
            sample_rate: SampleRate::new(rate).unwrap(),
            ..canonical_format()
        })
    };
    let cfg = PrefetchConfig {
        sample_rate: rate,
        ..prefetch()
    };
    let deps = RoutingDeps {
        canonical_of: &canonical,
        clips: c
            .live()
            .clips
            .values()
            .map(|clip| prepare(c.live(), clip.source_id, &root.join("media"), &cfg).unwrap())
            .collect(),
        inputs: Vec::new(),
        engine_config_generation: 1,
        source_format_generation: 1,
    };
    let revision = c.live_revision();
    let mut request = realtime_request(revision);
    request.request_id = synvelis_project::RoutingBuildRequestId(request_id);
    let plan = engine
        .prepare(&request, c.live(), revision, deps)
        .unwrap()
        .expect_built();
    engine.publish(plan, c.live(), revision).unwrap();
}

fn bake_both(fixture: &mut Fixture, rate: u32) {
    let c = &mut fixture.controller;
    for (target, assignment) in fixture.authored {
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
            sample_rate: rate,
            max_points: 75,
        };
        let cmd = prepare_bake(intent, c, || false)
            .unwrap()
            .into_command(c)
            .unwrap();
        c.apply(cmd).unwrap();
    }
}

fn expected(channel: usize, frame: usize, rate: u32) -> f32 {
    let high = is_high(frame, rate);
    let a = if high { 0.75_f32 } else { 0.5_f32 };
    let b = if high { 0.5_f32 } else { 0.25_f32 };
    let dry = fixture_sample_f32(channel, frame);
    dry * a + dry * b
}

fn assert_compensated(
    pcm: &[Vec<f32>],
    rate: u32,
    start: usize,
    latency: usize,
    clean_beginning: bool,
) {
    assert_eq!(pcm.len(), 2);
    for (channel, plane) in pcm.iter().enumerate() {
        assert!(plane.len() > latency);
        for (output_frame, sample) in plane.iter().enumerate() {
            if let Some(logical) = output_frame.checked_sub(latency) {
                let frame = start + logical;
                assert_eq!(
                    sample.to_bits(),
                    expected(channel, frame, rate).to_bits(),
                    "rate {rate}, latency {latency}, output {output_frame}/{channel}"
                );
            } else if clean_beginning {
                assert_eq!(sample.abs().to_bits(), 0, "initial PDC fill");
            }
        }
    }
}

fn wav(
    fixture: &Fixture,
    root: &Path,
    rate: u32,
    latency: u32,
    block: u32,
    name: &str,
) -> Vec<Vec<f32>> {
    let mut req = export_request(root.join(name), 2);
    req.engine.sample_rate = rate;
    req.range_start = 73;
    req.range_end = 201;
    req.preroll = 17;
    req.max_block = block;
    let mut host = host(fixture.processor, latency);
    let (receipt, pcm) = export_readback(
        &RenderSnapshot::freeze(&fixture.controller, root.join("media")),
        &req,
        Some(&mut host),
    );
    assert_eq!(receipt.capability.total_latency, u64::from(latency));
    assert_eq!(receipt.render.frames_emitted, 128);
    pcm
}

#[test]
fn distinct_fader_node_times_align_under_real_pdc_and_bake_at_two_rates() {
    for (rate, latency) in [(48_000, 2_u32), (44_100, 3), (48_000, 257)] {
        let root = scratch("strip-pdc-two-paths");
        let mut f = fixture(&root, rate);
        let delay = usize::try_from(latency).unwrap();
        let mut engine = rt(&f, &root, rate, latency, 32);
        let before = engine.run(32, PumpPolicy::Every(1)).unwrap().pcm;
        assert_compensated(&before, rate, 0, delay, true);
        assert_eq!(engine.strip_control_faults(), 0);
        let offline = wav(&f, &root, rate, latency, 32, "before.wav");
        assert_compensated(&offline, rate, 73, 0, true);
        bake_both(&mut f, rate);
        let mut after = rt(&f, &root, rate, latency, 64);
        let baked = after.run(16, PumpPolicy::Every(1)).unwrap().pcm;
        assert_compensated(&baked, rate, 0, delay, true);
        assert_eq!(baked, before);
        assert_eq!(after.strip_control_faults(), 0);
        let baked_wav = wav(&f, &root, rate, latency, 64, "baked.wav");
        assert_compensated(&baked_wav, rate, 73, 0, true);
        assert_eq!(baked_wav, offline);

        // The pre-existing seek path does not clear all plugin/PDC
        // history. Compare the newly filled, settled interval after the
        // exact latency horizon; do not claim the old-history prefix.
        after.seek(73);
        let settled = after.run(16, PumpPolicy::Every(1)).unwrap().pcm;
        assert_compensated(&settled, rate, 73, delay, false);
        // Exactly the delayed strip's unqualified prefix is observable;
        // the undelayed strip never needs this refusal window.
        assert_eq!(after.strip_control_unqualified_frames(), u64::from(latency));
        assert_eq!(
            after.strip_control_faults(),
            u64::try_from(delay.div_ceil(64)).unwrap()
        );
        fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn explicit_rebuild_with_changed_processing_latency_binds_the_new_generation() {
    let root = scratch("strip-pdc-generation");
    let rate = 48_000;
    let f = fixture(&root, rate);
    let mut engine = rt(&f, &root, rate, 2, 32);
    let initial = engine.run(4, PumpPolicy::Every(1)).unwrap().pcm;
    assert_compensated(&initial, rate, 0, 2, true);
    let initial_gen = engine.rt_status().active_generation;
    assert_eq!(engine.strip_control_unqualified_frames(), 0);

    // Same project revision's explicit rebuild is the established
    // host reprepare path; the compiled plan now reports real latency 37.
    publish_latency(&mut engine, &f, &root, rate, 37, 2);
    engine.seek(73);
    let unqualified_before = engine.strip_control_unqualified_frames();
    let faults_before = engine.strip_control_faults();
    let settled = engine.run(16, PumpPolicy::Every(1)).unwrap().pcm;
    assert_compensated(&settled, rate, 73, 37, false);
    assert!(engine.rt_status().active_generation > initial_gen);
    assert_eq!(
        engine.strip_control_unqualified_frames() - unqualified_before,
        37
    );
    assert_eq!(engine.strip_control_faults() - faults_before, 2);
    fs::remove_dir_all(root).unwrap();
}

#[path = "pdc/baked_depth.rs"]
mod baked_depth;

#[path = "pdc/smooth_bake.rs"]
mod smooth_bake;

#[path = "pdc/random_hold.rs"]
mod random_hold;

#[path = "pdc/raw_lane.rs"]
mod raw_lane;
