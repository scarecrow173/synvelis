//! Real first-party VST3 preset file exchange through the existing Player state port.
//! This does not provide a product preset command or any authority to load a module.
//!
//! Run `mise run test-vstpreset-current-lock <clean Ruviform checkout>`.
//! The lane builds the tracked VST3 cdylib from the exact Cargo.lock revision
//! and passes its independent SHA-256, explicit path, and build revision.
//! There is no artifact path discovery inside the tests.

#![cfg(target_os = "linux")]

use std::cell::RefCell;
use std::env;
use std::fs;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use ruviform_audio_core::{PlanarBufferView, PlanarBufferViewMut, SampleRate};
use ruviform_plugin_core::{
    Event, EventKind, EventList, HostInput, HostOutput, LifecycleState, ParamEvent, ParamId,
    ParamValue, PluginArtifactIdentity, PluginFactory, ProcessConfig, ProcessResult,
};
use ruviform_plugin_host::{HostCommand, HostReply, PluginHandle, PluginHost};
use ruviform_plugin_vst3::host::Vst3Library;
use ruviform_plugin_vst3::preset::{
    PresetClassId, PresetError, PresetLayout, decode_v1, encode_v1,
};
use sha2::{Digest, Sha256};
use synvelis_player::plugin_state::PluginStateHost;
use synvelis_project::{CaptureMode, PluginRef, PluginStatePort, ProcessorId, StateCaptureQuality};

const FRAMES: usize = 64;
const BLOCK: u32 = 64;
const PROCESSOR: ProcessorId = ProcessorId::new(1);
static SCRATCH_SERIAL: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy)]
struct FixtureClass {
    name: &'static str,
    cid: &'static str,
    layout: PresetLayout,
}

// The exact fixture's component classes and topologies are oracle input from
// RF factory.rs / single.rs, not inferred from the destination filename,
// contents of a preset, or promoted to a product provenance or consent token.
const SINGLE: FixtureClass = FixtureClass {
    name: "test_stateful_single",
    cid: "7A3E5C912D4F8B36E9A16C42B5D83F07",
    layout: PresetLayout::Single,
};
const DISTRIBUTED: FixtureClass = FixtureClass {
    name: "test_stateful",
    cid: "8D2F6B94A1C53E07F4B89D26C7E35A81",
    layout: PresetLayout::Distributed,
};

