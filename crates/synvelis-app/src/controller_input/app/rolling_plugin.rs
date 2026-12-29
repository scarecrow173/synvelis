//! Real CLAP L1, mock carried MIDI and the app's split service cadence.

mod cases;

use super::*;
use crate::{
    ProductOutOfProcessPlugin, SessionRoutingCallback, compose_split_routing_engine_with_plugins,
    composition::ProductPluginComposition,
    engine::TransportApplicationCommand,
    tim03_l1::{self as l1, BLOCK_FRAMES as BLOCK},
};
use ruviform_audio_core::midi_input::{
    MidiPortCapabilities, MidiPortOrigin, TimedMidiInput,
    mock::{MockBackend, MockPort},
};
use ruviform_media_core::{
    ClockDomainId, InBlockTransportSupport, InputStamp, MediaTime, MidiChannel, MidiController,
    MidiEvent, MidiGroup, MidiKind, MidiValue, ScheduleBudget, TimestampProvenance,
};
use ruviform_plugin_host::{
    HostCommand, OutOfProcessSpec, ProcessOutcomeProvenance, ProcessOutcomeSubstitution,
};
use ruviform_ui::BackendReport;
use synvelis_player::{
    BoundaryDeclaration, DispatchCycle, TimingPrecision,
    dispatch::PlanInstallLifecycle,
    fixture::{fixture_sample_f32, write_fixture},
    import::{ImportRequest, import_local},
};
use synvelis_project::{
    AutomationPoint, AutomationRegion, AutomationTimeScope, BeatPoint, BeatRange, ConflictPolicy,
    ControlOwner, Interpolation, ParamMapping, ParameterRole, ProcessorId, ProjectController,
    TargetCapability, ValueKind,
};
use synvelis_workspace::{AutomationMode, EnginePort};

const DOMAIN: ClockDomainId = ClockDomainId::new(77);

fn beat(frame: u64) -> BeatPoint {
    BeatPoint::new(i64::try_from(frame).unwrap(), 24_000).unwrap()
}

fn automate(c: &mut ProjectController, target: ParameterTargetId) {
    l1::apply(c, ProjectOp::AddAutomationLane { target });
    let lane = c
        .live()
        .control
        .lanes
        .values()
        .find(|l| l.target == target)
        .unwrap()
        .id;
    l1::apply(
        c,
        ProjectOp::WriteAutomationRegion {
            lane,
            region: AutomationRegion {
                range: BeatRange::try_new(BeatPoint::ZERO, beat(16_384)).unwrap(),
                interpolation: Interpolation::Step,
                points: vec![
                    AutomationPoint {
                        pos: beat(0),
                        value: 0.25,
                    },
                    AutomationPoint {
                        pos: beat(1024),
                        value: 0.75,
                    },
                    AutomationPoint {
                        pos: beat(2048),
                        value: 0.125,
                    },
                ],
            },
            policy: ConflictPolicy::Replace,
        },
    );
}

fn authored(frame: u64) -> f64 {
    match frame {
        0..1024 => 0.25,
        1024..2048 => 0.75,
        _ => 0.125,
    }
}

fn target(
    c: &mut ProjectController,
    processor: ProcessorId,
    id: u32,
    kind: ValueKind,
    base: f64,
) -> ParameterTargetId {
    let target = ParameterTargetId::new(c.peek_raw_id());
    l1::apply(
        c,
        ProjectOp::AddParameterTarget {
            name: format!("dynamic {id}"),
            owner: ControlOwner::Processor(processor),
            role: ParameterRole::ProcessorParam,
            time_scope: AutomationTimeScope::ProjectMusical,
            kind,
            mapping: ParamMapping::Linear,
            capability: Some(TargetCapability {
                param_id: id,
                flags_bits: ruviform_plugin_core::ParamFlags::AUTOMATABLE.bits(),
                min_value: 0.0,
                max_value: 1.0,
                default_value: if id == 0 { 1.0 } else { 0.0 },
            }),
            base,
        },
    );
    target
}

