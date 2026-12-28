//! Actual composition-host reports → explicit RF `MockOutput`. The driver
//! uses real product input/output subscription and control report cadence;
//! it is not a VST3/CLAP or physical device measurement.
use super::*;

#[path = "controller_feedback/split.rs"]
mod split;
use ruviform_audio_core::{
    midi_input::{
        MidiInputInfo, MidiPortCapabilities as InputCapabilities, MidiPortOrigin as InputOrigin,
        TimedMidiInput,
        mock::{MockBackend as InputBackend, MockPort as InputPort},
    },
    midi_output::{
        MidiOutputInfo, MidiPortCapabilities as OutputCapabilities, MidiPortOrigin as OutputOrigin,
        mock::{MockBackend as OutputBackend, MockPort as OutputPort},
    },
};
use ruviform_media_core::{
    ClockAnchor, ClockDomainId, InputStamp, MidiController, MidiValue, TimestampProvenance,
};
use synvelis_app::{
    ProductPlugin, compose_routing_engine,
    controller_input::{
        ControllerDomainBlock, ControllerDomainStatus, ControllerFeedbackOutcome,
        ControllerLearnProgress, ControllerOutputChoice, ControllerOutputFault,
    },
};
use synvelis_project::{
    ControllerCcAddress, ControllerMappingId, ControllerMappingSpec, ControllerSourceId,
    MASTER_FADER_RAW,
};

const INPUT_CC: u8 = 74;
const OUTPUT_CC: u8 = 75;

// The actual host can issue ordinary control ticks for every bound
// target. This reporting fixture deliberately responds only to selected
// explicit parameter values, so a positive report is independently
// distinguishable from routine host scheduling and no-report cadence.
struct SelectiveReporter(ReportPlugin);

impl PluginProcessor for SelectiveReporter {
    fn prepare(
        &mut self,
        config: &ProcessConfig,
        context: &mut ProcessContext,
    ) -> Result<(), PrepareError> {
        self.0.prepare(config, context)
    }

    fn process<I: BufferView, O: BufferViewMut>(
        &mut self,
        inputs: &[I],
        outputs: &mut [O],
        events: EventList<'_>,
        transport: Option<TransportInfo>,
        context: &mut ProcessContext,
    ) -> ProcessResult {
        self.0.process(inputs, outputs, events, transport, context)
    }

    fn drain_output_reports(&mut self, out: &mut Vec<Event>) {
        let mut actual = Vec::new();
        self.0.drain_output_reports(&mut actual);
        out.extend(actual.into_iter().filter(|event|{
            matches!(event.kind(), EventKind::ParamValue(param)
                if param.param_id == ParamId(7)
                    && [0.4_f64.to_bits(),0.25_f64.to_bits()].contains(&param.value.get().to_bits()))
        }));
    }
}
impl Plugin for SelectiveReporter {
    fn descriptor(&self) -> PluginDescriptor {
        self.0.descriptor()
    }
    fn params(&self) -> &[ParamInfo] {
        self.0.params()
    }
    fn buses(&self) -> Option<&[BusDescriptor]> {
        self.0.buses()
    }
}
struct SelectiveFactory;
impl PluginFactory for SelectiveFactory {
    fn descriptor(&self) -> PluginDescriptor {
        REC_DESCRIPTOR
    }
    fn create(&self) -> Box<dyn ErasedPlugin> {
        erase(SelectiveReporter(ReportPlugin {
            pending: Vec::new(),
            announce: false,
        }))
    }
    fn create_sendable(&self) -> Option<Box<dyn ErasedPlugin + Send>> {
        Some(erase_sendable(SelectiveReporter(ReportPlugin {
            pending: Vec::new(),
            announce: false,
        })))
    }
}

struct PluginFeedbackFixture {
    app: SynvelisApp,
    engine: SessionRoutingEngine,
    processor: ProcessorId,
    target: ParameterTargetId,
    slot: ControllerSourceId,
    learn_slot: ControllerSourceId,
    mapping: ControllerMappingId,
    port: OutputPort,
    choice: ControllerOutputChoice,
}

fn source(c: &mut ProjectController, name: &str) -> ControllerSourceId {
    let id = ControllerSourceId::new(c.peek_raw_id());
    apply(c, ProjectOp::AddControllerSource { name: name.into() });
    id
}

