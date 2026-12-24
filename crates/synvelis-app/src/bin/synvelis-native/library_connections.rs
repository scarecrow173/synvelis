//! Assemble saved connections into the normal provider registry without opening Git.
use super::library_git::{self, GitSource};
use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use synvelis_app::library_provider::settings::{LibraryConnection, LibraryConnections};
use synvelis_library::{
    LocalFolderProvider, ProviderDescriptor, ProviderId, ProviderKind, ProviderRegistry,
};

enum Source {
    Local(PathBuf),
    Git { source: GitSource, root: PathBuf },
}

/// Derive a new/mutated row's identity through the same constructors used
/// on startup. No clone, fetch or directory creation happens here.
pub(super) fn identify(row: &LibraryConnection) -> Result<ProviderId, &'static str> {
    Ok(Source::from_row(row)?.id())
}

impl Source {
    fn from_row(row: &LibraryConnection) -> Result<Self, &'static str> {
        match row {
            LibraryConnection::LocalFolder { root, .. } => Self::local(root),
            LibraryConnection::GitRemote {
                remote,
                mirror_root,
                reference,
                ..
            } => Ok(Self::Git {
                source: GitSource::parse(OsStr::new(remote), reference.as_deref().map(OsStr::new))?,
                root: mirror_root.clone(),
            }),
        }
    }

    fn local(path: &Path) -> Result<Self, &'static str> {
        let path = path
            .canonicalize()
            .map_err(|_| "local library directory is unavailable")?;
        if !path.is_dir() {
            return Err("local library directory is unavailable");
        }
        Ok(Self::Local(path))
    }

    fn id(&self) -> ProviderId {
        match self {
            Self::Local(path) => synvelis_app::provider_id_for_root(path),
            Self::Git { source, .. } => source.id,
        }
    }

    fn protected_path(&self) -> Option<PathBuf> {
        match self {
            Self::Local(root) => Some(root.clone()),
            Self::Git { source, .. } => source.local_source(),
        }
    }

    fn register(
        self,
        registry: &mut ProviderRegistry,
        name: String,
        protected: &[&Path],
    ) -> Result<(), &'static str> {
        match self {
            Self::Local(path) => {
                let id = synvelis_app::provider_id_for_root(&path);
                let p = LocalFolderProvider::new(id, &path)
                    .map_err(|_| "local library directory is unavailable")?;
                registry
                    .register(
                        ProviderDescriptor {
                            id,
                            display_name: name,
                            kind: ProviderKind::LocalFolder,
                        },
                        Arc::new(p),
                    )
                    .map_err(|_| "duplicate local library connection")
            }
            Self::Git { source, root } => source.install(registry, &root, name, protected),
        }
    }
}

/// Includes all session overrides, but never saves them into the user's file.
pub(super) struct Startup<'a> {
    pub(super) local: Option<&'a Path>,
    pub(super) remote: Option<&'a OsStr>,
    pub(super) mirror: Option<&'a OsStr>,
    pub(super) reference: Option<&'a OsStr>,
    pub(super) project: Option<&'a Path>,
}

pub(super) fn assemble(
    saved: &LibraryConnections,
    session: &Startup<'_>,
) -> Result<ProviderRegistry, &'static str> {
    let mut rows = BTreeMap::new();
    for row in &saved.connections {
        let source = Source::from_row(row)?;
        if row.id() != source.id() {
            return Err(
                "saved library identity no longer matches its source; re-add the connection",
            );
        }
        if rows
            .insert(source.id(), (row.name().to_string(), source))
            .is_some()
        {
            return Err("duplicate saved library connection");
        }
    }
    // Matching named connections remain single registry entries. Explicit
    // session settings choose the live mirror; the stored settings are untouched.
    if let Some(path) = session.local {
        match Source::local(path) {
            Ok(source) => {
                rows.entry(source.id())
                    .or_insert_with(|| ("Local Folder".into(), source));
            }
            Err(reason) => tracing::warn!(reason, "session local library not registered"),
        }
    }
    if let Some((git, path)) =
        library_git::session(session.remote, session.mirror, session.reference)?
    {
        let source = Source::Git {
            source: git,
            root: path.to_owned(),
        };
        let name = rows
            .remove(&source.id())
            .map_or_else(|| "Git Remote".into(), |r| r.0);
        rows.insert(source.id(), (name, source));
    }
    // Protect every source directory, not just the Git source owning a given
    // mirror. A sibling connection must not create its derived cache in one.
    let paths: Vec<_> = rows
        .values()
        .filter_map(|(_, r)| r.protected_path())
        .collect();
    let mut protected: Vec<_> = paths.iter().map(PathBuf::as_path).collect();
    protected.extend(session.project);
    let mut registry = ProviderRegistry::new();
    for (_, (name, source)) in rows {
        source.register(&mut registry, name, &protected)?;
    }
    Ok(registry)
}

pub(super) fn load_saved(
    directory: Option<&Path>,
    session: &Startup<'_>,
) -> Result<Option<(ProviderRegistry, Option<ProviderId>)>, &'static str> {
    use synvelis_app::library_provider::settings::SettingsError;
    let Some(directory) = directory else {
        return Ok(None);
    };
    let Some(saved) = LibraryConnections::load(directory).map_err(|error| {
        // The typed error carries only a row number and fixed diagnostics.
        tracing::warn!(?error, "saved library settings rejected and preserved");
        match error {
            SettingsError::UnknownSchema => {
                "library-connections.json has an unsupported settings version"
            }
            SettingsError::InvalidFile => {
                "library-connections.json is malformed, oversized, or not a regular file"
            }
            SettingsError::InvalidRow(_, reason) => reason,
            SettingsError::Io => "library-connections.json could not be read; check permissions",
            SettingsError::ReloadRequired => "library-connections.json must be reloaded",
        }
    })?
    else {
        return Ok(None);
    };
    Ok(Some((assemble(&saved, session)?, saved.selected_id())))
}
