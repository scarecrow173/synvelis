//! Test-only inputs produced by the exact pinned Ruviform build, not product
//! configuration. The verifier supplies the tracked fixture and runner paths
//! and independent digests; the tests do not discover or trust other binaries.

use std::path::{Path, PathBuf};

use ruviform_plugin_core::ArtifactSha256;

use super::ApprovedScanGrant;
use crate::plugin_registry::PluginArtifactFormat;

pub(super) struct ControlledFixture {
    format: PluginArtifactFormat,
    module: PathBuf,
    module_digest: ArtifactSha256,
    runner: PathBuf,
    runner_digest: ArtifactSha256,
}

impl ControlledFixture {
    pub(super) fn from_build_receipt(format: PluginArtifactFormat) -> Self {
        let abi = format.as_str();
        let prefix = format!("SV1047_RF_{}", abi.to_ascii_uppercase());
        Self {
            format,
            module: proof_path(&format!("{prefix}_MODULE"), &module_name(abi)),
            module_digest: proof_digest(&format!("{prefix}_MODULE_SHA256")),
            runner: proof_path(&format!("{prefix}_RUNNER"), &runner_name(abi)),
            runner_digest: proof_digest(&format!("{prefix}_RUNNER_SHA256")),
        }
    }

    pub(super) fn duplicate_clap_from_build_receipt(&self) -> Self {
        assert_eq!(self.format, PluginArtifactFormat::Clap);
        let module = proof_path("SV1047_RF_CLAP_DUPLICATE_MODULE", &module_name("clap"));
        let module_digest = proof_digest("SV1047_RF_CLAP_DUPLICATE_MODULE_SHA256");
        assert_ne!(module, self.module);
        assert_ne!(module_digest, self.module_digest);
        Self {
            format: self.format,
            module,
            module_digest,
            runner: self.runner.clone(),
            runner_digest: self.runner_digest.clone(),
        }
    }

    pub(super) fn module(&self) -> &Path {
        &self.module
    }

    pub(super) const fn module_digest(&self) -> &ArtifactSha256 {
        &self.module_digest
    }

    pub(super) fn grant(&self, module: &Path) -> ApprovedScanGrant {
        ApprovedScanGrant::new(
            self.format,
            module.to_owned(),
            self.module_digest.clone(),
            self.runner.clone(),
            self.runner_digest.clone(),
        )
        .unwrap()
    }
}

fn module_name(abi: &str) -> String {
    if cfg!(windows) {
        format!("ruviform_plugin_test_{abi}.dll")
    } else if cfg!(target_os = "macos") {
        format!("libruviform_plugin_test_{abi}.dylib")
    } else {
        format!("libruviform_plugin_test_{abi}.so")
    }
}

fn runner_name(abi: &str) -> String {
    if cfg!(windows) {
        format!("ruviform-plugin-{abi}-artifact-runner.exe")
    } else {
        format!("ruviform-plugin-{abi}-artifact-runner")
    }
}

fn proof_path(variable: &str, name: &str) -> PathBuf {
    let raw = std::env::var_os(variable).unwrap_or_else(|| panic!("missing {variable}"));
    let path = PathBuf::from(raw).canonicalize().unwrap();
    assert_eq!(
        path.file_name().and_then(std::ffi::OsStr::to_str),
        Some(name)
    );
    path
}

fn proof_digest(variable: &str) -> ArtifactSha256 {
    ArtifactSha256::new(std::env::var(variable).unwrap_or_else(|_| panic!("missing {variable}")))
        .unwrap()
}
