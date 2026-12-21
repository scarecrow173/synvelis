//! Actual SF2 parser, product MIDI planning and offline PCM audition.
//! The first-party 2.01 bank contains a 96-frame triangle, 46 guard samples,
//! and two presets: 0:0 (Baseline), 7:18 (Audition triangle). No external bank.
use ruviform_io_sf2::{BankIdentity, Error as BankError};
use ruviform_media_core::{MidiChannel, MidiKind};
use synvelis_player::offline_instrument::{
    AuditionError, AuditionInstrument, PcmPreparationError, PreparedAudition,
};
use synvelis_project::{
    MidiCompRegionId, MidiCompSelection, MidiControllerEvent, MidiControllerKind,
    MidiControllerLane, MidiControllerLanes, MidiDivision, MidiNote, MidiPhraseRegion, MidiRange,
    MidiSource, MidiTick, MusicalRange, MusicalTick, NoteId, Project, ProjectId, SourceId,
};

const BANK: &[u8] = include_bytes!("fixtures/audition-triangle.sf2");
const BANK_LEN: u64 = 776;
const BANK_DIGEST: [u8; 32] = [
    0xde, 0xb2, 0xf9, 0x46, 0x5c, 0x22, 0x39, 0xfe, 0x68, 0x45, 0xb5, 0x38, 0xe9, 0x7c, 0xfd, 0xa6,
    0x15, 0xef, 0x86, 0x16, 0x38, 0x90, 0x7b, 0xaa, 0xcd, 0x02, 0x65, 0x35, 0x13, 0x01, 0x79, 0xaf,
];
const CH: u8 = 3;

fn instrument() -> AuditionInstrument {
    AuditionInstrument {
        bank_identity: BankIdentity {
            byte_len: BANK_LEN,
            sha256: BANK_DIGEST,
        },
        bank: 7,
        program: 18,
    }
}

fn tick(value: i64) -> MidiTick {
    MidiTick::new(value).unwrap()
}

fn material() -> (Project, MidiCompSelection, MidiControllerLanes) {
    let mut prj = Project::new(ProjectId::new(1), "Explicit audition");
    // 120 BPM, 24,000 ticks/quarter, 48 kHz: exactly one frame per tick.
    prj.ppqn.0 = 24_000;
    prj.tempo_map.ppqn = 24_000;
    let id = SourceId::new(1);
    let notes = [(0, 255), (255, 1)]
        .into_iter()
        .zip([5, 6])
        .map(|((start, len), id)| {
            let id = NoteId::new(id);
            (
                id,
                MidiNote {
                    id,
                    key: 60,
                    velocity: 100,
                    start: tick(start),
                    len: tick(len),
                },
            )
        })
        .collect();
    prj.midi_sources.insert(
        id,
        MidiSource {
            id,
            division: MidiDivision::ppqn(24_000).unwrap(),
            notes,
        },
    );
    let selection = MidiCompSelection {
        regions: vec![MidiPhraseRegion {
            id: MidiCompRegionId::new(3),
            source_id: id,
            phrase: MidiRange::try_new(tick(0), tick(256)).unwrap(),
            project_range: MusicalRange::try_new(MusicalTick::new(0), MusicalTick::new(256))
                .unwrap(),
        }],
    };
    let lanes = MidiControllerLanes {
        lanes: vec![MidiControllerLane {
            source_id: id,
            events: vec![MidiControllerEvent {
                tick: tick(0),
                channel: CH,
                kind: MidiControllerKind::Cc(11),
                value: 76,
            }],
        }],
    };
    (prj, selection, lanes)
}

#[test]
fn chosen_bank_and_ordered_midi_are_detached_from_master_state() {
    let (project, selection, lanes) = material();
    let before = project.clone();
    let plan = PreparedAudition::prepare(
        BANK,
        instrument(),
        &project,
        &selection,
        &lanes,
        MidiChannel::new(CH).unwrap(),
    )
    .unwrap();
    assert_eq!(plan.instrument(), instrument());
    assert_eq!(
        (
            plan.preset().bank,
            plan.preset().program,
            plan.preset().ordinal
        ),
        (7, 18, 1)
    );
    assert_eq!(plan.preset().name, "Audition triangle");
    assert!(std::ptr::eq(plan.bank_bytes(), BANK));
    let window = plan.events_in(0..257);
    let observed: Vec<_> = window
        .iter()
        .map(|(frame, e)| {
            assert_eq!(e.channel.get(), CH);
            (
                *frame,
                match e.kind {
                    MidiKind::ControlChange { controller, .. } => controller.get(),
                    MidiKind::NoteOn { .. } => 0x90,
                    MidiKind::NoteOff { .. } => 0x80,
                    _ => panic!("unexpected fixture event"),
                },
            )
        })
        .collect();
    assert_eq!(
        observed,
        [
            (0, 11),
            (0, 0x90),
            (255, 0x80),
            (255, 0x90),
            (256, 0x80),
            (256, 123)
        ]
    );
    for width in [1, 31, 128, 255, 256] {
        let mut split = Vec::new();
        let mut start = 0;
        while start < 257 {
            let end = (start + width).min(257);
            split.extend_from_slice(plan.events_in(start..end));
            start = end;
        }
        assert_eq!(split.as_slice(), window);
    }
    assert_eq!(plan.events_in(255..255), []);
    assert_eq!(project, before);
}

