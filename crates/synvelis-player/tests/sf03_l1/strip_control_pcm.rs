//! Ordinary routing callback with authored Fader, not a mock processor.

use synvelis_project::{
    BeatPoint, MASTER_FADER_RAW, ModulationAssignmentId, ParameterRole, ParameterTargetId,
    Polarity, Range, SessionFrame, SourceKind, Transform,
    control::bake::{BakePreviewIntent, prepare_bake},
};

use super::*;

fn add_step(c: &mut ProjectController, target: ParameterTargetId) -> ModulationAssignmentId {
    add_source(
        c,
        target,
        SourceKind::StepSeq {
            values: vec![0.0, 1.0],
            step: BeatPoint::new(1, 512).unwrap(),
        },
    )
}

fn add_source(
    c: &mut ProjectController,
    target: ParameterTargetId,
    kind: SourceKind,
) -> ModulationAssignmentId {
    apply(c, ProjectOp::SetParameterBase { target, value: 0.5 });
    apply(
        c,
        ProjectOp::AddModulationSource {
            owner: ControlOwner::Project,
            kind,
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

fn loop_fixture(label: &str) -> (PathBuf, ProjectController, synvelis_project::TrackId) {
    let root = scratch(label);
    let mut c = controller();
    let source_id = import_stereo(&mut c, &root, "period.wav", 64)
        .commit
        .source_id;
    let (track, lane_id) = add_track_strip(&mut c);
    let mut playback = natural_playback(10, 3);
    playback.mapping = PlaybackMapping::Loop;
    apply(
        &mut c,
        ProjectOp::AddClip {
            lane_id,
            source_id,
            placement: media_placement(0, 10_000, 48_000),
            playback,
        },
    );
    (root, c, track)
}

fn gain(frame: usize) -> f32 {
    if (frame * 512 / 24_000) % 2 == 1 {
        0.75
    } else {
        0.5
    }
}

fn prepared_master(
    label: &str,
) -> (
    PathBuf,
    synvelis_player::routing_engine::RoutingControl,
    synvelis_player::routing_engine::RoutingRt,
) {
    let (root, mut c, _) = loop_fixture(label);
    add_step(&mut c, ParameterTargetId::new(MASTER_FADER_RAW));
    let (mut control, rt) = loop_engine().split_rt_ownership();
    let rev = c.live_revision();
    let build = control
        .prepare(
            &request(1, rev),
            c.live(),
            rev,
            deps_for(c.live(), &root.join("media")),
        )
        .unwrap()
        .expect_built();
    control.publish(build, c.live(), rev).unwrap();
    (root, control, rt)
}

#[test]
fn rt_current_master_requires_the_same_runtime_even_for_equal_clocks() {
    use synvelis_player::routing_engine::MasterQueueError;
    use synvelis_project::control::ManualReference;

    let (root, mut control, mut rt) = prepared_master("master-ticket");
    let (other_root, mut other, mut other_rt) = prepared_master("other-master-ticket");
    for (ctl, callback) in [(&mut control, &mut rt), (&mut other, &mut other_rt)] {
        ctl.collect();
        assert_no_alloc::assert_no_alloc(|| callback.process(LOOP_BLOCK).unwrap());
    }
    let head = control.observed_callback().unwrap();
    let foreign = other.observed_callback().unwrap();
    assert_eq!(head.block, foreign.block);
    assert_eq!(head.device_end, foreign.device_end);
    let role = ParameterRole::Fader;
    let reference = ManualReference::held(0.25);
    assert_eq!(
        control
            .queue_master_reference(&foreign, head.device_end, role, reference)
            .unwrap_err(),
        MasterQueueError::Stale
    );
    let queued = control
        .queue_master_reference(&head, head.device_end, role, reference)
        .unwrap();
    let revoked = other
        .queue_master_reference(&foreign, foreign.device_end, role, reference)
        .unwrap();
    assert!(revoked.cancel_pending());
    for (ctl, callback) in [(&mut control, &mut rt), (&mut other, &mut other_rt)] {
        ctl.collect();
        assert_no_alloc::assert_no_alloc(|| callback.process(LOOP_BLOCK).unwrap());
    }
    let actual = control.observed_callback().unwrap();
    let other_call = other.observed_callback().unwrap();
    assert!(!queued.cancel_pending());
    assert!(queued.delivered_in(&actual));
    assert!(!queued.delivered_in(&other_call));
    assert!(!revoked.delivered_in(&other_call));
    assert!(!revoked.delivered_in(&actual));
    fs::remove_dir_all(root).unwrap();
    fs::remove_dir_all(other_root).unwrap();
}

#[test]
fn rt_current_master_reference_is_revocable_single_use_and_pre_modulation() {
    use synvelis_player::routing_engine::MasterQueueError;
    use synvelis_project::control::ManualReference;

    let (root, mut control, mut rt) = prepared_master("current-master");
    let device = control.device_input().unwrap();
    let mut start = 0;
    let mut process = |control: &mut synvelis_player::routing_engine::RoutingControl,
                       rt: &mut synvelis_player::routing_engine::RoutingRt,
                       reference: f32| {
        control.collect();
        assert_eq!(control.rt_status().plan_retire_overflows, 0);
        assert_no_alloc::assert_no_alloc(|| rt.process(LOOP_BLOCK).unwrap());
        let output = rt.output_reader(device).unwrap();
        for ch in 0..2 {
            for i in 0..LOOP_BLOCK {
                let frame = start + i;
                let dry = synvelis_player::fixture::fixture_sample_f32(ch, 10 + frame % 3);
                let modulation = gain(frame) - 0.5;
                assert_eq!(
                    output.data.channel(ch).unwrap()[i].to_bits(),
                    (dry * (reference + modulation)).to_bits(),
                    "frame {frame}, channel {ch}"
                );
            }
        }
        start += LOOP_BLOCK;
    };
    process(&mut control, &mut rt, 0.5);
    let fader = ParameterRole::Fader;
    let manual = ManualReference::held(0.125);
    let first = control.observed_callback().unwrap();
    let queued = control
        .queue_master_reference(&first, first.device_end, fader, manual)
        .unwrap();
    assert!(!queued.delivered_in(&first));
    assert_eq!(
        control
            .queue_master_reference(&first, first.device_end, fader, ManualReference::held(1.0))
            .unwrap_err(),
        MasterQueueError::QueueFull
    );
    process(&mut control, &mut rt, 0.125);
    let second = control.observed_callback().unwrap();
    assert!(queued.delivered_in(&second));
    process(&mut control, &mut rt, 0.5);
    let third = control.observed_callback().unwrap();
    assert!(!queued.delivered_in(&third));
    drop(queued);
    assert_eq!(
        control
            .queue_master_reference(&second, second.device_end, fader, manual)
            .unwrap_err(),
        MasterQueueError::Stale
    );
    assert_eq!(
        control
            .queue_master_reference(&third, first.device_end, fader, manual)
            .unwrap_err(),
        MasterQueueError::Stale
    );
    assert_eq!(
        control
            .queue_master_reference(&third, third.device_end, ParameterRole::Pan, manual)
            .unwrap_err(),
        MasterQueueError::Unsupported
    );
    drop(
        control
            .queue_master_reference(&third, third.device_end, fader, manual)
            .unwrap(),
    );
    process(&mut control, &mut rt, 0.5);
    let fourth = control.observed_callback().unwrap();
    let manual_return = ManualReference {
        value: 0.0,
        automation_weight: 0.5,
    };
    let returned = control
        .queue_master_reference(&fourth, fourth.device_end, fader, manual_return)
        .unwrap();
    process(&mut control, &mut rt, 0.25);
    let fifth = control.observed_callback().unwrap();
    assert!(returned.delivered_in(&fifth));
    drop(returned);
    let missed = control
        .queue_master_reference(&fifth, fifth.device_end, fader, manual)
        .unwrap();
    rt.process(0).unwrap();
    process(&mut control, &mut rt, 0.5);
    assert!(!missed.delivered_in(&control.observed_callback().unwrap()));
    assert_eq!(rt.strip_control_faults(), 0);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn split_baked_strip_callback_is_allocation_free_and_sample_exact() {
    let (root, mut c, _) = loop_fixture("baked-strip-rt");
    let target = ParameterTargetId::new(MASTER_FADER_RAW);
    let assignment = add_step(&mut c, target);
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
    let command = prepare_bake(intent, &c, || false)
        .unwrap()
        .into_command(&c)
        .unwrap();
    c.apply(command).unwrap();
    let (mut control, mut rt) = loop_engine().split_rt_ownership();
    let rev = c.live_revision();
    let prepared = control
        .prepare(
            &request(1, rev),
            c.live(),
            rev,
            deps_for(c.live(), &root.join("media")),
        )
        .unwrap()
        .expect_built();
    control.publish(prepared, c.live(), rev).unwrap();
    let device = control.device_input().unwrap();
    assert_no_alloc::permit_alloc(|| {});
    rt.process(LOOP_BLOCK).unwrap();
    assert_eq!(
        control.observed_callback().unwrap().block.call_start_frame,
        0
    );
    let mut actual = [0.0_f32; 4096];
    assert_no_alloc::assert_no_alloc(|| {
        for chunk in actual.as_chunks_mut::<LOOP_BLOCK>().0 {
            rt.process(LOOP_BLOCK).unwrap();
            let output = rt.output_reader(device).unwrap();
            chunk.copy_from_slice(&output.data.channel(0).unwrap()[..LOOP_BLOCK]);
        }
    });
    for (i, sample) in actual.into_iter().enumerate() {
        let frame = i + LOOP_BLOCK;
        let dry = synvelis_player::fixture::fixture_sample_f32(0, 10 + frame % 3);
        assert_eq!(
            sample.to_bits(),
            (dry * gain(frame)).to_bits(),
            "frame {frame}"
        );
    }
    assert_eq!(control.strip_control_faults(), 0);
    assert_eq!(rt.strip_control_faults(), 0);
    assert_eq!(control.strip_control_unqualified_frames(), 0);
    assert_eq!(rt.strip_control_unqualified_frames(), 0);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn dynamic_fader_changes_post_send_but_never_pre_send_signal() {
    for tap in [SendTap::PreFader, SendTap::PostFader] {
        let (root, mut c, track) = loop_fixture("strip-send-rt");
        let strip = strip_of_track(c.live(), track);
        let target = c
            .live()
            .control
            .targets
            .values()
            .find(|t| t.owner == ControlOwner::Strip(strip) && t.role == ParameterRole::Fader)
            .unwrap()
            .id;
        add_step(&mut c, target);
        wire_group_send_tap(&mut c, track, tap, 0.5);
        // A group is not implicitly routed to Master. Connect its real
        // output so the audible send contribution is independently observed.
        let master = c.live().routing.buses[&c.live().routing.master].strip;
        let group = c
            .live()
            .routing
            .buses
            .values()
            .find(|bus| bus.strip != master)
            .unwrap()
            .strip;
        let source = strip_port(c.live(), group, PortDirection::Output, PortRole::Main);
        let destination = strip_port(c.live(), master, PortDirection::Input, PortRole::Main);
        apply(
            &mut c,
            ProjectOp::AddConnection {
                source,
                destination,
                kind: synvelis_project::ConnectionKind::Main,
                channel_map: None,
            },
        );
        let mut engine = loop_engine();
        let rev = c.live_revision();
        let prepared = engine
            .prepare(
                &request(1, rev),
                c.live(),
                rev,
                deps_for(c.live(), &root.join("media")),
            )
            .unwrap()
            .expect_built();
        engine.publish(prepared, c.live(), rev).unwrap();
        let pcm = engine.run(16, PumpPolicy::Every(0)).unwrap().pcm;
        for (channel, plane) in pcm.iter().enumerate() {
            for (frame, sample) in plane.iter().enumerate() {
                let dry = synvelis_player::fixture::fixture_sample_f32(channel, 10 + frame % 3);
                let post = dry * gain(frame);
                let sent = if tap == SendTap::PreFader { dry } else { post } * 0.5;
                assert_eq!(
                    sample.to_bits(),
                    (post + sent).to_bits(),
                    "{tap:?} frame {frame}/{channel}"
                );
            }
        }
        assert_eq!(engine.strip_control_faults(), 0);
        fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn edited_strip_assignment_rebuilds_and_rejects_previous_prepared_plan() {
    let (root, mut c, _) = loop_fixture("strip-rebuild");
    let target = ParameterTargetId::new(MASTER_FADER_RAW);
    let assignment = add_step(&mut c, target);
    let mut engine = loop_engine();
    let media = root.join("media");
    let rev = c.live_revision();
    let before_key = routing_fingerprint(c.live());
    let deps = |project: &Project| deps_for(project, &media);
    let prepared = engine
        .prepare(&request(1, rev), c.live(), rev, deps(c.live()))
        .unwrap()
        .expect_built();
    engine.publish(prepared, c.live(), rev).unwrap();
    let pcm_before = engine.run(8, PumpPolicy::Every(0)).unwrap().pcm;
    let active = engine.rt_status().active_generation;

    let obsolete = engine
        .prepare(&request(2, rev), c.live(), rev, deps(c.live()))
        .unwrap()
        .expect_built();
    apply(
        &mut c,
        ProjectOp::SetModulationAssignment {
            id: assignment,
            depth: Some(0.125),
            enabled: None,
        },
    );
    let new_rev = c.live_revision();
    assert_ne!(routing_fingerprint(c.live()), before_key);
    assert_eq!(
        engine.publish(obsolete, c.live(), new_rev).unwrap_err(),
        RoutingFault::StaleProjectSnapshot,
    );
    engine.seek(0);
    assert_eq!(engine.run(8, PumpPolicy::Every(0)).unwrap().pcm, pcm_before,);
    assert_eq!(engine.rt_status().active_generation, active);

    let fresh = engine
        .prepare(&request(3, new_rev), c.live(), new_rev, deps(c.live()))
        .unwrap()
        .expect_built();
    engine.publish(fresh, c.live(), new_rev).unwrap();
    engine.seek(0);
    let pcm_after = engine.run(8, PumpPolicy::Every(0)).unwrap().pcm;
    assert_ne!(pcm_before, pcm_after);
    assert!(engine.rt_status().active_generation > active);
    for (channel, plane) in pcm_after.iter().enumerate() {
        for (frame, sample) in plane.iter().enumerate() {
            let dry = synvelis_player::fixture::fixture_sample_f32(channel, 10 + frame % 3);
            let expected_gain = if (frame * 512 / 24_000) % 2 == 1 {
                0.625_f32
            } else {
                0.5_f32
            };
            assert_eq!(sample.to_bits(), (dry * expected_gain).to_bits());
        }
    }
    apply(
        &mut c,
        ProjectOp::SetProjectName {
            name: "view-only rename".into(),
        },
    );
    let rename_rev = c.live_revision();
    let renamed = engine
        .prepare(
            &request(4, rename_rev),
            c.live(),
            rename_rev,
            deps(c.live()),
        )
        .unwrap();
    assert!(matches!(
        renamed,
        synvelis_player::routing_engine::RoutingPrepare::Equivalent(_)
    ));
    assert_eq!(engine.strip_control_faults(), 0);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn ordinary_macro_and_square_fader_reach_actual_callback_samples() {
    let kinds = [
        SourceKind::Macro { value: 0.5 },
        SourceKind::Lfo {
            rate: BeatPoint::new(1, 256).unwrap(),
            shape: synvelis_project::LfoShape::Square,
            bipolar: true,
        },
    ];
    for (case, kind) in kinds.into_iter().enumerate() {
        let (root, mut c, _) = loop_fixture("strip-macro-square");
        let target = ParameterTargetId::new(MASTER_FADER_RAW);
        add_source(&mut c, target, kind);
        let mut engine = loop_engine();
        let rev = c.live_revision();
        let prepared = engine
            .prepare(
                &request(1, rev),
                c.live(),
                rev,
                deps_for(c.live(), &root.join("media")),
            )
            .unwrap()
            .expect_built();
        engine.publish(prepared, c.live(), rev).unwrap();
        let pcm = engine.run(16, PumpPolicy::Every(0)).unwrap().pcm;
        for (channel, plane) in pcm.iter().enumerate() {
            for (frame, sample) in plane.iter().enumerate() {
                let dry = synvelis_player::fixture::fixture_sample_f32(channel, 10 + frame % 3);
                let gain = if case == 0 {
                    0.625_f32
                } else if (frame * 512 / 24_000) % 2 == 0 {
                    0.75_f32
                } else {
                    0.25_f32
                };
                assert_eq!(
                    sample.to_bits(),
                    (dry * gain).to_bits(),
                    "case {case} frame {frame}"
                );
            }
        }
        assert_eq!(engine.strip_control_faults(), 0);
        fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn piecewise_tempo_changes_both_live_control_time_and_captured_bake_coordinates() {
    let (root, mut c, _) = loop_fixture("strip-tempo");
    let target = ParameterTargetId::new(MASTER_FADER_RAW);
    let assignment = add_step(&mut c, target);
    let prior = routing_fingerprint(c.live());
    // Default 960 PPQN, 120 BPM; tick 4 is frame 100 at 48 kHz.
    apply(
        &mut c,
        ProjectOp::AddTempoEvent {
            tick: 4,
            bpm_milli: 60_000,
        },
    );
    assert_ne!(routing_fingerprint(c.live()), prior);
    let media = root.join("media");
    let play = |c: &ProjectController| {
        let mut engine = loop_engine();
        let revision = c.live_revision();
        let prepared = engine
            .prepare(
                &request(1, revision),
                c.live(),
                revision,
                deps_for(c.live(), &media),
            )
            .unwrap()
            .expect_built();
        engine.publish(prepared, c.live(), revision).unwrap();
        let pcm = engine.run(16, PumpPolicy::Every(0)).unwrap().pcm;
        assert_eq!(engine.strip_control_faults(), 0);
        pcm
    };
    let before = play(&c);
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
    let prepared = prepare_bake(intent, &c, || false).unwrap();
    let command = prepared.into_command(&c).unwrap();
    c.apply(command).unwrap();
    assert_eq!(play(&c), before);
    for (channel, plane) in before.iter().enumerate() {
        for (frame, sample) in plane.iter().enumerate() {
            // Independent piecewise rational beat, no production TempoMap or
            // evaluator borrowed for the numerical oracle.
            let cell = if frame < 100 {
                frame * 512 / 24_000
            } else {
                (frame + 100) * 512 / 48_000
            };
            let gain = if cell % 2 == 0 { 0.5_f32 } else { 0.75_f32 };
            let dry = synvelis_player::fixture::fixture_sample_f32(channel, 10 + frame % 3);
            assert_eq!(sample.to_bits(), (dry * gain).to_bits(), "frame {frame}");
        }
    }
    fs::remove_dir_all(root).unwrap();
}

/// Test-only processing delay with the same declared and applied length.
/// No calls into the host or allocator from the callback.
struct AppliedDelay {
    latency: u32,
    rings: [Vec<f32>; 2],
    cursor: [usize; 2],
}

impl AppliedDelay {
    fn new(latency: u32) -> Self {
        Self {
            latency,
            rings: std::array::from_fn(|_| vec![0.0; usize::try_from(latency).unwrap()]),
            cursor: [0; 2],
        }
    }
}

impl ruviform_audio::typed::GraphProcessor for AppliedDelay {
    fn latency(&self) -> u32 {
        self.latency
    }

    fn process(
        &mut self,
        io: &mut ruviform_audio::typed::NodeIo<'_>,
        _ctx: &ruviform_rt::RtContext,
    ) {
        let input = io.input(0);
        let mut output = io.output(0).unwrap();
        for channel in 0..2 {
            let src = input
                .as_ref()
                .and_then(|input| input.channel(channel))
                .unwrap();
            let dst = output.channel_mut(channel).unwrap();
            let ring = &mut self.rings[channel];
            let pos = &mut self.cursor[channel];
            for (dry, wet) in src.iter().zip(dst) {
                *wet = ring[*pos];
                ring[*pos] = *dry;
                *pos = (*pos + 1) % ring.len();
            }
        }
    }
}

#[test]
fn split_nonzero_pdc_callback_is_allocation_free_and_sample_exact() {
    let (root, mut c, track) = loop_fixture("strip-pdc-noalloc");
    let target = ParameterTargetId::new(MASTER_FADER_RAW);
    add_step(&mut c, target);
    let strip = strip_of_track(c.live(), track);
    apply(
        &mut c,
        ProjectOp::InsertProcessor {
            strip_id: strip,
            index: 0,
            name: "actual latency ring".into(),
            binding: synvelis_project::ProcessorBinding::Unresolved {
                descriptor: "test.latency-ring".into(),
            },
            sidechain_input: false,
        },
    );
    let processor = *c.live().routing.processors.keys().next().unwrap();
    let latency = 37_u32;
    let mut host = synvelis_player::StaticProcessorHost::new();
    host.insert(processor, Box::new(AppliedDelay::new(latency)));
    let mut engine = loop_engine();
    engine.set_processor_host(Box::new(host));
    let (mut control, mut rt) = engine.split_rt_ownership();
    let rev = c.live_revision();
    let prepared = control
        .prepare(
            &request(1, rev),
            c.live(),
            rev,
            deps_for(c.live(), &root.join("media")),
        )
        .unwrap()
        .expect_built();
    control.publish(prepared, c.live(), rev).unwrap();
    let device = control.device_input().unwrap();
    assert_no_alloc::permit_alloc(|| {});
    rt.process(LOOP_BLOCK).unwrap();
    assert_eq!(control.non_finite_output_frames(), LOOP_BLOCK as u64);
    assert_eq!(control.rt_status().fault_flags, 0);
    assert!(control.observed_callback().is_none());
    let delay = usize::try_from(latency).unwrap();
    let mut actual = [0.0_f32; 4096];
    assert_no_alloc::assert_no_alloc(|| {
        for chunk in actual.as_chunks_mut::<LOOP_BLOCK>().0 {
            rt.process(LOOP_BLOCK).unwrap();
            let output = rt.output_reader(device).unwrap();
            chunk.copy_from_slice(&output.data.channel(0).unwrap()[..LOOP_BLOCK]);
        }
    });
    for (i, sample) in actual.into_iter().enumerate() {
        let frame = i + LOOP_BLOCK;
        if let Some(logical) = frame.checked_sub(delay) {
            let dry = synvelis_player::fixture::fixture_sample_f32(0, 10 + logical % 3);
            assert_eq!(
                sample.to_bits(),
                (dry * gain(logical)).to_bits(),
                "logical frame {logical}"
            );
        } else {
            assert_eq!(sample.abs().to_bits(), 0);
        }
    }
    assert_eq!(control.strip_control_faults(), 0);
    assert_eq!(rt.strip_control_faults(), 0);
    assert_eq!(control.strip_control_unqualified_frames(), 0);
    assert_eq!(rt.strip_control_unqualified_frames(), 0);
    fs::remove_dir_all(root).unwrap();
}

fn install_baked_depth_for_loop(c: &mut ProjectController) {
    use synvelis_project::{AutomationTimeScope, ParamMapping, ValueKind};
    apply(
        c,
        ProjectOp::AddParameterTarget {
            name: "internal depth".into(),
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
        .find(|target| target.name == "internal depth")
        .unwrap()
        .id;
    let assignment = add_step(c, driver);
    let fader = ParameterTargetId::new(MASTER_FADER_RAW);
    apply(
        c,
        ProjectOp::SetParameterBase {
            target: fader,
            value: 0.5,
        },
    );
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
            target: fader,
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
        target: driver,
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

#[test]
fn baked_generic_depth_only_split_callback_is_allocation_free_and_sample_exact() {
    let (root, mut c, _) = loop_fixture("baked-depth-rt");
    install_baked_depth_for_loop(&mut c);

    let (mut control, mut runtime) = loop_engine().split_rt_ownership();
    let revision = c.live_revision();
    let prepared = control
        .prepare(
            &request(1, revision),
            c.live(),
            revision,
            deps_for(c.live(), &root.join("media")),
        )
        .unwrap()
        .expect_built();
    control.publish(prepared, c.live(), revision).unwrap();
    let port = control.device_input().unwrap();
    assert_no_alloc::permit_alloc(|| {});
    runtime.process(LOOP_BLOCK).unwrap();
    let mut actual = [0.0_f32; 4096];
    assert_no_alloc::assert_no_alloc(|| {
        for chunk in actual.as_chunks_mut::<LOOP_BLOCK>().0 {
            runtime.process(LOOP_BLOCK).unwrap();
            let output = runtime.output_reader(port).unwrap();
            chunk.copy_from_slice(&output.data.channel(0).unwrap()[..LOOP_BLOCK]);
        }
    });
    for (i, sample) in actual.into_iter().enumerate() {
        let frame = i + LOOP_BLOCK;
        let dry = synvelis_player::fixture::fixture_sample_f32(0, 10 + frame % 3);
        let expected = dry * (0.5 + 0.5 * gain(frame));
        assert_eq!(sample.to_bits(), expected.to_bits());
    }
    assert_eq!(runtime.strip_control_faults(), 0);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn linked_clip_gain_actual_split_callback_is_allocation_free_and_sample_exact() {
    use synvelis_project::{AutomationTimeScope, MusicalDuration, MusicalTick};
    let root = scratch("clip-gain-noalloc");
    let mut c = controller();
    assert_eq!(c.live().ppqn.0, 960);
    let source_id = import_stereo(&mut c, &root, "natural.wav", 512)
        .commit
        .source_id;
    let (_, lane_id) = add_track_strip(&mut c);
    apply(
        &mut c,
        ProjectOp::AddClip {
            lane_id,
            source_id,
            placement: ClipPlacement {
                anchor: TimeAnchor::Musical(MusicalTick::new(0)),
                extent: ClipExtent::Musical(MusicalDuration::new(16).unwrap()),
            },
            playback: natural_playback(5, 400),
        },
    );
    let clip = *c.live().clips.keys().last().unwrap();
    apply(
        &mut c,
        ProjectOp::AddParameterTarget {
            name: "local amplitude".into(),
            owner: ControlOwner::Clip(clip),
            role: ParameterRole::ClipGain,
            time_scope: AutomationTimeScope::ClipLocal,
            kind: ValueKind::Continuous,
            mapping: ParamMapping::Linear,
            capability: None,
            base: 0.5,
        },
    );
    let target = synvelis_project::control::clip_gain::target_of(c.live(), clip).unwrap();
    let assignment = add_source(
        &mut c,
        target,
        SourceKind::StepSeq {
            values: vec![0.0, 1.0],
            step: BeatPoint::new(1, 480).unwrap(),
        },
    );
    let intent = BakePreviewIntent {
        project: c.live().project_id,
        revision: c.live_revision(),
        target,
        assignment,
        frames: Range::try_new(
            SessionFrame::new(48).unwrap(),
            SessionFrame::new(52).unwrap(),
        )
        .unwrap(),
        sample_rate: 48_000,
        max_points: 4,
    };
    let command = prepare_bake(intent, &c, || false)
        .unwrap()
        .into_command(&c)
        .unwrap();
    c.apply(command).unwrap();
    let (mut control, mut rt) = loop_engine().split_rt_ownership();
    let rev = c.live_revision();
    let prepared = control
        .prepare(
            &request(1, rev),
            c.live(),
            rev,
            deps_for(c.live(), &root.join("media")),
        )
        .unwrap()
        .expect_built();
    control.publish(prepared, c.live(), rev).unwrap();
    control.pump_prefetch();
    let device = control.device_input().unwrap();
    assert_no_alloc::permit_alloc(|| {});
    rt.process(LOOP_BLOCK).unwrap();
    let mut actual = [0.0_f32; 128];
    assert_no_alloc::assert_no_alloc(|| {
        for chunk in actual.as_chunks_mut::<LOOP_BLOCK>().0 {
            rt.process(LOOP_BLOCK).unwrap();
            let output = rt.output_reader(device).unwrap();
            chunk.copy_from_slice(&output.data.channel(0).unwrap()[..LOOP_BLOCK]);
        }
    });
    for (i, value) in actual.into_iter().enumerate() {
        let frame = i + LOOP_BLOCK;
        let gain = if frame / 50 % 2 == 1 {
            0.75_f32
        } else {
            0.5_f32
        };
        assert_eq!(
            value.to_bits(),
            (synvelis_player::fixture::fixture_sample_f32(0, 5 + frame) * gain).to_bits(),
            "frame {frame}"
        );
    }
    fs::remove_dir_all(root).unwrap();
}
