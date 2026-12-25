#!/usr/bin/env python3
"""Disposable reporting fixture only. No SDK/runtime source modification."""
import hashlib
import pathlib
import subprocess
import sys

ROOT = pathlib.Path(sys.argv[1]).resolve()
PIN = "aafd83e6e52ae2ee0fe872c627e481c63e95471a"
assert subprocess.check_output(["git", "-C", str(ROOT), "rev-parse", "HEAD"], text=True).strip() == PIN

def replace_once(path, old, new):
    file = ROOT / path
    text = file.read_text()
    assert text.count(old) == 1, (path, "fixture anchor mismatch")
    file.write_text(text.replace(old, new))

VST3 = "crates/ruviform-plugin-test-vst3/src/component.rs"
CLAP = "crates/ruviform-plugin-test-clap/src/plugin.rs"
replace_once(VST3,
"""        // A bus pointer must be non-null whenever its count is
""",
"""        // QA-only reporting fixture: actual input parameter -> distinct
        // reported value only for selected .25/.375 explicit inputs.
        // Other routine writes (including .625) have no report; .875
        // deliberately emits a malformed ABI offset for negative testing.
        let qa_report = events.iter().filter_map(|event| {
            if let EventKind::ParamValue(param) = event.kind()
                && param.param_id == GAIN_PARAM.id
                && [0.25_f64.to_bits(), 0.375_f64.to_bits(), 0.875_f64.to_bits()].contains(&param.value.get().to_bits())
            {
                Some((param.param_id, event.frame_offset(), param.value.get()))
            } else {
                None
            }
        }).last();

        // A bus pointer must be non-null whenever its count is
""")
replace_once(VST3,
"""        self.tail.store(result.tail_frames, Ordering::Release);
        match result.status {
""",
"""        if matches!(result.status, ProcessStatus::Continue | ProcessStatus::Sleep)
            && let Some((param, offset, value)) = qa_report
            // SAFETY: ProcessData's live optional ABI output queue has
            // the same lifetime as the input queues in this callback.
            && let Some(changes) = (unsafe { ComRef::from_raw(data.outputParameterChanges) })
        {
            let mut queue_index = 0_i32;
            // SAFETY: live ABI queue, valid in/out parameters.
            let queue = unsafe { changes.addParameterData(&raw const param.0, &raw mut queue_index) };
            if let Some(queue) = (unsafe { ComRef::from_raw(queue) }) {
                let output_offset = if value.to_bits() == 0.875_f64.to_bits() {
                    i32::MAX
                } else {
                    i32::try_from(offset).unwrap()
                };
                let mut point_index = 0_i32;
                // SAFETY: the host-owned queue receives a synthetic test
                // report, normal or explicitly malformed by test case.
                let _ = unsafe { queue.addPoint(output_offset, value * 0.5, &raw mut point_index) };
            }
        }
        self.tail.store(result.tail_frames, Ordering::Release);
        match result.status {
""")
replace_once(CLAP,
"""use clack_common::events::io::{InputEvents, OutputEvents};
""",
"""use clack_common::events::io::{InputEvents, OutputEvents};
use clack_common::events::{Pckn, event_types::ParamValueEvent};
""")
replace_once(CLAP,
"""        let inputs = [input_view];
        let mut outputs = [output_view];
        let result =
            self.processor
                .process(&inputs, &mut outputs, event_list, None, &mut self.context);
        self.shared.gain_mirror.store(self.processor.gain_plain());
        block::map_process_status(result)
""",
"""        let qa_report = event_list.iter().filter_map(|event| {
            if let EventKind::ParamValue(param) = event.kind()
                && param.param_id == GAIN_PARAM.id
                && [0.25_f64.to_bits(), 0.375_f64.to_bits(), 0.875_f64.to_bits()].contains(&param.value.get().to_bits())
            {
                Some((event.frame_offset(), param.value.get()))
            } else {
                None
            }
        }).last();
        let inputs = [input_view];
        let mut outputs = [output_view];
        let result =
            self.processor
                .process(&inputs, &mut outputs, event_list, None, &mut self.context);
        if matches!(result.status, ruviform_plugin_core::ProcessStatus::Continue | ruviform_plugin_core::ProcessStatus::Sleep)
            && let Some((offset, value)) = qa_report
        {
            let output_offset = if value.to_bits() == 0.875_f64.to_bits() {
                u32::MAX
            } else {
                offset
            };
            let reported = ruviform_plugin_core::ParamValue::new(value * 0.5).unwrap();
            let event = ParamValueEvent::new(
                output_offset, ClapId::new(GAIN_PARAM.id.0), Pckn::match_all(),
                GAIN_PARAM.denormalize(reported),
            );
            let _ = events.output.try_push(event);
        }
        self.shared.gain_mirror.store(self.processor.gain_plain());
        block::map_process_status(result)
""")
changed = subprocess.check_output(["git", "-C", str(ROOT), "diff", "--name-only"], text=True).splitlines()
assert set(changed) == {VST3, CLAP}, changed
for name in sorted(changed):
    print(name, hashlib.sha256((ROOT / name).read_bytes()).hexdigest())
subprocess.run(["git", "-C", str(ROOT), "diff", "--stat"], check=True)
subprocess.run(["git", "-C", str(ROOT), "diff", "--check"], check=True)
