//! Synchronous Format 0/1 SMPTE clips through the existing attached node.
use super::*;
use std::{fs, io::Read as _, num::NonZeroU32};
use synvelis_library::{LocalBlobDir, ObjectIdentity, ProjectBlobStore as _};
use synvelis_player::midi::smpte::{
    NoteRefusal, SmptePlaybackError, compile_smpte_note_clip, stage_smpte_note_clip,
};
use synvelis_project::smf::{
    native_import::{
        NativeSmfProjectIntent, NativeSmfProjectOrigin, NativeSmfProjectPlan, SmpteSmfClipIntent,
        SmpteSmfPlacementBasis, SmpteSmfSourceError, commit_smpte_smf, place_smpte_smf_clip,
    },
    native_preview::NativeSmfSelection,
};

fn rate(hz: u32) -> NonZeroU32 {
    NonZeroU32::new(hz).unwrap()
}

fn saved_clip(bytes: &[u8], anchor: MediaTimeValue) -> (ProjectController, ClipId) {
    let mut c = controller();
    let resolver = SnapshotResolver::new();
    let cancel = SnapshotCancel::new();
    let origin = MediaTimeValue::new(7, 1, 1).unwrap(); // explicitly not the clip start
    let plan = NativeSmfProjectPlan::prepare(
        &c,
        &resolver,
        NativeSmfProjectIntent {
            project_id: c.live().project_id,
            expected_revision: c.live_revision(),
            selection: NativeSmfSelection::Synchronous,
            origin: NativeSmfProjectOrigin::Absolute(origin),
        },
        bytes.to_vec(),
        &cancel,
    )
    .unwrap();
    let registered = commit_smpte_smf(&mut c, &resolver, &plan, bytes, &cancel).unwrap();
    apply(
        &mut c,
        ProjectOp::AddTrack {
            name: "SMPTE".into(),
        },
    );
    let track_id = *c.live().tracks.keys().next().unwrap();
    apply(&mut c, ProjectOp::AddLane { track_id });
    let lane_id = c.live().tracks[&track_id].lane_ids[0];
    let basis = SmpteSmfPlacementBasis {
        import_id: registered.id,
        project_id: c.live().project_id,
        revision: c.live_revision().0,
        original_digest: c.live().smpte_smf_imports[&registered.id].original_digest(),
        absolute_origin: origin,
    };
    let id = place_smpte_smf_clip(
        &mut c,
        SmpteSmfClipIntent {
            basis,
            track_id,
            lane_id,
            absolute_origin: anchor,
        },
        bytes,
        rate(48_000),
    )
    .unwrap()
    .clip
    .id;
    let mut saved = InMemoryStore::new();
    c.save(&mut saved).unwrap();
    let mut reopened = controller();
    reopened.load(&saved).unwrap();
    (reopened, id)
}

fn off_velocity(channel: u8, key: u8, velocity: u8) -> MidiEvent {
    MidiEvent {
        group: MidiGroup::ZERO,
        channel: MidiChannel::new(channel).unwrap(),
        kind: MidiKind::NoteOff {
            key: NoteKey::new(key).unwrap(),
            velocity: MidiValue::from_u7(velocity),
        },
    }
}

