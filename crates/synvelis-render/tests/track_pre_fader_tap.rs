//! Verify real graph taps with decoded PCM and a deterministic insert.
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use ruviform_audio::render::{
    PreparedRender, RenderError, SilentFeeder, TailSpec, TapRenderSpec, TapSink, TapSpec, TapView,
    render_taps,
};
use ruviform_audio::typed::{
    CompilerConfig, FactoryError, GraphProcessor, InstalledInfo, PrepareOutcome,
};
use ruviform_audio_core::{AudioFormat, ChannelLayout, SampleRate};
use ruviform_exec::CancellationToken;
use ruviform_graph::{GraphProject, NodeSpec, PortId};
use ruviform_media_core::MediaTime;
use synvelis_player::EngineConfig;
use synvelis_player::fixture::{fixture_sample_f32, write_fixture};
use synvelis_player::import::{ImportRequest, import_local};
use synvelis_player::routing_lower::{
    IsolatedTrackPreFader, SemanticLowered, SemanticNodeRole, SemanticOutput, StripProcessor,
    TrackPreFaderError, lower_semantic_taps, lower_track_pre_fader,
};
use synvelis_project::{
    ArmState, BuildBudget, BuildMode, BusKind, ClipExtent, ClipPlacement, ClipPlayback, Command,
    ControlOwner, CounterIdGenerator, LOWERING_POLICY_VERSION, MediaDuration, MediaTimeValue,
    MonitorChannelMap, MonitorState, ParameterRole, PlaybackMapping, PluginRef, PortDirection,
    PortRole, ProcessorBinding, Project, ProjectController, ProjectId, ProjectOp, RoutingBuildKey,
    RuntimeClockEpochRef, RuntimeInstanceId, SemanticPortId, SendTap, SourceFrame, SourceId,
    SourceRange, StripId, TimeAnchor, TrackId, TrackMonitorDecl, port_capability_generation,
    routing_fingerprint,
};
use synvelis_render::prepare::{decode_window, open_source};
use synvelis_render::{ClipRenderer, GainProc, OfflineRenderSupport};

const RATE: u32 = 48_000;
const FRAMES: u64 = 64;
const OFFSET: u64 = 7;
const ENGINE: EngineConfig = EngineConfig {
    sample_rate: RATE,
    channels: 2,
    block_frames: 16,
};
const BUDGET: BuildBudget = BuildBudget {
    max_nodes: 64,
    max_connections: 128,
    max_frames: 16,
};
static NEXT: AtomicU64 = AtomicU64::new(0);

fn apply(c: &mut ProjectController, op: ProjectOp) {
    c.apply(Command {
        expected_revision: c.live_revision(),
        op,
    })
    .unwrap();
}

fn add_track(c: &mut ProjectController, name: &str, source: SourceId) -> (TrackId, StripId) {
    apply(c, ProjectOp::AddTrack { name: name.into() });
    let track_id = *c.live().tracks.keys().next_back().unwrap();
    apply(c, ProjectOp::AddLane { track_id });
    let lane_id = *c.live().lanes.keys().next_back().unwrap();
    if c.live().routing.strip_of_track(track_id).is_none() {
        apply(c, ProjectOp::AddTrackStrip { track_id });
    }
    apply(
        c,
        ProjectOp::AddClip {
            lane_id,
            source_id: source,
            placement: ClipPlacement {
                anchor: TimeAnchor::Absolute(MediaTimeValue::new(0, 1, RATE).unwrap()),
                extent: ClipExtent::Absolute(MediaDuration::new(64, 1, RATE).unwrap()),
            },
            playback: ClipPlayback {
                source_region: SourceRange::try_new(
                    SourceFrame::new(7).unwrap(),
                    SourceFrame::new(71).unwrap(),
                )
                .unwrap(),
                mapping: PlaybackMapping::Natural,
            },
        },
    );
    (
        track_id,
        c.live().routing.strip_of_track(track_id).unwrap().id,
    )
}

fn import(
    c: &mut ProjectController,
    root: &std::path::Path,
    label: &str,
    frames: usize,
) -> SourceId {
    let path = root.join(label);
    write_fixture(&path, 2, RATE, frames).unwrap();
    import_local(
        c,
        &ImportRequest {
            path,
            staging_root: root.join("stage"),
            media_root: root.join("media"),
            resume: None,
        },
    )
    .unwrap()
    .commit
    .source_id
}

