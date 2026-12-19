//! The real selected bundle + App committed revision path, not a direct
//! Player staging call. The processor is an in-process headless fixture.
use super::*;
use std::{num::NonZeroU32, path::Path};
use synvelis_app::engine::{SmpteClipDelivery, SmpteClipEvidence, SmpteUnsupported};
use synvelis_project::{
    ContentDigest, MediaTimeValue, SmpteSmfImportId, SnapshotCancel, SnapshotResolver,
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

fn absolute_smf(key: u8) -> Vec<u8> {
    // SMPTE 25 fps * 40 ticks/frame = 1000 ticks/s. Meta tempo is inert.
    let mut bytes = b"MThd\0\0\0\x06\0\0\0\x01\xe7\x28".to_vec();
    bytes.extend(mtrk(&[
        ev(0, &tempo(1_000_000)),
        ev(10, &note_on(2, key, 90)),
        ev(10, &note_off(2, key, 0)),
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
fn mixed_instrument_keeps_ppqn_and_reports_absolute_refusal() {
    let (mut f, root) = bundle_fixture("smpte-mixed");
    let bytes = absolute_smf(71);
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
fn second_absolute_clip_is_refused_without_last_writer_wins() {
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
        delivery: SmpteClipDelivery::Unsupported(SmpteUnsupported::MultipleAbsoluteClips),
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