fn insert_plugin(
    root: &std::path::Path,
    c: &mut ProjectController,
    strip: synvelis_project::StripId,
) -> (ProcessorId, ProductPluginComposition) {
    let (probe, _library) = l1::load_clap();
    // Parallel test cases must not replace a sibling DLL loaded by
    // another runner. Check both copies against the locked artifacts.
    let built = std::path::PathBuf::from(l1::runner_program(
        l1::CLAP_RUNNER_ENV,
        l1::CLAP_RUNNER_STEM,
    ));
    let runner = root.join(built.file_name().unwrap());
    std::fs::copy(&built, &runner).unwrap();
    assert_eq!(l1::file_facts(&runner), l1::file_facts(&built));
    l1::stage_fixture_sibling(&probe, &runner);
    let descriptor = l1::descriptor_named(&probe, l1::TEST_DYNAMIC_PARAMS);
    let processor = l1::insert_processor(c, strip, l1::TEST_DYNAMIC_PARAMS, descriptor.id);
    let plugins = ProductPluginComposition {
        plugins: Vec::new(),
        out_of_process: vec![ProductOutOfProcessPlugin {
            spec: OutOfProcessSpec::new(descriptor, runner.into_os_string()),
            params: Vec::new(),
        }],
        boundaries: vec![(
            processor,
            BoundaryDeclaration {
                precision: TimingPrecision::FrameAccurateEvents,
                in_block: InBlockTransportSupport::Unknown,
                consent: None,
                budget: ScheduleBudget::new(64, 256, 16, 4096),
            },
        )],
    };
    (processor, plugins)
}

fn publish(app: &SynvelisApp, control: &mut SessionRoutingControl) -> u64 {
    // Spawning every L1 child at once can exhaust the host's startup
    // budget on a busy builder. Serialize setup across libtest and
    // nextest workers of this binary, never a callback or its observation.
    let startup = std::fs::File::options()
        .write(true)
        .create(true)
        .truncate(false)
        .open(
            std::env::current_exe()
                .unwrap()
                .with_extension("clap-startup.lock"),
        )
        .unwrap();
    startup.lock().unwrap();
    let session = app.workspace().session();
    control.on_project_revision_for_owner(
        session.project(),
        session.revision(),
        &session.controller().baseline_identity(),
    );
    assert!(
        control.last_prepare_error().is_none(),
        "{:?}",
        control.last_prepare_error()
    );
    control.control_generation().unwrap_or_else(|| {
        panic!(
            "CLAP graph was not published: {:?}, {:?}",
            control.receipt(),
            control.last_control_error()
        )
    })
}

fn attach(
    app: &mut SynvelisApp,
    source: ControllerSourceId,
    name: &str,
) -> (MockPort, ClockAnchor) {
    let mut backend = MockBackend::new();
    let port = backend.add_port(MidiInputInfo::new(
        name.into(),
        "rolling".into(),
        MidiPortOrigin::External,
        MidiPortCapabilities::stamped(false, DOMAIN),
    ));
    let (now, base) = app.controller_observed_clock().unwrap();
    let anchor = ClockAnchor {
        domain: DOMAIN,
        stamp_ticks: 0,
        stamp_base: base,
        frame: EngineFrame::new(now.epoch(), 0),
        calibration: TimestampProvenance::Carried,
    };
    let choices = app.enumerate_controller_inputs(name, &backend).unwrap();
    app.attach_controller_input(source, &choices[0], anchor)
        .unwrap();
    (port, anchor)
}

struct Rig {
    app: SynvelisApp,
    control: SessionRoutingControl,
    callback: SessionRoutingCallback,
    processor: ProcessorId,
    target: ParameterTargetId,
    replacement: Option<ParameterTargetId>,
    sibling: ParameterTargetId,
    source: ControllerSourceId,
    port: MockPort,
    expected: std::collections::VecDeque<(u64, f32)>,
    node_origin: u64,
    retained_gain: Option<f64>,
    ms: u64,
    _root: tempfile::TempDir,
}

