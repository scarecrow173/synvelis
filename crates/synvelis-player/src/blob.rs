//! Verified blob resolution — the single authority mapping a recorded
//! content-digest string to its blob file with byte-level
//! re-verification.
//!
//! The recorded digest is classified by
//! [`synvelis_project::project::AssetDigest`]:
//!
//! - [`DigestKind::Sha256`] (`"sha256:<64hex>"`) resolves under the
//!   algorithm-namespaced store `<media_root>/blobs/sha256/<lowercase
//!   hex>` — the same mapping [`synvelis_library::LocalBlobDir`]
//!   applies to object identities — and is re-verified with SHA-256.
//! - [`DigestKind::Crc32Fold`] (exactly 16 lowercase hex chars)
//!   resolves under the legacy flat `<media_root>/blobs/<digest>` and
//!   is re-verified with the forward+reverse CRC32 fold.
//! - [`DigestKind::Opaque`] never resolves: it is not a verified
//!   content address, so resolution fails closed with
//!   [`ResolveError::UnsupportedDigest`].
//!
//! Digest measurement runs on the same [`File`] later handed to the
//! demuxer — a path swap between verify and decode cannot put
//! unverified bytes under a verified digest. The returned file is
//! rewound to byte 0.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use sha2::Digest as _;
use synvelis_project::project::{AssetDigest, DigestKind};

use crate::error::ResolveError;
use crate::import::{blob_path, content_digest, content_digest_stream};
use synvelis_project::snapshot::ContentDigest;

/// A content blob opened and digest-verified.
#[derive(Debug)]
pub struct VerifiedBlob {
    /// The same open object that produced the digest measurement,
    /// positioned at byte 0 — handing it to the demuxer closes the
    /// verify-then-open gap.
    pub file: File,
    /// The resolved blob path (diagnostics).
    pub path: PathBuf,
}

/// Opens the blob backing `digest` under `media_root` and re-verifies
/// its bytes with the digest kind's scheme.
///
/// # Errors
/// [`ResolveError::MissingMedia`] when the blob is absent,
/// [`ResolveError::Io`] when it exists but cannot be read,
/// [`ResolveError::HashMismatch`] on byte drift,
/// [`ResolveError::UnsupportedDigest`] for an opaque (non
/// content-addressed) digest string — fail-closed.
pub fn open_blob_verified(media_root: &Path, digest: &str) -> Result<VerifiedBlob, ResolveError> {
    let (path, kind) = resolve_path(media_root, digest)?;
    let mut file = open_typed(&path, digest)?;
    let (measured, expected) = match kind {
        DigestKind::Sha256 => (
            sha256_stream(&mut file).map_err(|error| blob_io(&error))?,
            digest
                .strip_prefix("sha256:")
                .unwrap_or(digest)
                .to_ascii_lowercase(),
        ),
        DigestKind::Crc32Fold => (
            content_digest_stream(&mut file).map_err(|error| blob_io(&error))?,
            digest.into(),
        ),
        DigestKind::Opaque => {
            return Err(ResolveError::UnsupportedDigest {
                digest: digest.into(),
            });
        }
    };
    if measured != expected {
        let actual = if matches!(kind, DigestKind::Sha256) {
            format!("sha256:{measured}")
        } else {
            measured
        };
        return Err(ResolveError::HashMismatch {
            expected: digest.into(),
            actual,
        });
    }
    Ok(VerifiedBlob { file, path })
}

fn resolve_path(media_root: &Path, digest: &str) -> Result<(PathBuf, DigestKind), ResolveError> {
    let kind = AssetDigest::parse(digest).kind();
    let path = match kind {
        DigestKind::Sha256 => media_root.join("blobs").join("sha256").join(
            digest
                .strip_prefix("sha256:")
                .unwrap_or(digest)
                .to_ascii_lowercase(),
        ),
        DigestKind::Crc32Fold => blob_path(media_root, digest),
        DigestKind::Opaque => {
            return Err(ResolveError::UnsupportedDigest {
                digest: digest.into(),
            });
        }
    };
    Ok((path, kind))
}

fn blob_io(error: &std::io::Error) -> ResolveError {
    ResolveError::Io {
        detail: error.to_string(),
    }
}