fn cc(number: u8, value: u8) -> MidiEvent {
    MidiEvent {
        group: MidiGroup::ZERO,
        channel: MidiChannel::new(2).unwrap(),
        kind: MidiKind::ControlChange {
            controller: MidiController::new(number).unwrap(),
            value: MidiValue::from_u7(value),
        },
    }
}

struct FeedbackProject {
    root: PathBuf,
    app: SynvelisApp,
    processor: ProcessorId,
    target: ParameterTargetId,
    slot: ControllerSourceId,
    learn_slot: ControllerSourceId,
    mapping: ControllerMappingId,
}

fn feedback_project(name: &str) -> FeedbackProject {
    let root = scratch(name);
    let mut app = SynvelisApp::new(BackendReport::available(
        "gpui",
        "controller-feedback".into(),
    ));
    let (processor, target, slot, learn_slot, mapping) = {
        let c = app.workspace_mut().session_mut().controller_mut();
        let out = import_stereo(c, &root, "constant.wav", 4_800);
        let (_, strip, lane) = add_track_strip(c);
        add_clip(c, lane, out.commit.source_id, 0, 4_800, 0);
        let processor = insert_rec_processor(c, strip, "rec");
        let target = add_gain_target(c, processor);
        let slot = source(c, "plugin-output");
        let learn_slot = source(c, "unrelated-learn-input");
        let mapping = ControllerMappingId::new(c.peek_raw_id());
        let mut spec = ControllerMappingSpec::new(
            slot,
            ControllerCcAddress::absolute7(2, INPUT_CC).unwrap(),
            target,
        );
        spec.feedback_address = Some(ControllerCcAddress::absolute7(2, OUTPUT_CC).unwrap());
        apply(c, ProjectOp::AddControllerMapping { spec });
        (processor, target, slot, learn_slot, mapping)
    };
    FeedbackProject {
        root,
        app,
        processor,
        target,
        slot,
        learn_slot,
        mapping,
    }
}

impl PluginFeedbackFixture {
    fn new() -> Self {
        let FeedbackProject {
            root,
            mut app,
            processor,
            target,
            slot,
            learn_slot,
            mapping,
        } = feedback_project("controller-feedback");

        // Use the production composition's actual host and report drain,
        // not the existing fixture's manually replayed output closure.
        let engine = compose_routing_engine(
            &mut app,
            session_config(root.join("media")),
            vec![ProductPlugin {
                factory: Box::new(SelectiveFactory),
                params: REC_PARAMS.to_vec(),
            }],
        );
        let rev = app.workspace().session().revision();
        app.workspace_mut()
            .session_mut()
            .apply(
                ProjectOp::SetProjectName {
                    name: "feedback".into(),
                },
                rev,
            )
            .unwrap();
        let _ = activate(&engine);
        // Establish the actual no-report state before output consent.
        app.drain_control_reports();
        app.drain_control_param_notices();
        assert!(app.controller_observed_clock().is_some());
        assert!(
            app.workspace()
                .session()
                .control()
                .transport_generation()
                .is_some()
        );

        let mut backend = OutputBackend::new();
        let port = backend.add_port(MidiOutputInfo::new(
            "current-plugin-feedback".into(),
            "plugin feedback".into(),
            OutputOrigin::Virtual,
            OutputCapabilities::midi1_unstamped(),
        ));
        let choices = app
            .enumerate_controller_outputs("plugin-feedback", &backend)
            .unwrap();
        app.set_ui_now(0);
        app.ui_pump();
        assert_eq!(port.sent_count(), 0);
        assert!(!port.is_open());
        Self {
            app,
            engine,
            processor,
            target,
            slot,
            learn_slot,
            mapping,
            port,
            choice: choices[0].clone(),
        }
    }

    fn attach_output(&mut self) {
        self.app
            .attach_controller_output(self.slot, &self.choice)
            .unwrap();
        assert!(self.port.is_open());
        // Current eligible output requests the Player observation;
        // actual empty+notice cadence must precede any report.
        self.app.set_ui_now(1);
        self.app.ui_pump();
        self.app.set_ui_now(2);
        self.app.ui_pump();
        assert_eq!(self.port.sent_count(), 0);
        assert_eq!(
            self.status(),
            Some(Err(ControllerOutputFault::UnprovenReference))
        );
    }

