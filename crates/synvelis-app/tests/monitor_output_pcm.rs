//! Genuine app commands and typed monitor PCM, with no physical endpoint.
use ruviform_audio_core::{AudioFormat, ChannelLayout, SampleFormat, SampleRate};
use ruviform_ui::BackendReport;
use serde_json::json;
use sha2::{Digest, Sha256};
use stats_alloc::{INSTRUMENTED_SYSTEM, Region, StatsAlloc};
use std::{alloc::System, fs, path::Path};
use synvelis_app::{SynvelisApp, monitoring::MonitorOutputBindingError};
use synvelis_player::{
    MonitorRoute, MonitorRtNodeConfig, MonitorRtSchedule, MonitorRtSegment,
    fixture::wav_pcm16,
    import::{ImportRequest, import_local},
    lowering::EngineConfig,
    monitor_rt::output::{MonitorOutputCallback, MonitorOutputError},
};
use synvelis_project::{
    ClipExtent, ClipPlacement, ClipPlayback, ClockEpochId, MediaDuration, MediaTimeValue,
    PlaybackMapping, ProjectOp, SourceFrame, SourceRange, TimeAnchor,
};
use synvelis_render::{
    ExportJob, ExportRequest, OfflineRenderSupport, OutputHooks, RenderSnapshot, TailPolicy, export,
};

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
    let mut output = install_click_output(&mut app, clock);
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
    assert_active_metronome_does_not_change_real_master_wav();
    assert_count_in_join_preserves_only_a_continuous_monitor_pulse();
}

