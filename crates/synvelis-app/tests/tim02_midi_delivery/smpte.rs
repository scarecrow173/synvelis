//! The real selected bundle + App committed revision path, not a direct
//! Player staging call. The processor is an in-process headless fixture.
use super::*;

#[path = "smpte/budget.rs"]
mod budget;

#[path = "smpte/controllers.rs"]
mod controllers;
#[path = "smpte/pitch_bend.rs"]
mod pitch_bend;
#[path = "smpte/voice_state.rs"]
mod voice_state;
use std::{num::NonZeroU32, path::Path};
use synvelis_app::engine::{SmpteClipDelivery, SmpteClipEvidence, SmpteUnsupported};
use synvelis_project::{
    BeatPoint, ContentDigest, MediaTimeValue, SmpteSmfImportId, SnapshotCancel, SnapshotResolver,
    smf::{
        native_import::{
            NativeSmfProjectIntent, NativeSmfProjectOrigin, NativeSmfProjectPlan,
            SmpteSmfClipIntent, SmpteSmfPlacementBasis, commit_smpte_smf, place_smpte_smf_clip,
        },
        native_preview::NativeSmfSelection,
    },
};
use synvelis_workspace::EnginePort;

fn bundle_fixture(name: &str) -> (Fixture, PathBuf) {
    let root = scratch(name);
    let mut app = SynvelisApp::new_with_local_bundle_imports(BackendReport::available(
        "gpui",
        "test-0.1".into(),
    ));
    app.project_new(root.to_str().unwrap(), Some("SMPTE fixture"))
        .unwrap();
    let engine = SessionRoutingEngine::new(session_config(root.join("media")));
    (
        Fixture {
            app,
            engine,
            instances: None,
        },
        root,
    )
}

fn format_zero(events: &[Vec<u8>]) -> Vec<u8> {
    // 25 fps x 40 ticks/frame = 1 ms/tick; the App runs at 48 kHz.
    let mut bytes = b"MThd\0\0\0\x06\0\0\0\x01\xe7\x28".to_vec();
    bytes.extend(mtrk(events));
    bytes
}

fn absolute_smf(key: u8) -> Vec<u8> {
    absolute_note_file(2, key, 10)
}

fn absolute_note_file(channel: u8, key: u8, duration: u64) -> Vec<u8> {
    absolute_note_file_on_grid(0xe728, channel, key, duration)
}

fn absolute_note_file_on_grid(division: u16, channel: u8, key: u8, duration: u64) -> Vec<u8> {
    // Meta tempo is inert; each source explicitly declares its own SMPTE grid.
    let mut bytes = b"MThd\0\0\0\x06\0\0\0\x01".to_vec();
    bytes.extend(division.to_be_bytes());
    bytes.extend(mtrk(&[
        ev(0, &tempo(1_000_000)),
        ev(10, &note_on(channel, key, 90)),
        ev(duration, &note_off(channel, key, 0)),
        ev(0, &eot()),
    ]));
    bytes
}

fn register(f: &mut Fixture, root: &Path, bytes: &[u8]) -> (SmpteSmfImportId, PathBuf) {
    let location = root.join("media/blobs/sha256");
    fs::create_dir_all(&location).unwrap();
    let digest = ContentDigest::sha256(bytes).to_string();
    let blob = location.join(digest.strip_prefix("sha256:").unwrap());
    fs::write(&blob, bytes).unwrap();
    let c = controller(f);
    let resolver = SnapshotResolver::new();
    let cancel = SnapshotCancel::new();
    let plan = NativeSmfProjectPlan::prepare(
        c,
        &resolver,
        NativeSmfProjectIntent {
            project_id: c.live().project_id,
            expected_revision: c.live_revision(),
            selection: NativeSmfSelection::Synchronous,
            origin: NativeSmfProjectOrigin::Absolute(MediaTimeValue::new(3, 1, 1).unwrap()),
        },
        bytes.to_vec(),
        &cancel,
    )
    .unwrap();
    let registered = commit_smpte_smf(c, &resolver, &plan, bytes, &cancel).unwrap();
    (registered.id, blob)
}

