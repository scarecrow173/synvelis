//! TIM-04 decode budget: headless processor instances, not a plugin ABI lane.

use std::cell::Cell;
use std::fs;
use std::path::{Path, PathBuf};

use ruviform_audio::typed::{GraphProcessor, NodeIo, OfflineRenderSupport};
use ruviform_audio_core::SampleFormat;
use ruviform_rt::RtContext;
use synvelis_player::StaticProcessorHost;
use synvelis_player::fixture::{fixture_sample_f32, write_fixture};
use synvelis_player::import::{ImportRequest, import_local};
use synvelis_player::lowering::EngineConfig;
use synvelis_project::{
    ClipExtent, ClipPlacement, ClipPlayback, Command, CounterIdGenerator, MediaDuration,
    MediaTimeValue, PlaybackMapping, ProcessorBinding, ProcessorId, Project, ProjectController,
    ProjectId, ProjectOp, SourceFrame, SourceId, SourceRange, TimeAnchor,
};
use synvelis_render::job::{ExportJob, ExportOutcome, ExportStage};
use synvelis_render::snapshot::RenderSnapshot;
use synvelis_render::spec::{ExportRequest, Insert, OutputHooks, TailPolicy};
use synvelis_render::{ExportError, export_with_host};

const RATE: u32 = 48_000;
const RANGE_END: u64 = 4096;
const TAIL: u64 = 4096;
const OUTPUT_FRAMES: usize = 8192;
const MAX_BLOCK: usize = 8192;
const FIXTURE_LATENCY: u32 = 524_288;
const SHORT_LATENCY: u32 = 2048;
const INSERT_LATENCY: u32 = 23;
const SOURCE_FRAMES: usize = OUTPUT_FRAMES + FIXTURE_LATENCY as usize;

struct Scratch(PathBuf);

