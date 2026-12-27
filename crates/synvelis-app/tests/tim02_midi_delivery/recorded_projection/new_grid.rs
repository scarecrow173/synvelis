//! Additional exact projection acceptance: a newly chosen PPQN and
//! independent same-key channel voices, not a reconstruction of the raw
//! capture's recording-time musical position.

use super::*;
use synvelis_project::PpqnConversionPolicy;

fn channel_input(frame: u64, channel: u8, kind: MidiKind) -> TimedMidiInput {
    let mut event = input(frame, kind);
    event.event.channel = MidiChannel::new(channel).unwrap();
    event
}

fn capture_distinct_channels() -> Captured {
    let channel3_release = MidiKind::NoteOff {
        key: NoteKey::new(61).unwrap(),
        velocity: 0,
    };
    let raw = [
        channel_input(25, 2, note(MidiValue::from_u7(103))),
        channel_input(25, 3, note(MidiValue::from_u7(29))),
        channel_input(50, 3, channel3_release),
        channel_input(50, 3, note(MidiValue::from_u7(67))),
        channel_input(75, 3, note(0)),
        channel_input(75, 2, note(0)),
    ];
    let c = capture("take-metrical-new-grid", &raw);
    assert_eq!(c.take.capture_v1.events.len(), raw.len());
    for (event, expected) in c.take.capture_v1.events.iter().zip(&raw) {
        assert_eq!(event.original().unwrap(), (expected.stamp, expected.event));
    }
    c
}

fn choose_new_grid(f: &mut Fixture, c: &Captured) {
    let session = f.app.workspace_mut().session_mut();
    assert_eq!(session.project().ppqn.0, 960);
    let revision = session.revision();
    let changed = session
        .apply(
            ProjectOp::SetProjectPpqn {
                old_ppqn: 960,
                new_ppqn: 1_920,
                policy: PpqnConversionPolicy::Exact,
            },
            revision,
        )
        .unwrap();
    assert_eq!(changed.0, revision.0 + 1);
    let project = session.project();
    assert_eq!(project.ppqn.0, 1_920);
    assert_eq!(project.tempo_map.ppqn, 1_920);
    assert_eq!(project.tempo_map.tempo_events[0].bpm_milli, 120_000);
    assert_eq!(project.recording.midi_takes[&take_id(c)], c.take);
    assert!(project.midi_sources.is_empty());
    assert!(project.clips.is_empty());
}

fn assert_generated_events(document: &synvelis_project::smf::SmfDocument) {
    assert_eq!(document.format, SmfFormat::Format0);
    assert_eq!(document.division, 1_920);
    assert!(document.provenance.is_none());
    assert_eq!(document.tracks.len(), 1);
    let attack = |channel, velocity| SmfEventKind::NoteOn {
        channel,
        key: 61,
        velocity,
    };
    let release = |channel| SmfEventKind::NoteOff {
        channel,
        key: 61,
        velocity: 0,
    };
    assert_eq!(
        document.tracks[0]
            .events
            .iter()
            .map(|event| (event.tick.value(), event.kind.clone()))
            .collect::<Vec<_>>(),
        [
            (0, attack(2, 103)),
            (0, attack(3, 29)),
            (2, release(3)),
            (2, attack(3, 67)),
            (4, release(3)),
            (4, release(2)),
            (6, SmfEventKind::EndOfTrack),
        ]
    );
}

fn convert(f: &mut Fixture, c: &Captured) -> RecordedMidiMetricalReceipt {
    let before = f.app.workspace().session().project().clone();
    let revision = f.app.workspace().session().revision();
    let next = f.app.workspace().session().controller().peek_raw_id();
    let generation = f.engine.control_generation();

    // 48k / 120 BPM / 1920 PPQN is 12.5 frames/tick.
    // A rounded odd anchor is not a valid exact musical placement.
    assert!(matches!(
        f.app
            .preview_recorded_midi_metrical(take_id(c), c.target_lane, MusicalTick::new(21)),
        Err(RecordedMidiMetricalError::InexactTime)
    ));
    let preview = f
        .app
        .preview_recorded_midi_metrical(take_id(c), c.target_lane, ANCHOR)
        .unwrap();
    let summary = preview.summary();
    assert_eq!(summary.take_id, take_id(c));
    assert_eq!(summary.lane_id, c.target_lane);
    assert_ne!(summary.lane_id, c.capture_lane);
    assert_eq!(summary.anchor, ANCHOR);
    assert_eq!(summary.ppqn, 1_920);
    assert_eq!(summary.bpm_milli, 120_000);
    assert_eq!(summary.frame_rate, 48_000);
    assert_eq!(summary.length.value(), 6);
    assert_eq!(summary.note_count, 3);
    assert_generated_events(preview.document());
    assert_eq!(f.app.workspace().session().revision(), revision);
    assert_eq!(f.app.workspace().session().project(), &before);
    assert_eq!(f.app.workspace().session().controller().peek_raw_id(), next);
    assert_eq!(f.engine.control_generation(), generation);

    let receipt = f.app.apply_recorded_midi_metrical(preview).unwrap();
    assert_eq!(receipt.take_id, take_id(c));
    assert_eq!(receipt.revision.0, revision.0 + 1);
    let project = f.app.workspace().session().project();
    assert_eq!(project.recording, before.recording);
    assert_eq!(project.tempo_map, before.tempo_map);
    assert_eq!(project.midi_sources.len(), 1);
    assert_eq!(project.midi_sources[&receipt.source_id].notes.len(), 3);
    assert_generated_events(&project.smf_documents[&receipt.source_id]);
    assert_eq!(project.clips.len(), 1);
    let clip = &project.clips[&receipt.clip_id];
    assert_eq!(clip.source_id, receipt.source_id);
    assert_eq!(clip.lane_id, c.target_lane);
    assert_eq!(clip.placement.anchor, TimeAnchor::Musical(ANCHOR));
    assert_eq!(clip.placement.extent, ClipExtent::Musical(summary.length));
    assert_eq!(clip.playback.source_region.start(), SourceFrame::ZERO);
    assert_eq!(clip.playback.source_region.end().value(), 6);
    receipt
}