impl Rig {
    fn new(kind: ValueKind) -> Self {
        Self::with_rebind(kind, false)
    }

    fn with_rebind(kind: ValueKind, allow_rebind: bool) -> Self {
        let root = tempfile::tempdir().unwrap();
        let media_root = root.path().join("media");
        let wav = root.path().join("clip.wav");
        write_fixture(&wav, 2, l1::SAMPLE_RATE, l1::SOURCE_FRAMES).unwrap();
        let mut app = SynvelisApp::new(BackendReport::available("gpui", "rolling".into()));
        let c = app.workspace_mut().session_mut().controller_mut();
        let clip = import_local(
            c,
            &ImportRequest {
                path: wav,
                staging_root: root.path().join("staging"),
                media_root: media_root.clone(),
                resume: None,
            },
        )
        .unwrap()
        .commit
        .source_id;
        let (_, strip, lane) = l1::add_track_strip(c);
        l1::add_clip(c, lane, clip, 0, l1::SOURCE_FRAMES as u64, 0);
        let (processor, plugins) = insert_plugin(root.path(), c, strip);
        let sibling = target(c, processor, 0, ValueKind::Continuous, 0.25);
        automate(c, sibling);
        let original = target(c, processor, 1, kind, 0.5);
        let replacement =
            allow_rebind.then(|| target(c, processor, 1, ValueKind::Continuous, 0.125));
        let target = original;
        l1::apply(c, ProjectOp::AddAutomationLane { target });
        let source = ControllerSourceId::new(c.peek_raw_id());
        l1::apply(c, ProjectOp::AddControllerSource { name: "CC".into() });
        l1::apply(
            c,
            ProjectOp::AddControllerMapping {
                spec: ControllerMappingSpec::new(
                    source,
                    ControllerCcAddress::absolute7(2, 74).unwrap(),
                    target,
                ),
            },
        );
        app.workspace_mut()
            .session_mut()
            .control_with(|control, project| {
                control
                    .set_mode(project, target, AutomationMode::Read)
                    .unwrap();
            });
        let mut split = compose_split_routing_engine_with_plugins(
            &mut app,
            l1::session_config(media_root),
            plugins,
        )
        .unwrap();
        let planned = publish(&app, &mut split.control);
        for _ in 0..4 {
            let _ = split.control.pump_prefetch();
        }
        app.process_controller_block(&mut split.callback, BLOCK)
            .unwrap();
        assert_eq!(
            split.control.rt_status().active_generation,
            planned,
            "CLAP activation: {:?}",
            split.control.receipt()
        );
        assert_eq!(
            app.controller_observed_clock().unwrap().0.frame(),
            BLOCK as u64
        );
        let (port, anchor) = attach(&mut app, source, "mock");
        let mut rig = Self {
            app,
            control: split.control,
            callback: split.callback,
            processor,
            target,
            replacement,
            sibling,
            source,
            port,
            expected: [(0, 1.0)].into(),
            node_origin: 0,
            retained_gain: None,
            ms: 100,
            _root: root,
        };
        rig.app
            .workspace_mut()
            .session_mut()
            .control_with(|control, project| {
                control.install_clock_anchor(project, anchor);
                control.transport_play(project);
            });
        rig.seek_and_play();
        rig.block(&[], 0.5);
        rig.block(&[], 0.5);
        rig
    }

    fn cc(&self, frame: u64, raw: u8) {
        self.port.push(TimedMidiInput {
            stamp: InputStamp {
                ticks: frame,
                base: l1::frame_base(),
                domain: DOMAIN,
                provenance: TimestampProvenance::Carried,
            },
            event: MidiEvent {
                group: MidiGroup::ZERO,
                channel: MidiChannel::new(2).unwrap(),
                kind: MidiKind::ControlChange {
                    controller: MidiController::new(74).unwrap(),
                    value: MidiValue::from_u7(raw),
                },
            },
        });
    }

