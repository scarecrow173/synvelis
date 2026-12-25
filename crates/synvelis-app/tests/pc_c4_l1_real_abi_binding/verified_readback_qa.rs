//! Disposable real VST3/CLAP reporting/no-report fixture proof.
//! Actual product composition and locked L1 runner, no GUI or hardware claim.
use super::*;
use ruviform_audio_core::midi_output::{
    MidiOutputInfo, MidiPortCapabilities, MidiPortOrigin, mock::MockBackend as OutputBackend,
};
use ruviform_media_core::{MidiChannel, MidiController, MidiEvent, MidiGroup, MidiKind, MidiValue};
use ruviform_plugin_core::ParamWriteMeans;
use synvelis_app::controller_input::{ControllerFeedbackOutcome, ControllerOutputFault};
use synvelis_player::{
    FastControlOutcome, FastControlWrite,
    routing_control::{CurrentPluginReadback, PluginReadbackBlock},
};
use synvelis_project::{
    ControllerCcAddress, ControllerMappingId, ControllerMappingSpec, ControllerSourceId,
};

struct AbiReadback {
    app: SynvelisApp,
    engine: synvelis_app::SessionRoutingEngine,
    processor: ProcessorId,
    target: ParameterTargetId,
    generation: u64,
    slot: ControllerSourceId,
    mapping: ControllerMappingId,
}

impl AbiReadback {
    fn new(probe: &FixtureProbe, runner_env: &str, runner_stem: &str) -> Self {
        let runner = runner_program(runner_env, runner_stem);
        let runner_path = PathBuf::from(&runner);
        let staged = stage_fixture_sibling(probe, &runner_path);
        assert_eq!(sha256_hex(&staged).unwrap(), probe.sha256);
        println!(
            "1616 actual {} fixture={} sha256={} runner={} sha256={}",
            probe.format,
            staged.display(),
            probe.sha256,
            runner_path.display(),
            sha256_hex(&runner_path).unwrap()
        );
        let root = scratch(&format!("readback-{}", probe.format));
        fs::create_dir_all(root.join("media")).unwrap();
        let mut app = SynvelisApp::new(BackendReport::available(
            "gpui",
            "pc-c4-initial-readback-abi".to_owned(),
        ));
        let (processor, lane, target, source) = build_project(&mut app, &root, probe.gain.id);
        // Continue the constant source beyond the first fixture clip, so
        // the fourth event has the same full L1 settling interval.
        add_clip(
            app.workspace_mut().session_mut().controller_mut(),
            lane,
            source,
            FIRST_CLIP_END,
            SOURCE_FRAMES as u64,
            i64::try_from(FIRST_CLIP_END).unwrap(),
        );
        let (slot, mapping) = {
            let controller = app.workspace_mut().session_mut().controller_mut();
            let slot = ControllerSourceId::new(controller.peek_raw_id());
            apply(
                controller,
                ProjectOp::AddControllerSource {
                    name: "abi-output".into(),
                },
            );
            let mapping = ControllerMappingId::new(controller.peek_raw_id());
            let mut spec = ControllerMappingSpec::new(
                slot,
                ControllerCcAddress::absolute7(2, 74).unwrap(),
                target,
            );
            spec.feedback_address = Some(ControllerCcAddress::absolute7(2, 75).unwrap());
            apply(controller, ProjectOp::AddControllerMapping { spec });
            (slot, mapping)
        };
        let engine = compose_routing_engine_with_out_of_process(
            &mut app,
            session_config(root.join("media")),
            Vec::new(),
            vec![ProductOutOfProcessPlugin {
                spec: OutOfProcessSpec::new(probe.gain, runner),
                params: vec![gain_param()],
            }],
        )
        .expect("actual production L1 registration");
        let revision = app.workspace().session().revision();
        app.workspace_mut()
            .session_mut()
            .apply(
                ProjectOp::SetProjectName {
                    name: "pc-c4-readback-abi".into(),
                },
                revision,
            )
            .unwrap();
        let initial = verify_initial_binding(
            &engine,
            app.workspace().session().project(),
            processor,
            target,
            probe,
        );
        let generation = initial.generation;
        Self {
            app,
            engine,
            processor,
            target,
            generation,
            slot,
            mapping,
        }
    }

