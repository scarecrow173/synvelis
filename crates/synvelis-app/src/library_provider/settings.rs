//! Local user settings for the asset-library browser, never project state.
//!
//! Reading or writing a preference does not construct providers or start Git.
//! Registering providers and checking mirror ownership against the open project
//! belongs to native composition, after the entire settings file is validated.
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};

use ruviform_io_file::{Durability, PublishEffect, PublishMode, PublishOptions, StagedFile};
use serde::{Deserialize, Serialize};
use synvelis_library::{GitRemoteConfig, GitRemoteUrl, ProviderId};

const FILE_NAME: &str = "library-connections.json";
const LIMIT: u64 = 1024 * 1024;

/// A row has a persistent identity independent of its display name or order.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum LibraryConnection {
    /// Read from a local asset directory.
    LocalFolder {
        /// Stable connection identity.
        id: ProviderId,
        /// Display label, not an identity.
        name: String,
        /// Absolute source directory, not owned by this settings file.
        root: PathBuf,
    },
    /// Read from one Git source. No field accepts a password or credential.
    GitRemote {
        /// Stable connection identity.
        id: ProviderId,
        /// Display label, not an identity.
        name: String,
        /// Credential-free Git source.
        remote: String,
        /// Parent of the connection-specific derived mirror.
        mirror_root: PathBuf,
        /// Optional default revision, otherwise HEAD.
        #[serde(rename = "ref", default, skip_serializing_if = "Option::is_none")]
        reference: Option<String>,
    },
}

impl LibraryConnection {
    /// Stable provider identity, as used by the registry.
    #[must_use]
    pub fn id(&self) -> ProviderId {
        match self {
            Self::LocalFolder { id, .. } | Self::GitRemote { id, .. } => *id,
        }
    }

    /// User-facing label.
    #[must_use]
    pub fn name(&self) -> &str {
        match self {
            Self::LocalFolder { name, .. } | Self::GitRemote { name, .. } => name,
        }
    }

    fn same_source(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::LocalFolder { root: a, .. }, Self::LocalFolder { root: b, .. }) => a == b,
            (
                Self::GitRemote {
                    remote: a,
                    reference: ar,
                    ..
                },
                Self::GitRemote {
                    remote: b,
                    reference: br,
                    ..
                },
            ) => a == b && ar.as_deref().unwrap_or("HEAD") == br.as_deref().unwrap_or("HEAD"),
            _ => false,
        }
    }
}

/// Redacted errors: never carry a raw JSON field, remote, path or credential.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsError {
    /// The settings file is not a bounded regular file or is malformed.
    InvalidFile,
    /// The file uses another settings version; leave it untouched.
    UnknownSchema,
    /// Zero-based row plus a fixed diagnostic, safe to display.
    InvalidRow(usize, &'static str),
    /// The file could not be opened or a replacement could not be staged.
    Io,
    /// Publish reported an error after a possible change; reload before retry.
    ReloadRequired,
}

/// Validated connection preferences. An absent settings file remains absent
/// until the caller explicitly saves user input.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct LibraryConnections {
    /// Connections, in display order.
    pub connections: Vec<LibraryConnection>,
    /// Last user selection; a removed/stale ID never selects a different row.
    pub last_selected_id: Option<ProviderId>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct FileV1 {
    schema: u32,
    connections: Vec<LibraryConnection>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last_selected_id: Option<ProviderId>,
}

fn absolute(path: &Path) -> bool {
    path.is_absolute()
        && !path.components().any(|c| c == Component::ParentDir)
        && path
            .to_str()
            .is_some_and(|s| !s.chars().any(char::is_control))
}

