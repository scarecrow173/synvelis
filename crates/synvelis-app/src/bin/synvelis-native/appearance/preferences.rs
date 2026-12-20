//! Store and restore the existing versioned preference with no window backend.
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::thread;

use ruviform_io_file::{Durability, PublishEffect, PublishMode, PublishOptions, StagedFile};
use synvelis_theme::{Appearance, ThemeCatalog, ThemeError, ThemePreferences};

pub(super) struct RestoredPreferences {
    pub(super) appearance: Appearance,
    pub(super) preference_path: Option<PathBuf>,
    pub(super) no_store_reason: &'static str,
}

pub(super) fn restore_preferences(
    catalog: &ThemeCatalog,
    prefs_json: Option<&str>,
    mut preference_path: Option<PathBuf>,
) -> Result<RestoredPreferences, ThemeError> {
    let mut appearance = Appearance::new(catalog)?;
    let mut no_store_reason = "unavailable";
    let mut from_file = None;
    if prefs_json.is_some() {
        // The explicit startup override is session-only and must not
        // overwrite the ordinary desktop preference.
        preference_path = None;
        no_store_reason = "environment-override";
    } else if let Some(path) = &preference_path {
        match read_preferences(path) {
            Ok(prefs) => from_file = prefs,
            Err(error) => {
                tracing::warn!(%error, "appearance preferences could not be read; using default");
                preference_path = None;
                no_store_reason = "read-error";
            }
        }
    }
    if let Some(json) = prefs_json.or(from_file.as_deref()) {
        match ThemePreferences::from_json(json)
            .and_then(|p| appearance.request(p.selection).resolve(catalog))
        {
            Ok(candidate) => {
                let _ = appearance.publish(candidate, |_| Ok::<_, std::convert::Infallible>(()));
            }
            Err(e) => {
                tracing::warn!(error = %e, "theme preference rejected; using default");
                if from_file.is_some() {
                    // Do not silently destroy a corrupt or newer-format preference.
                    preference_path = None;
                    no_store_reason = "invalid-stored-preferences";
                }
            }
        }
    }
    Ok(RestoredPreferences {
        appearance,
        preference_path,
        no_store_reason,
    })
}

pub(super) type PreferenceWriteResult = Result<(), PreferenceWriteError>;

#[derive(Debug)]
pub(super) struct PreferenceWriteError {
    pub(super) detail: String,
    pub(super) effect: PublishEffect,
}

impl PreferenceWriteError {
    fn not_published(error: impl std::fmt::Display) -> Self {
        Self {
            detail: error.to_string(),
            effect: PublishEffect::NotPublished,
        }
    }

    pub(super) fn receipt(&self) -> &'static str {
        match self.effect {
            PublishEffect::NotPublished => "failed",
            PublishEffect::Published => "published-with-error",
            _ => "unknown",
        }
    }
}

const MAX_PREFERENCES_BYTES: u64 = 16 * 1024;

fn read_preferences(path: &Path) -> io::Result<Option<String>> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    if !metadata.is_file() || metadata.len() > MAX_PREFERENCES_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "appearance preferences must be a small regular file",
        ));
    }
    let mut text = String::new();
    File::open(path)?
        .take(MAX_PREFERENCES_BYTES + 1)
        .read_to_string(&mut text)?;
    if u64::try_from(text.len()).unwrap_or(u64::MAX) > MAX_PREFERENCES_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "appearance preferences exceed the size limit",
        ));
    }
    Ok(Some(text))
}

fn store_preferences(path: &Path, preferences: &ThemePreferences) -> PreferenceWriteResult {
    let parent = path
        .parent()
        .ok_or_else(|| PreferenceWriteError::not_published("appearance path has no parent"))?;
    fs::create_dir_all(parent).map_err(PreferenceWriteError::not_published)?;
    let mut stage = StagedFile::create(path).map_err(PreferenceWriteError::not_published)?;
    if let Err(error) = stage.write_all(preferences.to_json().as_bytes()) {
        let _ = stage.abort();
        return Err(PreferenceWriteError::not_published(error));
    }
    // Content sync plus an atomic replacement, not a guarantee about
    // the parent directory surviving abrupt power loss.
    match stage.seal().publish(PublishOptions::new(
        PublishMode::Replace,
        Durability::FileSync,
    )) {
        Ok(mut receipt) => {
            if let Some(handle) = receipt.take_recovery_handle() {
                let _ = handle.cleanup();
            }
            Ok(())
        }
        Err(mut error) => {
            let effect = error.effect();
            if effect != PublishEffect::Indeterminate
                && let Some(handle) = error.take_recovery_handle()
            {
                let _ = handle.cleanup();
            }
            Err(PreferenceWriteError {
                detail: error.to_string(),
                effect,
            })
        }
    }
}

