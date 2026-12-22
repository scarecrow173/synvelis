//! Numerical oracle for the production named-bus lowering, PDC and capture.
//! A local, known processor is NOT a verified restored plugin instance: only
//! a test-only observation comes back. No production or adoption API is opened.
use super::*;
use crate::OnePoleProc;
use ruviform_audio::typed::{GraphProcessor, NodeIo};
use ruviform_rt::RtContext;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, AtomicUsize, Ordering},
};
use synvelis_player::{StaticProcessorHost, fixture::wav_pcm16};
use synvelis_project::{
    BusKind, ClipExtent, ClipPlacement, ClipPlayback, Command, ConnectionKind, ControlOwner,
    CounterIdGenerator, LaneId, MediaDuration, MediaTimeValue, ParameterRole, PlaybackMapping,
    ProcessorBinding, ProcessorId, Project, ProjectController, ProjectOp, SourceFrame, SourceId,
    SourceRange, SourceState, TimeAnchor, TrackId,
};

const RATE: u32 = 48_000;
const START: usize = 5;
const END: usize = 13;
static SEQUENCE: AtomicU64 = AtomicU64::new(0);

struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[derive(Default)]
struct Count {
    calls: AtomicUsize,
    frames: AtomicUsize,
}
struct Counted {
    declared_only: bool,
    processor: OnePoleProc,
    counts: Arc<Count>,
}
impl GraphProcessor for Counted {
    fn latency(&self) -> u32 {
        self.processor.latency()
    }
    fn offline_support(&self) -> OfflineRenderSupport {
        if self.declared_only {
            OfflineRenderSupport::Declared
        } else {
            self.processor.offline_support()
        }
    }
    fn process(&mut self, io: &mut NodeIo<'_>, ctx: &RtContext) {
        self.counts.calls.fetch_add(1, Ordering::Relaxed);
        self.counts.frames.fetch_add(io.frames(), Ordering::Relaxed);
        self.processor.process(io, ctx);
    }
}

fn edit(c: &mut ProjectController, op: ProjectOp) {
    c.apply(Command {
        expected_revision: c.live_revision(),
        op,
    })
    .unwrap();
}

// Sparse asymmetric impulses both before the requested interval (warm-up) and
// at its first/internally split/last/excluded frames. The unrelated branch
// reads a separate range with constant, distinct samples in the same WAV.
fn input(ch: usize, frame: usize) -> i16 {
    if frame >= 32 {
        return if ch == 0 { 4096 } else { -2048 };
    }
    let pulse: i16 = match frame {
        0 => 1024,
        3 => -512,
        5 => 2048,
        8 => -1024,
        12 => 512,
        13 => 8192,
        _ => 0,
    };
    if ch == 0 { pulse } else { -pulse / 2 }
}
fn install_file(c: &mut ProjectController, root: &Path) -> SourceId {
    let mut wav = wav_pcm16(2, RATE, 64);
    for frame in 0..64 {
        for ch in 0..2 {
            let i = 44 + 4 * frame + 2 * ch;
            wav[i..i + 2].copy_from_slice(&input(ch, frame).to_le_bytes());
        }
    }
    let digest = ContentDigest::sha256(&wav).to_string();
    let dir = root.join("media/blobs/sha256");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join(digest.strip_prefix("sha256:").unwrap()), wav).unwrap();
    edit(
        c,
        ProjectOp::RegisterAsset {
            digest: digest.clone(),
        },
    );
    let asset = *c.live().assets.keys().next_back().unwrap();
    edit(
        c,
        ProjectOp::RegisterSource {
            asset_id: asset,
            content_digest: digest,
        },
    );
    let source = *c.live().sources.keys().next_back().unwrap();
    edit(
        c,
        ProjectOp::SetSourceState {
            source_id: source,
            state: SourceState::Verified,
        },
    );
    source
}
fn port(c: &ProjectController, strip: StripId, direction: PortDirection) -> SemanticPortId {
    *c.live().routing.strips[&strip]
        .port_ids
        .iter()
        .find(|id| {
            let p = &c.live().routing.ports[id];
            p.direction == direction && p.role == PortRole::Main
        })
        .unwrap()
}
fn add_track(c: &mut ProjectController, source: SourceId, offset: i64) -> (TrackId, LaneId) {
    edit(
        c,
        ProjectOp::AddTrack {
            name: format!("offset-{offset}"),
        },
    );
    let track = *c.live().tracks.keys().next_back().unwrap();
    edit(c, ProjectOp::AddTrackStrip { track_id: track });
    edit(c, ProjectOp::AddLane { track_id: track });
    let lane = *c.live().tracks[&track].lane_ids.last().unwrap();
    edit(
        c,
        ProjectOp::AddClip {
            lane_id: lane,
            source_id: source,
            placement: ClipPlacement {
                anchor: TimeAnchor::Absolute(MediaTimeValue::new(0, 1, RATE).unwrap()),
                extent: ClipExtent::Absolute(MediaDuration::new(24, 1, RATE).unwrap()),
            },
            playback: ClipPlayback {
                mapping: PlaybackMapping::Natural,
                source_region: SourceRange::try_new(
                    SourceFrame::new(offset).unwrap(),
                    SourceFrame::new(offset + 24).unwrap(),
                )
                .unwrap(),
            },
        },
    );
    (track, lane)
}
struct Fixture {
    root: Scratch,
    snapshot: RenderSnapshot,
    req: BounceRequest,
    processor: ProcessorId,
    master_only: Option<ProcessorId>,
}