// An offline local source must not make the settings uneditable. Check
// absolute local paths lexically here; provider construction checks existence.
fn valid_remote(text: &str) -> bool {
    if text.trim() != text || text.chars().any(char::is_control) || text.len() > 4096 {
        return false;
    }
    // Match the native startup contract, including Windows' verbatim prefix.
    let checked = text.strip_prefix(r"\\?\").unwrap_or(text);
    if checked.contains(['?', '#']) {
        return false;
    }
    let path = Path::new(text);
    if path.is_absolute() {
        return absolute(path);
    }
    let Some((host_or_scheme, tail)) = text.split_once(':') else {
        return false;
    };
    if host_or_scheme.is_empty() || host_or_scheme.contains(['/', '\\']) {
        return false;
    }
    if let Some(rest) = tail.strip_prefix("//")
        && !host_or_scheme.eq_ignore_ascii_case("file")
        && (rest.is_empty() || rest.starts_with('/'))
    {
        return false;
    }
    GitRemoteUrl::parse(text).is_ok()
}

impl LibraryConnections {
    /// Return a selected ID only if that same connection still exists.
    #[must_use]
    pub fn selected_id(&self) -> Option<ProviderId> {
        self.last_selected_id
            .filter(|id| self.connections.iter().any(|r| r.id() == *id))
    }

    pub(crate) fn validate(&self) -> Result<(), SettingsError> {
        let mut ids = BTreeSet::new();
        let mut names = BTreeSet::new();
        for (i, row) in self.connections.iter().enumerate() {
            let bad = |reason| SettingsError::InvalidRow(i, reason);
            if !ids.insert(row.id()) {
                return Err(bad("duplicate connection ID"));
            }
            let name = row.name();
            if name.is_empty()
                || name != name.trim()
                || name.len() > 256
                || name.chars().any(char::is_control)
            {
                return Err(bad("invalid display name"));
            }
            if !names.insert(name) {
                return Err(bad("duplicate display name"));
            }
            match row {
                LibraryConnection::LocalFolder { root, .. } => {
                    if !absolute(root) {
                        return Err(bad("invalid local path"));
                    }
                }
                LibraryConnection::GitRemote {
                    remote,
                    mirror_root,
                    reference,
                    ..
                } => {
                    if !absolute(mirror_root) {
                        return Err(bad("invalid mirror root"));
                    }
                    if !valid_remote(remote) {
                        return Err(bad("invalid or credential-bearing Git remote"));
                    }
                    if GitRemoteConfig::validate_reference(reference.as_deref().unwrap_or("HEAD"))
                        .is_err()
                    {
                        return Err(bad("invalid Git reference"));
                    }
                }
            }
        }
        Ok(())
    }

    /// Read only the settings file in the supplied per-user config directory.
    ///
    /// # Errors
    /// Returns a redacted error for invalid data; never replaces the bad file.
    pub fn load(directory: &Path) -> Result<Option<Self>, SettingsError> {
        #[derive(Deserialize)]
        struct Version {
            schema: u32,
        }
        let path = directory.join(FILE_NAME);
        let meta = match fs::symlink_metadata(&path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err(SettingsError::Io),
        };
        if !meta.is_file() || meta.len() > LIMIT {
            return Err(SettingsError::InvalidFile);
        }
        let mut bytes = Vec::new();
        File::open(path)
            .and_then(|f| f.take(LIMIT + 1).read_to_end(&mut bytes))
            .map_err(|_| SettingsError::Io)?;
        if bytes.len() as u64 > LIMIT {
            return Err(SettingsError::InvalidFile);
        }
        let version: Version =
            serde_json::from_slice(&bytes).map_err(|_| SettingsError::InvalidFile)?;
        if version.schema != 1 {
            return Err(SettingsError::UnknownSchema);
        }
        let data: FileV1 =
            serde_json::from_slice(&bytes).map_err(|_| SettingsError::InvalidFile)?;
        let settings = Self {
            connections: data.connections,
            last_selected_id: data.last_selected_id,
        };
        settings.validate()?;
        Ok(Some(settings))
    }

    /// Validate and atomically replace only the per-user settings file.
    /// Reassigning an existing ID to a different source requires a fresh ID.
    ///
    /// # Errors
    /// Invalid proposals and unrecognized existing files remain unpublished.
    /// On an indeterminate publication outcome the caller must reload.
    pub fn save(&self, directory: &Path) -> Result<(), SettingsError> {
        self.validate()?;
        let mode = if let Some(previous) = Self::load(directory)? {
            let by_id: BTreeMap<_, _> = previous.connections.iter().map(|r| (r.id(), r)).collect();
            for (i, next) in self.connections.iter().enumerate() {
                if by_id
                    .get(&next.id())
                    .is_some_and(|old| !old.same_source(next))
                {
                    return Err(SettingsError::InvalidRow(
                        i,
                        "changed source requires a new ID",
                    ));
                }
            }
            PublishMode::Replace
        } else {
            PublishMode::CreateNew
        };
        let data = FileV1 {
            schema: 1,
            connections: self.connections.clone(),
            last_selected_id: self.last_selected_id,
        };
        let bytes = serde_json::to_vec_pretty(&data).map_err(|_| SettingsError::InvalidFile)?;
        if bytes.len() as u64 > LIMIT {
            return Err(SettingsError::InvalidFile);
        }
        fs::create_dir_all(directory).map_err(|_| SettingsError::Io)?;
        let mut stage =
            StagedFile::create(directory.join(FILE_NAME)).map_err(|_| SettingsError::Io)?;
        if stage.write_all(&bytes).is_err() {
            let _ = stage.abort();
            return Err(SettingsError::Io);
        }
        match stage
            .seal()
            .publish(PublishOptions::new(mode, Durability::FileSync))
        {
            Ok(mut receipt) => {
                if let Some(handle) = receipt.take_recovery_handle() {
                    let _ = handle.cleanup();
                }
                Ok(())
            }
            Err(mut e) => {
                let effect = e.effect();
                if effect != PublishEffect::Indeterminate
                    && let Some(handle) = e.take_recovery_handle()
                {
                    let _ = handle.cleanup();
                }
                Err(if effect == PublishEffect::NotPublished {
                    SettingsError::Io
                } else {
                    SettingsError::ReloadRequired
                })
            }
        }
    }
}

#[cfg(test)]
mod tests;