    fn frame(&self) -> u64 {
        self.app.controller_observed_clock().unwrap().0.frame()
    }

    fn position(&mut self) {
        let start = self.frame();
        self.app
            .workspace_mut()
            .session_mut()
            .control_with(|control, project| {
                control.transport_advance(project, beat(start)).unwrap();
                control
                    .clock_advance(MediaTime::new(
                        i64::try_from(start).unwrap(),
                        l1::frame_base(),
                    ))
                    .unwrap();
            });
        self.ms += 1;
        self.app.set_ui_now(self.ms);
    }

    fn queue(&mut self, raw: u8) {
        self.position();
        self.wait_for_runner();
        self.cc(self.frame(), raw);
        self.app.drain_control_param_notices();
        self.app.pump_controller_inputs();
        assert!(
            matches!(self.status(), Some(SampleOutcome::Queued { frame, .. }) if frame.frame() == self.frame())
        );
    }

    fn rearm(&mut self) {
        (self.port, _) = attach(&mut self.app, self.source, "fresh");
    }

    fn seek_and_play(&mut self) {
        self.control
            .control_apply_transport(
                self.app.workspace().session().project(),
                self.processor,
                &[
                    TransportApplicationCommand::Seek(beat(self.frame())),
                    TransportApplicationCommand::Play,
                ],
                None,
            )
            .unwrap();
    }

    fn wait_for_runner(&self) {
        let generation = self.control.rt_status().active_generation;
        let endpoints = self.control.plugin_state_handles(generation);
        let capture = self.app.plugin_state_capture.as_ref().unwrap();
        assert_eq!(endpoints.len(), 1);
        assert!(capture.wait_for_audio_completion(endpoints[0]));
    }

    fn restore_layout(&mut self, layout: u8, expected_ids: &[u32]) {
        use ruviform_audio_core::SampleRate;
        use ruviform_plugin_core::{ParameterEnumerationStatus, ProcessConfig};
        self.wait_for_runner();
        let generation = self.control.rt_status().active_generation;
        let endpoint = self.control.plugin_state_handles(generation)[0];
        let handle = endpoint.handle;
        let host = self
            .app
            .plugin_state_capture
            .as_ref()
            .unwrap()
            .preset_host();
        {
            let mut host = host.borrow_mut();
            host.execute(HostCommand::StopProcessing { handle })
                .unwrap();
            host.execute(HostCommand::Deactivate { handle }).unwrap();
            let bytes = vec![b'R', b'F', b'D', b'P', 1, layout, 0];
            host.execute(HostCommand::RestoreState { handle, bytes })
                .unwrap();
        }
        self.app.drain_control_param_notices();
        let notices = self.app.ui.last_control_notice_drain.as_ref().unwrap();
        assert_eq!((notices.drained, notices.rescans), (1, 1));
        assert_eq!(notices.authority_changed, [self.processor]);
        if layout == 2 {
            // Same device head and UI cadence as queue(). The notice
            // alone must retire the grant's pending sample and held value
            // before a new enumeration could mask a missing revocation.
            assert!(matches!(self.status(), Some(SampleOutcome::Queued { .. })));
            self.app.pump_controller_inputs();
            assert!(matches!(
                self.status(),
                Some(SampleOutcome::Discarded { .. })
            ));
            assert!(
                self.app
                    .workspace()
                    .session()
                    .control()
                    .manual_reference(self.target)
                    .is_none()
            );
            assert!(
                self.control
                    .with_control_dispatch(|d| d.binding(self.target))
                    .unwrap()
                    .is_none()
            );
        }
        let current = self
            .control
            .with_control_dispatch(|dispatch| {
                dispatch.reenumerate_parameters(
                    self.app.workspace().session().project(),
                    self.processor,
                )
            })
            .unwrap()
            .unwrap();
        let ParameterEnumerationStatus::Current(snapshot) = current else {
            panic!("no current CLAP snapshot");
        };
        assert_eq!(snapshot.generation().get(), u64::from(layout));
        assert_eq!(
            snapshot.params().iter().map(|p| p.id.0).collect::<Vec<_>>(),
            expected_ids
        );
        let config = ProcessConfig::new(SampleRate::new(l1::SAMPLE_RATE).unwrap(), 1, 256).unwrap();
        let mut host = host.borrow_mut();
        host.execute(HostCommand::Activate { handle, config })
            .unwrap();
        host.execute(HostCommand::StartProcessing { handle })
            .unwrap();
        assert_eq!(
            self.control.plugin_state_handles(generation)[0].handle,
            handle
        );
        self.expected.clear();
    }

