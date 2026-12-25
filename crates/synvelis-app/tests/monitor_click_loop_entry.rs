//! Exact first entry into a frozen metronome loop through the genuine app
//! monitor output. All PCM is synthetic; no physical or GUI endpoint.
use ruviform_audio_core::{AudioFormat, ChannelLayout, SampleFormat, SampleRate};
use ruviform_ui::BackendReport;
use serde_json::json;
use synvelis_app::{SynvelisApp, monitoring::MonitorOutputBindingError};
use synvelis_player::{
    MonitorRoute, MonitorRtNodeConfig, MonitorRtSchedule, MonitorRtSegment,
    monitor_rt::{cue::CueError, output::MonitorOutputCallback},
};
use synvelis_project::{ClockEpochId, ProjectOp};

const MAX_FRAMES: usize = 128;

struct Fixture {
    app: SynvelisApp,
    clock: ClockEpochId,
    output: MonitorOutputCallback,
}

impl Fixture {
    fn new(loop_start: i64, loop_end: i64, count_in: bool) -> Self {
        let mut app = SynvelisApp::new(BackendReport::available("headless", "loop-cue".into()));
        let session = app.workspace_mut().session_mut();
        for op in [
            ProjectOp::RegisterClockEpoch {
                description: "loop-cue".into(),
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
            "track":track.to_tagged(),"monitor":"auto","arm":"on","input_output_ready":true,
        }))
        .unwrap();
        let output = app
            .install_monitor_output(
                clock,
                MonitorRtNodeConfig {
                    format: AudioFormat {
                        sample_rate: SampleRate::new(48_000).unwrap(),
                        layout: ChannelLayout::Stereo,
                        sample_format: SampleFormat::F32,
                    },
                    max_block_frames: MAX_FRAMES,
                    ramp_frames: 0,
                    control_capacity: 4,
                },
            )
            .unwrap();
        let mut params = json!({
            "action":"start","transport_start":0,"stop":960,"sample_rate":48000,
            "loop_start":loop_start,"loop_end":loop_end,"metronome":true,
        });
        if count_in {
            params["count_in_start"] = json!(-1);
            params["count_in_end"] = json!(0);
        }
        app.op_monitoring_session(&params).unwrap();
        app.op_monitoring_transport(&json!({"action":"play"}))
            .unwrap();
        Self { app, clock, output }
    }

    fn queue(
        &mut self,
        frame: i64,
        sequence: u64,
        frames: u32,
    ) -> Result<bool, MonitorOutputBindingError> {
        let route = MonitorRtSchedule::tile(
            sequence,
            frames,
            &[MonitorRtSegment::new(0, frames, MonitorRoute::Playback)],
            MAX_FRAMES,
        )
        .unwrap();
        self.app
            .queue_monitor_output(self.clock, frame, route)
            .map(|receipt| receipt.cue_queued)
    }

    fn render(&mut self, frames: usize, expected: impl Fn(usize) -> f32) {
        let playback = [vec![0.25; frames], vec![-0.125; frames]];
        let capture = [vec![0.75; frames], vec![-0.5; frames]];
        let (mut left, mut right) = (vec![0.0; frames], vec![0.0; frames]);
        self.output
            .process(
                &[&playback[0], &playback[1]],
                &[&capture[0], &capture[1]],
                &mut [&mut left, &mut right],
            )
            .unwrap();
        for index in 0..frames {
            assert_eq!(
                left[index].to_bits(),
                (0.25 + expected(index)).to_bits(),
                "left at {index}",
            );
            assert_eq!(
                right[index].to_bits(),
                (-0.125 + expected(index)).to_bits(),
                "right at {index}",
            );
        }
        assert_eq!(playback, [vec![0.25; frames], vec![-0.125; frames]]);
        assert_eq!(capture, [vec![0.75; frames], vec![-0.5; frames]]);
    }
}

// Independent, exactly representable amplitude oracle for the existing
// 4/4 accented cue: 128 frames, 12-frame square, linearly falling envelope.
fn accent(phase: usize) -> f32 {
    let remaining = u8::try_from(128 - phase).unwrap();
    let level = f32::from(remaining) / 1024.0;
    if phase % 12 < 6 { level } else { -level }
}

#[test]
fn exact_first_loop_wrap_after_count_in_is_a_legal_continuation() {
    // 48 kHz, 120 bpm, PPQN960: one tick = 25 frames.
    // Approach [-25,25) reaches the first loop boundary exactly.
    let mut fixture = Fixture::new(0, 1, true);
    let revision = fixture.app.workspace().session().revision();
    assert!(fixture.queue(-25, 0, 50).unwrap());
    fixture.render(50, |i| if i < 25 { 0.0 } else { accent(i - 25) });
    let wrapped = fixture.queue(0, 1, 25);
    assert!(matches!(wrapped, Ok(true)), "first wrap: {wrapped:?}");
    // Prequeue the next valid lap without retiring the earlier pulse.
    assert!(fixture.queue(0, 2, 25).unwrap());
    fixture.render(25, accent);
    fixture.render(25, accent);
    assert_eq!(fixture.app.workspace().session().revision(), revision);
}

#[test]
fn first_loop_entry_preserves_only_the_intro_pulse_until_the_first_wrap() {
    // Beat 0 starts outside the beatless loop [25,50).
    // Its still-audible tail is contiguous on the first pass, but must
    // never be resurrected after the loop wraps to 25.
    let mut fixture = Fixture::new(1, 2, false);
    let revision = fixture.app.workspace().session().revision();
    assert!(fixture.queue(0, 0, 25).unwrap());
    assert!(fixture.queue(25, 1, 25).unwrap());
    assert!(fixture.queue(25, 2, 25).unwrap());
    fixture.render(25, accent);
    fixture.render(25, |i| accent(25 + i));
    fixture.render(25, |_| 0.0);
    assert_eq!(fixture.app.workspace().session().revision(), revision);
}

#[test]
fn first_loop_entry_does_not_admit_an_unannounced_jump_or_unsplit_wrap() {
    let mut fixture = Fixture::new(0, 1, true);
    // Driver explicitly promised to split an approach that enters and
    // wraps in one tile; only an exact boundary is a valid exception.
    assert!(matches!(
        fixture.queue(-25, 0, 51),
        Err(MonitorOutputBindingError::Cue(CueError::Timing))
    ));
    fixture
        .app
        .op_monitoring_transport(&json!({"action":"seek","position":-1}))
        .unwrap();
    assert!(fixture.queue(-25, 0, 50).unwrap());
    fixture.render(50, |i| if i < 25 { 0.0 } else { accent(i - 25) });
    assert!(matches!(
        fixture.queue(1, 1, 24),
        Err(MonitorOutputBindingError::Cue(CueError::Epoch))
    ));
    fixture
        .app
        .op_monitoring_transport(&json!({"action":"seek","position":0}))
        .unwrap();
    assert!(fixture.queue(0, 1, 25).unwrap());
    fixture.render(25, accent);
}
