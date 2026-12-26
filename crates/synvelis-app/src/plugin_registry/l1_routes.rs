//! Native process-boundary opt-in to Ruviform's production L1 instance route.
//!
//! The caller supplies both the existing, explicitly load-authorized
//! registry and a separate trusted runtime-runner provision. A scan-only
//! catalog row or a Project reference is neither of these authorities.
//! The registry's existing in-process metadata scan is unchanged; selected
//! instances (DSP, state and editor) are routed to the child instead of
//! registering their L0 factories. This is not isolated initial discovery,
//! an OS permission sandbox, or a per-spawn runner attestation.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::{Path, PathBuf};

use ruviform_plugin_core::scan_artifact::{measure_scan_bytes, open_scan_file};
use ruviform_plugin_core::{
    AdapterIdentity, ArtifactSha256, L1ArtifactLaunch, PluginArtifactIdentity,
};
use ruviform_plugin_host::{L1ArtifactLauncher, OutOfProcessSpec};

use crate::composition::{ProductOutOfProcessPlugin, ProductPlugin, ProductPluginComposition};

use super::{ExplicitPluginRegistry, PluginArtifactFormat, PluginRegistryEntry};

const MAX_CONFIG_BYTES: usize = 64 * 1024;
const MAX_ROUTES: usize = 64;

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct RouteInput {
    format: String,
    descriptor: String,
    artifact_sha256: String,
    runner: PathBuf,
    runner_sha256: String,
}

#[derive(Debug)]
struct RouteSelection {
    format: PluginArtifactFormat,
    artifact: ArtifactSha256,
    runner: PathBuf,
    runner_digest: ArtifactSha256,
}

/// Explicit, session-local selection of descriptor/ABI/artifact tuples.
/// The empty/default configuration keeps every existing factory L0.
#[derive(Debug, Default)]
pub struct ProductL1Routes {
    selections: BTreeMap<String, RouteSelection>,
}

/// Typed refusal of L1 provisioning. No refusal is a request to fall back
/// to an in-process instance.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ProductL1RouteError {
    /// Malformed, duplicate, oversized or unsupported-format configuration.
    InvalidConfiguration,
    /// This finite native provisioning path is unavailable on the current OS.
    UnsupportedPlatform,
    /// No already explicitly registered descriptor matched the selected ID.
    UnregisteredDescriptor(String),
    /// Registration ABI did not match the explicit selection.
    FormatMismatch(String),
    /// The exact current artifact bytes could not be observed.
    ArtifactUnavailable(String),
    /// The measured or adapter-observed artifact SHA-256 did not match.
    ArtifactMismatch(String),
    /// The explicitly provisioned runner could not be read as a local file.
    RunnerUnavailable(String),
    /// The independently measured runner did not match its expected digest.
    RunnerMismatch(String),
    /// A module was reused as a runner or one runner had conflicting pins.
    RunnerConflict(String),
}

impl fmt::Display for ProductL1RouteError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "explicit product L1 route: {self:?}")
    }
}

impl std::error::Error for ProductL1RouteError {}

impl ProductL1Routes {
    /// Decode the explicitly supplied startup JSON array. This has no file I/O
    /// or process launch and installs no permission. The caller must be the
    /// trusted native process boundary, not a Project or an IPC payload.
    ///
    /// # Errors
    /// Invalid format, path shape, digest, duplicate ID or exceeding bounds.
    pub fn parse(input: &str) -> Result<Self, ProductL1RouteError> {
        let invalid = ProductL1RouteError::InvalidConfiguration;
        if input.len() > MAX_CONFIG_BYTES {
            return Err(invalid);
        }
        let rows: Vec<RouteInput> = serde_json::from_str(input).map_err(|_| invalid.clone())?;
        if rows.len() > MAX_ROUTES {
            return Err(invalid);
        }
        let mut selections = BTreeMap::new();
        for row in rows {
            let format = PluginArtifactFormat::parse(&row.format).ok_or_else(|| invalid.clone())?;
            if row.descriptor.trim().is_empty()
                || row.descriptor.len() > 1024
                || row.descriptor.chars().any(char::is_control)
                || !row.runner.is_absolute()
            {
                return Err(invalid);
            }
            let selection = RouteSelection {
                format,
                artifact: ArtifactSha256::new(row.artifact_sha256).map_err(|_| invalid.clone())?,
                runner: row.runner,
                runner_digest: ArtifactSha256::new(row.runner_sha256)
                    .map_err(|_| invalid.clone())?,
            };
            if selections.insert(row.descriptor, selection).is_some() {
                return Err(invalid);
            }
        }
        Ok(Self { selections })
    }