struct Fixture {
    root: PathBuf,
    control: ProjectController,
    track: TrackId,
    strip: StripId,
    source: SourceId,
    format: AudioFormat,
}
impl Fixture {
    fn new() -> Self {
        let root = synvelis_test_support::test_tmp_dir().join(format!(
            "sv1046-prefader-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        let mut control = ProjectController::new(
            Project::new(ProjectId::new(1046), "bounded tap oracle"),
            Box::new(CounterIdGenerator::new(1)),
        );
        let source = import(&mut control, &root, "selected.wav", 96);
        let (track, strip) = add_track(&mut control, "selected", source);
        let fader = control
            .live()
            .control
            .targets
            .values()
            .find(|t| t.owner == ControlOwner::Strip(strip) && t.role == ParameterRole::Fader)
            .unwrap()
            .id;
        apply(
            &mut control,
            ProjectOp::SetParameterBase {
                target: fader,
                value: 0.25,
            },
        );
        apply(
            &mut control,
            ProjectOp::SetStripPan {
                strip_id: strip,
                pan: 0.0,
            },
        );
        apply(
            &mut control,
            ProjectOp::InsertProcessor {
                strip_id: strip,
                index: 0,
                name: "deterministic half gain".into(),
                binding: ProcessorBinding::Resolved(PluginRef {
                    descriptor: "controlled-fixture".into(),
                    version: "1".into(),
                    capability_revision: 1,
                }),
                sidechain_input: false,
            },
        );
        let format = open_source(control.live(), source, &root.join("media"))
            .unwrap()
            .canonical;
        Self {
            root,
            control,
            track,
            strip,
            source,
            format,
        }
    }

    fn key(&self) -> RoutingBuildKey {
        let p = self.control.live();
        RoutingBuildKey {
            project_id: p.project_id,
            project_revision: self.control.live_revision(),
            routing_fingerprint: routing_fingerprint(p),
            capability_generation: port_capability_generation(p),
            engine_config_generation: 0,
            source_format_generation: 0,
            lowering_policy_version: LOWERING_POLICY_VERSION,
            build_mode: BuildMode::Offline,
            device_clock_epoch: RuntimeClockEpochRef(0),
            runtime_instance: RuntimeInstanceId(0),
        }
    }

    fn pre(&self) -> IsolatedTrackPreFader {
        lower_track_pre_fader(
            self.control.live(),
            self.track,
            &|source| {
                assert_eq!(source, self.source, "unrelated input probed");
                Some(self.format)
            },
            &ENGINE,
            &self.key(),
            0,
            &BUDGET,
        )
        .unwrap()
    }

    fn compile(
        &self,
        lowered: &SemanticLowered,
        admit_insert: bool,
    ) -> Result<PreparedRender, RenderError> {
        let mut project = GraphProject::new();
        project.prepare(lowered.spec.clone()).unwrap();
        let graph = project.published().unwrap().graph();
        let mut factory =
            |node: &NodeSpec, _: Option<&InstalledInfo>| -> Result<PrepareOutcome, FactoryError> {
                let installed: Box<dyn GraphProcessor> = match lowered.node_roles.get(&node.id()) {
                    Some(SemanticNodeRole::Playback(i)) => {
                        let p = &lowered.playbacks[*i];
                        let mut reader =
                            open_source(self.control.live(), p.source_id, &self.root.join("media"))
                                .map_err(|e| FactoryError(e.to_string()))?;
                        let pcm = decode_window(
                            &mut reader.reader,
                            p.canonical,
                            p.window,
                            0..FRAMES,
                            &CancellationToken::new(),
                        )
                        .map_err(|e| FactoryError(e.to_string()))?;
                        Box::new(ClipRenderer::new(
                            pcm.planes,
                            pcm.base,
                            p.window,
                            None,
                            0,
                            OfflineRenderSupport::Verified,
                        ))
                    }
                    Some(SemanticNodeRole::StripFader { gains, .. }) => {
                        Box::new(StripProcessor::new(*gains))
                    }
                    Some(SemanticNodeRole::ChainProcessor { .. }) if admit_insert => {
                        Box::new(GainProc::new(20.0 * 0.5_f64.log10()))
                    }
                    Some(SemanticNodeRole::ChainProcessor { .. }) => {
                        return Err(FactoryError::from("controlled insert not provisioned"));
                    }
                    None => return Ok(PrepareOutcome::Boundary),
                    _ => return Err(FactoryError::from("unplanned test processor")),
                };
                Ok(PrepareOutcome::New(installed))
            };
        PreparedRender::compile(
            graph,
            &mut factory,
            CompilerConfig {
                max_frames: 16,
                ..Default::default()
            },
            16,
            16,
        )
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[derive(Default)]
struct Capture([Vec<f32>; 2]);
impl TapSink for Capture {
    fn write_group(
        &mut self,
        start: MediaTime,
        frames: u32,
        taps: &[TapView<'_>],
    ) -> Result<(), RenderError> {
        assert_eq!(taps.len(), 1);
        assert_eq!(
            u64::try_from(start.value()).unwrap(),
            u64::try_from(self.0[0].len()).unwrap()
        );
        for (channel, output) in self.0.iter_mut().enumerate() {
            let input = taps[0].channel(channel).unwrap();
            assert_eq!(input.len(), frames as usize);
            output.extend_from_slice(input);
        }
        Ok(())
    }
}

fn samples(prepared: PreparedRender, port: PortId) -> [Vec<f32>; 2] {
    let tap = [TapSpec {
        port,
        layout: ChannelLayout::Stereo,
    }];
    let mut capture = Capture::default();
    let spec = TapRenderSpec {
        sample_rate: SampleRate::new(RATE).unwrap(),
        range_start: 0,
        range_end: FRAMES,
        tail: TailSpec::None,
        job_start: 0,
        job_end: FRAMES,
        block_frames: 16,
        scratch_budget: 1024 * 1024,
        taps: &tap,
    };
    let emitted = render_taps(
        prepared,
        &spec,
        &mut SilentFeeder,
        &mut capture,
        &CancellationToken::new(),
    )
    .unwrap();
    assert_eq!(emitted, FRAMES);
    capture.0
}

#[test]
fn verified_pcm_tap_is_post_insert_but_pre_gain_and_pan() {
    let f = Fixture::new();
    let pre = f.pre();
    assert_eq!(pre.track(), f.track);
    let raw = samples(f.compile(pre.graph(), true).unwrap(), pre.boundary());
    let (post, ports) = lower_semantic_taps(
        f.control.live(),
        &|_| Some(f.format),
        &ENGINE,
        &f.key(),
        0,
        &BUDGET,
        (SemanticOutput::default(), &[f.strip]),
    )
    .unwrap();
    let wet = samples(f.compile(&post, true).unwrap(), ports[0]);
    assert_eq!(raw[0].len(), usize::try_from(FRAMES).unwrap());
    assert_eq!(raw[1].len(), raw[0].len());
    for i in 0..raw[0].len() {
        let frame = i + usize::try_from(OFFSET).unwrap();
        let left = fixture_sample_f32(0, frame);
        let right = fixture_sample_f32(1, frame);
        assert_eq!(raw[0][i].to_bits(), (left * 0.5).to_bits());
        assert_eq!(raw[1][i].to_bits(), (right * 0.5).to_bits());
        assert_eq!(wet[0][i].to_bits(), (left * 0.125).to_bits());
        assert_eq!(wet[1][i].abs().to_bits(), 0);
    }
    assert_ne!(raw[0], wet[0]);
    assert_ne!(raw[1], wet[1]);
}

#[test]
fn missing_insert_is_not_silent_or_bypassed() {
    let f = Fixture::new();
    let pre = f.pre();
    assert_read_only(&f, || {
        assert!(matches!(
            f.compile(pre.graph(), false),
            Err(RenderError::Process { detail }) if detail.contains("controlled insert not provisioned")
        ));
    });
}

#[test]
fn isolated_graph_never_probes_or_runs_unrelated_input_or_processor() {
    let mut f = Fixture::new();
    let other = import(&mut f.control, &f.root, "unrelated.wav", 128);
    let (_, other_strip) = add_track(&mut f.control, "unrelated", other);
    apply(
        &mut f.control,
        ProjectOp::InsertProcessor {
            strip_id: other_strip,
            index: 0,
            name: "absent other processor".into(),
            binding: ProcessorBinding::Unresolved {
                descriptor: "unrelated".into(),
            },
            sidechain_input: false,
        },
    );
    let graph = f.pre();

    assert_eq!(graph.graph().playbacks.len(), 1);
    assert_eq!(
        graph
            .graph()
            .node_roles
            .values()
            .filter(|role| matches!(role, SemanticNodeRole::ChainProcessor { .. }))
            .count(),
        1
    );
    assert_eq!(
        samples(f.compile(graph.graph(), true).unwrap(), graph.boundary())[0].len(),
        64
    );
}

fn port(project: &Project, strip: StripId, direction: PortDirection) -> SemanticPortId {
    let r = &project.routing;
    r.strips[&strip]
        .port_ids
        .iter()
        .copied()
        .find(|id| r.ports[id].direction == direction && r.ports[id].role == PortRole::Main)
        .unwrap()
}

// Rejections leave the actual fixture snapshot and every related file
// untouched; refusal before a source probe alone is not evidence of that.
fn fixture_tree(root: &Path) -> Vec<(PathBuf, Option<Vec<u8>>)> {
    fn collect(dir: &Path, entries: &mut Vec<(PathBuf, Option<Vec<u8>>)>) {
        for result in fs::read_dir(dir).unwrap() {
            let entry = result.unwrap();
            let path = entry.path();
            let kind = entry.file_type().unwrap();
            if kind.is_dir() {
                collect(&path, entries);
                entries.push((path, None));
            } else {
                assert!(
                    kind.is_file(),
                    "unexpected fixture entry: {}",
                    path.display()
                );
                let contents = fs::read(&path).unwrap();
                entries.push((path, Some(contents)));
            }
        }
    }
    let mut entries = Vec::new();
    collect(root, &mut entries);
    entries.sort_unstable_by(|left, right| left.0.cmp(&right.0));
    entries
}

fn assert_read_only(f: &Fixture, check: impl FnOnce()) {
    let revision = f.control.live_revision();
    let project = f.control.live().clone();
    let files = fixture_tree(&f.root);
    check();
    assert_eq!(f.control.live_revision(), revision);
    assert_eq!(f.control.live(), &project);
    assert_eq!(fixture_tree(&f.root), files);
}

#[test]
fn crossing_send_and_realtime_key_refuse_before_source_lookup() {
    let mut f = Fixture::new();
    let mut realtime = f.key();
    realtime.build_mode = BuildMode::Realtime;
    assert_read_only(&f, || {
        assert!(matches!(
            lower_track_pre_fader(
                f.control.live(),
                f.track,
                &|_| panic!("realtime lookup"),
                &ENGINE,
                &realtime,
                0,
                &BUDGET,
            ),
            Err(TrackPreFaderError::BuildKey)
        ));
    });
    apply(
        &mut f.control,
        ProjectOp::AddBus {
            kind: BusKind::Return,
            name: "external return".into(),
        },
    );
    let live = f.control.live();
    let ret = live
        .routing
        .buses
        .values()
        .find(|b| b.kind == BusKind::Return)
        .unwrap()
        .strip;
    let source = port(live, f.strip, PortDirection::Output);
    let destination = port(live, ret, PortDirection::Input);
    apply(
        &mut f.control,
        ProjectOp::AddSend {
            source,
            destination,
            tap: SendTap::PreFader,
            gain_target: None,
        },
    );
    rejected_without_source(&f);
}

fn rejected_without_source(f: &Fixture) {
    assert_read_only(f, || {
        assert!(matches!(
            lower_track_pre_fader(
                f.control.live(),
                f.track,
                &|_| panic!("open cut source lookup"),
                &ENGINE,
                &f.key(),
                0,
                &BUDGET
            ),
            Err(TrackPreFaderError::OpenCut { .. })
        ));
    });
}

#[test]
fn declared_sidechain_is_rejected_even_without_a_live_edge() {
    let mut f = Fixture::new();
    apply(
        &mut f.control,
        ProjectOp::InsertProcessor {
            strip_id: f.strip,
            index: 1,
            name: "untested sidechain".into(),
            binding: ProcessorBinding::Resolved(PluginRef {
                descriptor: "fixture-sidechain".into(),
                version: "1".into(),
                capability_revision: 1,
            }),
            sidechain_input: true,
        },
    );
    rejected_without_source(&f);
}

#[test]
fn monitoring_is_rejected_before_a_source_is_probed() {
    let mut f = Fixture::new();
    apply(
        &mut f.control,
        ProjectOp::SetTrackMonitor {
            track: f.track,
            decl: TrackMonitorDecl {
                lane: None,
                channel_map: MonitorChannelMap::identity(),
                arm: ArmState::On,
                monitor: MonitorState::On,
            },
        },
    );
    rejected_without_source(&f);
}

#[test]
fn hidden_undeclared_owner_port_cannot_evade_closed_cut_validation() {
    let f = Fixture::new();
    let mut p = f.control.live().clone();
    let existing = port(&p, f.strip, PortDirection::Output);
    let mut hidden = p.routing.ports[&existing].clone();
    let hidden_id = SemanticPortId::new(p.id_watermark);
    hidden.id = hidden_id;
    p.routing.ports.insert(hidden_id, hidden);
    let mut key = f.key();
    key.routing_fingerprint = routing_fingerprint(&p);
    key.capability_generation = port_capability_generation(&p);
    assert_read_only(&f, || {
        assert!(matches!(
            lower_track_pre_fader(
                &p,
                f.track,
                &|_| panic!("invalid topology source lookup"),
                &ENGINE,
                &key,
                0,
                &BUDGET
            ),
            Err(TrackPreFaderError::OpenCut { .. })
        ));
    });
}
