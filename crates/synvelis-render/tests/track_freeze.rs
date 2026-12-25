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
    SourceId, SourceRange, StripId, TimeAnchor, TrackId, store::InMemoryStore,
};
use synvelis_render::export::stems::{Stem, StemSet, export_stems};
use synvelis_render::track_freeze::{FreezeError, FreezeIntent, FreezeStageError};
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
        let path = synvelis_test_support::test_tmp_dir().join(format!(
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

// Independent fixture expectation: positioned natural window 16..64,
// followed neither by added tail nor scaling by the live strip's pan.
fn expected_frozen_pcm() -> [u8; 32] {
    use sha2::{Digest, Sha256};
    let mut digest = Sha256::new();
    digest.update(b"synvelis/track-freeze/pcm/v1\0");
    digest.update(48_000u32.to_le_bytes());
    digest.update(2u32.to_le_bytes());
    digest.update(64u64.to_le_bytes());
    for frame in 0..64 {
        for channel in 0..2 {
            let value = if frame < 16 {
                0.0
            } else {
                fixture_sample_f32(channel, frame)
            };
            digest.update(value.to_bits().to_le_bytes());
        }
    }
    digest.finalize().into()
}

#[test]
fn freeze_checks_the_selected_cut_geometry_not_an_unrelated_bus() {
    let mut fixture = Fixture::new();
    apply(
        &mut fixture.control,
        ProjectOp::AddBus {
            kind: BusKind::Group,
            name: "unrelated".into(),
        },
    );
    let original = fixture.control.live();
    let routing = &original.routing;
    let master = routing.buses[&routing.master].strip;
    let other = routing
        .buses
        .values()
        .find(|b| b.kind == BusKind::Group)
        .unwrap()
        .strip;
    let cancel = CancellationToken::new();
    let destination = fixture.temp.0.join("do-not-publish.wav");
    for (strip, direction, allow) in [
        (other, PortDirection::Input, true),
        (fixture.strip, PortDirection::Input, false),
        (master, PortDirection::Output, false),
    ] {
        let mut project = original.clone();
        let changed = port(&project, strip, direction);
        project.routing.ports.get_mut(&changed).unwrap().channels = 1;
        project.validate_references().unwrap();
        assert_eq!(project.routing.port_channel_count(), None);
        let controller = ProjectController::new(project, Box::new(CounterIdGenerator::new(1000)));
        let before = controller.live().clone();
        let revision = controller.live_revision();
        let cut = FreezeIntent::prepare(
            &controller,
            fixture.temp.0.join("media"),
            fixture.track,
            ENGINE,
            &cancel,
        );
        if allow {
            let intent = cut.unwrap();
            let mut stage = intent.stage_wav(&destination, &cancel).unwrap();
            let receipt = stage.verify_for(&controller, &cancel).unwrap();
            assert_eq!((receipt.channels, receipt.frames), (2, 64));
            assert_eq!(receipt.pcm_sha256, expected_frozen_pcm());
        } else {
            assert!(matches!(cut, Err(FreezeError::EngineFormat)));
        }
        assert!(!destination.exists());
        assert_eq!(controller.live(), &before);
        assert_eq!(controller.live_revision(), revision);
    }
}

#[test]
fn freeze_stage_keeps_both_pre_fader_channels_and_does_not_replace_anything() {
    let mut fixture = Fixture::new();
    let control = &mut fixture.control;
    let fader = control
        .live()
        .control
        .targets
        .values()
        .find(|target| {
            target.owner == synvelis_project::ControlOwner::Strip(fixture.strip)
                && target.role == synvelis_project::ParameterRole::Fader
        })
        .unwrap()
        .id;
    apply(
        control,
        ProjectOp::SetParameterBase {
            target: fader,
            value: 0.25,
        },
    );
    apply(
        control,
        ProjectOp::SetStripPan {
            strip_id: fixture.strip,
            pan: 0.0,
        },
    );
    let actual_project = fixture.control.live().clone();
    let revision = fixture.control.live_revision();
    let original = fs::read(&fixture.imported.blob.path).unwrap();

    let stage_root = fixture.temp.0.join("private-freeze-stage");
    fs::create_dir(&stage_root).unwrap();
    let destination = stage_root.join("do-not-replace.wav");
    fs::write(&destination, b"preexisting destination").unwrap();

    let cancel = CancellationToken::new();
    let intent = fixture.prepare(&cancel).unwrap();
    {
        let mut stage = intent.stage_wav(&destination, &cancel).unwrap();
        let second = intent.stage_wav(&destination, &cancel).unwrap();
        let receipt = stage.verify_for(&fixture.control, &cancel).unwrap();
        assert_eq!(receipt, second.receipt());
        assert_eq!(receipt.track, fixture.track);
        assert_eq!(receipt.frames, 64);
        assert_eq!((receipt.sample_rate, receipt.channels), (48_000, 2));
        assert_eq!(receipt.pcm_sha256, expected_frozen_pcm());
        assert_eq!(fs::read(&destination).unwrap(), b"preexisting destination");
    }
    assert_eq!(fs::read_dir(stage_root).unwrap().count(), 1);
    assert_eq!(fixture.control.live(), &actual_project);
    assert_eq!(fixture.control.live_revision(), revision);
    assert_eq!(fs::read(&fixture.imported.blob.path).unwrap(), original);
}

#[test]
fn freeze_stage_refuses_stale_foreign_and_changed_input_without_authorizing_a_swap() {
    use synvelis_render::track_freeze::FreezeStageError;
    let mut fixture = Fixture::new();
    let cancel = CancellationToken::new();
    apply(
        &mut fixture.control,
        ProjectOp::SetStripPan {
            strip_id: fixture.strip,
            pan: 0.25,
        },
    );
    let intent = fixture.prepare(&cancel).unwrap();
    let not_created = fixture.temp.0.join("private-stage-name.wav");
    let mut stage = intent.stage_wav(&not_created, &cancel).unwrap();
    let original = stage.receipt().clone();
    let mut foreign = fixture.control.live().clone();
    foreign.project_id = ProjectId::new(8080);
    let foreign = ProjectController::new(foreign, Box::new(CounterIdGenerator::new(500)));
    assert!(matches!(
        stage.verify_for(&foreign, &cancel),
        Err(FreezeStageError::Intent(FreezeError::Stale))
    ));

    apply(
        &mut fixture.control,
        ProjectOp::SetStripPan {
            strip_id: fixture.strip,
            pan: 0.75,
        },
    );
    assert!(matches!(
        stage.verify_for(&fixture.control, &cancel),
        Err(FreezeStageError::Intent(FreezeError::Stale))
    ));
    let next = fixture.prepare(&cancel).unwrap();
    let mut next_stage = next.stage_wav(&not_created, &cancel).unwrap();
    assert_eq!(next_stage.receipt().recipe, original.recipe);
    assert_eq!(next_stage.receipt().wav_sha256, original.wav_sha256);
    assert_ne!(next_stage.receipt().revision, original.revision);

    let revision = fixture.control.live_revision();
    let project = fixture.control.live().clone();
    // Replace bytes at the same path; recheck never trusts the prior FD or
    // an otherwise unchanged path. A newly staged attempt also refuses.
    fs::write(&fixture.imported.blob.path, b"changed PCM blob").unwrap();
    for result in [
        next_stage.verify_for(&fixture.control, &cancel).map(|_| ()),
        next.stage_wav(&not_created, &cancel).map(|_| ()),
    ] {
        assert!(matches!(
            result,
            Err(FreezeStageError::Source {
                error: ResolveError::HashMismatch { .. },
                ..
            })
        ));
    }
    assert_eq!(fixture.control.live(), &project);
    assert_eq!(fixture.control.live_revision(), revision);
    assert!(!not_created.exists());
}

#[cfg(unix)]
#[test]
fn freeze_stage_rechecks_owned_sealed_bytes_and_handles_cancel_without_publishing() {
    use synvelis_render::track_freeze::FreezeStageError;
    let fixture = Fixture::new();
    let cancel = CancellationToken::new();
    let intent = fixture.prepare(&cancel).unwrap();
    let directory = fixture.temp.0.join("isolated-stage");
    fs::create_dir(&directory).unwrap();
    let destination = directory.join("never-published.wav");

    let stopped = CancellationToken::new();
    stopped.cancel();
    assert!(matches!(
        intent.stage_wav(&destination, &stopped),
        Err(FreezeStageError::Cancelled)
    ));
    assert_eq!(fs::read_dir(&directory).unwrap().count(), 0);
    {
        let mut stage = intent.stage_wav(&destination, &cancel).unwrap();
        let entries: Vec<_> = fs::read_dir(&directory)
            .unwrap()
            .map(|item| item.unwrap().path())
            .collect();
        let [owned] = entries.as_slice() else {
            panic!("expected one owned staging file");
        };
        assert_ne!(owned, &destination);
        let mut bytes = fs::read(owned).unwrap();
        assert_eq!(bytes.len() as u64, stage.receipt().byte_len);
        *bytes.last_mut().unwrap() ^= 1;
        fs::write(owned, bytes).unwrap();
        assert!(matches!(
            stage.verify_for(&fixture.control, &cancel),
            Err(FreezeStageError::Integrity)
        ));
        assert!(!destination.exists());
    }
    assert_eq!(fs::read_dir(&directory).unwrap().count(), 0);
}

#[test]
fn staged_freeze_requires_the_original_live_controller_baseline() {
    let mut fixture = Fixture::new();
    let cancel = CancellationToken::new();
    let pin = fixture.prepare(&cancel).unwrap();
    let destination = fixture.temp.0.join("must-not-publish.wav");
    let mut stage = pin.stage_wav(&destination, &cancel).unwrap();

    let mut store = InMemoryStore::new();
    fixture.control.save(&mut store).unwrap();
    // A save alone preserves authority for this unchanged original.
    pin.recheck(&fixture.control, &cancel).unwrap();
    stage.verify_for(&fixture.control, &cancel).unwrap();
    let before = fixture.control.live().clone();
    let revision = fixture.control.live_revision();
    let wrong = ProjectController::new_at_revision(
        before.clone(),
        revision,
        Box::new(CounterIdGenerator::new(1)),
    );
    assert_eq!(wrong.live(), fixture.control.live());
    assert_eq!(wrong.live_revision(), revision);
    assert!(matches!(
        pin.recheck(&wrong, &cancel),
        Err(FreezeError::Stale)
    ));
    assert!(matches!(
        stage.verify_for(&wrong, &cancel),
        Err(FreezeStageError::Intent(FreezeError::Stale))
    ));
    assert!(matches!(
        stage.detach_for(&wrong, u64::MAX, &cancel),
        Err(FreezeStageError::Intent(FreezeError::Stale))
    ));

    fixture.control.load(&store).unwrap();
    assert_eq!(fixture.control.live(), &before);
    assert_eq!(fixture.control.live_revision(), revision);
    assert!(matches!(
        stage.detach_for(&fixture.control, u64::MAX, &cancel),
        Err(FreezeStageError::Intent(FreezeError::Stale))
    ));
    assert!(!destination.exists());
    fixture
        .prepare(&cancel)
        .unwrap()
        .recheck(&fixture.control, &cancel)
        .unwrap();
}

#[test]
fn reopened_freeze_wav_matches_verified_pcm_even_without_original() {
    use sha2::{Digest, Sha256};
    use synvelis_player::freeze_wav::verify_freeze_wav;
    use synvelis_project::freeze_wav::FreezeWavFacts;

    let fixture = Fixture::new();
    let cancel = CancellationToken::new();
    let intent = fixture.prepare(&cancel).unwrap();
    let destination = fixture.temp.0.join("unpublished.wav");
    let mut stage = intent.stage_wav(&destination, &cancel).unwrap();
    let snapshot = stage
        .detach_for(&fixture.control, u64::MAX, &cancel)
        .unwrap();
    let facts = snapshot.receipt().output_facts();
    assert_eq!(facts.pcm_sha256, expected_frozen_pcm());
    drop(stage);
    fs::remove_file(&fixture.imported.blob.path).unwrap();
    assert!(!destination.exists());

    let bytes = snapshot.as_bytes().to_vec();
    let verified = verify_freeze_wav(bytes.clone(), facts, None, &cancel).unwrap();
    assert_eq!(verified.facts(), facts);
    let mut reader = verified.into_reader().unwrap();
    let mut left = [0.0f32; 64];
    let mut right = [0.0f32; 64];
    let read = reader
        .read_planar(&mut [&mut left, &mut right], 64)
        .unwrap();
    assert_eq!(read.frames, 64);
    for (channel, plane) in [&left, &right].into_iter().enumerate() {
        for (frame, sample) in plane.iter().enumerate() {
            let expected = if frame < 16 {
                0.0
            } else {
                fixture_sample_f32(channel, frame)
            };
            assert_eq!(sample.to_bits(), expected.to_bits());
        }
    }

    // Matching complete WAV bytes must not launder incorrect decoded evidence.
    for forged in [
        FreezeWavFacts {
            frames: facts.frames + 1,
            ..facts
        },
        FreezeWavFacts {
            channels: 1,
            ..facts
        },
        FreezeWavFacts {
            sample_rate: 44_100,
            ..facts
        },
        FreezeWavFacts {
            byte_len: facts.byte_len - 1,
            ..facts
        },
        FreezeWavFacts {
            pcm_sha256: [0; 32],
            ..facts
        },
    ] {
        assert!(matches!(
            verify_freeze_wav(bytes.clone(), forged, None, &cancel),
            Err(ResolveError::Corrupt { .. })
        ));
    }

    let mut changed = bytes.clone();
    let data = changed.windows(4).position(|part| part == b"data").unwrap() + 8;
    changed[data + 16 * 2 * 4 + 1] ^= 16;
    assert!(matches!(
        verify_freeze_wav(changed.clone(), facts, None, &cancel),
        Err(ResolveError::Corrupt { .. })
    ));
    let forged = FreezeWavFacts {
        wav_sha256: Sha256::digest(&changed).into(),
        ..facts
    };
    assert!(matches!(
        verify_freeze_wav(changed, forged, None, &cancel),
        Err(ResolveError::Corrupt { .. })
    ));

    let false_pcm = vec![vec![0.0; 64]; 2];
    assert!(matches!(
        verify_freeze_wav(bytes.clone(), facts, Some(&false_pcm), &cancel),
        Err(ResolveError::Corrupt { .. })
    ));
    cancel.cancel();
    assert!(matches!(
        verify_freeze_wav(bytes, facts, None, &cancel),
        Err(ResolveError::Cancelled)
    ));
}

fn staged_solo_safe_snapshot(
    fixture: &Fixture,
    label: &str,
) -> synvelis_render::track_freeze::FreezeWavSnapshot {
    let cancel = CancellationToken::new();
    let intent = fixture.prepare(&cancel).unwrap();
    let mut staged = intent
        .stage_wav(&fixture.temp.0.join(label), &cancel)
        .unwrap();
    staged
        .detach_for(&fixture.control, u64::MAX, &cancel)
        .unwrap()
}

#[test]
fn solo_safe_does_not_change_frozen_pre_fader_identity() {
    let mut fixture = Fixture::new();
    let baseline = staged_solo_safe_snapshot(&fixture, "safe-off.wav");
    let strip_id = fixture.strip;
    apply(
        &mut fixture.control,
        ProjectOp::SetStripSoloSafe {
            strip_id,
            solo_safe: true,
        },
    );
    let safe = staged_solo_safe_snapshot(&fixture, "safe-on.wav");
    let off = baseline.frozen_binding(SourceId::new(99_999));
    let on = safe.frozen_binding(SourceId::new(99_999));
    assert_eq!(off.recipe, on.recipe);
    assert_eq!(off.output, on.output);
    assert_eq!(baseline.as_bytes(), safe.as_bytes());
    // Independent historical observation from exact main 6bbfb961
    // before the fix (hosted job 160046955124); default false is unchanged.
    assert_eq!(off.authoring.to_string(), LEGACY_SAFE_OFF);
    assert_eq!(on.authoring.to_string(), LEGACY_SAFE_OFF);
}

const LEGACY_SAFE_OFF: &str =
    "sha256:22ef8286016ac5df198185d0aa2b21bb234389464ac310e8d6654809ae4996e1";
const LEGACY_SAFE_ON: &str =
    "sha256:b21e63f97432882e3bbe8e0a114dd7dc056dd17c2e28bb0f1193acb659b525c7";

fn legacy_safe_frozen_controller(
    fixture: &mut Fixture,
) -> (
    ProjectController,
    synvelis_project::track_freeze::FrozenTrack,
    PathBuf,
) {
    // Reproduce the precise older producer fixture, not a hash from the
    // new normalization. Stage real bytes and use the observed old digest.
    let strip_id = fixture.strip;
    apply(
        &mut fixture.control,
        ProjectOp::SetStripSoloSafe {
            strip_id,
            solo_safe: true,
        },
    );
    let snapshot = staged_solo_safe_snapshot(fixture, "legacy-safe.wav");
    let mut binding = snapshot.frozen_binding(SourceId::new(99_999));
    assert_eq!(binding.authoring.to_string(), LEGACY_SAFE_OFF);
    let digest = binding.artifact_digest.to_string();
    let media = fixture.temp.0.join("media");
    let artifact = media
        .join("blobs/sha256")
        .join(digest.strip_prefix("sha256:").unwrap());
    fs::create_dir_all(artifact.parent().unwrap()).unwrap();
    fs::write(&artifact, snapshot.as_bytes()).unwrap();
    apply(
        &mut fixture.control,
        ProjectOp::RegisterAsset {
            digest: digest.clone(),
        },
    );
    let asset_id = *fixture.control.live().assets.keys().next_back().unwrap();
    apply(
        &mut fixture.control,
        ProjectOp::RegisterSource {
            asset_id,
            content_digest: digest,
        },
    );
    let source_id = *fixture.control.live().sources.keys().next_back().unwrap();
    apply(
        &mut fixture.control,
        ProjectOp::SetSourceState {
            source_id,
            state: synvelis_project::SourceState::Verified,
        },
    );
    binding.artifact_source = source_id;
    binding.authoring = LEGACY_SAFE_ON.parse().unwrap();

    let mut historical = fixture.control.live().clone();
    binding.validate_for(&historical).unwrap();
    historical
        .frozen_tracks
        .insert(fixture.track, binding.clone());
    historical.validate_references().unwrap();
    let controller = ProjectController::new_at_revision(
        historical,
        fixture.control.live_revision(),
        Box::new(CounterIdGenerator::new(100_000)),
    );
    (controller, binding, media)
}

#[test]
fn legacy_true_solo_safe_identity_reopens_both_policies_without_relaxing_cut_or_recipe() {
    use synvelis_player::freeze_wav::prepare_frozen_playback;
    use synvelis_project::{ContentDigest, DirectoryBundleStore};

    let mut fixture = Fixture::new();
    let (mut historical, binding, media) = legacy_safe_frozen_controller(&mut fixture);
    // An existing verified old true binding is accepted across an actual
    // policy edit, one undo/redo, and a fresh persisted Project load.
    let strip_id = fixture.strip;
    apply(
        &mut historical,
        ProjectOp::SetStripSoloSafe {
            strip_id,
            solo_safe: false,
        },
    );
    assert_eq!(historical.live().frozen_tracks[&fixture.track], binding);
    assert!(historical.undo().unwrap());
    assert!(historical.live().routing.strips[&strip_id].solo_safe);
    assert!(historical.redo().unwrap());
    assert!(!historical.live().routing.strips[&strip_id].solo_safe);
    let mut store =
        DirectoryBundleStore::create(&fixture.temp.0.join("legacy-safe-bundle")).unwrap();
    historical.save(&mut store).unwrap();
    let mut reopened = ProjectController::new(
        Project::new(ProjectId::new(1046), "reopen legacy"),
        Box::new(CounterIdGenerator::new(1)),
    );
    reopened.load(&store).unwrap();
    assert_eq!(reopened.live().frozen_tracks[&fixture.track], binding);
    assert!(!reopened.live().routing.strips[&strip_id].solo_safe);

    let cancel = CancellationToken::new();
    let ready = prepare_frozen_playback(reopened.live(), &binding, &media, &cancel).unwrap();
    assert_eq!(ready.facts(), binding.output);
    assert_eq!(ready.digest(), binding.artifact_digest);
    let mut reader = ready.into_reader().unwrap();
    let mut left = [0.0_f32; 64];
    let mut right = [0.0_f32; 64];
    assert_eq!(
        reader
            .read_planar(&mut [&mut left, &mut right], 64)
            .unwrap()
            .frames,
        64
    );
    for (channel, plane) in [&left, &right].into_iter().enumerate() {
        for (frame, sample) in plane.iter().enumerate() {
            let expected = if frame < 16 {
                0.0
            } else {
                fixture_sample_f32(channel, frame)
            };
            assert_eq!(sample.to_bits(), expected.to_bits());
        }
    }
    // The historical digest alone cannot authorize altered inputs,
    // recipe, or a genuinely changed pre-cut layout.
    let mut invalid_recipe = binding.clone();
    invalid_recipe.recipe = ContentDigest::sha256(b"not the frozen recipe");
    let mut invalid_input = binding.clone();
    invalid_input
        .inputs
        .get_mut(&fixture.imported.commit.source_id)
        .unwrap()
        .digest = ContentDigest::sha256(b"changed original");
    let mut invalid_authoring = binding.clone();
    invalid_authoring.authoring = ContentDigest::sha256(b"not a valid old cut");
    let mut changed = reopened.live().clone();
    changed.clips.values_mut().next().unwrap().muted = true;
    assert!(binding.validate_for(&changed).is_err());
    for invalid in [invalid_recipe, invalid_input, invalid_authoring] {
        assert!(invalid.validate_for(reopened.live()).is_err());
        assert!(prepare_frozen_playback(reopened.live(), &invalid, &media, &cancel).is_err());
    }
}
