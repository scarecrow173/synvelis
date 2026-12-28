//! Test-only fixture filesystem support shared by Synvelis crates.

pub mod picture_avi;
pub mod vst3_restore;

use std::ffi::OsString;
use std::path::PathBuf;

/// Environment variable that redirects test fixture output.
pub const TEST_TMP_ENV: &str = "SYNVELIS_TEST_TMP";

fn resolve_test_tmp(configured: Option<OsString>) -> PathBuf {
    match configured {
        Some(value) if value.is_empty() => {
            panic!("{TEST_TMP_ENV} must name a non-empty directory")
        }
        Some(value) => {
            let path = PathBuf::from(value);
            if path.is_absolute() {
                path
            } else {
                // A relative value is resolved once against the test
                // process working directory so the returned root is always
                // absolute. Under `cargo test` that directory is the package
                // root, which differs per crate — pass an absolute path
                // instead. `mise run` lanes normalize `--test-tmp` to an
                // absolute native path before exporting the variable.
                std::env::current_dir()
                    .unwrap_or_else(|error| {
                        panic!("failed to resolve the current directory: {error}")
                    })
                    .join(path)
            }
        }
        // Central fallback permitted by synvelis#1281: tests resolve the
        // legacy temporary root through this helper rather than calling it directly.
        None => std::env::temp_dir(),
    }
}

/// Return the root directory for test fixture output, creating it when needed.
///
/// `SYNVELIS_TEST_TMP` controls the root. The value should be an absolute
/// path; a relative value is resolved once against the test process working
/// directory (the package root under `cargo test`, which differs per crate),
/// so the returned root is always absolute. Without the variable, this
/// preserves the historical OS temporary-directory destination.
///
/// # Panics
///
/// Panics when `SYNVELIS_TEST_TMP` is empty or the root cannot be created.
#[must_use]
pub fn test_tmp_dir() -> PathBuf {
    let root = resolve_test_tmp(std::env::var_os(TEST_TMP_ENV));
    std::fs::create_dir_all(&root).unwrap_or_else(|error| {
        panic!(
            "failed to create test fixture root {}: {error}",
            root.display()
        )
    });
    root
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    const PROBE_ENV: &str = "SYNVELIS_TEST_TMP_RESOLUTION_PROBE";

    fn system_temp_root_for_oracle() -> PathBuf {
        // Independent bootstrap oracle for this helper's own tests only:
        // fixture-producing crates must use `test_tmp_dir` instead.
        std::env::temp_dir()
    }

    fn probe_root(tag: &str) -> PathBuf {
        system_temp_root_for_oracle().join(format!(
            "synvelis-test-support-{tag}-{}",
            std::process::id()
        ))
    }

    fn run_probe(configured: Option<&PathBuf>) -> String {
        let exe = std::env::current_exe().unwrap();
        let mut command = Command::new(exe);
        command
            .arg("--exact")
            .arg("tests::environment_probe")
            .arg("--nocapture")
            .env(PROBE_ENV, "1");
        if let Some(root) = configured {
            command.env(TEST_TMP_ENV, root);
        } else {
            command.env_remove(TEST_TMP_ENV);
        }
        let output = command.output().unwrap();
        assert!(output.status.success());
        String::from_utf8(output.stdout)
            .unwrap()
            .lines()
            .find_map(|line| line.strip_prefix("probe="))
            .unwrap()
            .to_owned()
    }

    #[test]
    fn environment_probe() {
        if std::env::var_os(PROBE_ENV).is_none() {
            return;
        }
        println!("probe={}", test_tmp_dir().display());
    }

    #[test]
    fn configured_environment_supplies_the_fixture_root() {
        let root = probe_root("configured");
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(run_probe(Some(&root)), root.to_string_lossy());
        assert!(root.is_dir());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn missing_environment_preserves_the_system_temp_fallback() {
        assert_eq!(
            run_probe(None),
            system_temp_root_for_oracle().to_string_lossy(),
            "bootstrap oracle compares the documented fallback"
        );
    }

    #[test]
    fn explicit_absolute_resolution_is_identifiable() {
        let root = system_temp_root_for_oracle().join("custom-root");
        assert_eq!(resolve_test_tmp(Some(root.clone().into())), root);
    }

    #[test]
    fn relative_resolution_is_normalized_against_the_process_directory() {
        let root = PathBuf::from("custom-root");
        assert_eq!(
            resolve_test_tmp(Some(root.into())),
            std::env::current_dir().unwrap().join("custom-root")
        );
    }

    #[test]
    #[should_panic(expected = "SYNVELIS_TEST_TMP must name a non-empty directory")]
    fn empty_environment_value_is_rejected() {
        let _ = resolve_test_tmp(Some(OsString::new()));
    }
}
