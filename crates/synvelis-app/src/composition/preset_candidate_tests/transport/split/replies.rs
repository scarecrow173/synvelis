//! Test-only pipe barriers around the real Dedicated runner. Delay EOF
//! across a real exit, or copy replies while the owner is inside `setState`
//! and cannot lend its `!Send` `PluginHost` to the callback thread. Never
//! touch the measured callback or generate protocol messages.
use super::*;
use ruviform_plugin_core::{ProcessStatus, wire};
use std::{
    fs, io,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64},
    },
};

const LOGS: &str = "block-replies";

pub(super) struct Restore<'a> {
    pub(super) dir: &'a Path,
    serviced: Arc<AtomicU64>,
}

impl<'a> Restore<'a> {
    pub(super) fn new(dir: &'a Path, control: &SessionRoutingControl) -> Self {
        Self {
            dir,
            serviced: control.preset_serviced_frames(),
        }
    }

    pub(super) fn after_callback(&self, calls: usize, published: Option<&AtomicBool>) {
        await_reply(self.dir, calls);
        // A real reply can arrive faster than the non-RT service loop
        // collects the previous guards. Wait for actual collection, or
        // for publication to return the service role to the owner.
        let frames = (calls * PRESET_BLOCK) as u64;
        wait_for(|| {
            self.serviced.load(Ordering::Acquire) >= frames
                || published.is_some_and(|done| done.load(Ordering::Acquire))
        });
    }
}

pub(super) fn enable(dir: &Path) {
    fs::create_dir(dir.join(LOGS)).unwrap();
}

pub(super) fn delay_exit(dir: &Path) -> std::path::PathBuf {
    let gate = dir.join("delay-exit");
    fs::create_dir(&gate).unwrap();
    gate
}

pub(super) fn observe(routes: &mut ProductPluginComposition) {
    let Some(gate) = std::env::var_os("SYNVELIS_STOPPED_CAPTURE_GATE_DIR") else {
        return;
    };
    let dir = Path::new(&gate);
    let (path, script) = if dir.join(LOGS).is_dir() {
        (dir.join(LOGS), include_str!("replies.py"))
    } else if dir.join("delay-exit").is_dir() {
        (dir.join("delay-exit"), include_str!("exit_gate.py"))
    } else {
        return;
    };
    let [plugin] = &mut routes.out_of_process[..] else {
        panic!("one Dedicated runner per generation")
    };
    let spec = &mut plugin.spec;
    // The original hash-checked binary and its arguments stay intact.
    let interpreter = if cfg!(windows) { "python" } else { "python3" };
    let runner = std::mem::replace(&mut spec.program, interpreter.into());
    spec.args.splice(
        0..0,
        [
            "-I".into(),
            "-c".into(),
            script.into(),
            path.into_os_string(),
            runner,
        ],
    );
}

fn count(path: &Path) -> usize {
    let mut log = fs::File::open(path).unwrap();
    let mut frame = Vec::new();
    let mut previous = None;
    let mut count = 0;
    loop {
        match wire::read_frame(&mut log, &mut frame) {
            Ok(true) => {}
            Ok(false) => break,
            // The mirror writes chunks. Retry the unfinished frame.
            Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => break,
            Err(e) => panic!("{e}"),
        }
        if let wire::Message::BlockDone {
            instance,
            seq,
            result,
        } = wire::decode(&frame).unwrap()
        {
            if let Some(expected) = previous {
                assert_eq!((instance, seq), expected);
            }
            previous = Some((instance, seq.checked_add(1).unwrap()));
            assert_eq!(result.status, ProcessStatus::Continue);
            assert_eq!(result.tail_frames, 0);
            count += 1;
        }
    }
    count
}

// There is exactly one submit per physical callback across all Dedicated
// instances. The apply/restore path may not run the candidate in parallel.
// The next callback is released only after this one has a real reply.
fn await_reply(dir: &Path, expected: usize) {
    wait_for(|| {
        let completed: usize = fs::read_dir(dir.join(LOGS))
            .unwrap()
            .map(|entry| count(&entry.unwrap().path()))
            .sum();
        assert!(
            completed <= expected,
            "extra child output {completed} for {expected} callbacks"
        );
        completed == expected
    });
}
