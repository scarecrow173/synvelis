// Shared independently decoded bounce project for unit and integration tests.
use super::{ExistingBounce, SynvelisApp};
use ruviform_ui::BackendReport;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};
use synvelis_player::fixture::wav_pcm16;
use synvelis_project::{
    BusKind, ClipExtent, ClipPlacement, ClipPlayback, ConnectionKind, ContentDigest, LaneId,
    MediaDuration, MediaTimeValue, PlaybackMapping, PortDirection, PortRole, ProjectOp,
    SourceFrame, SourceRange, SourceState, TimeAnchor,
};
use synvelis_render::{
    ExportJob, FrameInterval,
    export::bounce::{BounceDestination, BounceRequest},
};
use synvelis_workspace::ProjectSession;

static SEQ: AtomicU64 = AtomicU64::new(0);
pub(super) struct Scratch(pub(super) PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
pub(super) fn app() -> SynvelisApp {
    SynvelisApp::new_with_local_bundle_imports(BackendReport::available("test", "headless".into()))
}
fn op(session: &mut ProjectSession, op: ProjectOp) {
    session.apply(op, session.revision()).unwrap();
}
pub(super) fn leaf(root: &Path, digest: &str) -> PathBuf {
    root.join("media/blobs/sha256")
        .join(digest.strip_prefix("sha256:").unwrap())
}
pub(super) struct Fixture {
    pub(super) root: Scratch,
    pub(super) app: SynvelisApp,
    pub(super) input: PathBuf,
    pub(super) source: BounceRequest,
    pub(super) dest: BounceDestination,
}

fn main_port(
    s: &ProjectSession,
    strip: synvelis_project::StripId,
    dir: PortDirection,
) -> synvelis_project::SemanticPortId {
    *s.project().routing.strips[&strip]
        .port_ids
        .iter()
        .find(|id| {
            let p = &s.project().routing.ports[id];
            p.role == PortRole::Main && p.direction == dir
        })
        .unwrap()
}

fn add_tracks(
    s: &mut ProjectSession,
    source: synvelis_project::SourceId,
    dest_port: synvelis_project::SemanticPortId,
) -> LaneId {
    let mut tracks = Vec::<LaneId>::new();
    for name in ["source", "destination"] {
        op(s, ProjectOp::AddTrack { name: name.into() });
        let track = *s.project().tracks.keys().next_back().unwrap();
        op(s, ProjectOp::AddTrackStrip { track_id: track });
        op(s, ProjectOp::AddLane { track_id: track });
        let lane = *s.project().tracks[&track].lane_ids.last().unwrap();
        tracks.push(lane);
        if name == "source" {
            let strip = s.project().routing.strip_of_track(track).unwrap().id;
            let src = main_port(s, strip, PortDirection::Output);
            op(
                s,
                ProjectOp::AddConnection {
                    source: src,
                    destination: dest_port,
                    kind: ConnectionKind::Main,
                    channel_map: None,
                },
            );
            op(
                s,
                ProjectOp::AddClip {
                    lane_id: lane,
                    source_id: source,
                    placement: ClipPlacement {
                        anchor: TimeAnchor::Absolute(MediaTimeValue::new(0, 1, 48_000).unwrap()),
                        extent: ClipExtent::Absolute(MediaDuration::new(16, 1, 48_000).unwrap()),
                    },
                    playback: ClipPlayback {
                        mapping: PlaybackMapping::Natural,
                        source_region: SourceRange::try_new(
                            SourceFrame::new(0).unwrap(),
                            SourceFrame::new(16).unwrap(),
                        )
                        .unwrap(),
                    },
                },
            );
        }
    }
    tracks[1]
}

fn install(root: &Path, s: &mut ProjectSession) -> (PathBuf, synvelis_project::BusId, LaneId) {
    let data = wav_pcm16(2, 48_000, 32);
    let digest = ContentDigest::sha256(&data).to_string();
    let input = leaf(root, &digest);
    fs::create_dir_all(input.parent().unwrap()).unwrap();
    fs::write(&input, &data).unwrap();
    op(
        s,
        ProjectOp::RegisterAsset {
            digest: digest.clone(),
        },
    );
    let asset = *s.project().assets.keys().next_back().unwrap();
    op(
        s,
        ProjectOp::RegisterSource {
            asset_id: asset,
            content_digest: digest,
        },
    );
    let source = *s.project().sources.keys().next_back().unwrap();
    op(
        s,
        ProjectOp::SetSourceState {
            source_id: source,
            state: SourceState::Verified,
        },
    );
    op(
        s,
        ProjectOp::AddBus {
            kind: BusKind::Return,
            name: "source".into(),
        },
    );
    let bus = s
        .project()
        .routing
        .buses
        .values()
        .find(|b| b.kind == BusKind::Return)
        .unwrap();
    let bus_id = bus.id;
    let dest_port = main_port(s, bus.strip, PortDirection::Input);
    (input, bus_id, add_tracks(s, source, dest_port))
}

pub(super) fn fixture() -> Fixture {
    let root = Scratch(synvelis_test_support::test_tmp_dir().join(format!(
        "synvelis-existing-bounce-{}-{}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    )));
    let mut app = app();
    app.project_new(root.0.to_str().unwrap(), Some("existing bounce"))
        .unwrap();
    let (input, bus_id, lane) = install(&root.0, app.workspace_mut().session_mut());
    app.project_save().unwrap();
    let s = app.workspace().session();
    let source = BounceRequest {
        project: s.project().project_id,
        revision: s.revision(),
        bus: bus_id,
        range: FrameInterval::new(2, 9).unwrap(),
        sample_rate: 48_000,
        max_block: 3,
    };
    Fixture {
        root,
        app,
        input,
        source,
        dest: BounceDestination {
            lane,
            anchor_frame: 17,
        },
    }
}

pub(super) fn prep(f: &Fixture) -> ExistingBounce {
    f.app
        .prepare_existing_bounce(f.source, f.dest, &ExportJob::new())
        .unwrap()
}