fn place(
    f: &mut Fixture,
    track_id: TrackId,
    lane_id: LaneId,
    import_id: SmpteSmfImportId,
    bytes: &[u8],
    shift: i64,
) -> ClipId {
    let c = controller(f);
    let source = c.live().smpte_smf_imports[&import_id];
    let basis = SmpteSmfPlacementBasis {
        project_id: c.live().project_id,
        revision: c.live_revision().0,
        import_id,
        original_digest: source.original_digest(),
        absolute_origin: source.absolute_origin(),
    };
    place_smpte_smf_clip(
        c,
        SmpteSmfClipIntent {
            basis,
            track_id,
            lane_id,
            absolute_origin: MediaTimeValue::new(shift, 1, 48_000).unwrap(),
        },
        bytes,
        NonZeroU32::new(48_000).unwrap(),
    )
    .unwrap()
    .clip
    .id
}

fn expect(f: &Fixture, clip_id: ClipId, delivery: SmpteClipDelivery) {
    assert_eq!(
        f.engine.smpte_clip_evidence(),
        [SmpteClipEvidence {
            clip_id,
            delivery,
            reconcile_error: None
        }]
    );
}

#[test]
fn selected_saved_bundle_drives_real_app_instrument_transport() {
    let (mut f, root) = bundle_fixture("smpte-delivered");
    let bytes = absolute_smf(71);
    let (source, _) = register(&mut f, &root, &bytes);
    let (track, strip, lane) = add_track_strip(&mut f);
    let processor = insert_instrument(&mut f, strip);
    let clip = place(&mut f, track, lane, source, &bytes, 64);
    f.app.project_save().unwrap();
    f.app.project_reload().unwrap();
    bind_instrument_host(&mut f, processor);
    attach_and_rebuild(&mut f);
    expect(&f, clip, SmpteClipDelivery::Staged(processor));
    assert_eq!(evidence(&f).len(), 0);
    assert_eq!(
        f.app.capabilities()["midi"]["smpte_lane_clip"]["playable"],
        true
    );
    f.engine.run(2, PumpPolicy::Every(1)).unwrap();
    apply_play(&f, processor);
    f.engine.run(6, PumpPolicy::Every(1)).unwrap();
    let got = delivered(f.instances.as_ref().unwrap(), 0);
    assert_eq!(
        got.iter().map(|rec| rec.abs_frame).collect::<Vec<_>>(),
        [544, 1024]
    );
    assert!(matches!(got[0].event.kind, MidiKind::NoteOn{key,..} if key.get()==71));
    assert!(matches!(got[1].event.kind, MidiKind::NoteOff{key,..} if key.get()==71));
    assert_eq!(got[0].event.channel.get(), 2);
}

#[test]
fn shared_midi_channel_keeps_ppqn_and_reports_absolute_refusal() {
    let (mut f, root) = bundle_fixture("smpte-overlap");
    let bytes = absolute_note_file(0, 71, 10);
    let (original, _) = register(&mut f, &root, &bytes);
    let midi = import_midi(&mut f, &note_smf(60, 96));
    let (track, strip, lane) = add_track_strip(&mut f);
    let processor = insert_instrument(&mut f, strip);
    let absolute = place(&mut f, track, lane, original, &bytes, 0);
    let metrical = add_midi_clip(&mut f, lane, midi, 0, 1_920);
    bind_instrument_host(&mut f, processor);
    attach_and_rebuild(&mut f);
    expect(
        &f,
        absolute,
        SmpteClipDelivery::Unsupported(SmpteUnsupported::MixedMetricalAndAbsolute),
    );
    assert_eq!(
        f.app.capabilities()["midi"]["smpte_lane_clip"]["playable"],
        false
    );
    assert_eq!(evidence(&f)[0].clip_id, metrical);
    assert_eq!(
        evidence(&f)[0].delivery,
        MidiClipDelivery::Staged(processor)
    );
    f.engine.run(2, PumpPolicy::Every(1)).unwrap();
    apply_play(&f, processor);
    f.engine.run(12, PumpPolicy::Every(1)).unwrap();
    let got = delivered(f.instances.as_ref().unwrap(), 0);
    assert!(
        got.iter()
            .any(|record| matches!(record.event.kind,MidiKind::NoteOn{key,..} if key.get()==60))
    );
    assert!(
        !got.iter()
            .any(|record| matches!(record.event.kind,MidiKind::NoteOn{key,..} if key.get()==71))
    );
}

