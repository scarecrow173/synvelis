//! Independent receiving instrument: explicitly separates physical keys, sounding
//! voices, pedal, program and per-key pressure. Recorded inside the real callback,
//! never computed by inspecting or replaying the SDK's transport ledger.
use ruviform_media_core::{MidiEvent, MidiKind, MidiValue};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Snapshot {
    pub(super) program: Option<u8>,
    pub(super) channel_pressure: Option<u8>,
    pub(super) key_pressure: Option<u8>,
    pub(super) keys: u128,
    pub(super) sounding: u128,
}

struct Channel {
    program: Option<u8>,
    pressure: Option<u8>,
    per_key: [Option<u8>; 128],
    pedal: bool,
    keys: u128,
    sounding: u128,
}

impl Default for Channel {
    fn default() -> Self {
        Self {
            program: None,
            pressure: None,
            per_key: [None; 128],
            pedal: false,
            keys: 0,
            sounding: 0,
        }
    }
}

#[derive(Default)]
pub(super) struct Instrument([Channel; 16]);

impl Instrument {
    pub(super) fn receive(&mut self, event: MidiEvent) -> Snapshot {
        let c = &mut self.0[usize::from(event.channel.get())];
        let key = event.note_identity().map(|id| id.key.get());
        match event.kind {
            MidiKind::ProgramChange { program } => c.program = Some(program.get()),
            MidiKind::ChannelPressure { pressure } => c.pressure = Some(MidiValue::as_u7(pressure)),
            MidiKind::NoteOn { key, velocity } if velocity != 0 => {
                let bit = 1_u128 << key.get();
                c.keys |= bit;
                c.sounding |= bit;
                c.per_key[usize::from(key.get())] = None;
            }
            MidiKind::NoteOff { key, .. } | MidiKind::NoteOn { key, .. } => {
                let bit = 1_u128 << key.get();
                c.keys &= !bit;
                if !c.pedal {
                    c.sounding &= !bit;
                }
            }
            MidiKind::PolyPressure { key, pressure }
                if (c.sounding & (1_u128 << key.get())) != 0 =>
            {
                c.per_key[usize::from(key.get())] = Some(MidiValue::as_u7(pressure));
            }
            MidiKind::ControlChange { controller, value } if controller.get() == 64 => {
                c.pedal = MidiValue::as_u7(value) >= 64;
                if !c.pedal {
                    c.sounding = c.keys;
                }
            }
            _ => {}
        }
        Snapshot {
            program: c.program,
            channel_pressure: c.pressure,
            key_pressure: key.and_then(|k| c.per_key[usize::from(k)]),
            keys: c.keys,
            sounding: c.sounding,
        }
    }
}