pub(super) fn start_preferences_write(
    path: PathBuf,
    preferences: &ThemePreferences,
) -> io::Result<Receiver<PreferenceWriteResult>> {
    let (sender, result) = mpsc::sync_channel(1);
    let snapshot = preferences.clone();
    // The window loop polls the bounded result; it never joins on disk I/O.
    drop(
        thread::Builder::new()
            .name("syn-appearance-save".to_owned())
            .spawn(move || {
                let _ = sender.send(store_preferences(&path, &snapshot));
            })?,
    );
    Ok(result)
}

#[cfg(test)]
mod preference_tests {
    use super::*;

    fn restore(prefs: Option<&str>, path: Option<PathBuf>) -> RestoredPreferences {
        restore_preferences(&ThemeCatalog::bundled().unwrap(), prefs, path).unwrap()
    }

    fn fixture_dir(label: &str) -> PathBuf {
        let tag = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = synvelis_test_support::test_tmp_dir()
            .join(format!("sv177-{label}-{}-{tag}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        dir
    }

    #[test]
    fn invalid_or_future_preference_falls_back_without_touching_the_file() {
        let dir = fixture_dir("future-preferences");
        let path = dir.join("appearance.json");
        let current = restore(None, None);
        let mut future = current.appearance.preferences().clone();
        future.schema += 1;
        let contents = future.to_json();
        fs::write(&path, &contents).unwrap();
        let state = restore(None, Some(path.clone()));
        assert_eq!(
            state.appearance.preferences(),
            current.appearance.preferences()
        );
        assert_eq!(state.no_store_reason, "invalid-stored-preferences");
        assert!(state.preference_path.is_none());
        assert_eq!(fs::read_to_string(&path).unwrap(), contents);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn oversized_preferences_force_read_only_fallback() {
        let dir = fixture_dir("oversized-preferences");
        let path = dir.join("appearance.json");
        let bytes = vec![b' '; usize::try_from(MAX_PREFERENCES_BYTES + 1).unwrap()];
        fs::write(&path, &bytes).unwrap();
        let state = restore(None, Some(path.clone()));
        assert_eq!(state.no_store_reason, "read-error");
        assert!(state.preference_path.is_none());
        assert_eq!(fs::read(&path).unwrap(), bytes);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn explicit_environment_override_never_publishes_to_the_normal_preference_file() {
        let dir = fixture_dir("environment-preferences");
        let path = dir.join("appearance.json");
        let current = restore(None, None);
        let original = current.appearance.preferences().clone();
        let mut saved = original.clone();
        "compact".clone_into(&mut saved.selection.density);
        for preferences in [&original, &saved] {
            start_preferences_write(path.clone(), preferences)
                .unwrap()
                .recv_timeout(std::time::Duration::from_secs(3))
                .unwrap()
                .unwrap();
        }
        let reopened = restore(None, Some(path.clone()));
        assert_eq!(reopened.appearance.preferences(), &saved);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        let mut chosen = saved.clone();
        "light".clone_into(&mut chosen.selection.mode);
        let overridden = restore(Some(&chosen.to_json()), Some(path.clone()));
        assert_eq!(overridden.appearance.preferences(), &chosen);
        assert_eq!(overridden.no_store_reason, "environment-override");
        assert!(overridden.preference_path.is_none());
        let loaded =
            ThemePreferences::from_json(&read_preferences(&path).unwrap().unwrap()).unwrap();
        assert_eq!(loaded, saved);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn publish_receipts_preserve_known_and_unknown_destination_effects() {
        for (effect, expected) in [
            (PublishEffect::NotPublished, "failed"),
            (PublishEffect::Published, "published-with-error"),
            (PublishEffect::Indeterminate, "unknown"),
        ] {
            assert_eq!(
                PreferenceWriteError {
                    detail: String::new(),
                    effect,
                }
                .receipt(),
                expected,
            );
        }
    }

    #[test]
    fn failed_publish_does_not_replace_a_directory_or_its_content() {
        let dir = fixture_dir("failed-preference-publish");
        let path = dir.join("appearance.json");
        fs::create_dir(&path).unwrap();
        fs::write(path.join("sentinel"), b"keep").unwrap();
        let current = restore(None, None);
        let original = current.appearance.preferences().clone();
        let result = start_preferences_write(path.clone(), &original)
            .unwrap()
            .recv_timeout(std::time::Duration::from_secs(3))
            .unwrap();
        let error = result.expect_err("a directory cannot be replaced by a preference");
        // Windows may classify a denied replacement as ambiguous.
        assert!(matches!(error.receipt(), "failed" | "unknown"));
        assert_eq!(fs::read(path.join("sentinel")).unwrap(), b"keep");
        fs::remove_dir_all(dir).unwrap();
    }
}