#[test]
fn overlapping_absolute_channels_are_refused_without_last_writer_wins() {
    let (mut f, root) = bundle_fixture("smpte-double");
    let bytes = absolute_smf(71);
    let (original, _) = register(&mut f, &root, &bytes);
    let (track, strip, lane) = add_track_strip(&mut f);
    let processor = insert_instrument(&mut f, strip);
    let first = place(&mut f, track, lane, original, &bytes, 0);
    bind_instrument_host(&mut f, processor);
    attach_and_rebuild(&mut f);
    expect(&f, first, SmpteClipDelivery::Staged(processor));
    let second = place(&mut f, track, lane, original, &bytes, 48);
    f.app
        .workspace_mut()
        .session_mut()
        .notify_committed_change();
    let expected = [first, second].map(|clip_id| SmpteClipEvidence {
        clip_id,
        delivery: SmpteClipDelivery::Unsupported(SmpteUnsupported::SharedAbsoluteChannels),
        reconcile_error: None,
    });
    assert_eq!(f.engine.smpte_clip_evidence(), expected);
    f.engine.run(2, PumpPolicy::Every(1)).unwrap();
    apply_play(&f, processor);
    f.engine.run(8, PumpPolicy::Every(1)).unwrap();
    let logs = f.instances.as_ref().unwrap().lock().unwrap();
    assert_eq!(
        logs.iter()
            .map(|tape| tape.lock().unwrap().len())
            .sum::<usize>(),
        0
    );
}

#[test]
fn incorrect_loaded_owner_refuses_read_and_actual_missing_blob_is_distinct() {
    let (mut f, root) = bundle_fixture("smpte-owner");
    let bytes = absolute_smf(71);
    let (original, blob) = register(&mut f, &root, &bytes);
    let (track, strip, lane) = add_track_strip(&mut f);
    let processor = insert_instrument(&mut f, strip);
    let clip = place(&mut f, track, lane, original, &bytes, 0);
    bind_instrument_host(&mut f, processor);
    attach_and_rebuild(&mut f);
    expect(&f, clip, SmpteClipDelivery::Staged(processor));
    f.app.project_save().unwrap();
    f.app.project_reload().unwrap(); // Same ProjectId/revision/source, a new owner.
    let current = f.app.workspace().session();
    f.engine.on_project_revision_for_owner(
        current.project(),
        current.revision(),
        &current.controller().baseline_identity(),
    );
    expect(&f, clip, SmpteClipDelivery::BundleUnavailable);
    fs::remove_file(blob).unwrap();
    attach_and_rebuild(&mut f); // Authentic new owner binds its bundle, but readback now fails.
    expect(&f, clip, SmpteClipDelivery::ReadBackFailed);
}