    fn active(&self) -> Option<u64> {
        let actual = self.engine.rt_status().active_generation;
        assert_eq!(actual, self.generation);
        Some(actual)
    }

    fn request(&self) -> Result<(), PluginReadbackBlock> {
        let session = self.app.workspace().session();
        let active = self.active();
        self.engine
            .with_control_dispatch(|dispatch| {
                dispatch.request_plugin_readback(
                    session.project(),
                    session.revision(),
                    self.target,
                    active,
                )
            })
            .expect("current actual surface")
    }

    fn readback(&self) -> Result<CurrentPluginReadback, PluginReadbackBlock> {
        let session = self.app.workspace().session();
        let active = self.active();
        self.engine
            .with_control_dispatch(|dispatch| {
                dispatch.current_plugin_readback(
                    session.project(),
                    session.revision(),
                    self.target,
                    active,
                )
            })
            .expect("current actual surface")
    }

    fn actual_drains(&mut self) {
        self.app.drain_control_reports();
        self.app.drain_control_param_notices();
    }

    fn empty_boundary(&mut self) {
        self.request()
            .expect("verified initial actual ABI publication");
        assert_eq!(
            self.readback(),
            Err(PluginReadbackBlock::AwaitingEmptyBoundary)
        );
        for _ in 0..4 {
            self.actual_drains();
            if self.readback() == Err(PluginReadbackBlock::NoCurrentReport) {
                return;
            }
        }
        panic!(
            "actual empty+notice boundary did not qualify: {:?}",
            self.readback()
        );
    }

    fn write_and_capture(&mut self, frame: i64, normalized: f64, blocks: usize) {
        let session = self.app.workspace().session();
        assert_eq!(
            self.engine.control_fast_control(
                session.project(),
                FastControlWrite {
                    target: self.target,
                    value: normalized,
                    means: ParamWriteMeans::TimedEvent,
                    position: MediaTime::new(frame, frame_base()),
                    project_revision: session.revision(),
                    transport_generation: None,
                }
            ),
            Some(FastControlOutcome::Delivered)
        );
        let pcm = run_paced(&self.engine, blocks);
        let gain = (normalized * 2.0) as f32;
        // The last two blocks are after the selected ahead-of-time event
        // and L1 pipeline latency. Actual independent PCM confirms the
        // input parameter reached real processing; report is distinct.
        for (channel, samples) in pcm.pcm.iter().enumerate() {
            let expected = if channel == 0 {
                INPUT * gain
            } else {
                -INPUT * gain
            };
            let tail = &samples[samples.len() - 2 * BLOCK_FRAMES..];
            assert!(
                tail.iter()
                    .all(|sample| (*sample - expected).abs() <= TOLERANCE),
                "actual PCM not stable after frame {frame} expected {expected}; tail = {:?}",
                &tail[..8]
            );
        }
    }

    fn confirmed(&mut self, expected: f64) {
        for _ in 0..5 {
            self.actual_drains();
            if let Ok(value) = self.readback() {
                assert_eq!(value.target(), self.target);
                assert_eq!(value.graph_generation(), self.generation);
                assert_eq!(value.capability_generation().get(), 1);
                assert_eq!(value.value().to_bits(), expected.to_bits());
                return;
            }
            thread::sleep(Duration::from_millis(20));
        }
        panic!(
            "actual positive ABI readback missing: {:?}",
            self.readback()
        );
    }

    fn no_report(&mut self) {
        for _ in 0..3 {
            self.actual_drains();
            assert_eq!(self.readback(), Err(PluginReadbackBlock::NoCurrentReport));
        }
    }
}

