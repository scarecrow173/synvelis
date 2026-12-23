//! Session-only native Git Asset Library connection (#89). Never put these
//! local connection settings, credentials or mirror paths in project state.

use sha2::{Digest, Sha256};
use std::ffi::OsStr;
use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use synvelis_library::{
    GitRemoteConfig, GitRemoteProvider, GitRemoteUrl, ProviderDescriptor, ProviderId, ProviderKind,
    ProviderRegistry,
};

const BAD_REMOTE: &str = "invalid credential-free Git remote";
const BAD_REF: &str = "invalid Git asset reference";
const BAD_MIRROR: &str =
    "Git mirror root must be an existing absolute directory outside the project and source library";
const NOT_OWNED: &str = "Git mirror namespace is not owned by this connection";

fn reference(value: Option<&OsStr>) -> Result<&str, &'static str> {
    let value = match value {
        None => "HEAD",
        Some(raw) => raw.to_str().ok_or(BAD_REF)?,
    };
    // Same bounded ref subset used for Git asset locators. In particular
    // never pass rev expressions or option-like strings to the git worker.
    if value.is_empty()
        || value.len() > 256
        || value.starts_with(['-', '/'])
        || value.ends_with(['/', '.'])
        || value.to_ascii_lowercase().ends_with(".lock")
        || value.contains("..")
        || value.contains("//")
        || !value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'/' | b'-'))
    {
        return Err(BAD_REF);
    }
    Ok(value)
}

fn connection_id(remote: &GitRemoteUrl, reference: &str) -> ProviderId {
    let mut digest = Sha256::new();
    digest.update(b"synvelis.git.asset.v1\0");
    digest.update(remote.as_str().as_bytes());
    digest.update([0u8]);
    digest.update(reference.as_bytes());
    let digest = digest.finalize();
    let mut id = [0; 16];
    id.copy_from_slice(&digest[..16]);
    ProviderId::new(u128::from_be_bytes(id))
}

fn mirror(root: &Path, id: ProviderId, forbidden: &[&Path]) -> Result<PathBuf, &'static str> {
    if !root.is_absolute() || !root.is_dir() {
        return Err(BAD_MIRROR);
    }
    let root = root.canonicalize().map_err(|_| BAD_MIRROR)?;
    let owned = root.join(format!("synvelis-git-{}", id.to_tagged()));
    for path in forbidden {
        let path = path.canonicalize().map_err(|_| BAD_MIRROR)?;
        if owned.starts_with(&path) || path.starts_with(&owned) {
            return Err(BAD_MIRROR);
        }
    }
    // The provider may clean up an incomplete clone. Only ever give it a
    // dedicated subdirectory below a namespace created by this application.
    let marker = owned.join("owner-v1");
    let tag = id.to_tagged();
    match fs::create_dir(&owned) {
        Ok(()) => {
            let mut f = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&marker)
                .map_err(|_| NOT_OWNED)?;
            f.write_all(tag.as_bytes()).map_err(|_| NOT_OWNED)?;
        }
        Err(e) if e.kind() == ErrorKind::AlreadyExists => {
            if !fs::symlink_metadata(&owned).is_ok_and(|m| m.file_type().is_dir())
                || owned.canonicalize().ok().as_ref() != Some(&owned)
                || !fs::symlink_metadata(&marker)
                    .is_ok_and(|m| m.file_type().is_file() && m.len() == tag.len() as u64)
                || fs::read(&marker).ok().as_deref() != Some(tag.as_bytes())
            {
                return Err(NOT_OWNED);
            }
        }
        Err(_) => return Err(NOT_OWNED),
    }
    let repo = owned.join("repo.git");
    match fs::symlink_metadata(&repo) {
        Ok(m) if m.file_type().is_dir() && repo.canonicalize().ok().as_ref() == Some(&repo) => (),
        Err(e) if e.kind() == ErrorKind::NotFound => (),
        _ => return Err(NOT_OWNED),
    }
    Ok(repo)
}

/// Register only when explicitly requested. No git fetch at startup; no
/// URL, credentials, raw reference or filesystem path in error messages.
pub(super) fn register(
    registry: &mut ProviderRegistry,
    remote: Option<&OsStr>,
    root: Option<&OsStr>,
    rev: Option<&OsStr>,
    protected: &[&Path],
) -> Result<Option<ProviderId>, &'static str> {
    let (raw, root) = match (remote, root, rev) {
        (None, None, None) => return Ok(None),
        (Some(remote), Some(root), _) => (remote, Path::new(root)),
        _ => return Err("configure Git asset remote and mirror root together"),
    };
    let raw = raw.to_str().ok_or(BAD_REMOTE)?;
    // Also exclude query/fragment tokens, which don't have to appear in URL userinfo.
    // A Windows verbatim local path starts with \\?\; the question mark there is not a query.
    let checked = raw.strip_prefix(r"\\?\").unwrap_or(raw);
    if raw.trim() != raw || checked.contains(['?', '#']) || raw.chars().any(char::is_control) {
        return Err(BAD_REMOTE);
    }
    let remote = GitRemoteUrl::parse(raw).map_err(|_| BAD_REMOTE)?;
    let rev = reference(rev)?;
    let id = connection_id(&remote, rev);
    // For a file transport, lfs_objects_root is the provider's resolved
    // <remote>/lfs/objects. Neither mirror nor its owner may overlap that remote.
    let lfs = remote.lfs_objects_root();
    let mut excluded = protected.to_vec();
    if let Some(local) = lfs.as_deref().and_then(Path::parent).and_then(Path::parent) {
        excluded.push(local);
    }
    let mut config = GitRemoteConfig::new(remote, mirror(root, id, &excluded)?);
    rev.clone_into(&mut config.reference);
    registry
        .register(
            ProviderDescriptor {
                id,
                kind: ProviderKind::GitRemote,
                display_name: "Git Remote".into(),
            },
            Arc::new(GitRemoteProvider::new(id, config)),
        )
        .map_err(|_| "Git asset provider could not be registered")?;
    Ok(Some(id))
}
