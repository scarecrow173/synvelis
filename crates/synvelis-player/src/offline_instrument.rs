//! Read-only, non-realtime preparation for an explicitly selected MIDI audition.
//! No device, plug-in, renderer, project edit, or master output is selected here.

use std::ops::Range;

use ruviform_io_sf2::{BankIdentity, Preset};
use ruviform_media_core::{MidiChannel, MidiEvent, TimeBase};
use synvelis_project::{
    MidiCompSelection, MidiControllerLanes, Project, TickTimeMapping, compile_midi_comp,
};

use crate::midi::{MidiCompileError, compile_midi_events};

/// The V1 audition transport uses absolute frames at this rate, independently
/// of the master export or currently installed audio device.
pub const SAMPLE_RATE: u32 = 48_000;

/// Expected identity and exact SF2 preset key supplied by the caller; never
/// inferred from a filename, first program, or missing plug-in.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AuditionInstrument {
    /// Expected serialized bank length and SHA-256 of the whole file.
    pub bank_identity: BankIdentity,
    /// MIDI bank number (0..=16383).
    pub bank: u16,
    /// MIDI program number (0..=127).
    pub program: u8,
}

/// A failure to prepare, not an instruction to render a fallback instrument.
#[derive(Debug)]
pub enum AuditionError {
    /// Actual bytes, bank structure, or requested key failed verification.
    Bank(ruviform_io_sf2::Error),
    /// Project selection or tempo mapping could not be validated.
    Selection(synvelis_project::Error),
    /// A selected MIDI event could not be lowered to an engine frame.
    Midi(MidiCompileError),
}

/// A verified, non-rendered handoff. The exact inspected bytes are borrowed
/// for the lifetime of the handoff, so a subsequent path change cannot switch
/// banks. The MIDI event sequence is detached from further project edits.
#[derive(Debug)]
pub struct PreparedAudition<'a> {
    bytes: &'a [u8],
    instrument: AuditionInstrument,
    preset: Preset,
    events: Vec<(i64, MidiEvent)>,
}

impl<'a> PreparedAudition<'a> {
    /// Select the exact preset in the supplied bytes, compile the selected
    /// MIDI material with its project tempo, and retain the resulting sequence.
    /// This neither renders PCM nor claims any renderer supports this preset.
    ///
    /// # Errors
    /// Returns the bank adapter's typed error for invalid identity or key,
    /// or the existing Project / Player error for invalid musical material.
    pub fn prepare(
        bytes: &'a [u8],
        instrument: AuditionInstrument,
        project: &Project,
        selection: &MidiCompSelection,
        lanes: &MidiControllerLanes,
        fallback_channel: MidiChannel,
    ) -> Result<Self, AuditionError> {
        let bank = ruviform_io_sf2::inspect(bytes, instrument.bank_identity)
            .map_err(AuditionError::Bank)?;
        let preset = bank
            .select(instrument.bank, u16::from(instrument.program))
            .map_err(AuditionError::Bank)?
            .preset()
            .clone();
        let plan =
            compile_midi_comp(project, selection, lanes).map_err(AuditionError::Selection)?;
        let mapping = TickTimeMapping::new(&project.tempo_map).map_err(AuditionError::Selection)?;
        let events = compile_midi_events(
            project,
            &plan,
            &mapping,
            AUDITION_BASE,
            fallback_channel.get(),
        )
        .map_err(AuditionError::Midi)?;
        Ok(Self {
            bytes,
            instrument,
            preset,
            events,
        })
    }

    /// Identity and exact key the caller explicitly chose.
    #[must_use]
    pub const fn instrument(&self) -> AuditionInstrument {
        self.instrument
    }

    /// Exact, already verified immutable bytes to use for any later render.
    #[must_use]
    pub const fn bank_bytes(&self) -> &'a [u8] {
        self.bytes
    }

    /// The selected physical header, including its ordinal and display name.
    #[must_use]
    pub const fn preset(&self) -> &Preset {
        &self.preset
    }

    /// Prepared MIDI for the half-open range of absolute audition frames.
    /// Equal-frame messages retain the compiled project's order. No event is
    /// consumed or replaced by a fabricated chase when ranges are inspected.
    #[must_use]
    pub fn events_in(&self, frames: Range<i64>) -> &[(i64, MidiEvent)] {
        if frames.is_empty() {
            return &[];
        }
        let start = self
            .events
            .partition_point(|(frame, _)| *frame < frames.start);
        let end = self
            .events
            .partition_point(|(frame, _)| *frame < frames.end);
        &self.events[start..end]
    }
}

const AUDITION_BASE: TimeBase = match TimeBase::sample_rate(SAMPLE_RATE) {
    Ok(base) => base,
    Err(_) => panic!("audition rate must be positive"),
};
