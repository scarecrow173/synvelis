//! `plugin_registry` 系 integration test の fixture 解決 helper。
//! production registry とは独立に、test harness だけが dev-dependency artifact を探す。

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

/// VST3 artifact の test-only 明示 path override。
pub const VST3_ENV: &str = "SYNVELIS_PLUGIN_REGISTRY_VST3";
/// CLAP artifact の test-only 明示 path override。
pub const CLAP_ENV: &str = "SYNVELIS_PLUGIN_REGISTRY_CLAP";

/// Resolution input is the explicit environment path only. Without it
/// resolution fails closed and names the canonical mise lane: no
/// target-layout scan, no sort-order or hashed-name candidate may
/// substitute for the locked compiler-artifact path the lane passes.
pub fn resolve_artifact(explicit: Option<&Path>, stem: &str) -> Result<PathBuf, String> {
    let Some(path) = explicit else {
        return Err(format!(
            "{stem} fixture artifact environment is unset — run the canonical mise lane (`mise run test synvelis-app`), which passes the compiler-artifact path of the locked fixture build"
        ));
    };
    if path.is_file() {
        Ok(path.to_path_buf())
    } else {
        Err(format!(
            "explicit artifact is not a file: {}",
            path.display()
        ))
    }
}

pub fn sha256_hex(path: &Path) -> Result<String, String> {
    let bytes =
        fs::read(path).map_err(|error| format!("cannot read {}: {error}", path.display()))?;
    Ok(format!("{:x}", Sha256::digest(bytes)))
}

pub fn fixture_path(format: &str) -> Result<PathBuf, String> {
    let (env_name, stem) = match format {
        "vst3" => (VST3_ENV, "ruviform_plugin_test_vst3"),
        "clap" => (CLAP_ENV, "ruviform_plugin_test_clap"),
        other => return Err(format!("unknown fixture format {other}")),
    };
    resolve_artifact(env::var_os(env_name).map(PathBuf::from).as_deref(), stem)
}