fn install_click_output(app: &mut SynvelisApp, clock: ClockEpochId) -> MonitorOutputCallback {
    app.install_monitor_output(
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
    .unwrap()
}

fn assert_count_in_join_preserves_only_a_continuous_monitor_pulse() {
    for (play_from, audible_frames) in [(1, FRAMES), (2, 25)] {
        let (mut app, clock) = fixture();
        let mut output = install_click_output(&mut app, clock);
        app.op_monitoring_session(&json!({
            "action":"start", "transport_start":play_from, "stop":960, "sample_rate":48000,
            "count_in_start":0, "count_in_end":1, "metronome":true,
        }))
        .unwrap();
        app.op_monitoring_transport(&json!({"action":"play"}))
            .unwrap();
        assert!(
            app.queue_monitor_output(clock, 0, route(0))
                .unwrap()
                .cue_queued
        );
        let master = [[0.25; FRAMES], [-0.125; FRAMES]];
        let input = [[0.75; FRAMES], [-0.5; FRAMES]];
        let (mut left, mut right) = ([0.0; FRAMES], [0.0; FRAMES]);
        output
            .process(
                &[&master[0], &master[1]],
                &[&input[0], &input[1]],
                &mut [&mut left, &mut right],
            )
            .unwrap();
        for frame in 0..FRAMES {
            // First accented beat: 128 samples of linear decay, period 12.
            let amplitude = f32::from(u8::try_from(FRAMES - frame).unwrap()) / 1024.0;
            let expected_pulse = if frame >= audible_frames {
                0.0
            } else if frame % 12 < 6 {
                amplitude
            } else {
                -amplitude
            };
            assert_eq!(left[frame].to_bits(), (0.25 + expected_pulse).to_bits());
            assert_eq!(right[frame].to_bits(), (-0.125 + expected_pulse).to_bits());
        }
    }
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

fn install_export_source(app: &mut SynvelisApp, root: &Path) {
    let wav_path = root.join("source.wav");
    let mut wav = wav_pcm16(2, 48_000, FRAMES);
    assert_eq!(wav.len(), 44 + FRAMES * 4);
    wav[44..].as_chunks_mut::<4>().0.fill([0, 16, 0, 240]);
    fs::write(&wav_path, wav).unwrap();
    let session = app.workspace_mut().session_mut();
    let source_id = import_local(
        session.controller_mut(),
        &ImportRequest {
            path: wav_path,
            staging_root: root.join("pending"),
            media_root: root.join("media"),
            resume: None,
        },
    )
    .unwrap()
    .commit
    .source_id;
    let lane_id = *session.project().lanes.keys().next().unwrap();
    let source_frames = i64::try_from(FRAMES).unwrap();
    session
        .apply(
            ProjectOp::AddClip {
                lane_id,
                source_id,
                placement: ClipPlacement {
                    anchor: TimeAnchor::Absolute(MediaTimeValue::new(0, 1, 48_000).unwrap()),
                    extent: ClipExtent::Absolute(
                        MediaDuration::new(source_frames, 1, 48_000).unwrap(),
                    ),
                },
                playback: ClipPlayback {
                    source_region: SourceRange::try_new(
                        SourceFrame::new(0).unwrap(),
                        SourceFrame::new(source_frames).unwrap(),
                    )
                    .unwrap(),
                    mapping: PlaybackMapping::Natural,
                },
            },
            session.revision(),
        )
        .unwrap();
}

fn render_master_file(app: &SynvelisApp, root: &Path, label: &str) -> Vec<u8> {
    let snapshot =
        RenderSnapshot::freeze(app.workspace().session().controller(), root.join("media"));
    let request = ExportRequest {
        engine: EngineConfig {
            sample_rate: 48_000,
            channels: 2,
            block_frames: FRAMES,
        },
        range_start: 0,
        range_end: u64::try_from(FRAMES).unwrap(),
        tail: Some(TailPolicy::None),
        preroll: 0,
        destination: root.join(label),
        replace_existing: false,
        wire_format: SampleFormat::S16,
        inserts: vec![],
        max_block: u32::try_from(FRAMES).unwrap(),
        clip_support: OfflineRenderSupport::Verified,
        plugin_state: None,
    };
    let result = export(
        &snapshot,
        &request,
        OutputHooks::default(),
        &ExportJob::new(),
    );
    assert!(result.is_completed(), "{result:?}");
    let bytes = fs::read(&request.destination).unwrap();
    assert_eq!(&bytes[..4], b"RIFF");
    assert_eq!(&bytes[36..40], b"data");
    assert_eq!(bytes.len(), 44 + FRAMES * 4);
    assert!(bytes[44..].iter().any(|&byte| byte != 0));
    bytes
}

// Keep this in the sole test of this binary: its global RT allocation
// instrument must not observe a concurrent export test.
fn assert_active_metronome_does_not_change_real_master_wav() {
    let (mut app, clock) = fixture();
    let root = synvelis_test_support::test_tmp_dir()
        .join(format!("synvelis-monitor-master-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    install_export_source(&mut app, &root);
    let revision = app.workspace().session().revision();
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

    let mut rendered = Vec::new();
    let master = [[0.25; FRAMES], [-0.125; FRAMES]];
    let capture = [[0.75; FRAMES], [-0.5; FRAMES]];
    for (sequence, metronome) in [(0, false), (1, true)] {
        app.op_monitoring_session(&json!({
            "action": "start", "transport_start": 0, "stop": 3840,
            "sample_rate": 48000, "metronome": metronome,
        }))
        .unwrap();
        app.op_monitoring_transport(&json!({"action": "play"}))
            .unwrap();
        assert_eq!(
            app.queue_monitor_output(clock, 0, route(sequence))
                .unwrap()
                .cue_queued,
            metronome
        );
        let mut left = [0.0; FRAMES];
        let mut right = [0.0; FRAMES];
        output
            .process(
                &[&master[0], &master[1]],
                &[&capture[0], &capture[1]],
                &mut [&mut left, &mut right],
            )
            .unwrap();
        let expected = if metronome {
            (0.375, 0.0)
        } else {
            (0.25, -0.125)
        };
        assert_eq!((left[0], right[0]), expected);
        rendered.push(render_master_file(
            &app,
            &root,
            if metronome { "on.wav" } else { "off.wav" },
        ));
        app.op_monitoring_session(&json!({"action": "stop"}))
            .unwrap();
    }
    assert_eq!(app.workspace().session().revision(), revision);
    assert_eq!(
        rendered[0], rendered[1],
        "monitor clicks must never reach master export"
    );
    assert_eq!(Sha256::digest(&rendered[0]), Sha256::digest(&rendered[1]));
    fs::remove_dir_all(&root).unwrap();
}

// App-selected monitor mix is an explicit nonpersistent choice. The
// negotiated callback consumes the real route tile derived from the frozen
// gate, not a fixture-authored InputAndPlayback tile.
fn begin_punch_test(app: &mut SynvelisApp) {
    app.op_monitoring_punch(&json!({"action":"set","punch_in":12,"punch_out":28}))
        .unwrap();
    app.op_monitoring_session(&json!({
        "action":"start","transport_start":0,"stop":40,"sample_rate":48000,
    }))
    .unwrap();
    app.op_monitoring_transport(&json!({"action":"play"}))
        .unwrap();
}

fn render_selected_route_block(
    app: &mut SynvelisApp,
    output: &mut MonitorOutputCallback,
    track: synvelis_project::TrackId,
    clock: ClockEpochId,
    start: i64,
    sequence: u64,
) -> [[f32; FRAMES]; 2] {
    app.queue_track_monitor_output(
        track,
        clock,
        start,
        sequence,
        u32::try_from(FRAMES).unwrap(),
    )
    .unwrap();
    let playback = [[0.25; FRAMES], [-0.125; FRAMES]];
    let capture = [[0.5; FRAMES], [-0.25; FRAMES]];
    let mut left = [0.0; FRAMES];
    let mut right = [0.0; FRAMES];
    output
        .process(
            &[&playback[0], &playback[1]],
            &[&capture[0], &capture[1]],
            &mut [&mut left, &mut right],
        )
        .unwrap();
    assert_eq!(playback, [[0.25; FRAMES], [-0.125; FRAMES]]);
    assert_eq!(capture, [[0.5; FRAMES], [-0.25; FRAMES]]);
    [left, right]
}

#[test]
fn app_explicit_monitor_mix_queues_real_punch_pcm_and_resets_on_stop() {
    for mix in ["exclusive", "sound_on_sound"] {
        let (mut app, clock) = fixture();
        let track = *app
            .workspace()
            .session()
            .project()
            .tracks
            .keys()
            .next()
            .unwrap();
        assert_eq!(app.op_monitoring_state()["tracks"][0]["mix"], "exclusive");
        let revision = app.workspace().session().revision();
        app.op_monitoring_set(&json!({"track":track.to_tagged(),"mix":mix}))
            .unwrap();
        assert_eq!(app.workspace().session().revision(), revision);
        let mut output = install_click_output(&mut app, clock);
        begin_punch_test(&mut app);
        let active_revision = app.workspace().session().revision();
        assert!(
            app.op_monitoring_set(&json!({"track":track.to_tagged(),"mix":"typo"}))
                .is_err()
        );
        assert!(
            app.op_monitoring_set(&json!({"track":track.to_tagged(),"mix":"exclusive"}))
                .is_err()
        );
        assert_eq!(app.op_monitoring_state()["tracks"][0]["mix"], mix);
        assert_eq!(app.workspace().session().revision(), active_revision);
        // 48k/960ppqn tempo 120 -> 25 frames per tick; [300,700) body.
        app.op_monitoring_transport(&json!({"action":"seek","position":10}))
            .unwrap();
        assert!(matches!(
            app.queue_track_monitor_output(track, clock, 990, 0, 128),
            Err(MonitorOutputBindingError::TrackTileUnavailable)
        ));
        let enter = render_selected_route_block(&mut app, &mut output, track, clock, 250, 0);
        app.op_monitoring_transport(&json!({"action":"seek","position":26}))
            .unwrap();
        let exit = render_selected_route_block(&mut app, &mut output, track, clock, 650, 1);
        let expected_mix = if mix == "sound_on_sound" {
            [0.75f32, -0.375]
        } else {
            [0.5f32, -0.25]
        };
        let expected_playback = [0.25f32, -0.125];
        for channel in 0..2 {
            for n in 0..FRAMES {
                let expected_enter = if n < 50 {
                    expected_playback[channel]
                } else {
                    expected_mix[channel]
                };
                let expected_exit = if n < 50 {
                    expected_mix[channel]
                } else {
                    expected_playback[channel]
                };
                assert_eq!(enter[channel][n].to_bits(), expected_enter.to_bits());
                assert_eq!(exit[channel][n].to_bits(), expected_exit.to_bits());
            }
        }
        assert_eq!(app.workspace().session().revision(), active_revision);
        app.op_monitoring_session(&json!({"action":"stop"}))
            .unwrap();
        assert_eq!(app.op_monitoring_state()["tracks"][0]["mix"], "exclusive");
    }
}

#[test]
fn app_selected_monitor_mix_does_not_admit_missing_input_or_ambiguous_loop_tile() {
    let (mut app, clock) = fixture();
    let track = *app
        .workspace()
        .session()
        .project()
        .tracks
        .keys()
        .next()
        .unwrap();
    app.op_monitoring_set(&json!({
        "track":track.to_tagged(),"mix":"sound_on_sound","input_output_ready":false,
    }))
    .unwrap();
    let mut output = install_click_output(&mut app, clock);
    begin_punch_test(&mut app);
    app.op_monitoring_transport(&json!({"action":"seek","position":16}))
        .unwrap();
    let state = app.op_monitoring_state();
    assert_eq!(state["tracks"][0]["route"], "playback");
    assert_eq!(state["tracks"][0]["notices"]["input_unavailable"], true);
    // The driver still supplies correctly shaped buffers; missing capability
    // means do not audibly admit its input, not fabricate a device signal.
    let pcm = render_selected_route_block(&mut app, &mut output, track, clock, 400, 0);
    assert_eq!(pcm, [[0.25; FRAMES], [-0.125; FRAMES]]);
    app.op_monitoring_session(&json!({"action":"stop"}))
        .unwrap();
    app.op_monitoring_set(&json!({"track":track.to_tagged(),"mix":"sound_on_sound"}))
        .unwrap();
    app.op_monitoring_session(&json!({
        "action":"start","transport_start":0,"stop":80,"sample_rate":48000,
        "loop_start":0,"loop_end":40,
    }))
    .unwrap();
    app.op_monitoring_transport(&json!({"action":"play"}))
        .unwrap();
    assert!(matches!(
        app.queue_track_monitor_output(track, clock, 400, 1, 128),
        Err(MonitorOutputBindingError::TrackTileUnavailable)
    ));
}
