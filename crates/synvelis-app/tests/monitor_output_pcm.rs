//! Genuine app commands and typed monitor PCM, with no physical endpoint.
use ruviform_audio_core::{AudioFormat, ChannelLayout, SampleFormat, SampleRate};
use ruviform_ui::BackendReport;
use serde_json::json;
use stats_alloc::{INSTRUMENTED_SYSTEM, Region, StatsAlloc};
use std::alloc::System;
use synvelis_app::{SynvelisApp, monitoring::MonitorOutputBindingError};
use synvelis_player::{
    MonitorRoute, MonitorRtNodeConfig, MonitorRtSchedule, MonitorRtSegment,
    monitor_rt::output::{MonitorOutputCallback, MonitorOutputError},
};
use synvelis_project::{ClockEpochId, ProjectOp};

#[global_allocator]
static ALLOC: &StatsAlloc<System> = &INSTRUMENTED_SYSTEM;

const FRAMES: usize = 128;

fn fixture() -> (SynvelisApp, ClockEpochId) {
    let mut app = SynvelisApp::new(BackendReport::available("headless", "monitor".into()));
    let session = app.workspace_mut().session_mut();
    for op in [
        ProjectOp::RegisterClockEpoch {
            description: "monitor-output".into(),
        },
        ProjectOp::AddTrack {
            name: "input".into(),
        },
    ] {
        session.apply(op, session.revision()).unwrap();
    }
    let clock = *session.project().clock_epochs.keys().next().unwrap();
    let track = *session.project().tracks.keys().next().unwrap();
    session
        .apply(
            ProjectOp::AddTrackStrip { track_id: track },
            session.revision(),
        )
        .unwrap();
    session
        .apply(ProjectOp::AddLane { track_id: track }, session.revision())
        .unwrap();
    app.op_monitoring_set(&json!({
        "track":track.to_tagged(), "monitor":"auto", "arm":"on", "input_output_ready":true,
    }))
    .unwrap();
    (app, clock)
}

fn route(sequence: u64) -> MonitorRtSchedule {
    MonitorRtSchedule::tile(
        sequence,
        128,
        &[MonitorRtSegment::new(0, 128, MonitorRoute::Playback)],
        FRAMES,
    )
    .unwrap()
}

fn start(app: &mut SynvelisApp) {
    app.op_monitoring_session(&json!({
        "action":"start", "transport_start":0, "stop":3840, "sample_rate":48000,
        "count_in_start":-960, "count_in_end":0, "metronome":true,
    }))
    .unwrap();
    app.op_monitoring_transport(&json!({"action":"play"}))
        .unwrap();
}

#[test]
fn app_count_in_and_playback_use_only_the_negotiated_monitor_pcm() {
    let (mut app, clock) = fixture();
    start(&mut app);
    assert_eq!(
        app.op_monitoring_state()["cue_output"]["status"],
        "unavailable"
    );
    assert!(matches!(
        app.queue_monitor_output(clock, -24_000, route(0)),
        Err(MonitorOutputBindingError::Unavailable)
    ));
    app.op_monitoring_session(&json!({"action":"stop"}))
        .unwrap();
    let mut output = app
        .install_monitor_output(
            clock,
            MonitorRtNodeConfig {
                format: AudioFormat {
                    sample_rate: SampleRate::new(48_000).unwrap(),
                    layout: ChannelLayout::Stereo,
                    sample_format: SampleFormat::F32,
                },
                max_block_frames: FRAMES,
                ramp_frames: 0,
                control_capacity: 4,
            },
        )
        .unwrap();
    let revision = app.workspace().session().revision();
    start(&mut app);

    let master = [[0.25; FRAMES], [-0.125; FRAMES]];
    let capture = [[0.75; FRAMES], [-0.5; FRAMES]];
    let mut left = [0.0; FRAMES];
    let mut right = [0.0; FRAMES];
    let master_planes = [&master[0][..], &master[1][..]];
    let capture_planes = [&capture[0][..], &capture[1][..]];
    assert!(
        app.queue_monitor_output(clock, -24_000, route(0))
            .unwrap()
            .cue_queued
    );
    output
        .process(
            &master_planes,
            &capture_planes,
            &mut [&mut left, &mut right],
        )
        .unwrap();
    assert_eq!((left[0], right[0]), (0.3125, -0.0625));
    // A repeated timeline position without an app seek cannot re-trigger
    // an already submitted cue. The following seek re-anchors explicitly.
    assert!(matches!(
        app.queue_monitor_output(clock, -24_000, route(1)),
        Err(MonitorOutputBindingError::Cue(_))
    ));

    // One physical-size callback crosses zero. The count-in has its
    // own half-open interval and the bar accent arrives exactly at +25.
    app.op_monitoring_transport(&json!({"action":"seek","position":-1}))
        .unwrap();
    app.queue_monitor_output(clock, -25, route(1)).unwrap();
    let region = Region::new(ALLOC);
    let processed = output.process(
        &master_planes,
        &capture_planes,
        &mut [&mut left, &mut right],
    );
    let delta = region.change();
    processed.unwrap();
    assert_eq!(
        (delta.allocations, delta.reallocations, delta.deallocations),
        (0, 0, 0)
    );
    assert_eq!(&left[..25], &master[0][..25]);
    assert_eq!((left[25], right[25]), (0.375, 0.0));

    assert_on_beat_pause_retracts_only_click(&mut app, clock, &mut output, &master, &capture);
    assert_eq!(master, [[0.25; FRAMES], [-0.125; FRAMES]]);
    assert_eq!(capture, [[0.75; FRAMES], [-0.5; FRAMES]]);
    assert_eq!(app.workspace().session().revision(), revision);
    assert_retired_callback_silences_pending_tile(&mut app, clock, &mut output, &master, &capture);
}