fn insert_local_probe(c: &mut ProjectController, strip: StripId) -> ProcessorId {
    edit(
        c,
        ProjectOp::InsertProcessor {
            strip_id: strip,
            index: 0,
            name: "measured local filter".into(),
            binding: ProcessorBinding::Unresolved {
                descriptor: "test-only:one-pole".into(),
            },
            sidechain_input: false,
        },
    );
    let chain = c.live().routing.strips[&strip].chain;
    c.live().routing.chains[&chain].processors[0]
}

fn fixture(with_master_probe: bool) -> Fixture {
    let root = Scratch(synvelis_test_support::test_tmp_dir().join(format!(
        "syn-bounce-real-pdc-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    )));
    let mut c = ProjectController::new(
        Project::new(ProjectId::new(1136), "selected bus PDC"),
        Box::new(CounterIdGenerator::new(1)),
    );
    let source = install_file(&mut c, &root.0);
    edit(
        &mut c,
        ProjectOp::AddBus {
            kind: BusKind::Return,
            name: "selected bus".into(),
        },
    );
    let b = c
        .live()
        .routing
        .buses
        .values()
        .find(|b| b.kind == BusKind::Return)
        .unwrap();
    let (bus, strip) = (b.id, b.strip);
    let fader = c
        .live()
        .control
        .targets
        .values()
        .find(|p| p.owner == ControlOwner::Strip(strip) && p.role == ParameterRole::Fader)
        .unwrap()
        .id;
    edit(
        &mut c,
        ProjectOp::SetParameterBase {
            target: fader,
            value: 0.5,
        },
    );
    let (a, _) = add_track(&mut c, source, 0);
    let (other, _) = add_track(&mut c, source, 32); // Distinct master-only signal.
    let a = c.live().routing.strip_of_track(a).unwrap().id;
    let (src, dst) = (
        port(&c, a, PortDirection::Output),
        port(&c, strip, PortDirection::Input),
    );
    edit(
        &mut c,
        ProjectOp::AddConnection {
            source: src,
            destination: dst,
            kind: ConnectionKind::Main,
            channel_map: None,
        },
    );
    let processor = insert_local_probe(&mut c, a);
    let other = c.live().routing.strip_of_track(other).unwrap().id;
    let master_only = with_master_probe.then(|| insert_local_probe(&mut c, other));
    let req = BounceRequest {
        project: c.live().project_id,
        revision: c.live_revision(),
        bus,
        range: FrameInterval::new(START as u64, END as u64).unwrap(),
        sample_rate: RATE,
        max_block: 4,
    };
    let snapshot = RenderSnapshot::freeze(&c, root.0.join("media"));
    Fixture {
        root,
        snapshot,
        req,
        processor,
        master_only,
    }
}

fn data(wav: &[u8]) -> &[u8] {
    assert_eq!(&wav[..4], b"RIFF");
    let mut cursor = 12;
    while cursor + 8 <= wav.len() {
        let size = u32::from_le_bytes(wav[cursor + 4..cursor + 8].try_into().unwrap()) as usize;
        if &wav[cursor..cursor + 4] == b"data" {
            return &wav[cursor + 8..cursor + 8 + size];
        }
        cursor += 8 + size + (size & 1);
    }
    panic!("verified WAV omitted data");
}

fn bind_counted(host: &mut StaticProcessorHost, id: ProcessorId, delay: u32) -> Arc<Count> {
    let counts = Arc::new(Count::default());
    host.insert(
        id,
        Box::new(Counted {
            declared_only: false,
            processor: OnePoleProc::new(0.5, delay, 2),
            counts: Arc::clone(&counts),
        }),
    );
    counts
}

fn check_bus_pcm(f: &Fixture, delay: u32, master_delay: u32, block: u32) {
    let mut req = f.req;
    req.max_block = block;
    let (export, mut tap) = select_bus(&f.snapshot, req)
        .map_err(|_| "named tap geometry")
        .unwrap();
    tap.measure_only = true;
    let mut host = StaticProcessorHost::new();
    let selected = bind_counted(&mut host, f.processor, delay);
    let other = f
        .master_only
        .map(|id| bind_counted(&mut host, id, master_delay));
    let result = dispatch(
        &f.snapshot,
        &export,
        &[],
        None,
        Target::Bounce(tap),
        &ExportJob::new(),
        Some(&mut host),
    )
    .map_err(|stop| format!("{:?}", stop.into_export_outcome()))
    .unwrap();
    let Completed::Measured { capture, latency } = result else {
        panic!("diagnostic must never mint a sealed bounce")
    };
    let max_delay = delay.max(master_delay);
    assert_eq!(latency, u64::from(max_delay));
    let driven = END + usize::try_from(max_delay).unwrap();
    for counts in std::iter::once(selected).chain(other) {
        assert_eq!(counts.frames.load(Ordering::Relaxed), driven);
        assert_eq!(
            counts.calls.load(Ordering::Relaxed),
            driven.div_ceil(usize::try_from(block).unwrap())
        );
    }
    let mut oracle = Vec::new();
    let mut last = [0.0_f32; 2];
    for frame in 0..END {
        for (ch, sample) in last.iter_mut().enumerate() {
            *sample = *sample * 0.5 + f32::from(input(ch, frame)) / 32768.0;
            if frame >= START {
                oracle.extend_from_slice(&(*sample * 0.5).to_le_bytes());
            }
        }
    }
    assert_eq!(
        data(&capture.bytes),
        oracle,
        "selected bus: delay={delay}, master-only delay={master_delay}, block={block}"
    );
    assert_eq!(
        capture.pcm_sha256,
        <[u8; 32]>::from(Sha256::digest(&oracle))
    );
}

#[test]
fn named_post_fader_bus_preserves_warm_state_and_aligns_real_two_and_three_frame_delay() {
    let f = fixture(false);
    let original = f.snapshot.project.clone();
    assert!(matches!(
        seal_bus_bounce(&f.snapshot, f.req, &ExportJob::new()),
        Err(stems::StemError::Failed(ExportStage::Preflight, _))
    ));
    for (delay, block) in [(2, 4), (3, 4), (2, 7), (3, 7)] {
        check_bus_pcm(&f, delay, 0, block);
    }
    assert_eq!(original, f.snapshot.project);
    assert!(!f.root.0.join("HEAD").exists());
}

#[test]
fn named_bus_preserves_pcm_when_an_independent_master_path_has_different_latency() {
    let f = fixture(true);
    let original = f.snapshot.project.clone();
    for (selected, master_only) in [(2, 3), (3, 2)] {
        for block in [4, 7] {
            check_bus_pcm(&f, selected, master_only, block);
        }
    }
    assert_eq!(original, f.snapshot.project);
    assert!(!f.root.0.join("HEAD").exists());
}

#[test]
fn named_bus_diagnostic_rejects_a_merely_declared_processor_before_a_callback() {
    let f = fixture(false);
    let (export, mut tap) = select_bus(&f.snapshot, f.req)
        .map_err(|_| "named tap geometry")
        .unwrap();
    tap.measure_only = true;
    let counts = Arc::new(Count::default());
    let mut host = StaticProcessorHost::new();
    host.insert(
        f.processor,
        Box::new(Counted {
            declared_only: true,
            processor: OnePoleProc::new(0.5, 3, 2),
            counts: Arc::clone(&counts),
        }),
    );
    let result = dispatch(
        &f.snapshot,
        &export,
        &[],
        None,
        Target::Bounce(tap),
        &ExportJob::new(),
        Some(&mut host),
    );
    assert!(matches!(
        result,
        Err(RunStop::Failed {
            stage: ExportStage::Preflight,
            error: ExportError::Preflight(PreflightError::RoutingLowering {
                fault: synvelis_project::RoutingFault::OfflineCapabilityMismatch,
                ..
            })
        })
    ));
    assert_eq!(counts.calls.load(Ordering::Relaxed), 0);
    assert_eq!(counts.frames.load(Ordering::Relaxed), 0);
}
