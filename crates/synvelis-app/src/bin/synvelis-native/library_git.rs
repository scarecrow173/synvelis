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
    GitRemoteConfig::validate_reference(value).map_err(|_| BAD_REF)?;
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

/// A parsed connection without a backend, directory creation, or network I/O.
pub(super) struct GitSource {
    remote: GitRemoteUrl,
    revision: String,
    pub(super) id: ProviderId,
}

impl GitSource {
    pub(super) fn parse(raw: &OsStr, rev: Option<&OsStr>) -> Result<Self, &'static str> {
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
        Ok(Self {
            remote,
            revision: rev.to_string(),
            id,
        })
    }

    pub(super) fn local_source(&self) -> Option<PathBuf> {
        let path = self.remote.lfs_objects_root()?;
        path.parent()?.parent().map(Path::to_owned)
    }

    pub(super) fn install(
        self,
        registry: &mut ProviderRegistry,
        root: &Path,
        name: String,
        protected: &[&Path],
    ) -> Result<(), &'static str> {
        let id = self.id;
        let mut config = GitRemoteConfig::new(self.remote, mirror(root, id, protected)?);
        config.reference = self.revision;
        registry
            .register(
                ProviderDescriptor {
                    id,
                    kind: ProviderKind::GitRemote,
                    display_name: name,
                },
                Arc::new(GitRemoteProvider::new(id, config)),
            )
            .map_err(|_| "Git asset provider could not be registered")
    }
}

/// Parse all-or-none session settings. No Git or filesystem mutation.
pub(super) fn session<'a>(
    remote: Option<&OsStr>,
    root: Option<&'a OsStr>,
    rev: Option<&OsStr>,
) -> Result<Option<(GitSource, &'a Path)>, &'static str> {
    match (remote, root, rev) {
        (None, None, None) => Ok(None),
        (Some(remote), Some(root), _) => {
            Ok(Some((GitSource::parse(remote, rev)?, Path::new(root))))
        }
        _ => Err("configure Git asset remote and mirror root together"),
    }
}

pub(super) fn register(
    registry: &mut ProviderRegistry,
    remote: Option<&OsStr>,
    root: Option<&OsStr>,
    rev: Option<&OsStr>,
    protected: &[&Path],
) -> Result<Option<ProviderId>, &'static str> {
    let Some((source, root)) = session(remote, root, rev)? else {
        return Ok(None);
    };
    let id = source.id;
    let local = source.local_source();
    let mut protected = protected.to_vec();
    protected.extend(local.as_deref());
    source.install(registry, root, "Git Remote".into(), &protected)?;
    Ok(Some(id))
}
