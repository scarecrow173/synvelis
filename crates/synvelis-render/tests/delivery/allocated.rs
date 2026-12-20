//! Opt-in non-sparse RF64 export through Synvelis delivery and an independent
//! Linux allocation/PCM oracle. Never writes to the default temporary directory.

use std::{
    env,
    ffi::OsStr,
    fmt::Write as _,
    fs,
    io::{self, ErrorKind},
    os::unix::fs::{DirBuilderExt, MetadataExt},
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicU64, Ordering},
};

use ruviform_audio_core::SampleFormat;
use ruviform_io_file::{DurabilityEvidence, TempState};
use synvelis_render::{
    ExportJob, ExportOutcome, ExportReceipt,
    delivery::{BroadcastOptions, Container, DeliveryEvidence, DeliveryRecipe},
    export_delivery,
};

use super::delivery::Fixture;

const RATE: u32 = 96_000;
const FRAME_BYTES: u64 = 8;
const CLIP_FRAMES: u64 = 128;
const HEADER_BYTES: u64 = 690;
const TIME_REFERENCE: u64 = (1 << 32) + 17;
const PROBE_BOUNDARY: u64 = 64 << 20;
const LONG_BOUNDARY: u64 = 1 << 32;
const ORACLE: &str = include_str!("rf64_allocated_verify.py");
static NEXT_RUN: AtomicU64 = AtomicU64::new(0);

fn identity(metadata: &fs::Metadata) -> (u64, u64) {
    (metadata.dev(), metadata.ino())
}

struct OwnedRun {
    path: PathBuf,
    created: (u64, u64),
    parent: (u64, u64),
}

impl OwnedRun {
    fn create(parent: &Path) -> io::Result<Self> {
        let parent_meta = fs::symlink_metadata(parent)?;
        if !parent.is_absolute() || !parent_meta.is_dir() || parent.canonicalize()? != parent {
            return Err(io::Error::other(
                "SYNVELIS_RF64_TEST_ROOT must name an existing canonical directory",
            ));
        }
        for _ in 0..16 {
            let seq = NEXT_RUN.fetch_add(1, Ordering::Relaxed);
            let path = parent.join(format!("rf64-{}-{seq}", std::process::id()));
            match fs::DirBuilder::new().mode(0o700).create(&path) {
                Ok(()) => {
                    let created = fs::symlink_metadata(&path)?;
                    if !created.is_dir() {
                        return Err(io::Error::other("new run path changed during creation"));
                    }
                    return Ok(Self {
                        path,
                        created: identity(&created),
                        parent: identity(&parent_meta),
                    });
                }
                Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error),
            }
        }
        Err(io::Error::other("no fresh RF64 test directory available"))
    }

    fn cleanup(&self) -> io::Result<()> {
        let meta = match fs::symlink_metadata(&self.path) {
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error),
            Ok(meta) => meta,
        };
        let parent = self
            .path
            .parent()
            .ok_or_else(|| io::Error::other("run root has no parent"))?;
        let parent_meta = fs::symlink_metadata(parent)?;
        if !meta.is_dir()
            || identity(&meta) != self.created
            || !parent_meta.is_dir()
            || identity(&parent_meta) != self.parent
        {
            return Err(io::Error::other(
                "refusing cleanup of a moved/replaced run directory",
            ));
        }
        fs::remove_dir_all(&self.path)?;
        match fs::symlink_metadata(&self.path) {
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
            Ok(_) => Err(io::Error::other("run directory still exists after cleanup")),
        }
    }
}

impl Drop for OwnedRun {
    fn drop(&mut self) {
        if let Err(error) = self.cleanup() {
            eprintln!("RF64 run cleanup failed: {error}");
        }
    }
}

fn oracle(mode: &str, path: &Path, boundary: u64, receipt: Option<&str>) {
    let output = Command::new("python3")
        .args(["-I", "-c", ORACLE, mode])
        .arg(path)
        .arg(boundary.to_string())
        .arg(OsStr::new(receipt.unwrap_or("-")))
        .output()
        .expect("opt-in allocated RF64 test needs host Python 3");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "RF64 {mode} {status}: {stdout}{stderr}",
        status = output.status
    );
    println!("RF64 {mode}: {stdout}");
}

