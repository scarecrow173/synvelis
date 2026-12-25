//! One-time hosted Windows enumeration only. Never open/send/provision.
#![cfg(windows)]

use ruviform_audio_core::midi_input::MidiInputEnumerator;
use ruviform_audio_core::midi_output::MidiOutputEnumerator;
use std::collections::BTreeSet;

#[test]
fn controller_winmm_readonly_preflight() {
    let backend = ruviform_midi_device::backend();
    let inputs = backend.input_ports();
    let outputs = backend.output_ports();
    let (inputs, outputs) = match (inputs, outputs) {
        (Ok(inputs), Ok(outputs)) => (inputs, outputs),
        (inputs, outputs) => {
            println!(
                "WINMM_PREFLIGHT NOT_RUN enumeration input={:?} output={:?}",
                inputs.as_ref().map(Vec::len),
                outputs.as_ref().map(Vec::len)
            );
            return;
        }
    };
    println!(
        "WINMM_PREFLIGHT inputs={} outputs={}",
        inputs.len(),
        outputs.len()
    );
    let matching: BTreeSet<_> = inputs
        .iter()
        .map(|input| input.info().name.clone())
        .filter(|name| outputs.iter().any(|output| &output.info().name == name))
        .collect();
    println!(
        "WINMM_PREFLIGHT bidirectional_name_candidates={}",
        matching.len()
    );
    for name in matching {
        for input in inputs.iter().filter(|input| input.info().name == name) {
            println!(
                "WINMM_PREFLIGHT candidate input id={} origin={:?} name={:?}",
                input.info().id,
                input.info().origin,
                name
            );
        }
        for output in outputs.iter().filter(|output| output.info().name == name) {
            println!(
                "WINMM_PREFLIGHT candidate output id={} origin={:?} name={:?}",
                output.info().id,
                output.info().origin,
                name
            );
        }
    }
    // A bidirectional name is only a candidate, not route identity or
    // isolation. This hosted task has no explicitly reserved A/B/F pair.
    println!(
        "WINMM_PREFLIGHT NOT_RUN no explicitly reserved isolated A/B/F routes supplied; no port opened or sent"
    );
}