#[test]
fn absolute_and_metrical_clips_share_the_app_transport_without_sharing_an_instrument() {
    let (mut f, root) = bundle_fixture("smpte-and-ppqn-isolated");
    let bytes = absolute_smf(71);
    let (original, _) = register(&mut f, &root, &bytes);
    let metrical = import_midi(&mut f, &note_smf(60, 96));

    let (absolute_track, absolute_strip, absolute_lane) = add_track_strip(&mut f);
    let (_, metrical_strip, metrical_lane) = add_track_strip(&mut f);
    let absolute_node = insert_instrument(&mut f, absolute_strip);
    let metrical_node = insert_instrument(&mut f, metrical_strip);

    // Make both onsets due at frame 600 independently: 120 + 10*48
    // for SMPTE, and 24*25 for PPQN. Releases differ: 1080 and 3000.
    let absolute_clip = place(&mut f, absolute_track, absolute_lane, original, &bytes, 120);
    let metrical_clip = add_midi_clip(&mut f, metrical_lane, metrical, 24, 1_920);
    let (mut processors, instances) = instrument_host();
    processors.register_params(INSTRUMENT_DESCRIPTOR.id, INSTRUMENT_PARAMS.to_vec());
    for processor in [metrical_node, absolute_node] {
        processors.register_boundary(
            processor,
            BoundaryDeclaration {
                precision: TimingPrecision::FrameAccurateEvents,
                in_block: InBlockTransportSupport::Unknown,
                consent: None,
                budget: ScheduleBudget::new(64, 256, 16, 4096),
            },
        );
    }
    let catalog = processors.param_catalog_cell();
    f.engine.set_processor_host(Box::new(processors));
    f.engine.set_param_catalog(catalog);
    attach_and_rebuild(&mut f);

    expect(&f, absolute_clip, SmpteClipDelivery::Staged(absolute_node));
    let metrical_evidence = evidence(&f);
    assert_eq!(metrical_evidence.len(), 1);
    assert_eq!(metrical_evidence[0].clip_id, metrical_clip);
    assert_eq!(
        metrical_evidence[0].delivery,
        MidiClipDelivery::Staged(metrical_node)
    );
    f.engine.run(2, PumpPolicy::Every(1)).unwrap();
    // Both Play commands are queued from the same App cursor before
    // either node can process another block.
    apply_play(&f, absolute_node);
    apply_play(&f, metrical_node);
    f.engine.run(16, PumpPolicy::Every(1)).unwrap();

    // Use the two distinct node logs, NOT a global MIDI collection that
    // could pass if both streams leaked into a single instrument.
    let logs = instances.lock().unwrap();
    assert_eq!(logs.len(), 2);
    let mut note_tapes = logs
        .iter()
        .map(|log| {
            log.lock()
                .unwrap()
                .iter()
                .filter_map(|rec| match rec.event.kind {
                    MidiKind::NoteOn { key, .. } => {
                        Some((rec.abs_frame, key.get(), rec.event.channel.get(), true))
                    }
                    MidiKind::NoteOff { key, .. } => {
                        Some((rec.abs_frame, key.get(), rec.event.channel.get(), false))
                    }
                    _ => None,
                })
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    note_tapes.sort_unstable();
    assert_eq!(
        note_tapes,
        [
            vec![(600, 60, 0, true), (3_000, 60, 0, false)],
            vec![(600, 71, 2, true), (1_080, 71, 2, false)]
        ]
    );
}

fn metrical_with_chase(controller_channel: u8) -> Vec<u8> {
    let mut bytes = b"MThd\0\0\0\x06\0\0\0\x01\x03\xc0".to_vec();
    bytes.extend(mtrk(&[
        ev(0, &tempo(500_000)),
        ev(0, &[0xb0 | controller_channel, 7, 20]),
        ev(0, &note_on(0, 60, 100)),
        ev(0, &note_on(0, 64, 100)),
        ev(16, &[0xb0 | controller_channel, 7, 90]),
        ev(72, &note_off(0, 60, 0)),
        ev(0, &note_off(0, 64, 0)),
        ev(8, &eot()),
    ]));
    bytes
}

fn mixed_fixture(name: &str, controller_channel: u8) -> (Fixture, ProcessorId, ClipId, ClipId) {
    let (mut f, root) = bundle_fixture(name);
    let bytes = absolute_note_file(2, 60, 140);
    let (source, _) = register(&mut f, &root, &bytes);
    let metrical = import_midi(&mut f, &metrical_with_chase(controller_channel));
    let (track, strip, lane) = add_track_strip(&mut f);
    let processor = insert_instrument(&mut f, strip);
    let absolute_clip = place(&mut f, track, lane, source, &bytes, 120);
    let metrical_clip = add_midi_clip(&mut f, lane, metrical, 24, 96);
    bind_instrument_host(&mut f, processor);
    attach_and_rebuild(&mut f);
    (f, processor, absolute_clip, metrical_clip)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ObservedMidi {
    On(u8, u8),
    Off(u8, u8),
    Cc(u8, u8, u32),
    Bend(u8, i32),
}

fn midi_event(rec: &Rec) -> Option<ObservedMidi> {
    let channel = rec.event.channel.get();
    match rec.event.kind {
        MidiKind::PitchBend { value } => Some(ObservedMidi::Bend(channel, value)),
        MidiKind::NoteOn { key, .. } => Some(ObservedMidi::On(channel, key.get())),
        MidiKind::NoteOff { key, .. } => Some(ObservedMidi::Off(channel, key.get())),
        MidiKind::ControlChange { controller, value } => {
            Some(ObservedMidi::Cc(channel, controller.get(), value))
        }
        _ => None,
    }
}

fn at(log: &[Rec], frame: i64) -> Vec<ObservedMidi> {
    log.iter()
        .filter(|rec| rec.abs_frame == frame)
        .filter_map(midi_event)
        .collect()
}

fn control(f: &Fixture, processor: ProcessorId, command: TransportApplicationCommand) {
    f.engine
        .control_apply_transport(
            f.app.workspace().session().project(),
            processor,
            &[command],
            None,
        )
        .unwrap();
}

#[test]
fn disjoint_channels_preserve_authored_order_chase_and_channel_panic_on_one_instrument() {
    use ObservedMidi::{Cc, Off, On};
    use ruviform_media_core::MidiValue;
    let (f, processor, native, metrical) = mixed_fixture("smpte-disjoint", 0);
    let instances = f.instances.as_ref().unwrap();
    expect(&f, native, SmpteClipDelivery::Staged(processor));
    assert_eq!(evidence(&f)[0].clip_id, metrical);
    assert_eq!(
        evidence(&f)[0].delivery,
        MidiClipDelivery::Staged(processor)
    );
    f.engine.run(2, PumpPolicy::Every(1)).unwrap();
    apply_play(&f, processor);
    f.engine.run(3, PumpPolicy::Every(1)).unwrap();

    // PPQN starts at tick 24*25 f/tick. SMPTE is 120+10*48.
    // All events are in the same actual instrument callback log.
    let log = delivered(instances, 0);
    assert_eq!(
        at(&log, 600),
        [
            Cc(0, 7, MidiValue::from_u7(20)),
            On(0, 60),
            On(0, 64),
            On(2, 60)
        ]
    );
    assert_eq!(instances.lock().unwrap().len(), 1);

    // Seek over the native PPQN CC7=90 at project tick 40 to tick
    // 48: both chan/key ledgers release and chase, preserving the
    // controller lane on channel 0 and the same pitch on channel 2.
    control(
        &f,
        processor,
        TransportApplicationCommand::Seek(BeatPoint::new(1, 20).unwrap()),
    );
    f.engine.run(1, PumpPolicy::Every(1)).unwrap();
    let seek = at(&delivered(instances, 0), 1_200);
    let pos = |event| {
        assert_eq!(
            seek.iter().filter(|&&seen| seen == event).count(),
            1,
            "{seek:?}"
        );
        seek.iter().position(|&seen| seen == event).unwrap()
    };
    for (channel, key) in [(0, 60), (0, 64), (2, 60)] {
        assert!(pos(Off(channel, key)) < pos(On(channel, key)), "{seek:?}");
    }
    assert!(
        pos(Cc(0, 7, MidiValue::from_u7(90))) < pos(On(0, 60)),
        "{seek:?}"
    );
    assert_eq!(seek.len(), 7);

    f.engine.run(8, PumpPolicy::Every(1)).unwrap();
    let log = delivered(instances, 0);
    // Existing metrical terminal CC123 is at tick (24+96)*25.
    // The absolute held note is not released by that channel's CC123.
    assert_eq!(at(&log, 3_000), [Cc(0, 123, 0)]);
    assert_eq!(
        log.iter()
            .filter_map(midi_event)
            .filter(|&e| e == Off(2, 60))
            .count(),
        1
    );
    let before = log.len();
    control(&f, processor, TransportApplicationCommand::Stop);
    f.engine.run(3, PumpPolicy::Every(1)).unwrap();
    let stopped = delivered(instances, 0);
    let tail = &stopped[before..];
    assert_eq!(
        tail.iter().filter_map(midi_event).collect::<Vec<_>>(),
        [Off(2, 60)]
    );
    assert_eq!(tail[0].abs_frame, 0);
}

#[test]
fn a_ppqn_controller_only_channel_blocks_mixing_without_dropping_ppqn() {
    use ObservedMidi::{Cc, On};
    use ruviform_media_core::MidiValue;
    let (f, processor, native, metrical) = mixed_fixture("smpte-controller-overlap", 2);
    expect(
        &f,
        native,
        SmpteClipDelivery::Unsupported(SmpteUnsupported::MixedMetricalAndAbsolute),
    );
    assert_eq!(evidence(&f)[0].clip_id, metrical);
    assert_eq!(
        evidence(&f)[0].delivery,
        MidiClipDelivery::Staged(processor)
    );
    f.engine.run(2, PumpPolicy::Every(1)).unwrap();
    apply_play(&f, processor);
    f.engine.run(13, PumpPolicy::Every(1)).unwrap();
    let log = delivered(f.instances.as_ref().unwrap(), 0);
    assert_eq!(
        at(&log, 600),
        [Cc(2, 7, MidiValue::from_u7(20)), On(0, 60), On(0, 64)]
    );
    assert!(
        log.iter()
            .filter_map(midi_event)
            .all(|event| event != On(2, 60))
    );
    assert_eq!(at(&log, 3_000), [Cc(0, 123, 0)]);
}

struct PairFixture {
    fixture: Fixture,
    root: PathBuf,
    processor: ProcessorId,
    clips: [ClipId; 2],
    second_blob: PathBuf,
}

fn pair_fixture(name: &str) -> PairFixture {
    let (mut f, root) = bundle_fixture(name);
    // Deliberately use two distinct files / native grids, yet align their
    // absolute onsets: 120+10*48 and 100+10*50. Higher channel is the
    // first clip, proving the authored tie is not numeric channel order.
    let first = absolute_note_file_on_grid(0xe728, 4, 60, 140);
    let second = absolute_note_file_on_grid(0xe828, 2, 60, 90);
    let (first_id, _) = register(&mut f, &root, &first);
    let (second_id, second_blob) = register(&mut f, &root, &second);
    let (track, strip, lane) = add_track_strip(&mut f);
    let second_lane = add_lane(&mut f, track);
    let processor = insert_instrument(&mut f, strip);
    let first_clip = place(&mut f, track, lane, first_id, &first, 120);
    let second_clip = place(&mut f, track, second_lane, second_id, &second, 100);
    bind_instrument_host(&mut f, processor);
    attach_and_rebuild(&mut f);
    PairFixture {
        fixture: f,
        root,
        processor,
        clips: [first_clip, second_clip],
        second_blob,
    }
}

fn evidence_for(clip_id: ClipId, delivery: SmpteClipDelivery) -> SmpteClipEvidence {
    SmpteClipEvidence {
        clip_id,
        delivery,
        reconcile_error: None,
    }
}

fn assert_two_channel_discontinuity(log: &[Rec], frame: i64) {
    use ObservedMidi::{Off, On};
    let observed = at(log, frame);
    assert_eq!(observed.len(), 4, "{observed:?}");
    for channel in [4, 2] {
        let off = observed
            .iter()
            .position(|&item| item == Off(channel, 60))
            .unwrap();
        let on = observed
            .iter()
            .position(|&item| item == On(channel, 60))
            .unwrap();
        assert!(off < on, "{observed:?}");
    }
}

#[test]
fn two_absolute_clips_keep_independent_clock_order_and_notes_across_discontinuities() {
    use ObservedMidi::{Off, On};
    let PairFixture {
        fixture: f,
        processor,
        clips,
        ..
    } = pair_fixture("two-smpte-clocks");
    assert_eq!(
        f.engine.smpte_clip_evidence(),
        clips.map(|clip| evidence_for(clip, SmpteClipDelivery::Staged(processor)))
    );
    assert_eq!(
        f.app.capabilities()["midi"]["smpte_lane_clip"]["maximum_absolute_clips_per_instrument"],
        2
    );
    let instances = f.instances.as_ref().unwrap();
    f.engine.run(2, PumpPolicy::Every(1)).unwrap();
    f.engine
        .control_apply_transport(
            f.app.workspace().session().project(),
            processor,
            &[
                TransportApplicationCommand::SetLoop {
                    start: BeatPoint::new(1, 25).unwrap(), // 960
                    end: BeatPoint::new(2, 25).unwrap(),   // 1920
                },
                TransportApplicationCommand::Play,
            ],
            None,
        )
        .unwrap();
    f.engine.run(8, PumpPolicy::Every(1)).unwrap();
    let looped = delivered(instances, 0);
    assert_eq!(at(&looped, 600), [On(4, 60), On(2, 60)]);
    assert_two_channel_discontinuity(&looped, 960);

    control(&f, processor, TransportApplicationCommand::ClearLoop);
    f.engine.run(1, PumpPolicy::Every(1)).unwrap();
    control(
        &f,
        processor,
        TransportApplicationCommand::Seek(BeatPoint::new(1, 16).unwrap()),
    );
    f.engine.run(1, PumpPolicy::Every(1)).unwrap();
    let chased = delivered(instances, 0);
    assert_two_channel_discontinuity(&chased, 1_500);
    f.engine.run(15, PumpPolicy::Every(1)).unwrap();
    let before_stop = delivered(instances, 0);
    // The second source falls on 100+100*50 = 5100. The first
    // remains held until its own 120+150*48 = 7320, beyond Stop.
    assert_eq!(at(&before_stop, 5_100), [Off(2, 60)]);
    assert!(
        before_stop[chased.len()..]
            .iter()
            .filter_map(midi_event)
            .all(|event| event != Off(4, 60))
    );
    control(&f, processor, TransportApplicationCommand::Stop);
    f.engine.run(3, PumpPolicy::Every(1)).unwrap();
    let stopped = delivered(instances, 0);
    let tail = &stopped[before_stop.len()..];
    assert_eq!(
        tail.iter().filter_map(midi_event).collect::<Vec<_>>(),
        [Off(4, 60)]
    );
    assert_eq!(tail[0].abs_frame, 0);
}

#[test]
fn invalid_second_absolute_original_removes_old_cohort_and_does_not_publish_valid_peer() {
    let PairFixture {
        fixture: mut f,
        processor,
        clips: [valid, invalid],
        second_blob,
        ..
    } = pair_fixture("two-smpte-corrupt-peer");
    assert_eq!(
        f.engine.smpte_clip_evidence(),
        [valid, invalid].map(|clip| evidence_for(clip, SmpteClipDelivery::Staged(processor)))
    );
    // Both were genuinely staged before corruption. Rebuild must remove
    // the old whole cohort; it must not stage just the still-valid file.
    fs::write(second_blob, b"damaged").unwrap();
    f.app
        .workspace_mut()
        .session_mut()
        .notify_committed_change();
    let result = f.engine.smpte_clip_evidence();
    assert_eq!(
        result[0],
        evidence_for(valid, SmpteClipDelivery::PeerRefused { peer: invalid })
    );
    assert_eq!(result[1].clip_id, invalid);
    assert!(
        matches!(&result[1].delivery,SmpteClipDelivery::Invalid(message) if message.contains("digest mismatch"))
    );
    assert_eq!(result[1].reconcile_error, None);
    f.engine.run(2, PumpPolicy::Every(1)).unwrap();
    apply_play(&f, processor);
    f.engine.run(26, PumpPolicy::Every(1)).unwrap();
    let logs = f.instances.as_ref().unwrap().lock().unwrap();
    assert_eq!(
        logs.iter()
            .map(|tape| tape.lock().unwrap().len())
            .sum::<usize>(),
        0
    );
}

#[test]
fn a_third_disjoint_absolute_clip_is_still_outside_the_bounded_contract() {
    let PairFixture {
        fixture: mut f,
        root,
        processor,
        clips: pair,
        ..
    } = pair_fixture("three-smpte-clip-limit");
    let bytes = absolute_note_file(7, 67, 10);
    let (import, _) = register(&mut f, &root, &bytes);
    let project = f.app.workspace().session().project();
    let lane = project.smpte_smf_clips[&pair[0]].lane_id;
    let track = project.lanes[&lane].track_id;
    let third = place(&mut f, track, lane, import, &bytes, 0);
    f.app
        .workspace_mut()
        .session_mut()
        .notify_committed_change();
    let expected = [pair[0], pair[1], third].map(|clip| {
        evidence_for(
            clip,
            SmpteClipDelivery::Unsupported(SmpteUnsupported::MultipleAbsoluteClips),
        )
    });
    assert_eq!(f.engine.smpte_clip_evidence(), expected);
    f.engine.run(2, PumpPolicy::Every(1)).unwrap();
    apply_play(&f, processor);
    f.engine.run(8, PumpPolicy::Every(1)).unwrap();
    let logs = f.instances.as_ref().unwrap().lock().unwrap();
    assert_eq!(
        logs.iter()
            .map(|tape| tape.lock().unwrap().len())
            .sum::<usize>(),
        0
    );
}