/// Admission for bounded detached blob verification.
#[derive(Debug)]
pub enum BlobSnapshotError {
    /// The opened length or actual read exceeded the declared byte budget.
    Budget,
    /// Existing digest scheme, blob resolution, I/O or cancellation failure.
    Resolve(ResolveError),
}

/// Read at most the caller's cap from one resolved FD. Verify the *owned
/// bytes* through the original stored digest scheme, then return the exact
/// immutable-read payload and a separate SHA-256 of those bytes. Legacy
/// CRC-fold admission remains weaker than a stored SHA-256 identity.
///
/// Copy and verification precede any consumer's use: source path switches
/// cannot change the opened object, and no later write to that object can
/// change the detached payload. Not an RT or trust-policy API.
///
/// # Errors
/// Rejects bad digest/path, empty/oversized or short/growing file, read errors,
/// cancellation, or a digest mismatch. May verify legacy admitted bytes.
pub fn read_blob_snapshot(
    media_root: &Path,
    expected: &str,
    max_bytes: usize,
    cancelled: &dyn Fn() -> bool,
) -> Result<(Vec<u8>, ContentDigest), BlobSnapshotError> {
    let checkpoint = || {
        if cancelled() {
            Err(BlobSnapshotError::Resolve(ResolveError::Cancelled))
        } else {
            Ok(())
        }
    };
    let io = |error| BlobSnapshotError::Resolve(blob_io(&error));
    checkpoint()?;
    let (path, kind) = resolve_path(media_root, expected).map_err(BlobSnapshotError::Resolve)?;
    let mut file = open_typed(&path, expected).map_err(BlobSnapshotError::Resolve)?;
    let len = usize::try_from(file.metadata().map_err(io)?.len())
        .map_err(|_| BlobSnapshotError::Budget)?;
    if len == 0 || len > max_bytes {
        return Err(BlobSnapshotError::Budget);
    }
    let mut bytes = vec![0_u8; len];
    for chunk in bytes.chunks_mut(64 * 1024) {
        checkpoint()?;
        file.read_exact(chunk).map_err(io)?;
    }
    if file.read(&mut [0u8; 1]).map_err(io)? != 0 {
        return Err(BlobSnapshotError::Resolve(ResolveError::Corrupt {
            detail: "blob grew during bounded verification".into(),
        }));
    }
    checkpoint()?;
    let strong = ContentDigest::sha256(&bytes);
    let (actual, matches) = match kind {
        DigestKind::Crc32Fold => {
            let actual = content_digest(&bytes);
            let matches = actual == expected;
            (actual, matches)
        }
        DigestKind::Sha256 => {
            let actual = strong.to_string();
            let matches = actual.eq_ignore_ascii_case(expected);
            (actual, matches)
        }
        DigestKind::Opaque => {
            return Err(BlobSnapshotError::Resolve(
                ResolveError::UnsupportedDigest {
                    digest: expected.into(),
                },
            ));
        }
    };
    if !matches {
        return Err(BlobSnapshotError::Resolve(ResolveError::HashMismatch {
            expected: expected.into(),
            actual,
        }));
    }
    checkpoint()?;
    Ok((bytes, strong))
}

/// Opens `path` keeping the missing/unreadable distinction honest:
/// absent means `MissingMedia`, present-but-unreadable means `Io`.
fn open_typed(path: &Path, digest: &str) -> Result<File, ResolveError> {
    File::open(path).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            ResolveError::MissingMedia {
                digest: digest.to_owned(),
            }
        } else {
            ResolveError::Io {
                detail: e.to_string(),
            }
        }
    })
}

/// Streams `file` to EOF measuring SHA-256, then rewinds to byte 0 —
/// the same shape as [`content_digest_stream`], for the strong-digest
/// namespace. Returns the lowercase hex payload.
pub(crate) fn sha256_stream(file: &mut File) -> std::io::Result<String> {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    file.rewind()?;
    let mut hasher = sha2::Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    file.seek(SeekFrom::Start(0))?;
    let digest = hasher.finalize();
    let mut out = String::with_capacity(64);
    for b in digest {
        out.push(HEX[usize::from(b >> 4)] as char);
        out.push(HEX[usize::from(b & 0x0f)] as char);
    }
    Ok(out)
}
