//! Real render -> verified artifact -> App monitor graph; no device required.

use ruviform_audio::typed::OfflineRenderSupport;
use ruviform_audio_core::{ChannelLayout, SampleFormat, SampleRate};
use ruviform_ui::BackendReport;
use serde_json::json;
use synvelis_app::{
    SynvelisApp,
    monitoring::{
        MonitorAuditionTile,
        audition_source::{AuditionSourceRefusal, AuditionSourceRequest},
    },
};
use synvelis_player::{
    fixture::write_fixture,
    import::{ImportRequest, import_local},
    lowering::EngineConfig,
    monitor_rt::output::{MonitorAuditionBasis, MonitorOutputCallback},
};
use synvelis_project::{
    ClipExtent, ClipId, ClipPlacement, ClipPlayback, ClockEpochId, ContentDigest,
    CounterIdGenerator, MediaDuration, MediaTimeValue, PlaybackMapping, ProjectController,
    ProjectOp, ProjectRevision, RENDER_INPUT_SCHEMA_VERSION, SourceFrame, SourceId, SourceRange,
    TimeAnchor,
    render_input::{RenderBranchTarget, resolve_render_project},
    store::SCHEMA_VERSION,
    variant::{
        AlignmentPolicy, AudioClipAdapter, BranchEditIntent, CompareSide, ComparisonOrchestrator,
        MonitoringPolicy, SessionOptions, SignalAlignment, VariantScope, edit_branch,
        fork_variant_set, match_audition::MonitorWindow,
    },
};
use synvelis_render::{
    ExternalPin, NoPluginStates, RecipeEnvironment, StaticExternalAssets,
    artifact::{
        ArtifactDraft, ArtifactPortSpec, ArtifactProvenance, ArtifactReproducibility,
        BranchRenderProjectionRequest, CodecClass, CodecDescriptor, InMemoryArtifactStore,
        IntendedUse, PublishExpectation, PublishOutcome, TrustScope, publish_artifact,
        resolve_branch_render_view,
    },
    export,
    job::{ExportJob, ExportOutcome},
    recipe::{
        ClockDependency, DenormalMode, FrameInterval, OutputContract, OutputPortContract,
        PcmFormat, RecipeResolution, RenderBoundary, RenderPrecision, RendererProfile,
        TemporalDomain,
    },
    snapshot::RenderSnapshot,
    spec::{ExportRequest, OutputHooks, TailPolicy},
};

use super::monitor_output_lifetime::{FRAMES, configuration, start};
use super::{DiffFixture, DirectoryBranchContentStore, SnapshotCancel, apply_op, bundle_dir};
use synvelis_project::snapshot::SnapshotResolver;

const RATE: u32 = 48_000;
const WINDOW: usize = 96_000;

fn layer(app: &mut SynvelisApp, source: SourceId) -> ClipId {
    apply_op(
        app,
        ProjectOp::AddTrack {
            name: "layer".into(),
        },
    );
    let track = *app
        .workspace()
        .session()
        .project()
        .tracks
        .keys()
        .next_back()
        .unwrap();
    apply_op(app, ProjectOp::AddTrackStrip { track_id: track });
    apply_op(app, ProjectOp::AddLane { track_id: track });
    let lane = *app.workspace().session().project().tracks[&track]
        .lane_ids
        .last()
        .unwrap();
    let frames = i64::try_from(WINDOW).unwrap();
    apply_op(
        app,
        ProjectOp::AddClip {
            lane_id: lane,
            source_id: source,
            placement: ClipPlacement {
                anchor: TimeAnchor::Absolute(MediaTimeValue::new(0, 1, RATE).unwrap()),
                extent: ClipExtent::Absolute(MediaDuration::new(frames, 1, RATE).unwrap()),
            },
            playback: ClipPlayback {
                source_region: SourceRange::try_new(
                    SourceFrame::ZERO,
                    SourceFrame::new(frames).unwrap(),
                )
                .unwrap(),
                mapping: PlaybackMapping::Natural,
            },
        },
    );
    *app.workspace()
        .session()
        .project()
        .clips
        .keys()
        .next_back()
        .unwrap()
}

