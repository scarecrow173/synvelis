//! #1046 finite input-only freeze cut backed by verified real WAV blobs.
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::{fs, io};

use ruviform_audio_core::SampleFormat;
use ruviform_exec::CancellationToken;
use synvelis_player::EngineConfig;
use synvelis_player::error::ResolveError;
use synvelis_player::fixture::{fixture_sample_f32, write_fixture};
use synvelis_player::import::{ImportOutcome, ImportRequest, import_local};
use synvelis_project::{
    BusKind, ClipExtent, ClipPlacement, ClipPlayback, Command, CounterIdGenerator, LaneId,
    MediaDuration, MediaTimeValue, PlaybackMapping, PortDirection, PortRole, ProcessorBinding,
    Project, ProjectController, ProjectId, ProjectOp, SemanticPortId, SendTap, SourceFrame,
    SourceId, SourceRange, StripId, TimeAnchor, TrackId,
};
use synvelis_render::export::stems::{Stem, StemSet, export_stems};
use synvelis_render::track_freeze::{FreezeError, FreezeIntent};
use synvelis_render::{ExportJob, ExportRequest, OfflineRenderSupport, RenderSnapshot, TailPolicy};

const ENGINE: EngineConfig = EngineConfig {
    sample_rate: 48_000,
    channels: 2,
    block_frames: 64,
};
static NEXT_ID: AtomicU64 = AtomicU64::new(0);

struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "synvelis-freeze-cut-{}-{}",
            std::process::id(),
            NEXT_ID.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn apply(c: &mut ProjectController, op: ProjectOp) {
    c.apply(Command {
        expected_revision: c.live_revision(),
        op,
    })
    .unwrap();
}

fn track(c: &mut ProjectController, name: &str) -> (TrackId, LaneId, StripId) {
    apply(c, ProjectOp::AddTrack { name: name.into() });
    let track_id = *c.live().tracks.keys().next_back().unwrap();
    apply(c, ProjectOp::AddLane { track_id });
    let lane = *c.live().lanes.keys().next_back().unwrap();
    if c.live().routing.strip_of_track(track_id).is_none() {
        apply(c, ProjectOp::AddTrackStrip { track_id });
    }
    (
        track_id,
        lane,
        c.live().routing.strip_of_track(track_id).unwrap().id,
    )
}

fn import(c: &mut ProjectController, root: &Path, name: &str, frames: usize) -> ImportOutcome {
    let source = root.join(name);
    write_fixture(&source, 2, ENGINE.sample_rate, frames).unwrap();
    import_local(
        c,
        &ImportRequest {
            path: source,
            staging_root: root.join("staging"),
            media_root: root.join("media"),
            resume: None,
        },
    )
    .unwrap()
}

fn clip(c: &mut ProjectController, lane_id: LaneId, source_id: SourceId) {
    apply(
        c,
        ProjectOp::AddClip {
            lane_id,
            source_id,
            placement: ClipPlacement {
                anchor: TimeAnchor::Absolute(
                    MediaTimeValue::new(16, 1, ENGINE.sample_rate).unwrap(),
                ),
                extent: ClipExtent::Absolute(
                    MediaDuration::new(48, 1, ENGINE.sample_rate).unwrap(),
                ),
            },
            playback: ClipPlayback {
                source_region: SourceRange::try_new(
                    SourceFrame::new(16).unwrap(),
                    SourceFrame::new(64).unwrap(),
                )
                .unwrap(),
                mapping: PlaybackMapping::Natural,
            },
        },
    );
}

struct Fixture {
    temp: Temp,
    control: ProjectController,
    track: TrackId,
    strip: StripId,
    imported: ImportOutcome,
}
impl Fixture {
    fn new() -> Self {
        let temp = Temp::new();
        let mut control = ProjectController::new(
            Project::new(ProjectId::new(1046), "freeze cut"),
            Box::new(CounterIdGenerator::new(1)),
        );
        let imported = import(&mut control, &temp.0, "selected.wav", 128);
        let (track, lane, strip) = track(&mut control, "selected");
        clip(&mut control, lane, imported.commit.source_id);
        Self {
            temp,
            control,
            track,
            strip,
            imported,
        }
    }

    fn prepare(&self, cancel: &CancellationToken) -> Result<FreezeIntent, FreezeError> {
        FreezeIntent::prepare(
            &self.control,
            self.temp.0.join("media"),
            self.track,
            ENGINE,
            cancel,
        )
    }
}

fn port(project: &Project, strip: StripId, direction: PortDirection) -> SemanticPortId {
    let routes = &project.routing;
    routes.strips[&strip]
        .port_ids
        .iter()
        .copied()
        .find(|id| {
            let p = &routes.ports[id];
            p.direction == direction && p.role == PortRole::Main
        })
        .unwrap()
}

