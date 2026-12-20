//! Regression tests for legacy local import (#1043).
use std::fs::{self, File};
use std::io::{Seek, Write};
use std::path::PathBuf;
use synvelis_player::ImportError;
use synvelis_player::fixture::{wav_pcm16, write_fixture};
use synvelis_player::import::{
    BlobMaterialization, ImportRequest, blob_path, content_digest, content_digest_stream,
    import_local,
};
use synvelis_project::{
    Command, CounterIdGenerator, ImportId, Project, ProjectController, ProjectId, ProjectOp,
};

struct Temp(PathBuf);

impl Temp {
    fn new(name: &str) -> Self {
        let path = synvelis_test_support::test_tmp_dir()
            .join(format!("syn-local-{}-{name}", std::process::id()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn request(&self) -> ImportRequest {
        ImportRequest {
            path: self.0.join("src.wav"),
            media_root: self.0.join("media"),
            staging_root: self.0.join("staging"),
            resume: None,
        }
    }
    fn staged(&self) -> PathBuf {
        self.0
            .join("staging")
            .join(format!("import-{:032x}", 1))
            .join("source.bin")
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn controller() -> ProjectController {
    ProjectController::new(
        Project::new(ProjectId::new(7), "stream"),
        Box::new(CounterIdGenerator::new(1)),
    )
}

#[test]
fn digest_boundaries_rewind_the_measured_handle() {
    let tmp = Temp::new("boundary");
    for n in [0, 1, 65_535, 65_536, 65_537, 131_073] {
        let data: Vec<u8> = (0..n)
            .map(|i: i32| (i * 17 + i / 251).to_le_bytes()[0])
            .collect();
        let path = tmp.0.join("bytes");
        fs::write(&path, &data).unwrap();
        let mut file = File::open(path).unwrap();
        file.seek(std::io::SeekFrom::End(0)).unwrap();
        assert_eq!(
            content_digest_stream(&mut file).unwrap(),
            content_digest(&data)
        );
        assert_eq!(file.stream_position().unwrap(), 0);
    }
}

#[test]
fn conflicting_existing_blob_never_replaced_and_recovery_preserves_pin() {
    let tmp = Temp::new("pin");
    let mut request = tmp.request();
    let bytes = write_fixture(&request.path, 2, 48_000, 65_537).unwrap();
    let path = blob_path(&request.media_root, &content_digest(&bytes));
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut bad = bytes.clone();
    *bad.last_mut().unwrap() ^= 1;
    fs::write(&path, &bad).unwrap();
    let mut c = controller();
    assert!(matches!(
        import_local(&mut c, &request),
        Err(ImportError::Corrupt { .. })
    ));
    assert!(c.live().sources.is_empty());
    assert_eq!(fs::read(&path).unwrap(), bad);
    assert_eq!(fs::read(&request.path).unwrap(), bytes);

    request.resume = Some(ImportId::new(1));
    fs::remove_file(&path).unwrap();
    fs::remove_file(tmp.staged()).unwrap();
    fs::write(&request.path, &bad).unwrap();
    assert!(matches!(
        import_local(&mut c, &request),
        Err(ImportError::Corrupt { .. })
    ));
    assert!(c.live().sources.is_empty());
    assert!(!path.exists());
    fs::write(&request.path, &bytes).unwrap();
    let out = import_local(&mut c, &request).unwrap();
    assert_eq!(out.blob.materialized, BlobMaterialization::Created);
    assert_eq!(fs::read(&path).unwrap(), bytes);
    fs::write(tmp.staged(), b"changed after publish").unwrap();
    assert_eq!(fs::read(&path).unwrap(), bytes);
    assert!(import_local(&mut c, &request).unwrap().reused);
    let rev = c.live_revision();
    fs::write(&path, &bad).unwrap();
    assert!(matches!(
        import_local(&mut c, &request),
        Err(ImportError::Corrupt { .. })
    ));
    assert_eq!(c.live_revision(), rev);
    assert_eq!(fs::read(&path).unwrap(), bad);
    assert_eq!(c.live().sources.len(), 1);
}

#[test]
fn stale_retry_cannot_commit_over_intervening_edit() {
    let tmp = Temp::new("revision");
    let mut r = tmp.request();
    let mut c = controller();
    assert!(matches!(
        import_local(&mut c, &r),
        Err(ImportError::StagingIo { .. })
    ));
    write_fixture(&r.path, 1, 48_000, 8).unwrap();
    c.apply(Command {
        expected_revision: c.live_revision(),
        op: ProjectOp::AddTrack {
            name: "edited".into(),
        },
    })
    .unwrap();
    let rev = c.live_revision();
    r.resume = Some(ImportId::new(1));
    assert!(matches!(
        import_local(&mut c, &r),
        Err(ImportError::Conflict { .. })
    ));
    assert_eq!(c.live_revision(), rev);
    assert!(c.live().sources.is_empty());
    assert!(!r.media_root.exists());
}

#[test]
#[ignore = "explicit large PCM payload and memory probe"]
fn large_wav_64() {
    large_wav(64);
}

#[test]
#[ignore = "explicit large PCM payload and memory probe"]
fn large_wav_256() {
    large_wav(256);
}

fn large_wav(mib: u32) {
    let tmp = Temp::new(&format!("large-{mib}"));
    let r = tmp.request();
    let size = mib * 1_048_576;
    let mut hdr = wav_pcm16(2, 48_000, 0);
    hdr[4..8].copy_from_slice(&(size + 36).to_le_bytes());
    hdr[40..44].copy_from_slice(&size.to_le_bytes());
    let mut file = File::create(&r.path).unwrap();
    file.write_all(&hdr).unwrap();
    file.set_len(u64::from(size) + 44).unwrap();
    drop(file);
    let mut c = controller();
    let out = import_local(&mut c, &r).unwrap();
    assert_eq!(out.media.frames, u64::from(size) / 4);
    assert_eq!(out.blob.byte_len, u64::from(size) + 44);
    assert_eq!(
        content_digest_stream(&mut File::open(&r.path).unwrap()).unwrap(),
        out.media.digest
    );
    eprintln!(
        "payload={mib}MiB frames={} byte_len={} digest={}",
        out.media.frames, out.blob.byte_len, out.media.digest
    );
}
