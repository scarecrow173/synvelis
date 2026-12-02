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

pub fn resolve_artifact(explicit: Option<&Path>, stem: &str) -> Result<PathBuf, String> {
    if let Some(path) = explicit {
        return if path.is_file() {
            Ok(path.to_path_buf())
        } else {
            Err(format!(
                "explicit artifact is not a file: {}",
                path.display()
            ))
        };
    }
    let exe = env::current_exe().map_err(|error| format!("current_exe failed: {error}"))?;
    let deps = exe
        .parent()
        .ok_or_else(|| "test executable has no parent".to_owned())?;
    let prefix = format!("{}{}", env::consts::DLL_PREFIX, stem);
    let suffix = env::consts::DLL_SUFFIX;
    let mut candidates: Vec<PathBuf> = fs::read_dir(deps)
        .map_err(|error| format!("cannot read {}: {error}", deps.display()))?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with(&prefix) && name.ends_with(suffix))
        })
        .collect();
    candidates.sort();
    candidates.into_iter().next().ok_or_else(|| {
        format!(
            "fixture artifact `{stem}` is not built in {}",
            deps.display()
        )
    })
}

pub fn sha256_hex(path: &Path) -> Result<String, String> {
    let bytes =
        fs::read(path).map_err(|error| format!("cannot read {}: {error}", path.display()))?;
    Ok(format!("{:x}", Sha256::digest(bytes)))
}

pub fn fixture_path(format: &str) -> Result<Option<PathBuf>, String> {
    let (env_name, stem) = match format {
        "vst3" => (VST3_ENV, "ruviform_plugin_test_vst3"),
        "clap" => (CLAP_ENV, "ruviform_plugin_test_clap"),
        other => return Err(format!("unknown fixture format {other}")),
    };
    if let Some(path) = env::var_os(env_name).map(PathBuf::from) {
        return resolve_artifact(Some(&path), stem).map(Some);
    }
    match resolve_artifact(None, stem) {
        Ok(path) => Ok(Some(path)),
        Err(reason) if reason.contains("is not built") => Ok(None),
        Err(reason) => Err(reason),
    }
}