fn real_fixture() -> DiffFixture {
    let bundle = bundle_dir("real-audition");
    let mut app = SynvelisApp::new(BackendReport::available("gpui", "test-0.1".into()));
    app.project_new(&bundle.to_string_lossy(), Some("audition-export"))
        .unwrap();
    let wave = bundle.join("source.wav");
    write_fixture(&wave, 2, RATE, WINDOW).unwrap();
    let source = import_local(
        app.workspace_mut().session_mut().controller_mut(),
        &ImportRequest {
            path: wave,
            staging_root: bundle.join("staging"),
            media_root: bundle.join("media"),
            resume: None,
        },
    )
    .unwrap()
    .commit
    .source_id;
    layer(&mut app, source);
    let clip = layer(&mut app, source);
    let adapter = AudioClipAdapter::new();
    let mut store = DirectoryBranchContentStore::new(bundle.join("branch-content"));
    let controller = app.workspace_mut().session_mut().controller_mut();
    let branches = fork_variant_set(
        controller,
        &adapter,
        &mut store,
        &SnapshotResolver::new(),
        VariantScope::AudioClip { clip },
        &SnapshotCancel::new(),
    )
    .unwrap();
    let rev = controller.live().variant_sets[&branches.variant_set].branches[&branches.candidate]
        .content
        .revision();
    edit_branch(
        controller,
        &adapter,
        &mut store,
        &BranchEditIntent {
            variant_set: branches.variant_set,
            branch: branches.candidate,
            expected_branch_revision: rev,
            op: ProjectOp::SetClipMuted {
                clip_id: clip,
                muted: true,
            },
        },
    )
    .unwrap();
    DiffFixture {
        app,
        bundle,
        variant_set: branches.variant_set,
        adopted: branches.adopted,
        candidate: branches.candidate,
    }
}

fn bind_monitor(f: &mut DiffFixture) -> (ClockEpochId, MonitorOutputCallback) {
    apply_op(
        &mut f.app,
        ProjectOp::RegisterClockEpoch {
            description: "real audition render".into(),
        },
    );
    let clock = *f
        .app
        .workspace()
        .session()
        .project()
        .clock_epochs
        .keys()
        .next()
        .unwrap();
    let track = *f
        .app
        .workspace()
        .session()
        .project()
        .tracks
        .keys()
        .next()
        .unwrap();
    f.app
        .op_monitoring_set(&json!({
            "track": track.to_tagged(), "monitor": "auto", "arm": "on",
            "input_output_ready": true,
        }))
        .unwrap();
    let callback = f
        .app
        .install_monitor_output(clock, configuration())
        .unwrap();
    start(f, clock);
    (clock, callback)
}

fn render_request<'a>(
    f: &DiffFixture,
    env: &'a RecipeEnvironment<'a>,
) -> BranchRenderProjectionRequest<'a> {
    let live = f.app.workspace().session();
    let boundary = RenderBoundary::master(live.project()).unwrap();
    let ports = boundary
        .ports
        .iter()
        .map(|p| OutputPortContract {
            port: *p,
            channels: 2,
            format: PcmFormat::F32,
        })
        .collect::<Vec<_>>();
    let span = FrameInterval::new(0, u64::try_from(WINDOW).unwrap()).unwrap();
    BranchRenderProjectionRequest {
        boundary,
        output: OutputContract {
            ports: ports.clone(),
        },
        required_ports: ports,
        temporal: TemporalDomain {
            sample_rate_hz: RATE,
            channels: 2,
            format: PcmFormat::F32,
            interval: span,
            preroll_frames: 0,
            warmup_frames: 0,
            tail_frames: 0,
            lookahead_frames: 0,
            pdc_frames: 0,
            clock: ClockDependency::None,
            loop_region: None,
            seek_boundaries: Vec::new(),
        },
        renderer: RendererProfile {
            renderer_id: "synvelis-offline-test".into(),
            renderer_version: "1".into(),
            compatibility_profile: ContentDigest::sha256(b"app-audition-offline"),
            precision: RenderPrecision::F32,
            backend: "offline".into(),
            seed: 0,
            denormal_mode: DenormalMode::Preserve,
        },
        environment: env,
        live_revision: live.revision(),
        intended_use: IntendedUse::Exact,
        requested_span: span,
        trust_scope: TrustScope::Local,
        project_schema_version: SCHEMA_VERSION,
        render_input_schema_version: RENDER_INPUT_SCHEMA_VERSION,
    }
}