fn assert_channel_delivery(f: &Fixture) {
    let logs = f.instances.as_ref().unwrap().lock().unwrap();
    let mut notes = std::collections::BTreeMap::<u8, Vec<_>>::new();
    for instance in logs.iter() {
        for rec in instance.lock().unwrap().iter() {
            let (key, velocity, attack) = match rec.event.kind {
                MidiKind::NoteOn { key, velocity } => (key, velocity, true),
                MidiKind::NoteOff { key, velocity } => (key, velocity, false),
                _ => continue,
            };
            notes.entry(rec.event.channel.get()).or_default().push((
                rec.abs_frame,
                key.get(),
                velocity,
                attack,
            ));
        }
    }
    // Independent per-channel receiving EventList, not the compiler's
    // plan. Channel3 really releases before its same-frame re-attack.
    assert_eq!(notes.len(), 2);
    assert_eq!(
        notes[&2],
        [
            (250, 61, MidiValue::from_u7(103), true),
            (300, 61, 0, false)
        ]
    );
    assert_eq!(
        notes[&3],
        [
            (250, 61, MidiValue::from_u7(29), true),
            (275, 61, 0, false),
            (275, 61, MidiValue::from_u7(67), true),
            (300, 61, 0, false),
        ]
    );
}

fn assert_multichannel_pcm(f: &Fixture, processor: ProcessorId, clip: ClipId) {
    let entries = evidence(f);
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].clip_id, clip);
    assert_eq!(entries[0].delivery, MidiClipDelivery::Staged(processor));
    assert_eq!(entries[0].error, None);
    let pending = f.engine.run(2, PumpPolicy::Every(1)).unwrap();
    assert!(
        pending
            .pcm
            .iter()
            .flatten()
            .all(|sample| sample.to_bits() == 0.0_f32.to_bits())
    );
    apply_play(f, processor);
    let actual = f.engine.run(3, PumpPolicy::Every(1)).unwrap();
    assert_eq!(actual.pcm.len(), 2);
    // The existing independent fixture instrument sounds *only* channel2
    // key61. Channel3's earlier actual release/re-attack cannot stop it.
    // The expected 50 frames straddle the fixed 256-frame callback edge.
    for (channel, samples) in actual.pcm.iter().enumerate() {
        assert_eq!(samples.len(), 768);
        for (frame, sample) in samples.iter().enumerate() {
            let expected: f32 = if (250..300).contains(&frame) {
                if channel == 0 { 0.25 } else { 0.125 }
            } else {
                0.0
            };
            assert_eq!(
                sample.to_bits(),
                expected.to_bits(),
                "channel {channel}, frame {frame}"
            );
        }
    }
    assert_channel_delivery(f);
}

#[test]
fn captured_same_key_channels_reproject_on_exact_new_ppqn_and_keep_release_order_after_reopen() {
    let c = capture_distinct_channels();
    let mut f = open_capture(&c, "current-grid-owner");
    choose_new_grid(&mut f, &c);
    prepare_playback(&mut f, c.processor);
    let before = f.app.workspace().session().project().clone();
    let receipt = convert(&mut f, &c);
    let after = f.app.workspace().session().project().clone();
    assert_multichannel_pcm(&f, c.processor, receipt.clip_id);

    f.engine
        .control_apply_transport(
            f.app.workspace().session().project(),
            c.processor,
            &[TransportApplicationCommand::Stop],
            None,
        )
        .unwrap();
    f.engine.run(1, PumpPolicy::Every(1)).unwrap();
    let session = f.app.workspace_mut().session_mut();
    assert!(session.undo().unwrap());
    assert_eq!(session.project(), &before);
    assert_eq!(session.project().ppqn.0, 1_920);
    assert!(session.redo().unwrap());
    assert_eq!(session.project(), &after);
    f.app.project_save().unwrap();

    let mut reopened = open_capture(&c, "new-grid-reopened");
    let project = reopened.app.workspace().session().project();
    assert_eq!(project, &after);
    assert_generated_events(&project.smf_documents[&receipt.source_id]);
    assert_eq!(project.recording.midi_takes[&take_id(&c)], c.take);
    prepare_playback(&mut reopened, c.processor);
    assert_multichannel_pcm(&reopened, c.processor, receipt.clip_id);
}
