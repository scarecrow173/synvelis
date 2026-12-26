//! 明示 artifact path だけを信頼境界とする production plugin registry。
//!
//! system-wide scan、既定ディレクトリ走査、cache、browser、trust policy、
//! test fixture の暗黙探索は行わない。artifact の load/scan は upstream
//! `Vst3Library` / `ClapLibrary` host bridge に委譲する。

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

use ruviform_plugin_clap::host::ClapLibrary;
use ruviform_plugin_core::{PluginArtifactIdentity, PluginDescriptor, PluginFactory};
use ruviform_plugin_vst3::host::Vst3Library;

use crate::composition::ProductPlugin;

/// Native process-boundary selection of explicitly provisioned L1 routes.
pub mod l1_routes;

/// registry が受け付ける plugin ABI format。
#[non_exhaustive]
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PluginArtifactFormat {
    /// VST3 module。
    Vst3,
    /// CLAP shared object。
    Clap,
}

impl PluginArtifactFormat {
    /// artifact spec の format 名を解釈する。
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "vst3" => Some(Self::Vst3),
            "clap" => Some(Self::Clap),
            _ => None,
        }
    }

    /// evidence 向けの安定した format 名。
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Vst3 => "vst3",
            Self::Clap => "clap",
        }
    }
}

/// 呼び出し側が明示した 1 つの artifact。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExplicitPluginArtifact {
    /// 呼び出し側が宣言した ABI format。
    pub format: PluginArtifactFormat,
    /// load 対象の明示 path。存在確認以外の探索はしない。
    pub path: PathBuf,
}

/// `format=path` 1 件を解釈する。AU を含む未対応 format は
/// [`PluginRegistryError::UnsupportedFormat`] に失敗収束する。
///
/// # Errors
///
/// format 名または `=` 区切りが不正な場合に [`PluginRegistryError`] を返す。
pub fn parse_artifact_spec(spec: &str) -> Result<ExplicitPluginArtifact, PluginRegistryError> {
    let Some((format, path)) = spec.split_once('=') else {
        return Err(PluginRegistryError::UnsupportedFormat {
            spec: spec.to_owned(),
        });
    };
    let Some(format) = PluginArtifactFormat::parse(format) else {
        return Err(PluginRegistryError::UnsupportedFormat {
            spec: spec.to_owned(),
        });
    };
    if path.is_empty() {
        return Err(PluginRegistryError::MissingArtifact {
            format,
            path: PathBuf::new(),
        });
    }
    Ok(ExplicitPluginArtifact {
        format,
        path: PathBuf::from(path),
    })
}

/// 複数 artifact spec を `|` 区切りで解釈する。
///
/// # Errors
///
/// いずれか 1 件でも不正なら全体を失敗させる。
pub fn parse_artifact_specs(
    input: &str,
) -> Result<Vec<ExplicitPluginArtifact>, PluginRegistryError> {
    input
        .split('|')
        .filter(|entry| !entry.trim().is_empty())
        .map(|entry| parse_artifact_spec(entry.trim()))
        .collect()
}

/// registry load/scan の失敗分類。すべて fail-closed であり、
/// 成功した一部だけを silently skip して登録しない。
#[non_exhaustive]
#[derive(Debug)]
pub enum PluginRegistryError {
    /// format 名が未対応、または spec 形が不正。
    UnsupportedFormat {
        /// 拒否した spec。
        spec: String,
    },
    /// process boundary の spec が Unicode として解釈できない。
    InvalidSpecEncoding,
    /// 明示 path が存在しない、または file ではない。
    MissingArtifact {
        /// 宣言 format。
        format: PluginArtifactFormat,
        /// 明示された path。
        path: PathBuf,
    },
    /// upstream host bridge の load/scan が失敗した。
    Load {
        /// 宣言 format。
        format: PluginArtifactFormat,
        /// 明示された path。
        path: PathBuf,
        /// upstream error の display 表現。
        message: String,
    },
    /// load は成功したが登録可能な descriptor が 0 件だった。
    EmptyScan {
        /// 宣言 format。
        format: PluginArtifactFormat,
        /// 明示された path。
        path: PathBuf,
    },
    /// 同一 plugin id が複数 artifact または同一 artifact 内で重複した。
    DuplicatePlugin {
        /// 重複した standard-neutral plugin id。
        plugin_id: String,
        /// 先に登録された artifact。
        first_path: PathBuf,
        /// 後から重複した artifact。
        duplicate_path: PathBuf,
    },
}

impl fmt::Display for PluginRegistryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedFormat { spec } => write!(
                f,
                "unsupported plugin artifact spec `{spec}`; expected vst3=PATH or clap=PATH"
            ),
            Self::InvalidSpecEncoding => {
                f.write_str("plugin artifact spec environment value is not valid Unicode")
            }
            Self::MissingArtifact { format, path } => write!(
                f,
                "{} plugin artifact is missing or not a file: {}",
                format.as_str(),
                path.display()
            ),
            Self::Load {
                format,
                path,
                message,
            } => write!(
                f,
                "{} plugin artifact failed to load/scan at {}: {message}",
                format.as_str(),
                path.display()
            ),
            Self::EmptyScan { format, path } => write!(
                f,
                "{} plugin artifact exposed no registerable plugin descriptors: {}",
                format.as_str(),
                path.display()
            ),
            Self::DuplicatePlugin {
                plugin_id,
                first_path,
                duplicate_path,
            } => write!(
                f,
                "duplicate plugin id `{plugin_id}`: {} conflicts with {}",
                duplicate_path.display(),
                first_path.display()
            ),
        }
    }
}

