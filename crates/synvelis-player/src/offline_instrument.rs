//! Read-only, non-realtime playback of an explicitly selected SF2 preset.
//! The preview is isolated from devices, plug-ins, Project edits and master output.

use std::ops::Range;

use ruviform_io_sf2::{BankIdentity, Preset, offline};
use ruviform_media_core::{MidiChannel, MidiEvent, MidiKind, MidiValue, TimeBase};
use synvelis_project::{
    MidiCompSelection, MidiControllerLanes, Project, TickTimeMapping, compile_midi_comp,
};

use crate::midi::{MidiCompileError, compile_midi_audition_events};

/// The V1 audition transport uses absolute frames at this rate, independently
/// of the master export or currently installed audio device.
pub const SAMPLE_RATE: u32 = offline::SAMPLE_RATE;
/// Maximum number of simultaneous physical sample voices in V1.
pub const VOICE_CAP: usize = offline::MAX_VOICES;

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

/// Failure to connect a verified selection to the offline PCM renderer.
#[derive(Debug)]
#[non_exhaustive]
pub enum PcmPreparationError {
    /// Failed SF2 admission, including unsupported render profiles.
    Bank(ruviform_io_sf2::Error),
    /// An event precedes zero, outside the offline renderer's absolute clock.
    NegativeFrame(i64),
    /// V1 does not collapse independently controlled channels into one voice state.
    MultipleChannels,
    /// The caller's MIDI event is outside the selected SF2 preview profile.
    UnsupportedMidi(MidiKind),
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
    terminal_panic: Range<usize>,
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
        let compiled = compile_midi_audition_events(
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
            events: compiled.events,
            terminal_panic: compiled.terminal_panic,
        })
    }

    /// Open the checked bank/preset with the shared Ruviform PCM renderer.
    ///
    /// Authored MIDI is never substituted by a different preset or CC. The
    /// compiler's terminal panic is tagged separately and clears all voices.
    ///
    /// # Errors
    /// Rejects unsupported SF2 render profiles, negative times, multiple
    /// channels or MIDI outside the single-channel note/CC7/CC64 profile.
    pub fn prepare_pcm(&self) -> Result<PreparedPcmAudition<'a>, PcmPreparationError> {
        let prepared = offline::prepare(
            self.bytes,
            self.instrument.bank_identity,
            self.instrument.bank,
            u16::from(self.instrument.program),
        )
        .map_err(PcmPreparationError::Bank)?;
        let mut channel = None;
        let mut events = Vec::with_capacity(self.events.len());
        for (index, &(frame, event)) in self.events.iter().enumerate() {
            let frame =
                u64::try_from(frame).map_err(|_| PcmPreparationError::NegativeFrame(frame))?;
            let lowered = if self.terminal_panic.contains(&index) {
                offline::Event::Reset
            } else {
                if *channel.get_or_insert(event.channel) != event.channel {
                    return Err(PcmPreparationError::MultipleChannels);
                }
                match event.kind {
                    MidiKind::NoteOn { key, velocity } => offline::Event::NoteOn {
                        key: key.get(),
                        velocity: MidiValue::as_u7(velocity),
                    },
                    MidiKind::NoteOff { key, .. } => offline::Event::NoteOff { key: key.get() },
                    MidiKind::ControlChange { controller, value }
                        if matches!(controller.get(), 7 | 64) =>
                    {
                        offline::Event::Control {
                            number: controller.get(),
                            value: MidiValue::as_u7(value),
                        }
                    }
                    _ => return Err(PcmPreparationError::UnsupportedMidi(event.kind)),
                }
            };
            events.push(offline::At {
                frame,
                event: lowered,
            });
        }
        Ok(PreparedPcmAudition { prepared, events })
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

/// Verified SF2 dry stereo preview and its immutable schedule.
#[derive(Debug)]
pub struct PreparedPcmAudition<'a> {
    prepared: offline::Prepared<'a>,
    events: Vec<offline::At>,
}

impl<'a> PreparedPcmAudition<'a> {
    /// The exact renderer, preset, sample format and bank identity.
    #[must_use]
    pub const fn recipe(&self) -> offline::Recipe {
        self.prepared.recipe()
    }

    /// Start an independent audition at absolute frame zero.
    #[must_use]
    pub fn start(&self) -> PcmAudition<'_, 'a> {
        PcmAudition {
            session: self.prepared.new_session(),
            events: &self.events,
            stopped: false,
        }
    }
}

/// Private offline transport; it has no connection to a Project or audio device.
#[derive(Debug)]
pub struct PcmAudition<'preview, 'bank> {
    session: offline::Session<'preview, 'bank>,
    events: &'preview [offline::At],
    stopped: bool,
}

impl PcmAudition<'_, '_> {
    /// Render exactly this half-open block, preserving equal-frame order.
    ///
    /// # Errors
    /// A bad block width or exhausted voice capacity publishes neither PCM
    /// nor partial state. No branch substitutes or steals a voice.
    pub fn render(&mut self, frames: usize) -> Result<offline::Rendered, offline::RenderError> {
        let start = self.session.frame();
        let end = start
            .checked_add(frames as u64)
            .ok_or(offline::RenderError::FrameOverflow)?;
        let events = if self.stopped {
            &[]
        } else {
            let first = self.events.partition_point(|event| event.frame < start);
            let last = self.events.partition_point(|event| event.frame < end);
            &self.events[first..last]
        };
        self.session.render(frames, events)
    }

    /// Stop and clear all held/releasing voices. Further blocks are silent
    /// until an explicit seek.
    pub fn stop(&mut self) {
        self.session.reset_to(self.session.frame());
        self.stopped = true;
    }

    /// Clear voices and start from this frame; notes before it are not chased.
    /// Authored events at and after this frame still take effect.
    pub fn seek(&mut self, frame: u64) {
        self.session.reset_to(frame);
        self.stopped = false;
    }

    /// Absolute cursor of the next frame, even when stopped.
    #[must_use]
    pub const fn frame(&self) -> u64 {
        self.session.frame()
    }

    /// Active physical voices, including release stages.
    #[must_use]
    pub fn voice_count(&self) -> usize {
        self.session.voices().len()
    }
}

const AUDITION_BASE: TimeBase = match TimeBase::sample_rate(SAMPLE_RATE) {
    Ok(base) => base,
    Err(_) => panic!("audition rate must be positive"),
};