fn assert_on_beat_pause_retracts_only_click(
    app: &mut SynvelisApp,
    clock: ClockEpochId,
    output: &mut MonitorOutputCallback,
    master: &[[f32; FRAMES]; 2],
    capture: &[[f32; FRAMES]; 2],
) {
    let mut left = [0.0; FRAMES];
    let mut right = [0.0; FRAMES];
    for sequence in [2, 3] {
        app.op_monitoring_transport(&json!({"action":"seek", "position":960}))
            .unwrap();
        let beat = app.op_monitoring_state()["session"]["position_frame"]
            .as_i64()
            .unwrap();
        assert_eq!(beat, 24_000);
        assert!(
            app.queue_monitor_output(clock, beat, route(sequence))
                .unwrap()
                .cue_queued
        );
        if sequence == 3 {
            // Exactly the same on-beat pulse is scheduled again after an
            // explicit seek, then retired before this callback entry.
            app.op_monitoring_transport(&json!({"action":"pause"}))
                .unwrap();
        }
        output
            .process(
                &[&master[0], &master[1]],
                &[&capture[0], &capture[1]],
                &mut [&mut left, &mut right],
            )
            .unwrap();
        if sequence == 2 {
            assert_eq!((left[0], right[0]), (0.3125, -0.0625));
        } else {
            assert_eq!(left, master[0]);
            assert_eq!(right, master[1]);
        }
    }
}

fn assert_retired_callback_silences_pending_tile(
    app: &mut SynvelisApp,
    clock: ClockEpochId,
    output: &mut MonitorOutputCallback,
    master: &[[f32; FRAMES]; 2],
    capture: &[[f32; FRAMES]; 2],
) {
    // Normal Playback PCM above already proved the route while owned.
    // Leave an additional ordinary tile pending, detach the app sink
    // and call this retained callback only after detach returns.
    assert!(
        !app.queue_monitor_output(clock, 24_128, route(4))
            .unwrap()
            .cue_queued
    );
    app.detach_monitor_output();
    assert_eq!(
        app.op_monitoring_state()["cue_output"]["status"],
        "unavailable"
    );
    let original_master = *master;
    let original_capture = *capture;
    let mut left = [7.0; FRAMES];
    let mut right = [-9.0; FRAMES];
    assert!(matches!(
        output.process(
            &[&master[0], &master[1]],
            &[&capture[0], &capture[1]],
            &mut [&mut left, &mut right]
        ),
        Err(MonitorOutputError::Retired)
    ));
    assert_eq!(left.map(f32::to_bits), [0; FRAMES]);
    assert_eq!(right.map(f32::to_bits), [0; FRAMES]);
    assert_eq!(master, &original_master);
    assert_eq!(capture, &original_capture);
}
