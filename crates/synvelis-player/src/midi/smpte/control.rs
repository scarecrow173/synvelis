//! Source-side admission, not a second playback/chase engine. The SDK
//! handles the actual restore, emission order, and receiver cleanup.
use super::super::{MidiCompileError, chase_kind, note_key};
use super::SMPTE_TRANSPORT_CONTROL_CHANGES;
use ruviform_media_core::{MidiKind, MidiProgram, MidiValue};
use synvelis_project::MidiControllerKind;

pub(super) fn lower(status: u8, data: &[u8]) -> Result<Option<MidiKind>, MidiCompileError> {
    Ok(Some(match (status >> 4, data) {
        (0xA, &[key, value]) => MidiKind::PolyPressure {
            key: note_key(key)?,
            pressure: MidiValue::from_u7(value),
        },
        (0xB, &[n, value]) if SMPTE_TRANSPORT_CONTROL_CHANGES.contains(&n) || n == 64 => {
            chase_kind(MidiControllerKind::Cc(n), i32::from(value))?
        }
        (0xC, &[value]) => MidiKind::ProgramChange {
            program: MidiProgram::new(value)?,
        },
        (0xD, &[value]) => MidiKind::ChannelPressure {
            pressure: MidiValue::from_u7(value),
        },
        (0xE, &[lsb, msb]) => chase_kind(
            MidiControllerKind::PitchBend,
            i32::from(lsb) | (i32::from(msb) << 7),
        )?,
        _ => return Ok(None),
    }))
}

#[derive(Default)]
pub(super) struct Pedals {
    down: [Option<(usize, usize)>; 16],
    retained: [u128; 16],
}

impl Pedals {
    pub(super) fn controller(&mut self, channel: u8, kind: MidiKind, origin: (usize, usize)) {
        if let MidiKind::ControlChange { controller, value } = kind
            && controller.get() == 64
        {
            let ch = usize::from(channel);
            if MidiValue::as_u7(value) >= 64 {
                self.down[ch] = Some(origin);
            } else {
                self.down[ch] = None;
                self.retained[ch] = 0;
            }
        }
    }

    pub(super) fn key_up(&mut self, channel: u8, key: u8) {
        let ch = usize::from(channel);
        if self.down[ch].is_some() {
            self.retained[ch] |= 1_u128 << key;
        }
    }

    pub(super) fn retains(&self, channel: u8, key: u8) -> bool {
        self.retained[usize::from(channel)] & (1_u128 << key) != 0
    }

    pub(super) fn unclosed(&self) -> Option<(usize, usize)> {
        self.down.iter().flatten().copied().min()
    }
}