    fn attach_input(
        &mut self,
        source: ControllerSourceId,
        id: &str,
        domain: ClockDomainId,
    ) -> InputPort {
        let mut backend = InputBackend::new();
        let port = backend.add_port(MidiInputInfo::new(
            id.into(),
            "controller input".into(),
            InputOrigin::External,
            InputCapabilities::stamped(false, domain),
        ));
        let choice = self
            .app
            .enumerate_controller_inputs(id, &backend)
            .unwrap()
            .remove(0);
        let (now, base) = self.app.controller_observed_clock().unwrap();
        self.app
            .attach_controller_input(
                source,
                &choice,
                ClockAnchor {
                    domain,
                    stamp_ticks: 0,
                    stamp_base: base,
                    frame: EngineFrame::new(now.epoch(), 0),
                    calibration: TimestampProvenance::Carried,
                },
            )
            .unwrap();
        assert!(port.is_open());
        port
    }

    fn actual_report(&mut self, value: f64, ms: u64) {
        let rev = self.app.workspace().session().revision();
        let frame =
            i64::try_from(self.app.controller_observed_clock().unwrap().0.frame()).unwrap() + 256;
        assert_eq!(
            self.app
                .control_fast_control(fast_write(self.target, frame, value, rev)),
            Some(FastControlOutcome::Delivered)
        );
        self.engine.run(4, PumpPolicy::Every(1)).unwrap();
        self.app.drain_control_reports();
        self.app.drain_control_param_notices();
        self.app.set_ui_now(ms);
        self.app.ui_pump();
    }

    fn status(&self) -> Option<Result<ControllerFeedbackOutcome, ControllerOutputFault>> {
        self.app.controller_last_feedback(self.mapping)
    }
}

#[test]
fn unproven_cc_cannot_enter_the_active_plugin_queue_or_replace_automation() {
    let mut f = PluginFeedbackFixture::new();
    let domain = ClockDomainId::new(79);
    let input = f.attach_input(f.slot, "plugin-controller", domain);
    let before = f.app.workspace().session().project().clone();
    let revision = f.app.workspace().session().revision();
    let generation = active_generation(&f.engine).unwrap();
    let (now, base) = f.app.controller_observed_clock().unwrap();
    for (offset, raw) in [(1, 0), (257, 127)] {
        input.push(TimedMidiInput {
            stamp: InputStamp {
                ticks: now.frame() + offset,
                base,
                domain,
                provenance: TimestampProvenance::Carried,
            },
            event: cc(INPUT_CC, raw),
        });
    }
    for ms in [1, 2] {
        f.engine.run(1, PumpPolicy::Every(1)).unwrap();
        f.app.set_ui_now(ms);
        f.app.ui_pump();
        let read = f.app.controller_last_read(f.slot).unwrap();
        assert_eq!(read.future_held, usize::from(ms == 1));
        assert_eq!(read.not_routed, 1);
        assert_eq!(
            f.app.controller_last_domain_status(f.slot),
            Some(ControllerDomainStatus::Blocked(
                ControllerDomainBlock::DeliveryUnproven
            ))
        );
        let tick = f.app.last_control_tick().unwrap();
        assert!(tick.attached && !tick.gated && !tick.stale);
        assert_eq!(tick.generation, generation);
        assert_eq!(
            (tick.evaluated, tick.events, tick.nodes_dispatched),
            (1, 1, 1)
        );
        assert_eq!(
            (
                tick.queue_delivered,
                tick.queue_dropped,
                tick.queue_retained
            ),
            (0, 0, 0)
        );
        assert_eq!(
            f.engine
                .with_control_dispatch(|dispatch| dispatch.queue_depth()),
            Some(0)
        );
    }
    f.engine.run(3, PumpPolicy::Every(1)).unwrap();
    let cycles = f.engine.control_drain_observations();
    let values: Vec<_> = cycles
        .iter()
        .flat_map(|cycle| &cycle.observations)
        .filter(|(target, _)| *target == f.target)
        .filter_map(|(_, observation)| observation.value.map(ParamValue::get))
        .collect();
    // The authored lane starts at 0.2. Both CC endpoints are distinct.
    assert!(!values.is_empty(), "{cycles:?}");
    assert!(
        values.iter().all(|v| v.to_bits() == 0.2_f64.to_bits()),
        "{values:?}"
    );
    f.app.set_ui_now(252);
    f.app.ui_pump();
    assert_eq!(f.app.workspace().session().revision(), revision);
    assert_eq!(f.app.workspace().session().project(), &before);
    assert!(!f.port.is_open());
}