#[test]
fn changed_bank_missing_preset_and_invalid_selection_do_not_fall_back() {
    let (project, selection, lanes) = material();
    let before = project.clone();
    let ch = MidiChannel::new(0).unwrap();
    let mut changed = BANK.to_vec();
    let i = changed.windows(4).position(|id| id == b"smpl").unwrap() + 8;
    changed[i] ^= 1;
    let prepare =
        |bytes, inst, sel| PreparedAudition::prepare(bytes, inst, &project, sel, &lanes, ch);
    assert!(matches!(
        prepare(&changed, instrument(), &selection),
        Err(AuditionError::Bank(BankError::DigestMismatch))
    ));
    for (bank, program, err) in [
        (7, 0, BankError::MissingPreset),
        (0, 18, BankError::MissingPreset),
        (16_384, 18, BankError::InvalidKey),
        (7, 128, BankError::InvalidKey),
    ] {
        let request = AuditionInstrument {
            bank,
            program,
            ..instrument()
        };
        assert!(matches!(prepare(BANK,request,&selection),Err(AuditionError::Bank(e)) if e==err));
    }
    let mut missing = selection.clone();
    missing.regions[0].source_id = SourceId::new(99);
    assert!(matches!(
        prepare(BANK, instrument(), &missing),
        Err(AuditionError::Selection(_))
    ));
    assert_eq!(project, before);
}

fn prepare_pcm<'a>(
    bytes: &'a [u8],
    project: &Project,
    selection: &MidiCompSelection,
    lanes: &MidiControllerLanes,
) -> synvelis_player::offline_instrument::PreparedPcmAudition<'a> {
    PreparedAudition::prepare(
        bytes,
        instrument(),
        project,
        selection,
        lanes,
        MidiChannel::new(CH).unwrap(),
    )
    .unwrap()
    .prepare_pcm()
    .unwrap()
}

#[test]
fn offline_pcm_matches_fixture_oracle_across_0_255_256_and_preserves_project() {
    let (project, selection, mut lanes) = material();
    let before = project.clone();
    lanes.lanes[0].events[0].kind = MidiControllerKind::Cc(7);
    let preview = prepare_pcm(BANK, &project, &selection, &lanes);
    let recipe = preview.recipe();
    assert_eq!(
        (recipe.renderer, recipe.sample_rate, recipe.channels),
        ("ruviform/sf2-dry-pcm16-v1", 48_000, 2)
    );
    assert_eq!((recipe.bank, recipe.program, recipe.ordinal), (7, 18, 1));
    assert_eq!(recipe.identity, instrument().bank_identity);

    let whole = preview.start().render(352).unwrap().stereo;
    // First party RIFF sample[48] = -3072; root key 60 at 48 kHz means no
    // resampling. Default envelope: delay=47 frames and attack=47 frames.
    // Same-frame CC7 happens before NoteOn; its gain is part of the oracle.
    let expected = (-3072.0_f32 / 32768.0)
        * (1.0 / 47.0)
        * (76.0_f32 / 127.0).powi(2)
        * (100.0_f32 / 127.0).powi(2)
        * std::f32::consts::FRAC_1_SQRT_2;
    for channel in whole[48] {
        assert!((channel - expected).abs() < 1.0e-8);
    }
    assert!(
        whole[..48]
            .iter()
            .all(|frame| frame.map(f32::to_bits) == [0; 2])
    );
    assert!(
        whole[256..]
            .iter()
            .all(|frame| frame.map(f32::to_bits) == [0; 2])
    );

    for sizes in [&[352][..], &[255, 1, 96], &[256, 96], &[1, 254, 1, 1, 95]] {
        let mut session = preview.start();
        let mut split = Vec::new();
        for &frames in sizes {
            let start = session.frame();
            let output = session.render(frames).unwrap();
            assert_eq!(output.start, start);
            assert_eq!(output.recipe, recipe);
            split.extend(output.stereo);
        }
        assert_eq!(split, whole);
        assert_eq!(session.voice_count(), 0);
    }
    let mut boundary = preview.start();
    boundary.render(255).unwrap();
    assert_eq!(boundary.voice_count(), 0);
    boundary.render(1).unwrap();
    assert_eq!(boundary.voice_count(), 1, "note-on at 255 was lost");
    boundary.render(1).unwrap();
    assert_eq!(boundary.voice_count(), 0, "terminal panic was not applied");
    assert_eq!(project, before);
}