impl FixtureClass {
    fn class_id(self) -> PresetClassId {
        PresetClassId(std::array::from_fn(|i| {
            u8::from_str_radix(&self.cid[i * 2..i * 2 + 2], 16).unwrap()
        }))
    }
}

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let serial = SCRATCH_SERIAL.fetch_add(1, Ordering::Relaxed);
        let dir = synvelis_test_support::test_tmp_dir()
            .join(format!("sv1065-{}-{nonce}-{serial}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn current_ruviform_revision() -> &'static str {
    let mut revisions = include_str!("../../../Cargo.lock")
        .lines()
        .filter_map(|line| {
            line.strip_prefix("source = \"git+https://github.com/scarecrow173/ruviform.git#")
                .and_then(|rest| rest.strip_suffix('"'))
        });
    let revision = revisions.next().expect("locked Ruviform revision");
    assert_eq!(revision.len(), 40);
    assert!(
        revision
            .bytes()
            .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'))
    );
    assert!(revisions.all(|other| other == revision));
    revision
}

struct LiveFixture {
    host: Rc<RefCell<PluginHost>>,
    state: PluginStateHost,
    handle: PluginHandle,
}

impl LiveFixture {
    fn load(class: FixtureClass) -> Self {
        assert_eq!(
            env::var("SV1065_RF_FIXTURE_REVISION").unwrap(),
            current_ruviform_revision()
        );
        let path = PathBuf::from(env::var_os("SV1065_VST3_MODULE").unwrap())
            .canonicalize()
            .unwrap();
        assert_eq!(
            path.file_name().and_then(std::ffi::OsStr::to_str),
            Some("libruviform_plugin_test_vst3.so")
        );
        let sha = env::var("SV1065_VST3_MODULE_SHA256").unwrap();
        assert_eq!(
            format!("{:x}", Sha256::digest(fs::read(&path).unwrap())),
            sha
        );
        let library = Vst3Library::load(path).unwrap();
        let factory = library
            .factories()
            .into_iter()
            .find(|f| f.descriptor().id.eq_ignore_ascii_case(class.cid))
            .expect("the owned fixture's exact component CID");
        let descriptor = factory.descriptor();
        assert_eq!(descriptor.name, class.name);
        let provenance = factory.adapter_load_provenance().unwrap();
        assert_eq!(provenance.abi, "vst3");
        assert_eq!(
            provenance.artifact,
            Some(PluginArtifactIdentity::BinarySha256(sha))
        );

        let mut host = PluginHost::new();
        host.register_factory(Box::new(factory));
        let HostReply::Instantiated { handle } = host
            .execute(HostCommand::Instantiate {
                plugin_id: descriptor.id.into(),
            })
            .unwrap()
        else {
            panic!("selected component did not instantiate");
        };
        assert_eq!(
            host.execute(HostCommand::Initialize { handle }).unwrap(),
            HostReply::Ok
        );
        let config = ProcessConfig::new(SampleRate::new(48_000).unwrap(), 1, BLOCK).unwrap();
        assert_eq!(
            host.execute(HostCommand::Activate { handle, config })
                .unwrap(),
            HostReply::Ok
        );
        let host = Rc::new(RefCell::new(host));
        let mut state = PluginStateHost::new(Rc::clone(&host));
        state.bind(
            PROCESSOR,
            handle,
            &PluginRef {
                descriptor: descriptor.id.into(),
                version: descriptor.version.into(),
                capability_revision: 1,
            },
            1,
        );
        Self {
            host,
            state,
            handle,
        }
    }

    fn run_gain(&self, normalized: Option<f64>, gain: f32) {
        let mut host = self.host.borrow_mut();
        let handle = self.handle;
        assert_eq!(
            host.execute(HostCommand::StartProcessing { handle })
                .unwrap(),
            HostReply::Ok
        );
        let input = [&[0.5_f32; FRAMES][..], &[-0.25_f32; FRAMES][..]];
        let input_view = PlanarBufferView::new(&input).unwrap();
        let mut left = [f32::NAN; FRAMES];
        let mut right = [f32::NAN; FRAMES];
        let mut channels = [&mut left[..], &mut right[..]];
        let mut output_view = PlanarBufferViewMut::new(&mut channels).unwrap();
        let event = normalized.map(|value| {
            Event::new(
                0,
                EventKind::ParamValue(ParamEvent {
                    param_id: ParamId(0),
                    value: ParamValue::new(value).unwrap(),
                }),
            )
        });
        let events = EventList::new(event.as_slice(), BLOCK).unwrap();
        assert_eq!(
            host.process(
                handle,
                &[HostInput(&input_view)],
                &mut [HostOutput(&mut output_view)],
                events,
                None
            ),
            Ok(ProcessResult::CONTINUE)
        );
        assert!(
            left.iter()
                .all(|v| v.to_bits() == (0.5_f32 * gain).to_bits())
        );
        assert!(
            right
                .iter()
                .all(|v| v.to_bits() == (-0.25_f32 * gain).to_bits())
        );
        assert_eq!(
            host.execute(HostCommand::StopProcessing { handle })
                .unwrap(),
            HostReply::Ok
        );
    }

    fn capture(&mut self) -> Vec<u8> {
        assert_eq!(
            self.host.borrow().lifecycle_state(self.handle),
            Some(LifecycleState::Activated)
        );
        let capture = self
            .state
            .capture(PROCESSOR, CaptureMode::Quiescent)
            .unwrap();
        assert_eq!(capture.achieved, StateCaptureQuality::Quiescent);
        assert!(capture.observation.stable_boundary);
        assert!(!capture.observation.processing);
        capture.blob
    }
}

fn le_u64(bytes: &[u8]) -> u64 {
    u64::from_le_bytes(bytes.try_into().unwrap())
}

// Independent framing oracle for both actual fixture payloads. No codec is used
// to discover extents, IDs, chunk order or controller presence.
fn check_file_bytes(file: &[u8], captured: &[u8], class: FixtureClass) {
    let distributed = class.layout == PresetLayout::Distributed;
    let count = if distributed { 2_u32 } else { 1 };
    let list = if distributed { 88 } else { 68 };
    assert_eq!(file.len(), if distributed { 136 } else { 96 });
    assert_eq!(&file[..8], b"VST3\x01\x00\x00\x00");
    assert_eq!(&file[8..40], class.cid.as_bytes());
    assert_eq!(le_u64(&file[40..48]), list as u64);
    assert_eq!(&file[list..list + 4], b"List");
    assert_eq!(&file[list + 4..list + 8], &count.to_le_bytes());
    assert_eq!(&file[list + 8..list + 12], b"Comp");
    assert_eq!(le_u64(&file[list + 12..list + 20]), 48);
    assert_eq!(le_u64(&file[list + 20..list + 28]), 20);
    assert_eq!(captured.len(), if distributed { 48 } else { 28 });
    assert_eq!(&captured[..4], &20_u32.to_le_bytes());
    assert_eq!(&file[48..68], &captured[4..24]);
    assert_eq!(&file[48..56], b"RFST\x02\x00\x00\x00");
    assert_eq!(&file[56..64], &0.75_f64.to_le_bytes());
    assert_eq!(
        &captured[24..28],
        &(if distributed { 20_u32 } else { 0 }).to_le_bytes()
    );
    if distributed {
        assert_eq!(&file[list + 28..list + 32], b"Cont");
        assert_eq!(le_u64(&file[list + 32..list + 40]), 68);
        assert_eq!(le_u64(&file[list + 40..list + 48]), 20);
        assert_eq!(&file[68..88], &captured[28..48]);
        assert_eq!(&file[68..76], b"RFST\x02\x00\x00\x00");
    }
}

fn exercise(class: FixtureClass, other: FixtureClass) {
    let mut live = LiveFixture::load(class);
    let binding = live.state.describe(PROCESSOR).unwrap();
    live.run_gain(None, 1.0);
    live.run_gain(Some(0.375), 0.75);
    let prior = live.capture();
    let dir = Scratch::new();
    let path = dir.0.join("selected.vstpreset");
    fs::write(
        &path,
        encode_v1(&prior, class.class_id(), class.layout).unwrap(),
    )
    .unwrap();
    let file = fs::read(&path).unwrap();
    check_file_bytes(&file, &prior, class);
    assert_eq!(live.capture(), prior, "export cannot apply state");

    live.run_gain(Some(0.875), 1.75);
    let modified = live.capture();
    assert_ne!(modified, prior);
    assert_eq!(
        decode_v1(&file, other.class_id(), class.layout),
        Err(PresetError::ClassMismatch)
    );
    assert_eq!(live.capture(), modified);
    if class.layout == PresetLayout::Distributed {
        assert_eq!(
            decode_v1(&file, class.class_id(), PresetLayout::Single),
            Err(PresetError::LayoutMismatch)
        );
        assert_eq!(live.capture(), modified);
    }
    assert_eq!(live.state.describe(PROCESSOR).as_ref(), Some(&binding));
    live.run_gain(None, 1.75);

    let decoded = decode_v1(&file, class.class_id(), class.layout).unwrap();
    assert_eq!(decoded, prior);
    live.state.restore(PROCESSOR, &decoded).unwrap();
    assert_eq!(live.capture(), prior);
    assert_eq!(live.state.describe(PROCESSOR).as_ref(), Some(&binding));
    live.run_gain(None, 0.75);
    assert_eq!(fs::read(path).unwrap(), file);
}

#[test]
#[ignore = "requires a current-lock source-built first-party Linux VST3 fixture receipt"]
fn real_single_component_preset_restores_live_state_and_pcm() {
    exercise(SINGLE, DISTRIBUTED);
}

#[test]
#[ignore = "requires a current-lock source-built first-party Linux VST3 fixture receipt"]
fn real_distributed_preset_restores_live_state_and_pcm() {
    exercise(DISTRIBUTED, SINGLE);
}