fn exercise(probe: &FixtureProbe, runner_env: &str, runner_stem: &str) {
    let mut f = AbiReadback::new(probe, runner_env, runner_stem);
    let reporting = env::var("SYN1616_REPORT_FIXTURE").unwrap_or_else(|_| "0".into()) == "1";
    println!(
        "1616 actual ABI mode={} format={}",
        if reporting { "reporting" } else { "normal" },
        probe.format
    );
    f.empty_boundary();
    f.write_and_capture(900, 0.25, 10);
    if !reporting {
        f.no_report();
        println!("1616-normal-no-report-complete {}", probe.format);
        return;
    }
    f.confirmed(0.125); // real ABI reports distinct value, actual PCM 0.125
    println!("1616-positive-complete {}", probe.format);

    // Ordinary processing with this test fixture's no-report sentinel
    // must not expose the old accepted .125 or the new host-resolved .625.
    f.write_and_capture(3400, 0.625, 10);
    f.no_report();
    println!("1616-no-report-complete {}", probe.format);
    // Real ABI fixture emits an intentionally malformed parameter offset.
    // Normal processing PCM still proves the actual write took effect.
    f.write_and_capture(5900, 0.875, 10);
    f.no_report();
    println!("1616-malformed-complete {}", probe.format);

    // Allow a full ahead-of-process scheduling window, not a write
    // within the next pre-submitted L1 block. Preserve the same exact
    // two-tail-block PCM oracle after ten paced blocks.
    f.write_and_capture(8900, 0.375, 10);
    f.confirmed(0.1875);
    // No concurrent caller processing: an explicit actual same-handle
    // publication refresh cannot revive the initial report authority.
    let session = f.app.workspace().session();
    let status = f
        .engine
        .with_control_dispatch(|dispatch| {
            dispatch.reenumerate_parameters(session.project(), f.processor)
        })
        .expect("current actual surface");
    println!("1616 actual refresh result {}: {status:?}", probe.format);
    assert_eq!(f.readback(), Err(PluginReadbackBlock::RetiredSource));
    assert_eq!(f.request(), Err(PluginReadbackBlock::RetiredSource));
    println!("1616-refresh-refused-complete {}", probe.format);
}

#[test]
#[ignore = "QA-only actual locked L1 fixture lane"]
fn plugin_readback_real_abi_vst3() {
    let (probe, _library) = load_vst3();
    exercise(&probe, VST3_RUNNER_ENV, VST3_RUNNER_STEM);
}

#[test]
#[ignore = "QA-only actual locked L1 fixture lane"]
fn plugin_readback_real_abi_clap() {
    let (probe, _library) = load_clap();
    exercise(&probe, CLAP_RUNNER_ENV, CLAP_RUNNER_STEM);
}

fn feedback_cc(value: u8) -> MidiEvent {
    MidiEvent {
        group: MidiGroup::ZERO,
        channel: MidiChannel::new(2).unwrap(),
        kind: MidiKind::ControlChange {
            controller: MidiController::new(75).unwrap(),
            value: MidiValue::from_u7(value),
        },
    }
}

fn publish_feedback(f: &mut AbiReadback, ms: u64) {
    f.actual_drains();
    f.app.set_ui_now(ms);
    // The App projection executes before the next control tick. It
    // can read only the actual current accepted marker, never a host
    // write, scheduled value or workspace estimate.
    f.app.ui_pump();
}

