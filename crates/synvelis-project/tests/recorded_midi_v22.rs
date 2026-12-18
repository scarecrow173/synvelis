//! A recorded virtual Take changes authored content and rejects damaged wire data.

use synvelis_project::{
    Command, CounterIdGenerator, InMemoryStore, PpqnConversionPolicy, ProcessorId, Project,
    ProjectController, ProjectId, ProjectOp, ProjectStore, RecordingSessionId, SessionFrame,
    SessionRange, SnapshotCancel, SnapshotResolver,
    diff::{ChangeKind, ComparisonSpec, ObjectKind, compare_snapshots},
    recorded_midi::{
        MidiCaptureBase, MidiCaptureClock, MidiCaptureMessage, MidiCaptureProvenance,
        RecordedMidiCapture, RecordedMidiEvent, RegisterMidiTake,
    },
};

fn controller() -> ProjectController {
    ProjectController::new(
        Project::new(ProjectId::new(0), "midi take"),
        Box::new(CounterIdGenerator::new(1)),
    )
}

fn fixture() -> (ProjectController, RecordedMidiCapture) {
    let mut c = controller();
    c.apply(Command {
        expected_revision: c.live_revision(),
        op: ProjectOp::AddTrack {
            name: "midi".into(),
        },
    })
    .unwrap();
    let track = *c.live().tracks.keys().next().unwrap();
    c.apply(Command {
        expected_revision: c.live_revision(),
        op: ProjectOp::AddLane { track_id: track },
    })
    .unwrap();
    let base = MidiCaptureBase {
        numerator: 1,
        denominator: 192_000,
    };
    let carry = MidiCaptureProvenance::Carried;
    let capture = RecordedMidiCapture {
        processor: ProcessorId::new(1),
        routing_generation: 7,
        armed_revision: c.live_revision(),
        lane_id: *c.live().lanes.keys().next().unwrap(),
        clock: MidiCaptureClock {
            domain: 42,
            native_base: base,
            anchor_ticks: 0,
            anchor_frame: 0,
            calibration: carry,
            engine_epoch: 4,
            engine_origin: 0,
            frame_base: MidiCaptureBase {
                numerator: 1,
                denominator: 48_000,
            },
        },
        gate: SessionRange::try_new(
            SessionFrame::new(127).unwrap(),
            SessionFrame::new(256).unwrap(),
        )
        .unwrap(),
        outside_gate: 1,
        events: vec![RecordedMidiEvent {
            ordinal: 1,
            ticks: 509,
            base,
            domain: 42,
            provenance: carry,
            channel: 2,
            message: MidiCaptureMessage::NoteOn {
                key: 61,
                velocity: 0,
            },
            frame: SessionFrame::new(127).unwrap(),
            mapped_provenance: carry,
        }],
    };
    (c, capture)
}

fn register(c: &mut ProjectController, capture: RecordedMidiCapture) {
    let project_id = c.live().project_id;
    let session_id = RecordingSessionId::new(c.draw_raw_id());
    c.apply(Command {
        expected_revision: c.live_revision(),
        op: RegisterMidiTake {
            project_id,
            session_id,
            capture,
        },
    })
    .unwrap();
}

#[test]
fn semantic_diff_and_ppqn_keep_native_midi_take_distinct() {
    let (mut c, capture) = fixture();
    let resolver = SnapshotResolver::new();
    let cancel = SnapshotCancel::new();
    let before = resolver
        .capture_live(&c, c.live_revision(), &cancel, None)
        .unwrap();
    register(&mut c, capture.clone());
    let take = c
        .live()
        .recording
        .midi_takes
        .values()
        .next()
        .unwrap()
        .receipt
        .take_id;
    let after = resolver
        .capture_live(&c, c.live_revision(), &cancel, None)
        .unwrap();
    let spec = ComparisonSpec::new(before.identity.clone(), after.identity.clone());
    let diff = compare_snapshots(&before, &after, &spec, &cancel).unwrap();
    assert!(
        diff.changes
            .iter()
            .any(|row| row.object.kind == ObjectKind::RecordedMidiTake
                && row.kind == ChangeKind::Added
                && row.object.stable_id == take.to_tagged())
    );

    c.apply(Command {
        expected_revision: c.live_revision(),
        op: ProjectOp::SetProjectPpqn {
            old_ppqn: c.live().ppqn.0,
            new_ppqn: 1_920,
            policy: PpqnConversionPolicy::Exact,
        },
    })
    .unwrap();
    assert_eq!(c.live().recording.midi_takes[&take].capture_v1, capture);
}

#[test]
fn schema_and_tampered_placement_are_rejected_without_changing_project() {
    let (mut c, capture) = fixture();
    register(&mut c, capture);
    let mut stable = InMemoryStore::new();
    let saved = c.save(&mut stable).unwrap();
    let bytes = stable.read_snapshot(&saved.head).unwrap();
    let baseline = c.live().clone();
    let take = c
        .live()
        .recording
        .midi_takes
        .keys()
        .next()
        .unwrap()
        .to_tagged();
    for (field, value) in [
        ("schema_version", 21),
        ("frame", 128),
        ("domain", 0),
        ("ordinal", 2),
    ] {
        let mut wire: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        if field == "schema_version" {
            wire[field] = value.into();
        } else {
            wire["project"]["recording"]["midi_takes"][&take]["capture_v1"]["events"][0][field] =
                value.into();
        }
        let mut bad = InMemoryStore::new();
        bad.save(
            &baseline.project_id.to_tagged(),
            c.live_revision(),
            &serde_json::to_vec(&wire).unwrap(),
        )
        .unwrap();
        assert!(c.load(&bad).is_err(), "{field} must be rejected");
        assert_eq!(
            c.live(),
            &baseline,
            "{field} must not replace the live project"
        );
    }
}