    fn drive(&mut self, raw: &[u8], expected_value: f64) -> Vec<DispatchCycle> {
        let start = self.frame();
        for &value in raw {
            self.cc(start, value);
        }
        self.position();
        self.process_at_head(expected_value)
    }

    fn process_at_head(&mut self, expected_value: f64) -> Vec<DispatchCycle> {
        let start = self.frame();
        let _ = self.control.collect();
        for _ in 0..4 {
            let _ = self.control.pump_prefetch();
        }
        if self.control.control_generation() == Some(self.control.rt_status().active_generation) {
            self.wait_for_runner();
        }
        let cycles = self.app.ui_pump_with_control(|app| {
            app.controller_handoff(&mut self.callback, Some(BLOCK), |cb| {
                let measured = allocation_counter::measure(|| cb.process(BLOCK).unwrap());
                assert_eq!((measured.count_total, measured.count_current), (0, 0));
            });
            self.control.control_drain_observations()
        });
        assert_eq!(self.frame(), start + BLOCK as u64);
        assert_eq!(self.control.rt_status().fault_flags, 0);
        assert_eq!(self.callback.rt().strip_control_faults(), 0);
        assert_eq!(self.control.non_finite_stats().affected_samples, 0);
        assert_eq!(
            self.control.with_control_dispatch(|d| d.queue_depth()),
            Some(0)
        );
        let reports = self.app.last_control_drain();
        assert_eq!((reports.param_reports, reports.reported), (0, 0));
        let outcomes = reports.process_outcomes;
        assert_eq!(outcomes.outcomes.len(), 1);
        let outcome = &outcomes.outcomes[0];
        assert_eq!(outcome.processor, self.processor);
        assert_eq!(
            outcome.generation,
            self.control.rt_status().active_generation
        );
        assert_eq!(outcome.report.frames, u32::try_from(BLOCK).unwrap());
        assert_eq!(outcomes.loss_brackets[0].outcome_overflows_after, 0);
        if self.expected.len() == 2 {
            assert_eq!(
                outcome.report.provenance,
                ProcessOutcomeProvenance::Observed
            );
        } else {
            assert_eq!(
                outcome.report.provenance,
                ProcessOutcomeProvenance::Substituted(ProcessOutcomeSubstitution::LatencyWarmup,)
            );
        }
        self.check_pcm(start, expected_value);
        cycles
    }

    #[allow(clippy::cast_possible_truncation)]
    fn check_pcm(&mut self, start: u64, expected_value: f64) {
        // Independent CLAP RFDP transfer. The L1 runner returns the input
        // from exactly two callbacks earlier; the initial plan uses unity.
        let gain = if start == self.node_origin {
            1.0
        } else {
            (self.retained_gain.unwrap_or_else(|| authored(start)) + 2.0 * expected_value) as f32
        };
        self.expected.push_back((start, gain));
        let delayed = (self.expected.len() == 3).then(|| self.expected.pop_front().unwrap());
        let pcm = self
            .callback
            .rt()
            .output_reader(self.control.device_input().unwrap())
            .unwrap();
        for ch in 0..2 {
            for (i, sample) in pcm.data.channel(ch).unwrap()[..BLOCK].iter().enumerate() {
                let expected = delayed.map_or(0.0, |(at, gain)| {
                    fixture_sample_f32(ch, usize::try_from(at).unwrap() + i) * gain
                });
                assert_eq!(
                    sample.to_bits(),
                    expected.to_bits(),
                    "frame {start}+{i} ch {ch}, delayed {delayed:?}"
                );
            }
        }
    }