#[test]
fn stop_and_seek_clear_voices_without_chasing_or_touching_project() {
    let (project, selection, mut lanes) = material();
    let before = project.clone();
    lanes.lanes[0].events[0].kind = MidiControllerKind::Cc(7);
    let preview = prepare_pcm(BANK, &project, &selection, &lanes);
    let mut playback = preview.start();
    assert!(playback.render(55).unwrap().stereo[48][0] < 0.0);
    assert_eq!(playback.voice_count(), 1);
    playback.stop();
    assert_eq!(playback.voice_count(), 0);
    assert_eq!(playback.render(300).unwrap().stereo, vec![[0.0; 2]; 300]);

    playback.seek(0);
    playback.render(55).unwrap();
    assert_eq!(playback.voice_count(), 1);
    playback.seek(80);
    assert_eq!(playback.voice_count(), 0);
    assert_eq!(playback.render(30).unwrap().stereo, vec![[0.0; 2]; 30]);
    assert_eq!(project, before);
}

#[test]
fn voice_65_fails_the_block_without_stealing_or_advancing() {
    let (mut project, selection, mut lanes) = material();
    lanes.lanes[0].events[0].kind = MidiControllerKind::Cc(7);
    project
        .midi_sources
        .get_mut(&SourceId::new(1))
        .unwrap()
        .notes = (0u8..65)
        .map(|key| {
            let id = NoteId::new(u128::from(key) + 1);
            let start = i64::from(key == 64);
            (
                id,
                MidiNote {
                    id,
                    key,
                    velocity: 100,
                    start: tick(start),
                    len: tick(128),
                },
            )
        })
        .collect();
    let before = project.clone();
    let preview = prepare_pcm(BANK, &project, &selection, &lanes);
    let mut playback = preview.start();
    assert_eq!(playback.render(1).unwrap().stereo, vec![[0.0; 2]]);
    assert_eq!(playback.voice_count(), 64);
    assert!(matches!(
        playback.render(1),
        Err(ruviform_io_sf2::offline::RenderError::CapacityExceeded {
            active: 64,
            requested: 1
        })
    ));
    assert_eq!(playback.frame(), 1);
    assert_eq!(playback.voice_count(), 64);
    let mut whole = preview.start();
    assert!(whole.render(2).is_err());
    assert_eq!(whole.frame(), 0);
    assert_eq!(whole.voice_count(), 0);
    assert_eq!(project, before);
}

#[test]
fn authored_controllers_cannot_be_mistaken_for_the_generated_panic() {
    let (project, selection, mut lanes) = material();
    for cc in [11, 123] {
        lanes.lanes[0].events[0].kind = MidiControllerKind::Cc(cc);
        lanes.lanes[0].events[0].value = 0;
        let plan = PreparedAudition::prepare(
            BANK,
            instrument(),
            &project,
            &selection,
            &lanes,
            MidiChannel::new(CH).unwrap(),
        )
        .unwrap();
        assert!(matches!(
            plan.prepare_pcm(),
            Err(PcmPreparationError::UnsupportedMidi(MidiKind::ControlChange { controller, .. }))
                if controller.get() == cc
        ));
    }
}

#[test]
fn note_off_renders_release_without_releasing_future_notes() {
    let (mut project, selection, mut lanes) = material();
    lanes.lanes[0].events[0].kind = MidiControllerKind::Cc(7);
    let source = project.midi_sources.get_mut(&SourceId::new(1)).unwrap();
    source.notes.get_mut(&NoteId::new(5)).unwrap().len = tick(65);
    let preview = prepare_pcm(BANK, &project, &selection, &lanes);
    let mut session = preview.start();
    session.render(65).unwrap();
    let released = session.render(31).unwrap().stereo;
    assert!(released[0][0] > 0.0);
    assert!(released[5][0] < released[0][0], "release did not decay");
    assert_eq!(session.voice_count(), 0);
    let gap = session.render(159).unwrap().stereo;
    assert!(gap.iter().all(|frame| frame.map(f32::to_bits) == [0; 2]));
    session.render(1).unwrap();
    assert_eq!(session.voice_count(), 1);
}

#[test]
fn same_frame_note_off_releases_the_old_voice_before_retriggering() {
    let (mut project, selection, mut lanes) = material();
    lanes.lanes[0].events[0].kind = MidiControllerKind::Cc(7);
    let source = project.midi_sources.get_mut(&SourceId::new(1)).unwrap();
    source.notes.get_mut(&NoteId::new(5)).unwrap().len = tick(65);
    let next = source.notes.get_mut(&NoteId::new(6)).unwrap();
    next.start = tick(65);
    next.len = tick(128);
    let preview = prepare_pcm(BANK, &project, &selection, &lanes);
    let mut playback = preview.start();
    playback.render(65).unwrap();
    assert_eq!(playback.voice_count(), 1);
    playback.render(1).unwrap();
    assert_eq!(playback.voice_count(), 2, "the second onset was cut off");
    let recovered = playback.render(53).unwrap();
    assert!(recovered.stereo[47][0] < 0.0, "the retrigger never sounded");
}