fn publish_rendered(
    f: &DiffFixture,
    artifacts: &mut InMemoryArtifactStore,
    request: &BranchRenderProjectionRequest<'_>,
    branch: synvelis_project::BranchId,
    file: &str,
) -> ContentDigest {
    let live = f.app.workspace().session().project();
    let branch_store = DirectoryBranchContentStore::new(f.bundle.join("branch-content"));
    let branch = RenderBranchTarget {
        variant_set: f.variant_set,
        branch,
        store: &branch_store,
    };
    let view = resolve_branch_render_view(live, branch, artifacts, request).unwrap();
    let (key, recipe) = match view.recipe {
        RecipeResolution::Resolved { key, recipe, .. } => (key, recipe),
        other => panic!("fixture render recipe must be resolved: {other:?}"),
    };
    let frozen = resolve_render_project(live, Some(branch)).unwrap();
    let detached = ProjectController::new_at_revision(
        frozen.project,
        request.live_revision,
        Box::new(CounterIdGenerator::new(1)),
    );
    let snapshot = RenderSnapshot::freeze(&detached, f.bundle.join("media"));
    let path = f.bundle.join(file);
    let outcome = export(
        &snapshot,
        &ExportRequest {
            engine: EngineConfig {
                sample_rate: RATE,
                channels: 2,
                block_frames: 256,
            },
            range_start: 0,
            range_end: request.requested_span.end,
            tail: Some(TailPolicy::None),
            preroll: 0,
            destination: path.clone(),
            replace_existing: false,
            wire_format: SampleFormat::F32,
            inserts: Vec::new(),
            max_block: 256,
            clip_support: OfflineRenderSupport::Verified,
            plugin_state: None,
        },
        OutputHooks::default(),
        &ExportJob::new(),
    );
    assert!(
        matches!(outcome, ExportOutcome::Completed { .. }),
        "{outcome:?}"
    );
    let bytes = std::fs::read(path).unwrap();
    let port = &request.required_ports[0];
    let draft = ArtifactDraft {
        recipe_key: key,
        target: recipe.target.clone(),
        snapshot: None,
        temporal: request.temporal.clone(),
        cut_frames: 0,
        latency_frames: 0,
        ports: vec![ArtifactPortSpec {
            port: port.port,
            channels: 2,
            channel_offset: 0,
            format: PcmFormat::F32,
        }],
        codec: CodecDescriptor {
            container: "wav".into(),
            codec: "pcm".into(),
            class: CodecClass::Lossless,
        },
        renderer: request.renderer.clone(),
        reproducibility: ArtifactReproducibility::VerifiedWithinTolerance,
        provenance: ArtifactProvenance {
            produced_by: "synvelis-real-export".into(),
            job_id: None,
        },
        trust: None,
    };
    let expected = PublishExpectation {
        frame_count: request.requested_span.end,
        sample_rate_hz: RATE,
        channels: 2,
        codec: "pcm".into(),
        container: "wav".into(),
    };
    match publish_artifact(artifacts, &draft, &bytes, &expected, None, None, None) {
        PublishOutcome::Published { manifest, .. } => manifest.content_digest,
        failed => panic!("render artifact publish failed: {failed:?}"),
    }
}

