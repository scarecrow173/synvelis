//! App-selected monitor mix and punch routing.

mod monitor_fixture;

use monitor_fixture::{FRAMES, fixture, install_click_output};
use serde_json::json;
use synvelis_app::{SynvelisApp, monitoring::MonitorOutputBindingError};
use synvelis_player::monitor_rt::output::MonitorOutputCallback;
use synvelis_project::ClockEpochId;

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