    /// Route only the selected registrations through an ABI-specific generic
    /// artifact runner. Recheck all configured identities on every rebuild.
    /// Unselected registrations retain their original L0 factories and the
    /// ordinary host route defaults (including L1 lookahead) are unchanged.
    ///
    /// The runner pin is verified here, at trusted provisioning time;
    /// Ruviform's runtime child launch independently verifies the plugin
    /// artifact, ABI and descriptor. The provisioned runner's installation
    /// path must remain stable during use (not a per-spawn runner pin).
    ///
    /// # Errors
    /// Any unavailable or mismatched selected tuple or conflicting runner.
    /// No partial composition is returned and no selected factory is routed
    /// to L0 on error.
    pub fn compose(
        &self,
        registry: ExplicitPluginRegistry,
    ) -> Result<ProductPluginComposition, ProductL1RouteError> {
        if self.selections.is_empty() {
            return Ok(ProductPluginComposition::in_process(
                registry.into_product_plugins(),
            ));
        }
        if !cfg!(any(target_os = "linux", windows)) {
            return Err(ProductL1RouteError::UnsupportedPlatform);
        }
        let ExplicitPluginRegistry { entries, factories } = registry;
        let by_id: BTreeMap<_, _> = entries
            .iter()
            .map(|entry| (entry.descriptor.id, entry))
            .collect();
        let mut specs = BTreeMap::new();
        let mut canonical_modules = BTreeSet::new();
        for entry in &entries {
            let path = entry.artifact_path.canonicalize().map_err(|_| {
                ProductL1RouteError::ArtifactUnavailable(entry.descriptor.id.to_owned())
            })?;
            canonical_modules.insert(path);
        }
        let mut runners = BTreeMap::new();
        for (id, selection) in &self.selections {
            let entry = by_id
                .get(id.as_str())
                .ok_or_else(|| ProductL1RouteError::UnregisteredDescriptor(id.clone()))?;
            let spec = build_spec(entry, selection, &canonical_modules, &mut runners)?;
            specs.insert(id.as_str(), spec);
        }
        let mut composition = ProductPluginComposition::empty();
        for (entry, factory) in entries.into_iter().zip(factories) {
            if let Some(spec) = specs.remove(entry.descriptor.id) {
                composition.out_of_process.push(ProductOutOfProcessPlugin {
                    spec,
                    params: Vec::new(),
                });
            } else {
                composition.plugins.push(ProductPlugin {
                    factory,
                    params: Vec::new(),
                });
            }
        }
        Ok(composition)
    }
}

type RunnerPins<'a> = BTreeMap<PathBuf, (PluginArtifactFormat, &'a ArtifactSha256)>;

fn measured(path: &Path) -> std::io::Result<ArtifactSha256> {
    measure_scan_bytes(open_scan_file(path)?)
}

fn build_spec<'a>(
    entry: &PluginRegistryEntry,
    selection: &'a RouteSelection,
    modules: &BTreeSet<PathBuf>,
    runners: &mut RunnerPins<'a>,
) -> Result<OutOfProcessSpec, ProductL1RouteError> {
    let id = entry.descriptor.id;
    if entry.format != selection.format {
        return Err(ProductL1RouteError::FormatMismatch(id.to_owned()));
    }
    let Some(PluginArtifactIdentity::BinarySha256(observed)) = &entry.artifact_identity else {
        return Err(ProductL1RouteError::ArtifactUnavailable(id.to_owned()));
    };
    if observed != selection.artifact.as_str() {
        return Err(ProductL1RouteError::ArtifactMismatch(id.to_owned()));
    }
    let current = measured(&entry.artifact_path)
        .map_err(|_| ProductL1RouteError::ArtifactUnavailable(id.to_owned()))?;
    if current != selection.artifact {
        return Err(ProductL1RouteError::ArtifactMismatch(id.to_owned()));
    }
    let runner = selection
        .runner
        .canonicalize()
        .map_err(|_| ProductL1RouteError::RunnerUnavailable(id.to_owned()))?;
    if modules.contains(&runner) {
        return Err(ProductL1RouteError::RunnerConflict(id.to_owned()));
    }
    let runner_pin = (selection.format, &selection.runner_digest);
    if runners
        .insert(runner, runner_pin)
        .is_some_and(|prior| prior != runner_pin)
    {
        return Err(ProductL1RouteError::RunnerConflict(id.to_owned()));
    }
    let current_runner = measured(&selection.runner)
        .map_err(|_| ProductL1RouteError::RunnerUnavailable(id.to_owned()))?;
    if current_runner != selection.runner_digest {
        return Err(ProductL1RouteError::RunnerMismatch(id.to_owned()));
    }
    let adapter = AdapterIdentity::new(selection.format.as_str())
        .map_err(|_| ProductL1RouteError::InvalidConfiguration)?;
    let artifact = L1ArtifactLaunch::new(
        entry.artifact_path.clone(),
        selection.artifact.clone(),
        adapter,
    );
    Ok(
        L1ArtifactLauncher::new(entry.descriptor, selection.runner.as_os_str(), artifact)
            .out_of_process_spec(),
    )
}

#[cfg(test)]
mod tests;
