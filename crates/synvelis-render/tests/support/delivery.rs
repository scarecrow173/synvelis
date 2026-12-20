use ruviform_audio_core::SampleFormat;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};
use synvelis_player::{
    EngineConfig,
    import::{ImportOutcome, ImportRequest, import_local},
};
use synvelis_project::{
    ClipExtent, ClipId, ClipPlacement, ClipPlayback, Command, CounterIdGenerator, MediaDuration,
    MediaTimeValue, PlaybackMapping, Project, ProjectController, ProjectId, ProjectOp,
    ProjectRevision, SourceFrame, SourceId, SourceRange, TimeAnchor,
};
use synvelis_render::{ExportRequest, Insert, OfflineRenderSupport, RenderSnapshot, TailPolicy};
static TEST_SEQ: AtomicU64 = AtomicU64::new(0);

pub(super) fn scratch(name: &str) -> PathBuf {
    let dir = synvelis_test_support::test_tmp_dir().join(format!(
        "synvelis-l2-{name}-{}-{}",
        std::process::id(),
        TEST_SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

pub(super) fn controller() -> ProjectController {
    ProjectController::new(
        Project::new(ProjectId::new(9), "l2"),
        Box::new(CounterIdGenerator::new(1)),
    )
}

fn cmd(c: &ProjectController, op: ProjectOp) -> Command<ProjectOp> {
    Command {
        expected_revision: c.live_revision(),
        op,
    }
}

pub(super) fn apply(c: &mut ProjectController, op: ProjectOp) -> ProjectRevision {
    c.apply(cmd(c, op)).unwrap()
}

pub(super) fn media_placement(start: i64, end: i64, rate: u32) -> ClipPlacement {
    ClipPlacement {
        anchor: TimeAnchor::Absolute(MediaTimeValue::new(start, 1, rate).unwrap()),
        extent: ClipExtent::Absolute(MediaDuration::new(end - start, 1, rate).unwrap()),
    }
}

pub(super) fn natural_playback(offset: u64, frames: u64) -> ClipPlayback {
    ClipPlayback {
        source_region: SourceRange::try_new(
            SourceFrame::new(i64::try_from(offset).unwrap()).unwrap(),
            SourceFrame::new(i64::try_from(offset + frames).unwrap()).unwrap(),
        )
        .unwrap(),
        mapping: PlaybackMapping::Natural,
    }
}

pub(super) fn import(c: &mut ProjectController, root: &Path, path: &Path) -> ImportOutcome {
    import_local(
        c,
        &ImportRequest {
            path: path.to_path_buf(),
            staging_root: root.join("staging"),
            media_root: root.join("media"),
            resume: None,
        },
    )
    .unwrap()
}

pub(super) fn add_clip(
    c: &mut ProjectController,
    lane: synvelis_project::LaneId,
    source_id: SourceId,
    start: i64,
    end: i64,
    rate: u32,
    offset: u64,
) -> ClipId {
    apply(
        c,
        ProjectOp::AddClip {
            lane_id: lane,
            source_id,
            placement: media_placement(start, end, rate),
            playback: natural_playback(offset, u64::try_from(end - start).unwrap()),
        },
    );
    *c.live().clips.keys().next_back().unwrap()
}

pub(super) fn engine(rate: u32, channels: u16, block: usize) -> EngineConfig {
    EngineConfig {
        sample_rate: rate,
        channels,
        block_frames: block,
    }
}

pub(super) fn freeze(c: &ProjectController, root: &Path) -> RenderSnapshot {
    RenderSnapshot::freeze(c, root.join("media"))
}

#[allow(clippy::too_many_arguments)]
pub(super) fn request(
    destination: PathBuf,
    engine: EngineConfig,
    range_start: u64,
    range_end: u64,
    tail: Option<TailPolicy>,
    preroll: u64,
    wire_format: SampleFormat,
    inserts: Vec<Insert>,
    max_block: u32,
) -> ExportRequest {
    ExportRequest {
        engine,
        range_start,
        range_end,
        tail,
        preroll,
        destination,
        replace_existing: false,
        wire_format,
        inserts,
        max_block,
        clip_support: OfflineRenderSupport::Verified,
        plugin_state: None,
    }
}

/// Leftover staged temp files in `dir` (`.rvf-tmp-` tag).
pub(super) fn leftover_temps(dir: &Path) -> Vec<PathBuf> {
    fs::read_dir(dir)
        .unwrap()
        .filter_map(std::result::Result::ok)
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .is_some_and(|n| n.to_string_lossy().contains(".rvf-tmp-"))
        })
        .collect()
}
