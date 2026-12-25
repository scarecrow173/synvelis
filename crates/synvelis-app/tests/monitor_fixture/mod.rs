use ruviform_audio_core::{AudioFormat, ChannelLayout, SampleFormat, SampleRate};
use ruviform_ui::BackendReport;
use serde_json::json;
use synvelis_app::SynvelisApp;
use synvelis_player::{MonitorRtNodeConfig, monitor_rt::output::MonitorOutputCallback};
use synvelis_project::{ClockEpochId, ProjectOp};

pub(super) const FRAMES: usize = 128;

pub(super) fn fixture() -> (SynvelisApp, ClockEpochId) {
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

pub(super) fn install_click_output(
    app: &mut SynvelisApp,
    clock: ClockEpochId,
) -> MonitorOutputCallback {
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
