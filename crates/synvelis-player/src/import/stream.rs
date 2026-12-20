//! Bounded I/O for the legacy local import path. Keep the existing
//! forward/reverse CRC32 identity; this is not an authentication scheme.
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use synvelis_recording::crc32::Crc32;

use super::{BlobMaterialization, ImportError, ImportManifest};

pub(super) const CHUNK: usize = 64 * 1024;

pub(super) fn io_error(e: impl std::fmt::Display) -> ImportError {
    ImportError::StagingIo {
        detail: e.to_string(),
    }
}

fn drift() -> ImportError {
    ImportError::Corrupt {
        detail: "source, staged copy or stored blob changed during verification".into(),
    }
}

// The byte count comes from the open handle, not an untrusted allocation hint.
// Reading *exactly* the original length also bounds work on a growing file.
fn forward(
    source: &mut impl Read,
    mut dest: impl Write,
    len: u64,
    buf: &mut [u8],
) -> io::Result<u32> {
    let mut left = len;
    let mut crc = Crc32::new();
    while left != 0 {
        let take = usize::try_from(left).unwrap_or(usize::MAX).min(buf.len());
        source.read_exact(&mut buf[..take])?;
        dest.write_all(&buf[..take])?;
        crc.update(&buf[..take]);
        left -= take as u64;
    }
    Ok(crc.finish())
}

pub(super) fn digest(source: &mut (impl Read + Seek), buf: &mut [u8]) -> io::Result<String> {
    let len = source.seek(SeekFrom::End(0))?;
    source.rewind()?;
    let fwd = forward(source, io::sink(), len, buf)?;
    let mut bwd = Crc32::new();
    let mut end = len;
    while end != 0 {
        let take = usize::try_from(end).unwrap_or(usize::MAX).min(buf.len());
        end -= take as u64;
        source.seek(SeekFrom::Start(end))?;
        source.read_exact(&mut buf[..take])?;
        buf[..take].reverse();
        bwd.update(&buf[..take]);
    }
    if source.seek(SeekFrom::End(0))? != len {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "byte length changed",
        ));
    }
    source.rewind()?;
    Ok(format!("{fwd:08x}{:08x}", bwd.finish()))
}

struct Pending(PathBuf);

