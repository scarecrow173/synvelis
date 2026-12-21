//! Product-owned, headless, existing-blob-only apply. No publication is delegated to App.
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

use ruviform_ui::BackendReport;
use synvelis_app::{
    SynvelisApp,
    bounce_copy::{ExistingBounce, ExistingBounceError as E},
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
struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn app() -> SynvelisApp {
    SynvelisApp::new_with_local_bundle_imports(BackendReport::available("test", "headless".into()))
}
fn op(session: &mut ProjectSession, op: ProjectOp) {
    session.apply(op, session.revision()).unwrap();
}
fn leaf(root: &Path, digest: &str) -> PathBuf {
    root.join("media/blobs/sha256")
        .join(digest.strip_prefix("sha256:").unwrap())
}
struct Fixture {
    root: Scratch,
    app: SynvelisApp,
    input: PathBuf,
    source: BounceRequest,
    dest: BounceDestination,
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

fn fixture() -> Fixture {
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

fn prep(f: &Fixture) -> ExistingBounce {
    f.app
        .prepare_existing_bounce(f.source, f.dest, &ExportJob::new())
        .unwrap()
}
fn publish(f: &Fixture, t: &ExistingBounce) -> PathBuf {
    let out = leaf(
        &f.root.0,
        &t.preview().audio().evidence().wav_sha256.to_string(),
    );
    // Simulates an explicitly published, existing CAS entry. Product code may only read it.
    fs::write(&out, t.preview().audio().wav_bytes()).unwrap();
    out
}

#[test]
fn existing_bounce_is_one_live_edit_replays_and_round_trips_only_after_explicit_save() {
    let mut f = fixture();
    let mut t = prep(&f);
    let out = publish(&f, &t);
    let before = f.app.workspace().session().project().clone();
    let head = fs::read(f.root.0.join("HEAD")).unwrap();
    let r = f
        .app
        .adopt_existing_bounce(&mut t, &ExportJob::new())
        .unwrap();
    let after = f.app.workspace().session().project().clone();
    assert_eq!(r.revision.0, f.source.revision.0 + 1);
    assert_eq!(after.clips.len(), before.clips.len() + 1);
    assert_eq!(after.sources.len(), before.sources.len() + 1);
    assert_eq!(after.assets.len(), before.assets.len() + 1);
    assert_eq!(after.routing, before.routing);
    assert_eq!(after.control, before.control);
    assert!(
        before
            .clips
            .iter()
            .all(|(id, c)| after.clips.get(id) == Some(c))
    );
    assert_eq!(after.sources[&r.source].state, SourceState::Verified);
    assert_eq!(after.sources[&r.source].asset_id, r.asset);
    assert_eq!(after.clips[&r.clip].source_id, r.source);
    assert_eq!(after.clips[&r.clip].placement, t.preview().placement());
    assert_eq!(after.clips[&r.clip].lane_id, f.dest.lane);
    let digest = t.preview().audio().evidence().wav_sha256;
    assert_eq!(after.assets[&r.asset].digest, digest.to_string());
    assert_eq!(fs::read(&out).unwrap(), t.preview().audio().wav_bytes());
    assert_eq!(
        f.app
            .adopt_existing_bounce(&mut t, &ExportJob::new())
            .unwrap(),
        r
    );
    assert_eq!(f.app.workspace().session().revision(), r.revision);
    assert_eq!(fs::read(f.root.0.join("HEAD")).unwrap(), head);
    let s = f.app.workspace_mut().session_mut();
    assert!(s.undo().unwrap());
    assert_eq!(s.project(), &before);
    assert!(matches!(
        f.app.adopt_existing_bounce(&mut t, &ExportJob::new()),
        Err(E::Stale)
    ));
    let s = f.app.workspace_mut().session_mut();
    assert!(s.redo().unwrap());
    assert_eq!(s.project(), &after);
    f.app.project_save().unwrap();
    let mut reopened = app();
    reopened.project_open(f.root.0.to_str().unwrap()).unwrap();
    assert_eq!(reopened.workspace().session().project(), &after);
}

#[test]
fn existing_bounce_refuses_missing_changed_cancelled_busy_and_foreign_without_mutation() {
    let mut f = fixture();
    let mut t = prep(&f);
    let original = f.app.workspace().session().project().clone();
    let head = fs::read(f.root.0.join("HEAD")).unwrap();
    let j = ExportJob::new();
    assert!(matches!(
        f.app.adopt_existing_bounce(&mut t, &j),
        Err(E::NotPublished)
    ));
    let out = publish(&f, &t);
    let mut bytes = t.preview().audio().wav_bytes().to_vec();
    *bytes.last_mut().unwrap() ^= 1;
    fs::write(&out, &bytes).unwrap();
    assert!(matches!(
        f.app.adopt_existing_bounce(&mut t, &j),
        Err(E::ChangedBlob)
    ));
    fs::write(&out, &bytes[..bytes.len() - 1]).unwrap();
    assert!(matches!(
        f.app.adopt_existing_bounce(&mut t, &j),
        Err(E::ChangedBlob)
    ));
    publish(&f, &t);
    let orig_src = fs::read(&f.input).unwrap();
    let mut src = orig_src.clone();
    *src.last_mut().unwrap() ^= 1;
    fs::write(&f.input, &src).unwrap();
    assert!(matches!(
        f.app.adopt_existing_bounce(&mut t, &j),
        Err(E::ChangedBlob)
    ));
    fs::write(&f.input, orig_src).unwrap();
    j.cancel.cancel();
    assert!(matches!(
        f.app.adopt_existing_bounce(&mut t, &j),
        Err(E::Cancelled)
    ));
    f.app.workspace_mut().session_mut().set_playing(true);
    assert!(matches!(
        f.app.adopt_existing_bounce(&mut t, &ExportJob::new()),
        Err(E::MutationUnavailable)
    ));
    f.app.workspace_mut().session_mut().set_playing(false);
    assert_eq!(&original, f.app.workspace().session().project());
    assert_eq!(head, fs::read(f.root.0.join("HEAD")).unwrap());
    let mut other = app();
    other.project_open(f.root.0.to_str().unwrap()).unwrap();
    assert!(matches!(
        other.adopt_existing_bounce(&mut t, &ExportJob::new()),
        Err(E::Stale)
    ));
    assert_eq!(other.workspace().session().project(), &original);
}

#[test]
fn identical_blob_copy_in_a_replaced_directory_is_not_the_selected_store() {
    let mut f = fixture();
    let mut t = prep(&f);
    let output = publish(&f, &t);
    let dir = output.parent().unwrap();
    let parked = dir.with_file_name("old-sha256");
    fs::rename(dir, &parked).unwrap();
    fs::create_dir(dir).unwrap();
    for entry in fs::read_dir(&parked).unwrap() {
        let entry = entry.unwrap();
        fs::copy(entry.path(), dir.join(entry.file_name())).unwrap();
    }
    let before = f.app.workspace().session().project().clone();
    assert!(matches!(
        f.app.adopt_existing_bounce(&mut t, &ExportJob::new()),
        Err(E::Stale)
    ));
    assert_eq!(&before, f.app.workspace().session().project());
    // Same baseline and bytes, restored original directory: the refusal was about
    // held store ownership, not a spurious one-time loss of the ticket.
    fs::rename(dir, dir.with_file_name("copy-sha256")).unwrap();
    fs::rename(&parked, dir).unwrap();
    assert!(
        f.app
            .adopt_existing_bounce(&mut t, &ExportJob::new())
            .is_ok()
    );
}

#[test]
fn saved_bounce_reads_back_bit_exact_in_the_actual_player_on_its_own() {
    saved_bounce_pcm(false);
}

#[cfg(target_os = "linux")]
#[test]
fn first_durable_bounce_reads_back_bit_exact_in_the_actual_player_on_its_own() {
    saved_bounce_pcm(true);
}

fn saved_bounce_pcm(create: bool) {
    use ruviform_audio_core::{AudioFormat, ChannelLayout, SampleFormat, SampleRate};
    use ruviform_media_reader::PrefetchConfig;
    use synvelis_player::{
        EngineConfig, HeadlessDriver, PumpPolicy, fixture::fixture_sample_f32, lowering::lower,
        resolver::prepare,
    };
    let mut f = fixture();
    let mut t = prep(&f);
    let before = f.app.workspace().session().project().clone();
    let saved_head = fs::read(f.root.0.join("HEAD")).unwrap();
    let job = ExportJob::new();
    let receipt = if create {
        let output = leaf(
            &f.root.0,
            &t.preview().audio().evidence().wav_sha256.to_string(),
        );
        assert!(!output.exists());
        let result = f.app.publish_and_adopt_bounce(&mut t, &job).unwrap();
        assert_eq!(
            result.publication,
            Some(ruviform_io_file::DurabilityEvidence::FileAndDirectorySynced)
        );
        assert_eq!(fs::read(&output).unwrap(), t.preview().audio().wav_bytes());
        assert_eq!(
            f.app.publish_and_adopt_bounce(&mut t, &job).unwrap(),
            result
        );
        let after = f.app.workspace().session().project().clone();
        assert_eq!(after.clips.len(), before.clips.len() + 1);
        assert_eq!(after.routing, before.routing);
        assert_eq!(after.control, before.control);
        assert_eq!(after.clips[&result.applied.clip].lane_id, f.dest.lane);
        assert_eq!(
            f.app.workspace().session().revision(),
            result.applied.revision
        );
        assert_eq!(fs::read(f.root.0.join("HEAD")).unwrap(), saved_head);
        let session = f.app.workspace_mut().session_mut();
        assert!(session.undo().unwrap());
        assert_eq!(session.project(), &before);
        assert!(session.redo().unwrap());
        assert_eq!(session.project(), &after);
        result.applied
    } else {
        publish(&f, &t);
        f.app.adopt_existing_bounce(&mut t, &job).unwrap()
    };
    f.app.project_save().unwrap();
    let mut reopened = app();
    reopened.project_open(f.root.0.to_str().unwrap()).unwrap();
    // A private audition clone isolates exactly the derived clip. The stored source
    // clips remain unchanged, and no playback buffer comes from the preview.
    let mut project = reopened.workspace().session().project().clone();
    for c in project.clips.values_mut() {
        c.muted = c.id != receipt.clip;
    }
    let engine = EngineConfig {
        sample_rate: 48_000,
        channels: 2,
        block_frames: 8,
    };
    let fmt = AudioFormat {
        sample_rate: SampleRate::new(48_000).unwrap(),
        layout: ChannelLayout::Stereo,
        sample_format: SampleFormat::F32,
    };
    let lowered = lower(&project, &|_| Some(fmt), &engine);
    assert_eq!(lowered.playbacks.len(), 1);
    let clip = prepare(
        &project,
        receipt.source,
        &f.root.0.join("media"),
        &PrefetchConfig {
            block_frames: 8,
            block_count: 8,
            channels: 2,
            sample_rate: 48_000,
        },
    )
    .unwrap();
    let mut player = HeadlessDriver::new(engine);
    player.activate(&lowered, vec![clip]).unwrap();
    let report = player.run(4, PumpPolicy::Every(1)).unwrap();
    assert_eq!(report.pcm.len(), 2);
    for (ch, channel) in report.pcm.iter().enumerate() {
        assert_eq!(channel.len(), 32);
        for (index, actual) in channel.iter().enumerate() {
            let expected = if (17..24).contains(&index) {
                fixture_sample_f32(ch, index - 17 + 2)
            } else {
                0.0
            };
            assert_eq!(
                actual.to_bits(),
                expected.to_bits(),
                "channel {ch} frame {index}"
            );
        }
    }
}

#[cfg(target_os = "linux")]
#[test]
fn first_bounce_refuses_cancelled_foreign_swapped_and_corrupt_without_mutation() {
    use synvelis_app::bounce_copy::PublishBounceError as P;
    let mut f = fixture();
    let mut ticket = prep(&f);
    let before = f.app.workspace().session().project().clone();
    let saved_head = fs::read(f.root.0.join("HEAD")).unwrap();
    let output = leaf(
        &f.root.0,
        &ticket.preview().audio().evidence().wav_sha256.to_string(),
    );
    let cancelled = ExportJob::new();
    cancelled.cancel.cancel();
    assert!(matches!(
        f.app.publish_and_adopt_bounce(&mut ticket, &cancelled),
        Err(P::Adoption(E::Cancelled))
    ));
    let mut other = app();
    other.project_open(f.root.0.to_str().unwrap()).unwrap();
    let job = ExportJob::new();
    assert!(matches!(
        other.publish_and_adopt_bounce(&mut ticket, &job),
        Err(P::Adoption(E::Stale))
    ));
    let dir = output.parent().unwrap();
    let parked = dir.with_file_name("original-sha256");
    fs::rename(dir, &parked).unwrap();
    fs::create_dir(dir).unwrap();
    assert!(matches!(
        f.app.publish_and_adopt_bounce(&mut ticket, &job),
        Err(P::Adoption(E::Stale))
    ));
    assert!(fs::read_dir(dir).unwrap().next().is_none());
    assert!(!parked.join(output.file_name().unwrap()).exists());
    fs::remove_dir(dir).unwrap();
    fs::rename(&parked, dir).unwrap();

    let mut data = ticket.preview().audio().wav_bytes().to_vec();
    *data.last_mut().unwrap() ^= 1;
    fs::write(&output, &data).unwrap();
    assert!(matches!(
        f.app.publish_and_adopt_bounce(&mut ticket, &job),
        Err(P::Adoption(E::ChangedBlob))
    ));
    assert_eq!(fs::read(&output).unwrap(), data, "must not overwrite");
    assert_eq!(f.app.workspace().session().project(), &before);
    assert_eq!(other.workspace().session().project(), &before);
    assert_eq!(fs::read(f.root.0.join("HEAD")).unwrap(), saved_head);
}

#[cfg(target_os = "linux")]
#[test]
fn durable_bounce_reuses_preexisting_exact_blob_without_claiming_a_new_write() {
    let mut f = fixture();
    let mut ticket = prep(&f);
    let output = publish(&f, &ticket);
    let current = fs::metadata(&output).unwrap();
    let job = ExportJob::new();
    let result = f.app.publish_and_adopt_bounce(&mut ticket, &job).unwrap();
    assert_eq!(result.publication, None);
    assert_eq!(
        fs::metadata(&output).unwrap().modified().unwrap(),
        current.modified().unwrap()
    );
    assert_eq!(
        f.app.publish_and_adopt_bounce(&mut ticket, &job).unwrap(),
        result
    );
}