#[test]
fn actual_plugin_feedback_uses_host_readback_not_reference_and_suppresses_live_learn_echo() {
    let mut f = PluginFeedbackFixture::new();
    let input_slot = f.learn_slot;
    let domain = ClockDomainId::new(77);
    let input = f.attach_input(input_slot, "unrelated-live-input", domain);
    f.attach_output();
    let before = f.app.workspace().session().project().clone();
    let rev = f.app.workspace().session().revision();
    let history = f
        .app
        .workspace()
        .session()
        .controller()
        .history_states()
        .count();
    f.actual_report(0.8, 20);
    // The real reporting plugin returns half the host input; this is
    // neither the host .8, persisted base .0, nor the workspace estimate.
    assert_eq!(f.port.sent_events(), [cc(OUTPUT_CC, 51)]);
    assert_eq!(f.status(), Some(Ok(ControllerFeedbackOutcome::Sent(51))));
    let marker = f
        .app
        .begin_controller_learn(input_slot, ParameterTargetId::new(MASTER_FADER_RAW))
        .unwrap();
    let (now, base) = f.app.controller_observed_clock().unwrap();
    input.push(TimedMidiInput {
        stamp: InputStamp {
            ticks: now.frame() + 1,
            base,
            domain,
            provenance: TimestampProvenance::Carried,
        },
        event: f.port.sent_events()[0],
    });
    f.engine.run(1, PumpPolicy::Every(1)).unwrap();
    f.app.set_ui_now(21);
    f.app.ui_pump();
    assert_eq!(
        f.app.controller_learn_progress(),
        ControllerLearnProgress::Armed(marker)
    );
    let observed = f.app.controller_last_read(input_slot).unwrap();
    assert_eq!(
        (
            observed.drained,
            observed.feedback_suppressed,
            observed.not_routed
        ),
        (1, 1, 0)
    );
    f.app.cancel_controller_learn(marker).unwrap();
    assert_eq!(f.app.workspace().session().project(), &before);
    assert_eq!(f.app.workspace().session().revision(), rev);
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
    assert!(f.port.is_closed() && input.is_open());
}

#[test]
fn actual_plugin_feedback_rejects_same_target_input_and_retired_publication() {
    let mut f = PluginFeedbackFixture::new();
    let output_slot = f.slot;
    let input = f.attach_input(output_slot, "same-target-input", ClockDomainId::new(78));
    f.attach_output();
    f.actual_report(0.8, 20);
    assert_eq!(f.port.sent_count(), 0);
    assert_eq!(
        f.status(),
        Some(Err(ControllerOutputFault::UnprovenReference))
    );
    assert!(f.app.revoke_controller_input(output_slot));
    assert!(input.is_closed() && f.port.is_open());
    // Releasing the input permission does not invent a report; the
    // output can now explicitly start the initial actual qualification.
    f.app.set_ui_now(21);
    f.app.ui_pump();
    f.app.set_ui_now(22);
    f.app.ui_pump();
    assert_eq!(f.port.sent_count(), 0);
    f.actual_report(0.5, 40);
    assert_eq!(f.port.sent_events(), [cc(OUTPUT_CC, 32)]);
    let project = f.app.workspace().session().project();
    let _ = f
        .engine
        .with_control_dispatch(|dispatch| dispatch.reenumerate_parameters(project, f.processor))
        .unwrap();
    f.app.set_ui_now(50);
    f.app.ui_pump();
    assert_eq!(f.port.sent_count(), 1);
    assert_eq!(
        f.status(),
        Some(Err(ControllerOutputFault::UnprovenReference))
    );
}