impl std::error::Error for PluginRegistryError {}

/// 1 descriptor 分の登録 provenance。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginRegistryEntry {
    /// registry が選択した ABI format。
    pub format: PluginArtifactFormat,
    /// 呼び出し側が明示した artifact path。
    pub artifact_path: PathBuf,
    /// upstream scan が返した descriptor。
    pub descriptor: PluginDescriptor,
    /// upstream adapter が測定した artifact identity。測定不能なら `None` のままにする。
    pub artifact_identity: Option<PluginArtifactIdentity>,
    /// upstream adapter の revision。adapter が報告しない場合は `None`。
    pub adapter_revision: Option<String>,
}

/// 明示 artifact 群から構築した production registry。
pub struct ExplicitPluginRegistry {
    entries: Vec<PluginRegistryEntry>,
    factories: Vec<Box<dyn PluginFactory>>,
}

impl fmt::Debug for ExplicitPluginRegistry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ExplicitPluginRegistry")
            .field("entries", &self.entries)
            .field("factory_count", &self.factories.len())
            .finish()
    }
}

impl ExplicitPluginRegistry {
    /// 明示 artifact path 群だけを load/scan する。
    ///
    /// # Errors
    ///
    /// missing artifact、load/scan 失敗、empty scan、duplicate id を typed に返す。
    pub fn load(
        artifacts: impl IntoIterator<Item = ExplicitPluginArtifact>,
    ) -> Result<Self, PluginRegistryError> {
        let mut entries = Vec::new();
        let mut factories: Vec<Box<dyn PluginFactory>> = Vec::new();
        let mut claimed: BTreeMap<String, PathBuf> = BTreeMap::new();
        for artifact in artifacts {
            if !artifact.path.is_file() {
                return Err(PluginRegistryError::MissingArtifact {
                    format: artifact.format,
                    path: artifact.path,
                });
            }
            match artifact.format {
                PluginArtifactFormat::Vst3 => {
                    let library = Vst3Library::load(&artifact.path).map_err(|error| {
                        PluginRegistryError::Load {
                            format: artifact.format,
                            path: artifact.path.clone(),
                            message: error.to_string(),
                        }
                    })?;
                    let before = entries.len();
                    for factory in library.factories() {
                        push_factory(
                            factory,
                            artifact.format,
                            &artifact.path,
                            &mut claimed,
                            &mut entries,
                            &mut factories,
                        )?;
                    }
                    if entries.len() == before {
                        return Err(PluginRegistryError::EmptyScan {
                            format: artifact.format,
                            path: artifact.path,
                        });
                    }
                }
                PluginArtifactFormat::Clap => {
                    let library = ClapLibrary::load(&artifact.path).map_err(|error| {
                        PluginRegistryError::Load {
                            format: artifact.format,
                            path: artifact.path.clone(),
                            message: error.to_string(),
                        }
                    })?;
                    let before = entries.len();
                    for factory in library.factories() {
                        push_factory(
                            factory,
                            artifact.format,
                            &artifact.path,
                            &mut claimed,
                            &mut entries,
                            &mut factories,
                        )?;
                    }
                    if entries.len() == before {
                        return Err(PluginRegistryError::EmptyScan {
                            format: artifact.format,
                            path: artifact.path,
                        });
                    }
                }
            }
        }
        Ok(Self { entries, factories })
    }

    /// scan/provenance 記録。順序は入力 artifact 順、artifact 内は upstream scan 順。
    #[must_use]
    pub fn entries(&self) -> &[PluginRegistryEntry] {
        &self.entries
    }

    /// composition-owned `PluginHost` へ登録する factory 列へ変換する。
    #[must_use]
    pub fn into_product_plugins(self) -> Vec<ProductPlugin> {
        self.factories
            .into_iter()
            .map(|factory| ProductPlugin {
                factory,
                params: Vec::new(),
            })
            .collect()
    }
}

fn push_factory<F>(
    factory: F,
    format: PluginArtifactFormat,
    path: &Path,
    claimed: &mut BTreeMap<String, PathBuf>,
    entries: &mut Vec<PluginRegistryEntry>,
    factories: &mut Vec<Box<dyn PluginFactory>>,
) -> Result<(), PluginRegistryError>
where
    F: PluginFactory + 'static,
{
    let descriptor = factory.descriptor();
    let plugin_id = descriptor.id.to_owned();
    if let Some(first_path) = claimed.get(&plugin_id) {
        return Err(PluginRegistryError::DuplicatePlugin {
            plugin_id,
            first_path: first_path.clone(),
            duplicate_path: path.to_path_buf(),
        });
    }
    let load = factory.adapter_load_provenance();
    entries.push(PluginRegistryEntry {
        format,
        artifact_path: path.to_path_buf(),
        descriptor,
        artifact_identity: load.as_ref().and_then(|load| load.artifact.clone()),
        adapter_revision: load.as_ref().map(|load| load.adapter_revision.clone()),
    });
    claimed.insert(plugin_id, path.to_path_buf());
    factories.push(Box::new(factory));
    Ok(())
}
