//! TIM-02 OS-endpoint live-input lane (synvelis#126).
//!
//! 2 つの検証を持つ。
//!
//! 1. non-ignored smoke: 新しい production composition seam
//!    `compose_routing_engine_with_out_of_process_and_live_inputs` が
//!    in-process plugin 経路でも subscription registration・anchor
//!    publish・non-RT pump・順序配送を既存 seam と同じ契約で配線することを
//!    mock backend で検証する（CI で常時実行）。
//! 2. `#[ignore]` の L3 lane: real OS MIDI backend の仮想 endpoint pair 経由で
//!    script 済みイベント列を送信し、synvelis production composition 経路
//!    （`LiveMidiInputRegistry` → `InputStage` → chain-head node）を通って
//!    out-of-process real ABI `test_instrument` に到達することを、受動 tap の
//!    stamp 証拠と PCM oracle で検証する。endpoint が無い環境では
//!    `verdict: NotRun` を記録して早期 return する（fail-closed。
//!    backend/ports/pair が無い場合は NotRun、artifact 欠損や oracle 違反は
//!    Fail）。endpoint 解決の失敗は遅延 `NotRun` として扱い、composition・
//!    project revision publish・attach 検証は endpoint 有無に関わらず
//!    mock-backed subscription で実行する — publish/attach 経路の構造的
//!    失敗を endpoint 不在の `NotRun` で隠さないため。
//!
//! 仮想 endpoint の provenance 注意: `WinMM` は `MidiPortOrigin::Unknown` を
//! 報告し、入出力の名前一致は `loopback` candidate であって仮想 endpoint の
//! 証明ではない。外部 provisioning なしの成功は real-OS-API round-trip
//! 証拠であり、`environment_kind=virtual-os-endpoint` は provisioning
//! provenance がある環境でのみ主張できる。

#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use ruviform_audio_core::ChannelLayout;
use ruviform_audio_core::device::DeviceResult;
use ruviform_audio_core::midi_input::mock::MockBackend;
use ruviform_audio_core::midi_input::{
    MidiInput, MidiInputEnumerator, MidiInputInfo, MidiInputPort, MidiPortCapabilities,
    MidiPortOrigin, MidiReadStats, TimedMidiInput,
};
use ruviform_audio_core::midi_output::{MidiOutput, MidiOutputEnumerator};
use ruviform_audio_plugin_bridge::InputConfig;
use ruviform_media_core::{
    ClockAnchor, ClockDomainId, ClockEpochId, EngineFrame, InputStamp, MidiChannel, MidiController,
    MidiEvent, MidiGroup, MidiKind, MidiValue, NoteKey, TimeBase, TimestampProvenance,
};
use ruviform_plugin_core::{
    BufferView, BufferViewMut, BusDescriptor, BusDirection, BusRole, ErasedPlugin, EventKind,
    EventList, ParamInfo, Plugin, PluginDescriptor, PluginFactory, PluginProcessor, PrepareError,
    ProcessConfig, ProcessContext, ProcessResult, TransportInfo, erase, erase_sendable,
};
use ruviform_plugin_host::OutOfProcessSpec;
use ruviform_ui::BackendReport;
use synvelis_app::{
    LiveMidiInput, ProductOutOfProcessPlugin, SynvelisApp,
    compose_routing_engine_with_out_of_process_and_live_inputs,
};
use synvelis_player::PumpPolicy;

mod common;
use common::tim03_l1::{self, SAMPLE_RATE, TEST_INSTRUMENT, VST3_RUNNER_ENV, VST3_RUNNER_STEM};

const DOMAIN: ClockDomainId = ClockDomainId::new(42);
/// `test_instrument` release envelope length in frames (fixture law).
const RELEASE_FRAMES: u64 = 2_400;
static TEST_SEQ: AtomicU64 = AtomicU64::new(0);