    fn block(&mut self, raw: &[u8], expected: f64) {
        let start = self.frame();
        let cycles = self.drive(raw, expected);
        assert_eq!(cycles.len(), 1);
        assert_eq!(cycles[0].observations.len(), 2);
        for (target, value) in [(self.target, expected), (self.sibling, authored(start))] {
            let (_, observation) = cycles[0]
                .observations
                .iter()
                .find(|(t, _)| *t == target)
                .unwrap();
            assert_eq!(
                observation.value.map(ruviform_plugin_core::ParamValue::get),
                Some(value)
            );
            assert_eq!(
                observation.stage,
                ruviform_audio_plugin_bridge::DispatchStage::Dispatched {
                    call_start: start - self.node_origin,
                    frame_offset: 0,
                }
            );
            assert_eq!(
                ruviform_media_core::media_time_ticks(observation.position, l1::frame_base()),
                i64::try_from(start).ok()
            );
        }
        let tick = self.app.last_control_tick().unwrap();
        assert_eq!(
            (tick.nodes_dispatched, tick.events, tick.dispatch_errors),
            (1, 2, 0)
        );
    }

    fn staged(&mut self, raw: &[u8], expected: f64) {
        let (frame, _) = self.app.controller_observed_clock().unwrap();
        self.block(raw, expected);
        self.assert_staged(frame, expected);
    }

    fn assert_staged(&self, frame: EngineFrame, expected: f64) {
        let Some(SampleOutcome::PluginStaged(receipt)) = self.status() else {
            panic!("no current install {:?}", self.status());
        };
        assert_eq!(receipt.frame, frame);
        assert_eq!(receipt.stamp.ticks, frame.frame());
        assert_eq!(receipt.stamp.provenance, TimestampProvenance::Carried);
        assert_eq!(receipt.beat, beat(frame.frame()));
        assert_eq!(receipt.value.to_bits(), expected.to_bits());
        let binding = self
            .control
            .with_control_dispatch(|d| d.binding(self.target))
            .flatten()
            .unwrap();
        assert_eq!(receipt.binding, binding);
        assert_eq!(receipt.binding.plugin_param.0, 1);
        assert_eq!(
            receipt.binding.graph_generation,
            self.control.rt_status().active_generation
        );
        assert_eq!(receipt.install.capability_generation.unwrap().get(), 1);
        assert_eq!(
            receipt.install.absolute_apply.frame(),
            frame.frame() - self.node_origin
        );
        assert_eq!(receipt.install.offset_frames, 0);
        let records = self
            .control
            .control_scheduled_install_records(self.processor)
            .unwrap();
        let applied = records
            .iter()
            .filter(|r| r.requested_frame == receipt.install.absolute_apply)
            .collect::<Vec<_>>();
        assert_eq!(applied.len(), 1);
        let actual = applied[0];
        assert_eq!(actual.lifecycle, PlanInstallLifecycle::Applied);
        assert_eq!(actual.correlation, receipt.install.correlation);
        assert_eq!(actual.plan_generation, receipt.install.plan_generation);
        assert_eq!(
            actual.capability_generation,
            receipt.install.capability_generation
        );
        assert_eq!(actual.applied_frame, Some(receipt.install.absolute_apply));
    }

    fn status(&self) -> Option<SampleOutcome> {
        self.app.controller_last_domain_status(self.source)
    }

    fn pickup(&mut self) {
        self.block(&[0], 0.5);
        assert_eq!(self.status(), Some(SampleOutcome::PickupWaiting));
    }
}
