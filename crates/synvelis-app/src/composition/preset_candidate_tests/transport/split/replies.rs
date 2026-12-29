//! Test-only barriers around the real Dedicated runner. The non-Send
//! owner is inside setState. Its SDK reader handles one complete frame
//! before it reads the next, so an answered probe behind `BlockDone`
//! fences host result staging. Reading bytes from a pipe would not.
use super::*;
use ruviform_plugin_core::{ProcessStatus, wire};
use ruviform_plugin_host::{LivenessProbe, LivenessProbeKind, LivenessProbePoll};
use std::{
    fs, io,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64},
    },
};

const LOGS: &str = "block-replies";

/// The replacement has no pre-issued probes. Once the control owner
/// returns, it can fence the replacement directly on its actual handle.
#[derive(Default)]
pub(super) struct Publication {
    pub(super) returned: AtomicBool,
    staged_through: AtomicU64,
}

impl Publication {
    pub(super) fn service(
        &self,
        host: &mut PluginHost,
        old: PluginHandle,
        new: PluginHandle,
        finished: impl Fn() -> bool,
    ) {
        let mut staged = 0;
        wait_for(|| {
            if finished() {
                return true;
            }
            let sent = host.audio_counters(new).unwrap().submitted_blocks;
            if sent > staged {
                assert_eq!(sent, staged + 1);
                await_staged(host, new, sent);
                staged = sent;
                let cut = host.audio_counters(old).unwrap().submitted_blocks;
                self.staged_through.store(cut + staged, Ordering::Release);
            }
            false
        });
    }
}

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

    pub(super) fn after_callback(
        &self,
        calls: usize,
        probe: &LivenessProbe,
        publication: Option<&Publication>,
    ) {
        await_reply(self.dir, calls);
        // Publication by itself is never audio evidence. While the old
        // runner still serves us, its exact probe must be answered.
        wait_for(|| match probe.poll() {
            LivenessProbePoll::Answered => true,
            LivenessProbePoll::Pending => publication
                .is_some_and(|p| p.staged_through.load(Ordering::Acquire) == calls as u64),
            other => panic!("lost host acknowledgement for call {calls}: {other:?}"),
        });
        // A real reply can arrive faster than the non-RT service loop
        // collects the previous guards. Wait for actual collection, or
        // for publication to return the service role to the owner.
        let frames = (calls * PRESET_BLOCK) as u64;
        wait_for(|| {
            self.serviced.load(Ordering::Acquire) >= frames
                || publication.is_some_and(|p| p.returned.load(Ordering::Acquire))
        });
    }
}

/// Queue the real host's probes before it enters synchronous restore.
/// The runner has answered each one, but its proxy withholds the replies
/// until the corresponding old audio completions have passed through.
pub(super) fn arm(
    dir: &Path,
    host: &mut PluginHost,
    handle: PluginHandle,
    count: usize,
) -> Vec<LivenessProbe> {
    settle_before_readback(host, handle);
    let marker = dir.join("hold-scans");
    fs::write(&marker, count.to_string()).unwrap();
    let probes: Vec<_> = (0..count)
        .map(|_| {
            host.begin_liveness_probe(handle, LivenessProbeKind::CommandIpc)
                .unwrap()
        })
        .collect();
    wait_for(|| !marker.exists());
    assert!(
        probes
            .iter()
            .all(|probe| probe.poll() == LivenessProbePoll::Pending)
    );
    probes
}

/// Check the exact split before releasing any remaining diagnostic replies.
/// Each physical call must have run on just one of the two children.
pub(super) fn publication_cut(
    host: &mut PluginHost,
    before: PluginHandle,
    after: PluginHandle,
    initial: usize,
    blocks: usize,
    probes: &[LivenessProbe],
) -> usize {
    let submitted = |handle| {
        settle_before_readback(host, handle);
        usize::try_from(host.audio_counters(handle).unwrap().submitted_blocks).unwrap()
    };
    let cut = submitted(before);
    assert_eq!(cut + submitted(after), blocks);
    let (used, spare) = probes.split_at(cut - initial);
    assert!(used.iter().all(|p| p.poll() == LivenessProbePoll::Answered));
    assert!(spare.iter().all(|p| p.poll() == LivenessProbePoll::Pending));
    await_staged(host, before, cut as u64);
    assert!(
        spare
            .iter()
            .all(|p| p.poll() == LivenessProbePoll::Answered)
    );
    eprintln!(
        "publication cut {cut}/{blocks}, acknowledged {} old audio replies, recovered {} spare probes",
        used.len(),
        spare.len()
    );
    cut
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
// Check the child's actual sequence independently of the SDK probe.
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