#[test]
fn original_and_clip_anchor_drive_the_node_across_tracks() {
    // 30000/1001 frames/s, 80 ticks/frame => 20.02 engine frames/tick.
    // Clip origin is -0.5 engine frames, so ticks 1,2,50 -> 19,39,1000.
    let bytes = smf_file(
        1,
        0xe350,
        &[
            smf_mtrk(&[
                smf_ev(0, &smf_tempo(1_000_000)),
                smf_ev(1, &smf_note_on(4, 64, 91)),
                smf_ev(49, &smf_note_off(4, 64, 23)),
                smf_ev(0, &smf_eot()),
            ]),
            smf_mtrk(&[
                smf_ev(1, &smf_note_on(2, 60, 77)),
                smf_ev(1, &smf_note_on(2, 60, 0)),
                smf_ev(0, &smf_eot()),
            ]),
        ],
    );
    let (c, id) = saved_clip(&bytes, MediaTimeValue::new(-1, 1, 96_000).unwrap());
    let clip = c.live().smpte_smf_clips[&id];
    let original = c.live().smpte_smf_imports[&clip.import_id];
    let digest = &c.live().assets[&original.asset_id()].digest;
    let root = synvelis_test_support::test_tmp_dir()
        .join(format!("synvelis-129-smpte-{}", std::process::id()));
    let sha_dir = root.join("sha256");
    fs::create_dir_all(&sha_dir).unwrap();
    let path = sha_dir.join(digest.strip_prefix("sha256:").unwrap());
    fs::write(path, &bytes).unwrap();
    let read = LocalBlobDir::new(&root)
        .open(&ObjectIdentity::new(digest).unwrap())
        .unwrap();
    assert_eq!(read.byte_len, bytes.len() as u64);
    let mut raw = Vec::new();
    read.reader
        .take(read.byte_len + 1)
        .read_to_end(&mut raw)
        .unwrap();
    assert_eq!(raw, bytes);
    fs::remove_dir_all(root).unwrap();
    let frames = compile_smpte_note_clip(c.live(), id, &raw, rate(44_100)).unwrap();
    // floor((1001*tick/2400000 -1/96000) * 44100)
    assert_eq!(
        frames.iter().map(|e| e.0).collect::<Vec<_>>(),
        [17, 17, 36, 919]
    );
    let (mut driver, insert, delivered, _host) = driver_fixture(&c);
    let dispatch = driver.attached_dispatch(insert).unwrap();
    assert_eq!(
        stage_smpte_note_clip(dispatch, c.live(), id, &raw).unwrap(),
        4
    );
    let prior = dispatch.staged_midi().to_vec();
    assert!(matches!(
        stage_smpte_note_clip(dispatch, c.live(), id, &raw),
        Err(SmptePlaybackError::Occupied)
    ));
    assert_eq!(dispatch.staged_midi(), prior);
    driver.run(9, PumpPolicy::Every(1)).unwrap();
    assert_eq!(
        *delivered.lock().unwrap(),
        [
            mid(19, note_on(4, 64, 91)),
            mid(19, note_on(2, 60, 77)),
            mid(39, note_off(2, 60)),
            mid(1000, off_velocity(4, 64, 23))
        ]
    );
}

#[test]
fn original_or_asset_mismatch_cannot_stage_anything() {
    let bytes = smf_file(
        0,
        0xe728,
        &[smf_mtrk(&[
            smf_ev(1, &smf_note_on(3, 60, 99)),
            smf_ev(10, &smf_note_off(3, 60, 0)),
            smf_ev(0, &smf_eot()),
        ])],
    );
    let (c, id) = saved_clip(&bytes, MediaTimeValue::new(0, 1, 1).unwrap());
    let (mut driver, insert, _, _host) = driver_fixture(&c);
    let dispatch = driver.attached_dispatch(insert).unwrap();
    assert!(matches!(
        stage_smpte_note_clip(dispatch, c.live(), id, &[]),
        Err(SmptePlaybackError::Original(
            SmpteSmfSourceError::DigestMismatch
        ))
    ));
    let mut wrong = c.live().clone();
    let asset = wrong.smpte_smf_imports[&wrong.smpte_smf_clips[&id].import_id].asset_id();
    wrong.assets.get_mut(&asset).unwrap().digest = "0".repeat(64);
    assert!(matches!(
        stage_smpte_note_clip(dispatch, &wrong, id, &bytes),
        Err(SmptePlaybackError::Original(
            SmpteSmfSourceError::AssetMismatch
        ))
    ));
    let mut detached = c.live().clone();
    detached
        .lanes
        .get_mut(&detached.smpte_smf_clips[&id].lane_id)
        .unwrap()
        .clip_ids
        .clear();
    assert!(matches!(
        stage_smpte_note_clip(dispatch, &detached, id, &bytes),
        Err(SmptePlaybackError::Binding)
    ));
    assert_eq!(dispatch.staged_midi(), []);
}