impl Drop for Pending {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn pending(path: &Path) -> io::Result<(Pending, File)> {
    static ID: AtomicU64 = AtomicU64::new(0);
    let name = format!(
        ".import-{}-{}.part",
        std::process::id(),
        ID.fetch_add(1, Ordering::Relaxed)
    );
    let part = path.with_file_name(name);
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(&part)?;
    Ok((Pending(part), file))
}

fn copy(source: &mut File, dest: &mut File, buf: &mut [u8]) -> Result<(String, u64), ImportError> {
    let before = source.metadata().map_err(io_error)?;
    let len = before.len();
    source.rewind().map_err(io_error)?;
    let fwd = forward(source, &mut *dest, len, buf).map_err(io_error)?;
    dest.sync_all().map_err(io_error)?;
    let measured = digest(dest, buf).map_err(io_error)?;
    if !measured.starts_with(&format!("{fwd:08x}"))
        || measured != digest(source, buf).map_err(io_error)?
    {
        return Err(drift());
    }
    let after = source.metadata().map_err(io_error)?;
    if after.len() != len || before.modified().ok() != after.modified().ok() {
        return Err(drift());
    }
    Ok((measured, len))
}

pub(super) fn verify(
    file: &mut File,
    pin: &ImportManifest,
    buf: &mut [u8],
) -> Result<(), ImportError> {
    if file.metadata().map_err(io_error)?.len() != pin.byte_len
        || digest(file, buf).map_err(io_error)? != pin.digest
    {
        return Err(drift());
    }
    Ok(())
}

// Never truncate the source or a prior, potentially linked staging path.
// A missing staged file can be recovered only from the pinned original.
pub(super) fn stage(
    path: &Path,
    staged: &Path,
    pin: &mut ImportManifest,
    buf: &mut [u8],
) -> Result<File, ImportError> {
    if !pin.digest.is_empty() {
        match File::open(staged) {
            Ok(mut file) => {
                verify(&mut file, pin, buf)?;
                return Ok(file);
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            Err(e) => return Err(io_error(e)),
        }
    }
    let mut source = File::open(path).map_err(io_error)?;
    let (part, mut file) = pending(staged).map_err(io_error)?;
    let (measured, len) = copy(&mut source, &mut file, buf)?;
    if !pin.digest.is_empty() && (pin.digest != measured || pin.byte_len != len) {
        return Err(drift());
    }
    fs::rename(&part.0, staged).map_err(io_error)?;
    pin.digest = measured;
    pin.byte_len = len;
    Ok(file)
}

pub(super) fn materialize(
    path: &Path,
    source: &mut File,
    pin: &ImportManifest,
    buf: &mut [u8],
) -> Result<BlobMaterialization, ImportError> {
    match File::open(path) {
        Ok(mut file) => {
            verify(&mut file, pin, buf)?;
            return Ok(BlobMaterialization::Reused);
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => (),
        Err(e) => return Err(io_error(e)),
    }
    let (part, mut file) = pending(path).map_err(io_error)?;
    let (measured, len) = copy(source, &mut file, buf)?;
    if measured != pin.digest || len != pin.byte_len {
        return Err(drift());
    }
    drop(file);
    // Link a verified *private sibling* (never the staged source itself).
    // A competing importer cannot be clobbered by a replacing rename.
    match fs::hard_link(&part.0, path) {
        Ok(()) => Ok(BlobMaterialization::Created),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
            verify(&mut File::open(path).map_err(io_error)?, pin, buf)?;
            Ok(BlobMaterialization::Reused)
        }
        Err(e) => Err(io_error(e)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    struct ShortWriter {
        bytes: Vec<u8>,
        fail_at: usize,
    }

    impl Write for ShortWriter {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            if self.bytes.len() >= self.fail_at {
                return Err(io::Error::other("injected interruption"));
            }
            let n = 7.min(bytes.len());
            self.bytes.extend_from_slice(&bytes[..n]);
            Ok(n)
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    struct Meter<R> {
        inner: R,
        max: usize,
        limit: usize,
    }

    impl<R: Read> Read for Meter<R> {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            self.max = self.max.max(buf.len());
            let n = buf.len().min(self.limit);
            self.inner.read(&mut buf[..n])
        }
    }

    impl<R: Seek> Seek for Meter<R> {
        fn seek(&mut self, from: SeekFrom) -> io::Result<u64> {
            self.inner.seek(from)
        }
    }

    #[test]
    #[ignore = "explicit read request probe, independent of the codec"]
    fn meter_large_wav_copy_and_digest() {
        for mib in [64u32, 256] {
            let path = synvelis_test_support::test_tmp_dir().join("meter");
            let (_part, mut file) = pending(&path).unwrap();
            let size = mib * 1_048_576;
            let mut hdr = crate::fixture::wav_pcm16(2, 48_000, 0);
            hdr[4..8].copy_from_slice(&(size + 36).to_le_bytes());
            hdr[40..44].copy_from_slice(&size.to_le_bytes());
            file.write_all(&hdr).unwrap();
            let len = u64::from(size) + 44;
            file.set_len(len).unwrap();
            file.rewind().unwrap();
            let mut meter = Meter {
                inner: file,
                max: 0,
                limit: usize::MAX,
            };
            let mut buf = vec![0; CHUNK];
            let fwd = forward(&mut meter, io::sink(), len, &mut buf).unwrap();
            let copy_max = meter.max;
            meter.max = 0;
            let measured = digest(&mut meter, &mut buf).unwrap();
            assert_eq!((copy_max, meter.max), (65_536, 65_536));
            assert!(measured.starts_with(&format!("{fwd:08x}")));
            eprintln!(
                "payload={mib}MiB copy={copy_max} digest={} identity={measured}",
                meter.max
            );
        }
    }

    #[test]
    fn bounded_copy_short_reads_and_writes_and_retry() {
        let data: Vec<u8> = (0..=CHUNK).map(|n| n.to_le_bytes()[0]).collect();
        let mut buf = vec![0; CHUNK];
        let mut source = Meter {
            inner: Cursor::new(&data),
            max: 0,
            limit: 13,
        };
        let mut out = ShortWriter {
            bytes: Vec::new(),
            fail_at: 7 * 100,
        };
        assert!(forward(&mut source, &mut out, data.len() as u64, &mut buf).is_err());
        assert_eq!(out.bytes.len(), 700);
        source.rewind().unwrap();
        out.bytes.clear();
        out.fail_at = usize::MAX;
        let got = forward(&mut source, &mut out, data.len() as u64, &mut buf).unwrap();
        assert_eq!(out.bytes, data);
        assert_eq!(got, synvelis_recording::crc32::crc32(&data));
        assert_eq!(
            digest(&mut source, &mut buf).unwrap(),
            super::super::content_digest(&data)
        );
        assert_eq!(source.max, 65_536);
        assert_eq!(source.stream_position().unwrap(), 0);
        assert_eq!(
            forward(&mut source, io::sink(), data.len() as u64 + 1, &mut buf)
                .unwrap_err()
                .kind(),
            io::ErrorKind::UnexpectedEof
        );
    }
}