#[test]
fn opens_only_the_closed_track_inputs_and_keeps_the_original() {
    let mut fixture = Fixture::new();
    let other = import(&mut fixture.control, &fixture.temp.0, "unrelated.wav", 160);
    let (_, lane, _) = track(&mut fixture.control, "unrelated");
    clip(&mut fixture.control, lane, other.commit.source_id);
    fs::remove_file(other.blob.path).unwrap();
    let authored = fixture.control.live().clone();
    let revision = fixture.control.live_revision();
    let cancel = CancellationToken::new();
    let pin = fixture.prepare(&cancel).unwrap();
    assert_eq!(pin.revision(), revision);
    assert_eq!(pin.track(), fixture.track);
    assert_eq!(pin.strip(), fixture.strip);
    assert_eq!(pin.end_frame(), 64);
    let edge = &authored.routing.connections[&pin.main_connection()];
    assert_eq!(
        edge.source,
        port(&authored, fixture.strip, PortDirection::Output)
    );
    assert_eq!(
        pin.source_digest(fixture.imported.commit.source_id),
        Some(
            authored.sources[&fixture.imported.commit.source_id]
                .content_digest
                .as_str()
        )
    );
    assert_eq!(pin.source_digest(other.commit.source_id), None);
    pin.recheck(&fixture.control, &cancel).unwrap();
    assert_eq!(fixture.control.live(), &authored);
    assert_eq!(fixture.control.live_revision(), revision);
}

#[test]
fn undo_cannot_reauthorize_an_old_cut_and_recheck_reopens_bytes() {
    let mut fixture = Fixture::new();
    let token = CancellationToken::new();
    let first = fixture.prepare(&token).unwrap();
    let prior = fixture.control.live().clone();
    apply(
        &mut fixture.control,
        ProjectOp::SetStripPan {
            strip_id: fixture.strip,
            pan: 0.2,
        },
    );
    assert!(matches!(
        first.recheck(&fixture.control, &token),
        Err(FreezeError::Stale)
    ));
    assert!(fixture.control.undo().unwrap());
    assert_eq!(fixture.control.live(), &prior);
    assert!(matches!(
        first.recheck(&fixture.control, &token),
        Err(FreezeError::Stale)
    ));
    let second = fixture.prepare(&token).unwrap();
    fs::write(&fixture.imported.blob.path, b"not the original WAV").unwrap();
    assert!(matches!(
        second.recheck(&fixture.control, &token),
        Err(FreezeError::Source {
            error: ResolveError::HashMismatch { .. },
            ..
        })
    ));
    assert_eq!(
        fs::read(&fixture.imported.blob.path).unwrap(),
        b"not the original WAV"
    );
}

#[test]
fn rejects_crossing_send_even_when_the_main_route_is_valid() {
    let mut fixture = Fixture::new();
    apply(
        &mut fixture.control,
        ProjectOp::AddBus {
            kind: BusKind::Return,
            name: "return".into(),
        },
    );
    let live = fixture.control.live();
    let dest = live
        .routing
        .buses
        .values()
        .find(|b| b.kind == BusKind::Return)
        .unwrap()
        .strip;
    let source = port(live, fixture.strip, PortDirection::Output);
    let destination = port(live, dest, PortDirection::Input);
    apply(
        &mut fixture.control,
        ProjectOp::AddSend {
            source,
            destination,
            tap: SendTap::PreFader,
            gain_target: None,
        },
    );
    assert!(matches!(
        fixture.prepare(&CancellationToken::new()),
        Err(FreezeError::OpenRouting)
    ));
}

#[test]
fn processor_state_and_tail_are_never_assumed_and_cancel_does_not_edit() {
    let mut fixture = Fixture::new();
    apply(
        &mut fixture.control,
        ProjectOp::InsertProcessor {
            strip_id: fixture.strip,
            index: 0,
            name: "missing".into(),
            binding: ProcessorBinding::Unresolved {
                descriptor: "missing".into(),
            },
            sidechain_input: false,
        },
    );
    let token = CancellationToken::new();
    assert!(matches!(
        fixture.prepare(&token),
        Err(FreezeError::ProcessorEvidenceRequired)
    ));
    let revision = fixture.control.live_revision();
    token.cancel();
    assert!(matches!(
        fixture.prepare(&token),
        Err(FreezeError::Cancelled)
    ));
    assert_eq!(fixture.control.live_revision(), revision);
}

#[test]
fn a_real_post_fader_stem_is_not_a_freeze_source() -> io::Result<()> {
    let mut fixture = Fixture::new();
    apply(
        &mut fixture.control,
        ProjectOp::SetStripPan {
            strip_id: fixture.strip,
            pan: 0.0,
        },
    );
    let cut = fixture.prepare(&CancellationToken::new()).unwrap();
    let snapshot = RenderSnapshot::freeze(&fixture.control, fixture.temp.0.join("media"));
    let path = fixture.temp.0.join("wet-stem.wav");
    let request = ExportRequest {
        engine: ENGINE,
        range_start: 0,
        range_end: cut.end_frame(),
        tail: Some(TailPolicy::None),
        preroll: 0,
        destination: path.clone(),
        replace_existing: false,
        wire_format: SampleFormat::F32,
        inserts: vec![],
        max_block: 64,
        clip_support: OfflineRenderSupport::Verified,
        plugin_state: None,
    };
    assert_ne!(fixture_sample_f32(1, 17).to_bits(), 0);
    let set = StemSet::freeze(
        &snapshot,
        request,
        vec![Stem {
            strip: cut.strip(),
            path: path.clone(),
            tail: TailPolicy::None,
            expect_pcm: Some(Box::new(|channels| {
                channels.len() == 2
                    && channels[0].iter().any(|sample| *sample != 0.0)
                    && channels[1].iter().all(|sample| *sample == 0.0)
            })),
        }],
    );
    let receipt = export_stems(&snapshot, set, &ExportJob::new(), None).unwrap();
    assert!(receipt.complete());
    assert!(fs::metadata(path)?.len() > 44);
    assert_eq!(fixture.control.live_revision(), cut.revision());
    Ok(())
}