fn scratch(name: &str) -> PathBuf {
    let dir = synvelis_test_support::test_tmp_dir().join(format!(
        "synvelis-tim02osin-{}-{}-{}",
        name,
        std::process::id(),
        TEST_SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn frame_base() -> TimeBase {
    TimeBase::sample_rate(SAMPLE_RATE).unwrap()
}

fn anchor() -> ClockAnchor {
    ClockAnchor {
        domain: DOMAIN,
        stamp_ticks: 0,
        stamp_base: frame_base(),
        frame: EngineFrame::new(ClockEpochId::new(0), 0),
        calibration: TimestampProvenance::Carried,
    }
}

fn note_on(key: u8) -> MidiEvent {
    MidiEvent {
        group: MidiGroup::ZERO,
        channel: MidiChannel::new(0).unwrap(),
        kind: MidiKind::NoteOn {
            key: NoteKey::new(key).unwrap(),
            velocity: MidiValue::from_u7(100),
        },
    }
}

fn note_off(key: u8) -> MidiEvent {
    MidiEvent {
        group: MidiGroup::ZERO,
        channel: MidiChannel::new(0).unwrap(),
        kind: MidiKind::NoteOff {
            key: NoteKey::new(key).unwrap(),
            velocity: 0,
        },
    }
}

fn timed(frame: u64, event: MidiEvent) -> TimedMidiInput {
    TimedMidiInput {
        stamp: InputStamp {
            ticks: frame,
            base: frame_base(),
            domain: DOMAIN,
            provenance: TimestampProvenance::Carried,
        },
        event,
    }
}

// ---------------------------------------------------------------- plugin

const STEREO_BUSES: [BusDescriptor; 2] = [
    BusDescriptor {
        direction: BusDirection::Input,
        layout: ChannelLayout::Stereo,
        name: "Main In",
        role: BusRole::Main,
        enabled: true,
    },
    BusDescriptor {
        direction: BusDirection::Output,
        layout: ChannelLayout::Stereo,
        name: "Main Out",
        role: BusRole::Main,
        enabled: true,
    },
];

const MIDI_DESCRIPTOR: PluginDescriptor = PluginDescriptor {
    id: "org.synvelis.test.tim02-os-endpoint-midi-input",
    name: "TIM-02 OS Endpoint MIDI Recorder",
    vendor: "Synvelis",
    version: "0.1.0",
    features: &[],
};

#[derive(Debug, Clone, PartialEq)]
struct Rec {
    frame_offset: i64,
    event: MidiEvent,
}

struct MidiRecPlugin {
    delivered: Arc<Mutex<Vec<Rec>>>,
}

impl PluginProcessor for MidiRecPlugin {
    fn prepare(
        &mut self,
        _config: &ProcessConfig,
        _context: &mut ProcessContext,
    ) -> Result<(), PrepareError> {
        Ok(())
    }

    fn process<I, O>(
        &mut self,
        _inputs: &[I],
        _outputs: &mut [O],
        events: EventList<'_>,
        _transport: Option<TransportInfo>,
        _context: &mut ProcessContext,
    ) -> ProcessResult
    where
        I: BufferView,
        O: BufferViewMut,
    {
        let mut log = self.delivered.lock().unwrap();
        for ev in events.iter() {
            if let EventKind::Midi(event) = ev.kind() {
                log.push(Rec {
                    frame_offset: i64::from(ev.frame_offset()),
                    event,
                });
            }
        }
        ProcessResult::CONTINUE
    }
}

impl Plugin for MidiRecPlugin {
    fn descriptor(&self) -> PluginDescriptor {
        MIDI_DESCRIPTOR
    }

    fn params(&self) -> &[ParamInfo] {
        &[]
    }

    fn buses(&self) -> Option<&[BusDescriptor]> {
        Some(&STEREO_BUSES)
    }
}

type InstanceLogs = Arc<Mutex<Vec<Arc<Mutex<Vec<Rec>>>>>>;

struct MidiFactory {
    instances: InstanceLogs,
}

impl PluginFactory for MidiFactory {
    fn descriptor(&self) -> PluginDescriptor {
        MIDI_DESCRIPTOR
    }

    fn create(&self) -> Box<dyn ErasedPlugin> {
        let delivered = Arc::new(Mutex::new(Vec::new()));
        self.instances.lock().unwrap().push(Arc::clone(&delivered));
        erase(MidiRecPlugin { delivered })
    }

    fn create_sendable(&self) -> Option<Box<dyn ErasedPlugin + Send>> {
        let delivered = Arc::new(Mutex::new(Vec::new()));
        self.instances.lock().unwrap().push(Arc::clone(&delivered));
        Some(erase_sendable(MidiRecPlugin { delivered }))
    }
}

fn delivered(instances: &InstanceLogs, index: usize) -> Vec<Rec> {
    instances.lock().unwrap()[index].lock().unwrap().clone()
}

// ---------------------------------------------------------------- smoke

/// non-ignored smoke: the new out-of-process+live-input composition seam
/// keeps the existing in-process contract — pre-attach registration,
/// anchor publish, non-RT pump, ordered delivery — when the
/// out-of-process registry is empty. This is the CI-executed regression
/// net for the seam the OS-endpoint lane drives.
#[test]
fn out_of_process_live_input_seam_in_process_contract() {
    let root = scratch("smoke");
    fs::create_dir_all(root.join("media")).unwrap();
    let mut app = SynvelisApp::new(BackendReport::available("gpui", "test-0.1".into()));
    let (strip, instrument) = {
        let c = app.workspace_mut().session_mut().controller_mut();
        let (_track, strip, _lane) = tim03_l1::add_track_strip(c);
        let processor = tim03_l1::insert_processor(c, strip, "instrument", MIDI_DESCRIPTOR.id);
        (strip, processor)
    };
    let _ = strip;
    let mut backend = MockBackend::new();
    let port = backend.add_port(MidiInputInfo::new(
        "mock-live-os-endpoint".into(),
        "Mock OS Endpoint Live".into(),
        MidiPortOrigin::Virtual,
        MidiPortCapabilities::stamped(false, DOMAIN),
    ));
    let input = port.open().unwrap();
    let mut subscriptions = BTreeMap::new();
    subscriptions.insert(
        instrument,
        LiveMidiInput::new(input, InputConfig::new(8), anchor()),
    );
    let instances = Arc::new(Mutex::new(Vec::new()));
    let engine = compose_routing_engine_with_out_of_process_and_live_inputs(
        &mut app,
        tim03_l1::session_config(root.join("media")),
        vec![synvelis_app::ProductPlugin {
            factory: Box::new(MidiFactory {
                instances: Arc::clone(&instances),
            }),
            params: Vec::new(),
        }],
        Vec::new(),
        subscriptions,
    )
    .expect("out-of-process+live-input composition");
    let revision = app.workspace().session().revision();
    app.workspace_mut()
        .session_mut()
        .apply(
            synvelis_project::ProjectOp::SetProjectName {
                name: "tim02-os-endpoint-smoke".into(),
            },
            revision,
        )
        .unwrap();

    let generation1 = 1_u64;
    assert!(
        app.live_midi_input_handle(generation1, instrument)
            .is_some(),
        "subscribed processor must have a generation-scoped input handle"
    );

    port.push_batch([
        timed(288, note_on(60)),
        timed(416, note_off(60)),
        timed(416, note_on(62)),
    ]);

    // RT engine run must not drain the backend subscription.
    engine.run(1, PumpPolicy::Every(1)).unwrap();
    assert_eq!(port.pending_len(), 3);
    assert_eq!(delivered(&instances, 0), Vec::<Rec>::new());

    app.ui_pump();
    let status = app
        .live_midi_input_status(instrument)
        .expect("subscription status");
    assert!(status.wired);
    let pump_stats = status
        .last_pump
        .expect("ui_pump recorded a live-input pump")
        .expect("first pump succeeds");
    assert_eq!(pump_stats.received, 3);
    assert_eq!(pump_stats.pushed, 3);
    assert_eq!(port.pending_len(), 0);

    engine.run(2, PumpPolicy::Every(1)).unwrap();
    assert_eq!(
        delivered(&instances, 0),
        vec![
            Rec {
                frame_offset: 32,
                event: note_on(60),
            },
            Rec {
                frame_offset: 160,
                event: note_off(60),
            },
            Rec {
                frame_offset: 160,
                event: note_on(62),
            },
        ],
        "ordered delivery through the new seam matches the existing live-input contract"
    );
}

// ---------------------------------------------------------------- L3 lane

/// 受動 tap: production `MidiInput` subscription を delegate し、各 read が
/// append した `TimedMidiInput` を記録する。改変・並替え・捏造はしない。
struct ObservingInput {
    inner: Box<dyn MidiInput>,
    observed: Arc<Mutex<Vec<TimedMidiInput>>>,
}

impl MidiInput for ObservingInput {
    fn read(
        &mut self,
        out: &mut Vec<TimedMidiInput>,
        max_events: usize,
    ) -> DeviceResult<MidiReadStats> {
        let before = out.len();
        let stats = self.inner.read(out, max_events)?;
        self.observed
            .lock()
            .unwrap()
            .extend_from_slice(&out[before..]);
        Ok(stats)
    }

    fn close(&mut self) {
        self.inner.close();
    }
}

/// Ordered subsequence match over observed events.
fn match_expected(
    observed: &[TimedMidiInput],
    expected: &[MidiEvent],
) -> Option<Vec<TimedMidiInput>> {
    let mut cursor = observed.iter();
    let mut matched = Vec::with_capacity(expected.len());
    for want in expected {
        matched.push(*cursor.find(|got| got.event == *want)?);
    }
    Some(matched)
}

fn emit_line(kind: &str, detail: &str) {
    println!("tim02-os-endpoint {kind}: {detail}");
}

/// The scripted sequence: note-on, CC64 sustain on, pitch bend, note-off.
/// CC and bend pin ordered/arbitrary payload delivery at the stamp level;
/// the note pair drives the PCM oracle.
fn scripted_sequence() -> Vec<MidiEvent> {
    vec![
        note_on(60),
        MidiEvent {
            group: MidiGroup::ZERO,
            channel: MidiChannel::new(0).unwrap(),
            kind: MidiKind::ControlChange {
                controller: MidiController::new(64).unwrap(),
                value: MidiValue::from_u7(127),
            },
        },
        MidiEvent {
            group: MidiGroup::ZERO,
            channel: MidiChannel::new(0).unwrap(),
            kind: MidiKind::PitchBend {
                value: MidiValue::bend_from_u14(0x2A00),
            },
        },
        note_off(60),
    ]
}

/// Resolved OS endpoint leg for the L3 lane: the opened pair plus the
/// stamp-domain metadata the subscription anchor and oracles need.
/// `input` is `Option` so the subscription phase can take ownership
/// for the tap-wrapped `LiveMidiInput` while the rest of the leg
/// stays available for the send/oracle phase.
struct EndpointLeg {
    input: Option<Box<dyn MidiInput>>,
    output: Box<dyn MidiOutput>,
    domain: ClockDomainId,
    stamp_base: TimeBase,
    in_name: String,
    environment_kind: &'static str,
}

/// synvelis#126 TIM-02 virtual-first acceptance case, real lane:
/// real OS MIDI endpoint pair → synvelis production composition
/// (`compose_routing_engine_with_out_of_process_and_live_inputs`) →
/// out-of-process real ABI VST3 `test_instrument` → PCM oracle.
///
/// 実行: `SYNVELIS_TIM02_OS_ENDPOINT=1` 相当の opt-in として
/// `cargo test -p synvelis-app --test tim02_os_endpoint_midi_input -- --ignored`
/// （mise タスク `test-tim02-os-endpoint`）。endpoint pair が無い環境では
/// `verdict: NotRun` を出力して return する。endpoint 解決の失敗は遅延
/// `NotRun` として扱い、composition・project revision publish・attach 検証は
/// endpoint 有無に関わらず実行する — publish/attach 経路の構造的失敗を
/// endpoint 不在の `NotRun` で隠さないため。
#[test]
#[ignore = "requires a provisioned OS MIDI loopback endpoint pair"]
#[expect(clippy::too_many_lines, reason = "linear evidence scenario assembly")]
fn os_endpoint_live_input_reaches_real_abi_instrument() {
    // --- resolve the OS endpoint leg (enumerate + name-match; name
    // match is a candidate only, not proof of a virtual endpoint).
    // Every absence is a *deferred* NotRun reason rather than an early
    // return: the composition, project-revision publish and attach
    // assertions below run regardless of endpoint presence, so a
    // structural failure in that path can never hide behind an
    // endpoint-absence verdict.
    let backend = ruviform_midi_device::backend();
    let resolution: Result<EndpointLeg, String> = 'resolve: {
        // --- enumerate + name-match (candidate only; not proof of virtual endpoint)
        let inputs = match backend.input_ports() {
            Ok(ports) => ports,
            Err(error) => {
                break 'resolve Err(format!("input enumeration unsupported/failed: {error:?}"));
            }
        };
        let outputs = match backend.output_ports() {
            Ok(ports) => ports,
            Err(error) => {
                break 'resolve Err(format!("output enumeration unsupported/failed: {error:?}"));
            }
        };
        let mut pair = None;
        'outer: for in_port in &inputs {
            let in_info = in_port.info();
            for out_port in &outputs {
                let out_info = out_port.info();
                if in_info.name.to_lowercase() == out_info.name.to_lowercase()
                    && !in_info.name.is_empty()
                {
                    pair = Some((in_info, out_info));
                    break 'outer;
                }
            }
        }
        let Some((in_info, out_info)) = pair else {
            break 'resolve Err(format!(
                "no name-matched input/output pair (inputs={}, outputs={})",
                inputs.len(),
                outputs.len()
            ));
        };
        let Some(domain) = in_info.capabilities.clock_domain else {
            break 'resolve Err(format!(
                "matched input port declares no clock domain (capabilities: {:?})",
                in_info.capabilities
            ));
        };
        if !in_info.capabilities.provides_timestamps {
            break 'resolve Err(format!(
                "matched input port does not provide timestamps (capabilities: {:?})",
                in_info.capabilities
            ));
        }
        // `WinMM` の名前一致は candidate であり仮想 endpoint の証明ではない。
        let environment_kind = if in_info.origin == MidiPortOrigin::Virtual {
            "virtual-os-endpoint"
        } else {
            "real-os-api-roundtrip-candidate"
        };
        emit_line(
            "pair",
            &format!(
                "input={} output={} origin={:?} environment_kind={environment_kind}",
                in_info.name, out_info.name, in_info.origin
            ),
        );

        // --- open (input first so nothing sent below arrives before subscription)
        let in_handle = inputs
            .iter()
            .find(|p| p.info().id == in_info.id)
            .expect("enumerated input port still present");
        let out_handle = outputs
            .iter()
            .find(|p| p.info().id == out_info.id)
            .expect("enumerated output port still present");
        let input = match in_handle.open() {
            Ok(input) => input,
            Err(error) => panic!("verdict: Fail — matched input port failed to open: {error:?}"),
        };
        let output: Box<dyn MidiOutput> = match out_handle.open() {
            Ok(output) => output,
            Err(error) => panic!("verdict: Fail — matched output port failed to open: {error:?}"),
        };
        // `WinMM` stamps are millisecond ticks on TimeBase::new(1, 1000) in the
        // port-declared clock domain with Carried provenance. The anchor maps
        // stamp tick 0 (= midiInStart) to engine frame 0 of epoch 0; at 48 kHz
        // the ms→frame conversion is exactly ×48 (integer-exact).
        let stamp_base = TimeBase::new(1, 1_000).unwrap();
        Ok(EndpointLeg {
            input: Some(input),
            output,
            domain,
            stamp_base,
            in_name: in_info.name,
            environment_kind,
        })
    };
    let (mut endpoint, notrun_reason) = match resolution {
        Ok(leg) => (Some(leg), None),
        Err(reason) => (None, Some(reason)),
    };

    // --- real ABI fixture artifacts (missing artifacts are Fail, not NotRun)
    let (probe, _library) = tim03_l1::load_vst3();
    let runner = tim03_l1::runner_program(VST3_RUNNER_ENV, VST3_RUNNER_STEM);
    let staged = tim03_l1::stage_fixture_sibling(&probe, std::path::Path::new(&runner));
    let instrument = tim03_l1::descriptor_named(&probe, TEST_INSTRUMENT);
    let _ = staged;

    // --- project + production composition with the live-input subscription injected
    let root = scratch("lane");
    fs::create_dir_all(root.join("media")).unwrap();
    let mut app = SynvelisApp::new(BackendReport::available(
        "gpui",
        "tim02-os-endpoint-midi-input".into(),
    ));
    let processor = {
        let c = app.workspace_mut().session_mut().controller_mut();
        let (_track, strip, _lane) = tim03_l1::add_track_strip(c);
        tim03_l1::insert_processor(c, strip, TEST_INSTRUMENT, instrument.id)
    };

    let observed = Arc::new(Mutex::new(Vec::new()));
    // The subscription leg is the resolved OS input when a pair exists
    // and a mock-backed input otherwise: composition, the revision
    // publish and the attach assertions are identical either way, so an
    // endpoint-absent run still proves the structural path instead of
    // hiding it behind NotRun. `MockInput` holds `Arc`-shared port
    // state, so dropping the backend/port after `open` is safe — the
    // fallback subscription is never pumped on the no-endpoint path.
    let (subscription_input, subscription_anchor) = if let Some(leg) = endpoint.as_mut() {
        let input = leg
            .input
            .take()
            .expect("resolved leg carries its opened input");
        let os_anchor = ClockAnchor {
            domain: leg.domain,
            stamp_ticks: 0,
            stamp_base: leg.stamp_base,
            frame: EngineFrame::new(ClockEpochId::new(0), 0),
            calibration: TimestampProvenance::Carried,
        };
        let tap = ObservingInput {
            inner: input,
            observed: Arc::clone(&observed),
        };
        (Box::new(tap) as Box<dyn MidiInput>, os_anchor)
    } else {
        let mut backend = MockBackend::new();
        let port = backend.add_port(MidiInputInfo::new(
            "mock-no-os-endpoint".into(),
            "Mock No OS Endpoint".into(),
            MidiPortOrigin::Virtual,
            MidiPortCapabilities::stamped(false, DOMAIN),
        ));
        let input = port.open().unwrap();
        (input, anchor())
    };
    let mut subscriptions = BTreeMap::new();
    subscriptions.insert(
        processor,
        LiveMidiInput::new(
            subscription_input,
            InputConfig::new(16),
            subscription_anchor,
        ),
    );

    let engine = compose_routing_engine_with_out_of_process_and_live_inputs(
        &mut app,
        tim03_l1::session_config(root.join("media")),
        Vec::new(),
        vec![ProductOutOfProcessPlugin {
            spec: OutOfProcessSpec::new(instrument, runner.clone()),
            params: Vec::new(),
        }],
        subscriptions,
    )
    .expect("production composition with out-of-process instrument and live input");

    // The processor was inserted via `controller_mut()` before
    // composition, and `set_engine` attaches the new engine with no
    // build history — publish the current project revision so the
    // out-of-process instrument attaches and the live-input
    // subscription wires (the same trigger the smoke lane applies).
    // This runs regardless of endpoint presence: it is the structural
    // path the L3 verdict depends on, not an endpoint capability.
    let revision = app.workspace().session().revision();
    app.workspace_mut()
        .session_mut()
        .apply(
            synvelis_project::ProjectOp::SetProjectName {
                name: "tim02-os-endpoint-midi-input".into(),
            },
            revision,
        )
        .unwrap();
    let generation = engine
        .control_generation()
        .expect("project revision publish must attach a control generation");
    assert!(
        app.live_midi_input_handle(generation, processor).is_some(),
        "subscribed processor must have a generation-scoped input handle"
    );
    assert!(
        engine
            .plugin_state_handles(generation)
            .iter()
            .any(|state_endpoint| state_endpoint.processor == processor),
        "published generation must expose the out-of-process instrument endpoint"
    );

    let Some(mut leg) = endpoint else {
        emit_line(
            "composition",
            "revision publish + out-of-process attach + subscription wiring verified (mock-backed input; no OS endpoint)",
        );
        emit_line(
            "verdict: NotRun",
            &notrun_reason.expect("endpoint absence records a reason"),
        );
        return;
    };

    // --- send the scripted sequence through the real OS output port.
    // Events carry driver ms stamps; the engine frame counter has not
    // advanced (no run() yet), so every event is in the engine's future.
    let sequence = scripted_sequence();
    for event in &sequence {
        leg.output
            .send(*event)
            .unwrap_or_else(|error| panic!("verdict: Fail — output send failed: {error:?}"));
        thread::sleep(Duration::from_millis(8));
    }

    // --- pump on the app-owned non-RT cadence until the sequence arrives
    let deadline = Instant::now() + Duration::from_secs(5);
    let matched = loop {
        app.ui_pump();
        let observed_snapshot = observed.lock().unwrap().clone();
        if let Some(matched) = match_expected(&observed_snapshot, &sequence) {
            break matched;
        }
        assert!(
            Instant::now() < deadline,
            "verdict: Fail — expected sequence did not arrive through the matched OS pair (observed {} events)",
            observed_snapshot.len()
        );
        thread::sleep(Duration::from_millis(20));
    };

    // --- stamp contract: ms base, declared domain, Carried, monotone
    let observed_snapshot = observed.lock().unwrap().clone();
    let foreign_base = observed_snapshot
        .iter()
        .filter(|e| e.stamp.base != leg.stamp_base)
        .count();
    assert_eq!(
        foreign_base, 0,
        "verdict: NotRun-ineligible — foreign stamp base observed (the oracle math assumes WinMM ms)"
    );
    for event in &observed_snapshot {
        assert_eq!(
            event.stamp.domain, leg.domain,
            "stamp domain must match the port declaration"
        );
        assert_eq!(
            event.stamp.provenance,
            TimestampProvenance::Carried,
            "WinMM driver stamps must carry Carried provenance"
        );
    }
    for pair in observed_snapshot.windows(2) {
        assert!(
            pair[1].stamp.ticks >= pair[0].stamp.ticks,
            "stamp ticks must be non-decreasing"
        );
    }
    emit_line(
        "stamps",
        &format!(
            "events={} tick_span={:?}",
            observed_snapshot.len(),
            match (observed_snapshot.first(), observed_snapshot.last()) {
                (Some(first), Some(last)) =>
                    Some(last.stamp.ticks.saturating_sub(first.stamp.ticks)),
                _ => None,
            }
        ),
    );

    // --- expected engine frames (exact ms→frame conversion at 48 kHz)
    let frames_per_ms = u64::from(SAMPLE_RATE) / 1_000;
    let f_on = matched[0].stamp.ticks * frames_per_ms;
    let f_off = matched[3].stamp.ticks * frames_per_ms;

    // --- subscription counter evidence before running
    let status = app
        .live_midi_input_status(processor)
        .expect("subscription status");
    assert!(status.wired, "subscription must be wired before the run");
    emit_line(
        "subscription",
        &format!(
            "attempted={} succeeded={} wired={}",
            status.attempted, status.succeeded, status.wired
        ),
    );

    // --- activate + run enough blocks to cover note-off + release + lookahead.
    // L1 lookahead: 2 blocks × 256 frames (the activated geometry).
    let lookahead_frames: u64 = 2 * u64::try_from(tim03_l1::BLOCK_FRAMES).unwrap();
    let target_frame = f_off
        + lookahead_frames
        + RELEASE_FRAMES
        + 2 * u64::try_from(tim03_l1::BLOCK_FRAMES).unwrap();
    let activation = tim03_l1::activate_generation_paced(&engine, "tim02 os-endpoint lane");
    emit_line("activation", &format!("generation={}", activation.0));
    let mut pcm: Vec<Vec<f32>> = vec![Vec::new(), Vec::new()];
    for (out, input) in pcm.iter_mut().zip(&activation.1.pcm) {
        out.extend_from_slice(input);
    }
    let mut frames_run = activation.1.frames;
    while frames_run < target_frame {
        let report = engine.run(1, PumpPolicy::Every(1)).unwrap();
        assert_eq!(report.pcm.len(), 2);
        for (out, input) in pcm.iter_mut().zip(&report.pcm) {
            out.extend_from_slice(input);
        }
        frames_run += report.frames;
        thread::sleep(Duration::from_millis(5));
    }

    // --- PCM oracle. The voice surfaces in the output stream delayed by
    // the L1 lookahead; onset must be zero before f_on + lookahead and
    // non-zero within one block after it.
    let left = &pcm[0];
    let right = &pcm[1];
    assert_eq!(left, right, "test_instrument output must be dual mono");
    let onset_frame = f_on + lookahead_frames;
    let onset_index = usize::try_from(onset_frame).unwrap();
    assert!(
        left.len() > onset_index + tim03_l1::BLOCK_FRAMES,
        "collected PCM must cover the onset window"
    );
    assert!(
        left[..onset_index].iter().all(|&s| s == 0.0),
        "voice must not sound before the stamped onset frame + lookahead (frame {onset_frame})"
    );
    let first_sound = left
        .iter()
        .position(|&s| s != 0.0)
        .expect("verdict: Fail — the note-on never sounded through the OS endpoint path");
    assert!(
        first_sound >= onset_index && first_sound < onset_index + tim03_l1::BLOCK_FRAMES,
        "voice onset must land within [f_on+lookahead, f_on+lookahead+block) — \
         expected {onset_index}..{} got {first_sound}",
        onset_index + tim03_l1::BLOCK_FRAMES
    );
    if first_sound == onset_index {
        // Exact landing: the attack sample must be the fixture law bit-exact —
        // triangle −1 × velocity(100 canonical u32 / 2^32-1) × envelope 1.
        #[expect(clippy::cast_precision_loss)]
        let expected_amp = -(MidiValue::from_u7(100) as f32 / 4_294_967_295.0);
        assert_eq!(
            left[first_sound].to_bits(),
            expected_amp.to_bits(),
            "voice frame 0 attack amplitude must match the fixture law bit-exactly"
        );
    }

    // Release oracle: silence must be reached within the release envelope
    // after the stamped note-off frame (plus lookahead), and not before it.
    let release_start = f_off + lookahead_frames;
    let release_bound =
        release_start + RELEASE_FRAMES + u64::try_from(tim03_l1::BLOCK_FRAMES).unwrap();
    let mut last_nonzero: Option<u64> = None;
    for (i, &v) in left.iter().enumerate() {
        if v != 0.0 {
            last_nonzero = Some(i as u64);
        }
    }
    let last_nonzero = last_nonzero.expect("voice must sound after attack");
    assert!(
        last_nonzero
            >= release_start.saturating_sub(u64::try_from(tim03_l1::BLOCK_FRAMES).unwrap()),
        "release cannot complete before the stamped note-off frame (last non-zero {last_nonzero}, note-off output frame {release_start})"
    );
    assert!(
        last_nonzero < release_bound,
        "release must complete within the envelope after the stamped note-off \
         (last non-zero {last_nonzero}, bound {release_bound}) — a hanging voice means the note-off was lost"
    );

    emit_line(
        "oracle",
        &format!(
            "f_on={f_on} f_off={f_off} onset={first_sound} last_nonzero={last_nonzero} frames_run={frames_run}"
        ),
    );
    emit_line(
        "verdict: Pass",
        &format!(
            "environment_kind={} pair={} oracle=ordered-subsequence+stamped-pcm",
            leg.environment_kind, leg.in_name
        ),
    );
}