impl Scratch {
    fn new(case: &str) -> Self {
        let root =
            std::env::temp_dir().join(format!("synvelis-tim04-{}-{case}", std::process::id()));
        fs::create_dir(&root).unwrap();
        Self(root)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn apply(controller: &mut ProjectController, op: ProjectOp) {
    controller
        .apply(Command {
            expected_revision: controller.live_revision(),
            op,
        })
        .unwrap();
}

fn add_branch(controller: &mut ProjectController, source_id: SourceId) -> ProcessorId {
    apply(
        controller,
        ProjectOp::AddTrack {
            name: "branch".into(),
        },
    );
    let track_id = *controller.live().tracks.keys().next_back().unwrap();
    apply(controller, ProjectOp::AddTrackStrip { track_id });
    apply(controller, ProjectOp::AddLane { track_id });
    let lane_id = controller.live().tracks[&track_id].lane_ids[0];
    let frames = i64::try_from(SOURCE_FRAMES).unwrap();
    apply(
        controller,
        ProjectOp::AddClip {
            lane_id,
            source_id,
            placement: ClipPlacement {
                anchor: TimeAnchor::Absolute(MediaTimeValue::new(0, 1, RATE).unwrap()),
                extent: ClipExtent::Absolute(MediaDuration::new(frames, 1, RATE).unwrap()),
            },
            playback: ClipPlayback {
                source_region: SourceRange::try_new(
                    SourceFrame::new(0).unwrap(),
                    SourceFrame::new(frames).unwrap(),
                )
                .unwrap(),
                mapping: PlaybackMapping::Natural,
            },
        },
    );
    let strip_id = controller
        .live()
        .routing
        .strip_of_track(track_id)
        .unwrap()
        .id;
    apply(
        controller,
        ProjectOp::InsertProcessor {
            strip_id,
            index: 0,
            name: "lookahead".into(),
            binding: ProcessorBinding::Unresolved {
                descriptor: "test.lookahead".into(),
            },
            sidechain_input: false,
        },
    );
    *controller
        .live()
        .routing
        .processors
        .keys()
        .next_back()
        .unwrap()
}

fn setup(
    root: &Path,
    processors: Vec<Box<dyn GraphProcessor>>,
) -> (RenderSnapshot, StaticProcessorHost) {
    let mut controller = ProjectController::new(
        Project::new(ProjectId::new(764), "tim04-offline-export"),
        Box::new(CounterIdGenerator::new(1)),
    );
    let wav = root.join("source.wav");
    write_fixture(&wav, 2, RATE, SOURCE_FRAMES).unwrap();
    let media_root = root.join("media");
    let source_id = import_local(
        &mut controller,
        &ImportRequest {
            path: wav,
            staging_root: root.join("staging"),
            media_root: media_root.clone(),
            resume: None,
        },
    )
    .unwrap()
    .commit
    .source_id;
    let mut host = StaticProcessorHost::new();
    for processor in processors {
        host.insert(add_branch(&mut controller, source_id), processor);
    }
    (RenderSnapshot::freeze(&controller, media_root), host)
}

fn request(root: &Path, inserts: Vec<Insert>) -> ExportRequest {
    ExportRequest {
        engine: EngineConfig {
            sample_rate: RATE,
            channels: 2,
            block_frames: MAX_BLOCK,
        },
        range_start: 0,
        range_end: RANGE_END,
        tail: Some(TailPolicy::Known(TAIL)),
        preroll: 0,
        destination: root.join("export.wav"),
        replace_existing: false,
        wire_format: SampleFormat::F32,
        inserts,
        max_block: u32::try_from(MAX_BLOCK).unwrap(),
        clip_support: OfflineRenderSupport::Verified,
        plugin_state: None,
    }
}

// A delayed signal modulated by the current input: the last emitted sample
// depends on source PCM at the end of the latency-extended decode window.
struct Lookahead {
    latency: u32,
    delay: [Vec<f32>; 2],
    cursor: [usize; 2],
}

impl Lookahead {
    fn new(latency: u32) -> Self {
        Self {
            latency,
            delay: std::array::from_fn(|_| vec![0.0; latency as usize]),
            cursor: [0; 2],
        }
    }
}

impl GraphProcessor for Lookahead {
    fn latency(&self) -> u32 {
        self.latency
    }

    fn offline_support(&self) -> OfflineRenderSupport {
        OfflineRenderSupport::Verified
    }

    fn process(&mut self, io: &mut NodeIo<'_>, _: &RtContext) {
        let input = io.input(0).unwrap();
        let mut output = io.output(0).unwrap();
        for (channel, (line, cursor)) in self.delay.iter_mut().zip(&mut self.cursor).enumerate() {
            let src = input.channel(channel).unwrap();
            let dst = output.channel_mut(channel).unwrap();
            for (&now, out) in src.iter().zip(dst) {
                let delayed = std::mem::replace(&mut line[*cursor], now);
                *cursor = (*cursor + 1) % line.len();
                *out = delayed * if now > 0.0 { 0.125 } else { 0.25 };
            }
        }
    }
}

fn verify_export(case: &str, branch_latencies: Vec<u32>, insert_latency: u32) {
    let root = Scratch::new(case);
    let (snapshot, mut host) = setup(
        &root.0,
        branch_latencies
            .iter()
            .map(|&latency| -> Box<dyn GraphProcessor> { Box::new(Lookahead::new(latency)) })
            .collect(),
    );
    let inserts = if insert_latency == 0 {
        vec![]
    } else {
        vec![Insert::OnePole {
            a: 0.0,
            latency: insert_latency,
        }]
    };
    let request = request(&root.0, inserts);
    let longest = branch_latencies.iter().copied().max().unwrap();
    let hooks = OutputHooks {
        expect_pcm: Some(Box::new(move |planes| {
            planes.len() == 2
                && planes.iter().enumerate().all(|(channel, plane)| {
                    plane.len() == OUTPUT_FRAMES
                        && plane.iter().enumerate().all(|(frame, actual)| {
                            let dry = fixture_sample_f32(channel, frame);
                            let expected: f32 = branch_latencies
                                .iter()
                                .map(|&latency| {
                                    if fixture_sample_f32(channel, frame + latency as usize) > 0.0 {
                                        dry / 8.0
                                    } else {
                                        dry / 4.0
                                    }
                                })
                                .sum();
                            actual.to_bits() == expected.to_bits()
                        })
                })
        })),
        ..OutputHooks::default()
    };
    let outcome = export_with_host(&snapshot, &request, hooks, &ExportJob::new(), &mut host);
    let ExportOutcome::Completed { receipt } = outcome else {
        panic!("expected completed export with PCM oracle, got {outcome:?}");
    };
    assert_eq!(
        receipt.capability.total_latency,
        u64::from(longest + insert_latency)
    );
    assert_eq!(receipt.render.frames_emitted, OUTPUT_FRAMES as u64);
    assert_eq!(receipt.render.range_start, 0);
    assert_eq!(receipt.render.range_end_with_tail, OUTPUT_FRAMES as u64);
    assert_eq!(receipt.verified.frames, OUTPUT_FRAMES as u64);
    assert_eq!(receipt.verified.channels, 2);
    assert_eq!(receipt.verified.sample_rate, RATE);
    assert!(receipt.verified.reopened);
    assert!(receipt.verified.pcm_checked);
    assert_eq!(receipt.render.path, request.destination);
    assert!(request.destination.is_file());
}

#[test]
fn fixture_latency_decodes_lookahead_through_the_last_emitted_frame() {
    verify_export("fixture", vec![FIXTURE_LATENCY], 0);
}

#[test]
fn parallel_branches_use_longest_path_plus_serial_insert() {
    verify_export(
        "parallel",
        vec![FIXTURE_LATENCY, SHORT_LATENCY],
        INSERT_LATENCY,
    );
}

struct ChangingLatency(Cell<u32>);

impl GraphProcessor for ChangingLatency {
    fn latency(&self) -> u32 {
        self.0.replace(2)
    }

    fn offline_support(&self) -> OfflineRenderSupport {
        OfflineRenderSupport::Verified
    }

    fn process(&mut self, _: &mut NodeIo<'_>, _: &RtContext) {
        panic!("a mismatched latency must not reach process");
    }
}

#[test]
fn compiled_latency_above_decode_budget_refuses_publish() {
    let root = Scratch::new("mismatch");
    let (snapshot, mut host) = setup(&root.0, vec![Box::new(ChangingLatency(Cell::new(1)))]);
    let request = request(&root.0, vec![]);
    let outcome = export_with_host(
        &snapshot,
        &request,
        OutputHooks::default(),
        &ExportJob::new(),
        &mut host,
    );
    let ExportOutcome::Failed {
        stage: ExportStage::Compile,
        error: ExportError::Graph { detail },
    } = outcome
    else {
        panic!("expected graph latency failure at compile, got {outcome:?}");
    };
    assert!(detail.contains("compiled graph latency 2 differs from decode budget latency 1"));
    assert!(!request.destination.exists());
}
