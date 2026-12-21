//! Shared fixture inputs for the TIM-02 and RCD-04 headless MIDI phrase suites.

use synvelis_project::{
    Command, MidiCompRegionId, MidiControllerEvent, MidiControllerKind, MidiControllerLane,
    MidiControllerLanes, MidiDivision, MidiPhraseRegion, MidiRange, MidiTick, MusicalRange,
    MusicalTick, ProjectController, ProjectOp, SourceId,
};

pub(super) fn apply(c: &mut ProjectController, op: ProjectOp) {
    c.apply(Command {
        expected_revision: c.live_revision(),
        op,
    })
    .unwrap();
}

fn mt(tick: i64) -> MidiTick {
    MidiTick::new(tick).unwrap()
}

pub(super) fn musical(tick: i64) -> MusicalTick {
    MusicalTick::new(tick)
}

/// Hand-built (non-SMF) MIDI source — no `smf_documents` entry, so
/// note channels resolve to the binding's `fallback_channel`.
pub(super) fn add_source(c: &mut ProjectController, division: u32) -> SourceId {
    apply(
        c,
        ProjectOp::AddMidiSource {
            division: MidiDivision::ppqn(division).unwrap(),
        },
    );
    *c.live().midi_sources.keys().next().unwrap()
}

pub(super) fn add_note(
    c: &mut ProjectController,
    source: SourceId,
    key: u8,
    vel: u8,
    start: i64,
    len: i64,
) {
    apply(
        c,
        ProjectOp::AddMidiNote {
            source_id: source,
            key,
            velocity: vel,
            start: mt(start),
            len: mt(len),
        },
    );
}

pub(super) fn region(
    id: u128,
    source: SourceId,
    phrase: (i64, i64),
    proj: (i64, i64),
) -> MidiPhraseRegion {
    MidiPhraseRegion {
        id: MidiCompRegionId::new(id),
        source_id: source,
        phrase: MidiRange::try_new(mt(phrase.0), mt(phrase.1)).unwrap(),
        project_range: MusicalRange::try_new(musical(proj.0), musical(proj.1)).unwrap(),
    }
}

pub(super) fn lanes_for(source: SourceId, events: Vec<MidiControllerEvent>) -> MidiControllerLanes {
    MidiControllerLanes {
        lanes: vec![MidiControllerLane {
            source_id: source,
            events,
        }],
    }
}

pub(super) fn ctrl(
    tick: i64,
    channel: u8,
    kind: MidiControllerKind,
    value: i32,
) -> MidiControllerEvent {
    MidiControllerEvent {
        tick: mt(tick),
        channel,
        kind,
        value,
    }
}