fn marker_samples(pcm16: &mut [u8]) {
    assert_eq!(pcm16.len(), usize::try_from(CLIP_FRAMES * 4).unwrap());
    let (frames, _) = pcm16.as_chunks_mut::<4>();
    for (frame, stereo) in frames.iter_mut().enumerate() {
        let i = i16::try_from(frame + 1).unwrap();
        stereo[..2].copy_from_slice(&(i * 128).to_le_bytes());
        stereo[2..].copy_from_slice(&(-i * 64).to_le_bytes());
    }
}

fn verify_delivery(
    receipt: &ExportReceipt,
    evidence: &DeliveryEvidence,
    destination: &Path,
    frames: u64,
) -> String {
    let data = frames * FRAME_BYTES;
    let size = HEADER_BYTES + data;
    assert_eq!(receipt.render.path.as_path(), destination);
    assert_eq!(receipt.render.frames_emitted, frames);
    assert_eq!(receipt.render.publish.destination(), destination);
    assert_eq!(
        receipt.render.publish.durability(),
        DurabilityEvidence::FileSynced
    );
    assert_eq!(receipt.render.publish.temp_state(), TempState::Absent);
    assert!(receipt.capability.wav_rf64);
    assert_eq!(
        (
            receipt.verified.frames,
            receipt.verified.sample_rate,
            receipt.verified.channels
        ),
        (frames, RATE, 2)
    );
    assert!(receipt.verified.reopened && receipt.verified.pcm_checked);
    assert_eq!(
        (
            evidence.layout.frames,
            evidence.layout.header_bytes,
            evidence.layout.data_bytes,
            evidence.layout.file_len,
            evidence.layout.riff_size,
            evidence.layout.pad_bytes
        ),
        (frames, HEADER_BYTES, data, size, size - 8, 0)
    );
    assert_eq!(
        evidence.recipe.broadcast.time_reference,
        Some(TIME_REFERENCE)
    );
    assert!(evidence.quantized.is_none());
    let mut hash = String::with_capacity(64);
    for byte in evidence.pcm_sha256 {
        write!(hash, "{byte:02x}").unwrap();
    }
    hash
}

fn run(boundary: u64) {
    let parent = PathBuf::from(
        env::var_os("SYNVELIS_RF64_TEST_ROOT")
            .expect("opt-in test needs SYNVELIS_RF64_TEST_ROOT (caller-owned output mount)"),
    );
    let owner = OwnedRun::create(&parent).expect("create a fresh owned run directory");
    oracle("preflight", &owner.path, boundary, None);
    let boundary_frame = boundary / FRAME_BYTES;
    let frames = boundary_frame + 8;
    let late = i64::try_from(frames - CLIP_FRAMES).unwrap();
    let f = Fixture::with_placements(
        owner.path.join("fixture"),
        RATE,
        usize::try_from(CLIP_FRAMES).unwrap(),
        &[0, late],
        marker_samples,
    );
    let mut request = f.request("allocated.rf64");
    request.engine.sample_rate = RATE;
    request.engine.block_frames = 4_096;
    request.max_block = 4_096;
    request.range_end = frames;
    request.wire_format = SampleFormat::F32;
    let recipe = DeliveryRecipe {
        broadcast: BroadcastOptions {
            container: Container::Rf64,
            time_reference: Some(TIME_REFERENCE),
            ..BroadcastOptions::default()
        },
        ..DeliveryRecipe::default()
    };
    let delivered = export_delivery(&f.1, &request, recipe, &ExportJob::new());
    let receipt = match delivered.outcome {
        ExportOutcome::Completed { receipt } => receipt,
        outcome => panic!("production export did not complete: {outcome:?}"),
    };
    let evidence = delivered.evidence.expect("sealed and published evidence");
    let hash = verify_delivery(&receipt, &evidence, &request.destination, frames);
    oracle("verify", &request.destination, boundary, Some(&hash));
    drop(f);
    owner.cleanup().expect("verify cleanup of exactly this run");
}

#[test]
#[ignore = "writes and reads a fully allocated 64 MiB probe; requires explicit Linux scratch"]
fn rf64_allocated_broadcast_probe_64mib() {
    run(PROBE_BOUNDARY);
}

#[test]
#[ignore = "writes and reads more than 4 GiB; requires explicitly budgeted Linux scratch"]
fn rf64_allocated_long_broadcast() {
    run(LONG_BOUNDARY);
}