fn comparison(f: &DiffFixture) -> synvelis_project::variant::ComparisonSession {
    let session = f.app.workspace().session();
    let branch_store = DirectoryBranchContentStore::new(f.bundle.join("branch-content"));
    let orch = ComparisonOrchestrator::new(0);
    let [left, right] = [f.adopted, f.candidate].map(|branch| {
        orch.pin_branch(session.project(), &branch_store, f.variant_set, branch)
            .unwrap()
    });
    orch.open_session(
        session.project(),
        &branch_store,
        left,
        right,
        session.revision(),
        &SessionOptions {
            alignment: AlignmentPolicy::Aligned,
            monitor: MonitoringPolicy {
                level_match: true,
                blind: true,
                ..MonitoringPolicy::default()
            },
            ..SessionOptions::default()
        },
        None,
        &SnapshotCancel::new(),
    )
    .unwrap()
}

fn asset_pins(f: &DiffFixture) -> StaticExternalAssets {
    StaticExternalAssets(
        f.app
            .workspace()
            .session()
            .project()
            .assets
            .iter()
            .map(|(asset_id, asset)| {
                let blob = f.bundle.join("media").join("blobs").join(&asset.digest);
                let bytes = std::fs::read(blob).unwrap();
                (
                    *asset_id,
                    ExternalPin::Pinned {
                        digest: ContentDigest::sha256(&bytes),
                    },
                )
            })
            .collect(),
    )
}

fn authored(f: &DiffFixture) -> (ProjectRevision, Vec<u8>, usize) {
    let session = f.app.workspace().session();
    (
        session.revision(),
        serde_json::to_vec(session.project()).unwrap(),
        session.controller().history_states().count(),
    )
}

#[test]
fn verified_real_branch_exports_supply_one_app_monitor_tile() {
    let mut f = real_fixture();
    let (clock, mut callback) = bind_monitor(&mut f);
    let comparison = comparison(&f);
    let pins = asset_pins(&f);
    let env = RecipeEnvironment {
        plugin_states: &NoPluginStates,
        external_assets: &pins,
    };
    let req = render_request(&f, &env);
    let mut artifacts = InMemoryArtifactStore::new();
    let a = publish_rendered(&f, &mut artifacts, &req, f.adopted, "branch-a.wav");
    let b = publish_rendered(&f, &mut artifacts, &req, f.candidate, "branch-b.wav");
    assert_ne!(a, b);
    let before = authored(&f);
    let request = AuditionSourceRequest {
        comparison: &comparison,
        window: MonitorWindow {
            start: Some(0),
            frames: WINDOW,
            rate: SampleRate::new(RATE).unwrap(),
            layout: ChannelLayout::Stereo,
        },
        clock,
        alignment: SignalAlignment::Aligned,
        side: CompareSide::Left,
    };
    let selection = MonitorAuditionBasis::default();
    assert!(matches!(
        f.app.prepare_verified_render_audition(
            &request,
            &req,
            &InMemoryArtifactStore::new(),
            selection.permit(),
        ),
        Err(AuditionSourceRefusal::Unavailable)
    ));
    let source = f
        .app
        .prepare_verified_render_audition(&request, &req, &artifacts, selection.permit())
        .unwrap();
    let block = f
        .app
        .submit_monitor_audition(
            &source,
            MonitorAuditionTile {
                sequence: 0,
                start: 257,
                frames: FRAMES,
            },
        )
        .unwrap();
    assert!(block.receipt().is_none());
    let mut pcm = [[0.0_f32; FRAMES]; 2];
    let [left, right] = &mut pcm;
    let receipt = callback
        .process_audition(&block, &mut [left, right])
        .unwrap();
    assert_eq!(receipt.frames, FRAMES);
    assert!(pcm[0].iter().any(|value| *value != 0.0));
    for (channel, plane) in pcm.iter().enumerate() {
        assert!(
            plane
                .iter()
                .zip(&source.monitor_planes()[channel][257..257 + FRAMES])
                .all(|(actual, expected)| actual.to_bits() == expected.to_bits())
        );
    }
    assert_eq!(authored(&f), before);
    for (file, digest) in [("branch-a.wav", a), ("branch-b.wav", b)] {
        assert_eq!(
            ContentDigest::sha256(&std::fs::read(f.bundle.join(file)).unwrap()),
            digest
        );
    }
    let bundle = f.bundle.clone();
    drop(f);
    std::fs::remove_dir_all(bundle).unwrap();
}