fn exercise_app_feedback(probe: &FixtureProbe, runner_env: &str, runner_stem: &str) {
    let mut f = AbiReadback::new(probe, runner_env, runner_stem);
    let reporting = env::var("SYN1616_REPORT_FIXTURE").unwrap_or_else(|_| "0".into()) == "1";
    assert!(f.app.controller_observed_clock().is_some());
    let before = f.app.workspace().session().project().clone();
    let revision = f.app.workspace().session().revision();
    let history = f
        .app
        .workspace()
        .session()
        .controller()
        .history_states()
        .count();
    let mut output = OutputBackend::new();
    let port = output.add_port(MidiOutputInfo::new(
        "real-abi-feedback".into(),
        "explicit controller output".into(),
        MidiPortOrigin::Virtual,
        MidiPortCapabilities::midi1_unstamped(),
    ));
    let choices = f
        .app
        .enumerate_controller_outputs("real-abi-feedback", &output)
        .unwrap();
    f.actual_drains();
    f.app.set_ui_now(0);
    f.app.ui_pump();
    assert!(!port.is_open());
    assert_eq!(port.sent_count(), 0);
    f.app.attach_controller_output(f.slot, &choices[0]).unwrap();
    assert!(port.is_open());
    // Explicit App output permission must itself request Player
    // qualification, never the test's direct readback request.
    f.app.set_ui_now(1);
    f.app.ui_pump();
    f.app.set_ui_now(2);
    f.app.ui_pump();
    assert_eq!(port.sent_count(), 0);
    assert_eq!(f.readback(), Err(PluginReadbackBlock::NoCurrentReport));

    f.write_and_capture(900, 0.25, 10);
    publish_feedback(&mut f, 20);
    if !reporting {
        assert_eq!(port.sent_count(), 0);
        assert_eq!(
            f.app.controller_last_feedback(f.mapping),
            Some(Err(ControllerOutputFault::UnprovenReference))
        );
        println!("1637-app-normal-no-report-complete {}", probe.format);
        return;
    }
    assert_eq!(port.sent_events(), [feedback_cc(16)]);
    assert_eq!(
        f.app.controller_last_feedback(f.mapping),
        Some(Ok(ControllerFeedbackOutcome::Sent(16)))
    );
    println!("1637-app-positive-complete {}", probe.format);

    f.write_and_capture(3400, 0.625, 10);
    publish_feedback(&mut f, 40);
    assert_eq!(port.sent_events(), [feedback_cc(16)]);
    assert_eq!(
        f.app.controller_last_feedback(f.mapping),
        Some(Err(ControllerOutputFault::UnprovenReference))
    );
    println!("1637-app-no-report-complete {}", probe.format);

    f.write_and_capture(5900, 0.875, 10);
    publish_feedback(&mut f, 60);
    assert_eq!(port.sent_events(), [feedback_cc(16)]);
    assert_eq!(
        f.app.controller_last_feedback(f.mapping),
        Some(Err(ControllerOutputFault::UnprovenReference))
    );
    println!("1637-app-malformed-complete {}", probe.format);

    f.write_and_capture(8900, 0.375, 10);
    publish_feedback(&mut f, 80);
    assert_eq!(port.sent_events(), [feedback_cc(16), feedback_cc(24)]);
    assert_eq!(
        f.app.controller_last_feedback(f.mapping),
        Some(Ok(ControllerFeedbackOutcome::Sent(24)))
    );

    let session = f.app.workspace().session();
    let refreshed = f
        .engine
        .with_control_dispatch(|dispatch| {
            dispatch.reenumerate_parameters(session.project(), f.processor)
        })
        .unwrap();
    println!("1637 actual refresh Result {}: {refreshed:?}", probe.format);
    f.app.set_ui_now(100);
    f.app.ui_pump();
    assert_eq!(port.sent_events(), [feedback_cc(16), feedback_cc(24)]);
    assert_eq!(
        f.app.controller_last_feedback(f.mapping),
        Some(Err(ControllerOutputFault::UnprovenReference))
    );
    assert_eq!(f.app.workspace().session().project(), &before);
    assert_eq!(f.app.workspace().session().revision(), revision);
    assert_eq!(
        f.app
            .workspace()
            .session()
            .controller()
            .history_states()
            .count(),
        history
    );
    assert!(f.app.revoke_controller_output(f.slot));
    assert!(port.is_closed());
    println!("1637-app-refresh-refused-complete {}", probe.format);
}

#[test]
#[ignore = "QA-only real locked L1 App output lane"]
fn plugin_feedback_real_abi_vst3() {
    let (probe, _library) = load_vst3();
    exercise_app_feedback(&probe, VST3_RUNNER_ENV, VST3_RUNNER_STEM);
}

#[test]
#[ignore = "QA-only real locked L1 App output lane"]
fn plugin_feedback_real_abi_clap() {
    let (probe, _library) = load_clap();
    exercise_app_feedback(&probe, CLAP_RUNNER_ENV, CLAP_RUNNER_STEM);
}