#[test]
fn refuses_unsupported_or_unrepresentable_records_atomically() {
    let on = smf_note_on(3, 60, 91);
    let off = smf_note_off(3, 60, 0);
    for (items, reason, ordinal) in [
        (
            vec![smf_ev(1, &on), smf_ev(2, &on)],
            NoteRefusal::OverlappingOn,
            1,
        ),
        (vec![smf_ev(1, &off)], NoteRefusal::UnmatchedOff, 0),
        (vec![smf_ev(1, &on)], NoteRefusal::Unreleased, 0),
        (
            vec![smf_ev(1, &on), smf_ev(0, &off)],
            NoteRefusal::CollapsedDuration,
            1,
        ),
        (
            vec![smf_ev(1, &on), smf_ev(1, &smf_cc(3, 64, 127))],
            NoteRefusal::UnsupportedMessage,
            1,
        ),
        (
            vec![smf_ev(1, &[0xf0, 2, 0x01, 0xf7])],
            NoteRefusal::UnsupportedMessage,
            0,
        ),
        (
            vec![smf_ev(1, &smf_meta(0x21, &[1]))],
            NoteRefusal::UnsupportedMessage,
            0,
        ),
    ] {
        let mut events = items;
        events.push(smf_ev(1, &smf_eot()));
        let bytes = smf_file(0, 0xe728, &[smf_mtrk(&events)]);
        let (c, id) = saved_clip(&bytes, MediaTimeValue::new(0, 1, 1).unwrap());
        let (mut driver, insert, _, _host) = driver_fixture(&c);
        let dispatch = driver.attached_dispatch(insert).unwrap();
        assert!(
            matches!(stage_smpte_note_clip(dispatch,c.live(),id,&bytes),Err(SmptePlaybackError::Record{track:0,ordinal:o,reason:r}) if (r,o)==(reason,ordinal))
        );
        assert_eq!(dispatch.staged_midi(), []);
    }
}

#[test]
fn loop_seek_and_panic_use_existing_node_ledger() {
    // 25 FPS x 40 ticks/frame = 1000 ticks/s at 48k. One long note [48,4800).
    let bytes = smf_file(
        0,
        0xe728,
        &[smf_mtrk(&[
            smf_ev(1, &smf_note_on(3, 62, 99)),
            smf_ev(99, &smf_note_off(3, 62, 0)),
            smf_ev(0, &smf_eot()),
        ])],
    );
    let (c, id) = saved_clip(&bytes, MediaTimeValue::new(0, 1, 1).unwrap());
    let (mut driver, insert, delivered, _host) = driver_fixture(&c);
    stage_smpte_note_clip(
        driver.attached_dispatch(insert).unwrap(),
        c.live(),
        id,
        &bytes,
    )
    .unwrap();
    driver.set_loop(256, 512).unwrap();
    driver.run(5, PumpPolicy::Every(1)).unwrap(); // wraps to 256: release + chase.
    driver.clear_loop().unwrap();
    driver.seek(2048).unwrap();
    driver.run(1, PumpPolicy::Every(1)).unwrap();
    driver.panic().unwrap();
    driver.run(1, PumpPolicy::Every(1)).unwrap();
    assert_eq!(
        *delivered.lock().unwrap(),
        [
            mid(48, note_on(3, 62, 99)),
            mid(256, note_off(3, 62)),
            mid(256, note_on(3, 62, 99)),
            mid(2048, note_off(3, 62)),
            mid(2048, note_on(3, 62, 99)),
            mid(0, note_off(3, 62))
        ]
    );
}

#[test]
fn pending_replacement_is_not_an_available_instrument_slot() {
    use ruviform_media_core::ScheduleCorrelationToken;
    use synvelis_player::dispatch::ScheduledPlanKind;
    let bytes = smf_file(
        0,
        0xe728,
        &[smf_mtrk(&[
            smf_ev(1, &smf_note_on(0, 60, 90)),
            smf_ev(1, &smf_note_off(0, 60, 0)),
            smf_ev(0, &smf_eot()),
        ])],
    );
    let (c, id) = saved_clip(&bytes, MediaTimeValue::new(0, 1, 1).unwrap());
    let (mut driver, insert, _, _host) = driver_fixture(&c);
    let dispatch = driver.attached_dispatch(insert).unwrap();
    let reserved = dispatch
        .mint_midi_plan(&[(0, note_on(2, 63, 100)), (100, note_off(2, 63))])
        .unwrap();
    let correlation = ScheduleCorrelationToken::new(19);
    dispatch.prepare_scheduled_install(
        correlation,
        ScheduledPlanKind::MidiClip,
        reserved,
        EngineFrame::new(ClockEpochId::new(1), 128),
    );
    assert_eq!(dispatch.staged_midi(), []); // pending owner is not a live/staged plan
    assert!(matches!(
        stage_smpte_note_clip(dispatch, c.live(), id, &bytes),
        Err(SmptePlaybackError::Occupied)
    ));
    dispatch.rollback_prepared_installs(&[correlation]);
    assert_eq!(
        stage_smpte_note_clip(dispatch, c.live(), id, &bytes).unwrap(),
        2
    );
}
