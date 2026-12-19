//! Cargo-built fixture artifact lookup shared by the real-ABI test lanes.
#![allow(dead_code)]

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

fn lib_name(stem: &str) -> String {
    format!(
        "{}{}{}",
        env::consts::DLL_PREFIX,
        stem,
        env::consts::DLL_SUFFIX
    )
}

fn modified(path: &Path) -> Option<SystemTime> {
    fs::metadata(path).and_then(|m| m.modified()).ok()
}

fn newest_build_out_artifact(package_dir: &Path, artifact_names: &[&str]) -> Option<PathBuf> {
    let entries = fs::read_dir(package_dir).ok()?;
    let mut candidates = Vec::new();
    for entry in entries.flatten() {
        for artifact_name in artifact_names {
            let path = entry.path().join("out").join(artifact_name);
            if path.is_file() {
                candidates.push(path);
            }
        }
    }
    candidates.into_iter().max_by(|left, right| {
        modified(left)
            .cmp(&modified(right))
            .then_with(|| left.cmp(right))
    })
}

fn cargo_build_layout_artifact(
    exe_dir: &Path,
    package: &str,
    artifact_names: &[&str],
) -> Option<PathBuf> {
    for ancestor in exe_dir.ancestors() {
        let package_dir = ancestor.join("build").join(package);
        if package_dir.is_dir()
            && let Some(path) = newest_build_out_artifact(&package_dir, artifact_names)
        {
            return Some(path);
        }
    }
    None
}

/// Finds the unversioned or hashed fixture cdylib next to the running
/// test executable, then falls back to Cargo 1.100's per-unit
/// `build/<package>/<unit>/out` intermediate-artifact layout.
#[must_use]
pub fn find_built_fixture(stem: &str) -> Option<PathBuf> {
    let dir = env::current_exe().ok()?.parent()?.to_path_buf();
    let name = lib_name(stem);
    if let Some(root) = dir.parent() {
        let candidate = root.join(&name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    let prefix = format!("{}{}-", env::consts::DLL_PREFIX, stem);
    let mut names: Vec<String> = fs::read_dir(&dir)
        .ok()?
        .filter_map(Result::ok)
        .filter_map(|entry| entry.file_name().to_str().map(str::to_owned))
        .filter(|name| name.starts_with(&prefix) && name.ends_with(env::consts::DLL_SUFFIX))
        .collect();
    names.sort_unstable();
    if let Some(name) = names.first() {
        return Some(dir.join(name));
    }
    cargo_build_layout_artifact(&dir, &stem.replace('_', "-"), &[&name])
}

/// Finds a Cargo-built binary in Cargo 1.100's per-unit
/// `build/<package>/<unit>/out` intermediate-artifact layout, then falls
/// back to the legacy profile-root copy. Cargo normalizes binary target
/// names to underscores in the per-unit layout while the profile-root
/// copy keeps the manifest's hyphenated name.
#[must_use]
pub fn find_built_executable(package: &str, stem: &str) -> Option<PathBuf> {
    let dir = env::current_exe().ok()?.parent()?.to_path_buf();
    let profile_name = format!("{stem}{}", env::consts::EXE_SUFFIX);
    let unit_name = format!("{}{}", stem.replace('-', "_"), env::consts::EXE_SUFFIX);
    if let Some(path) = cargo_build_layout_artifact(&dir, package, &[&profile_name, &unit_name]) {
        return Some(path);
    }
    let candidate = dir.parent()?.join(&profile_name);
    candidate.is_file().then_some(candidate)
}
