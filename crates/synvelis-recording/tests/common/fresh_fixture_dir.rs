//! Recording integration fixtures with the existing per-lane temp-path contract.

use std::{fs, path::PathBuf};

pub fn fresh_fixture_dir(lane: &str, name: &str) -> PathBuf {
    let dir = synvelis_test_support::test_tmp_dir()
        .join(format!("synvelis-{lane}-{}-{name}", std::process::id()));
    if dir.exists() {
        fs::remove_dir_all(&dir).unwrap();
    }
    fs::create_dir_all(&dir).unwrap();
    dir
}
