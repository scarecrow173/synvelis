//! Real native process + X11. The protocol's receipt journal deliberately
//! omits payloads; check durable project contents, not an IPC acknowledgement.
use super::{Repo, TempTree, bundle_str, native_git, product, remote_with_two_revisions};
use ruviform_ui_test::{ShutdownMode, TestDriver};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::ffi::OsStr;
use std::{
    fs,
    path::Path,
    process::Command,
    thread,
    time::{Duration, Instant},
};
use synvelis_app::library_provider::settings::{LibraryConnection, LibraryConnections};

fn wait_for<T>(label: &str, mut probe: impl FnMut() -> Option<T>) -> T {
    let start = Instant::now();
    loop {
        if let Some(result) = probe() {
            return result;
        }
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "timed out: {label}"
        );
        thread::sleep(Duration::from_millis(50));
    }
}

fn mounted_id(logs: &Path) -> Option<(u64, String)> {
    for file in fs::read_dir(logs).ok()?.flatten() {
        let text = fs::read_to_string(file.path()).ok()?;
        for line in text.lines() {
            let Ok(entry) = serde_json::from_str::<Value>(line) else {
                continue;
            };
            if entry["fields"]["message"] == "asset library window reserved" {
                let fields = &entry["fields"];
                let id = fields["window"].as_str()?.strip_prefix('w')?.parse().ok()?;
                return Some((id, fields["view_id"].as_str()?.to_owned()));
            }
        }
    }
    None
}

#[test]
#[ignore = "requires real X11 window server; run under xvfb-run with the uitest feature"]
fn native_git_process_imports_pinned_bytes_and_saved_asset_reopens_offline() {
    native_import(false);
}

#[test]
#[ignore = "requires real X11 window server; run under xvfb-run with the uitest feature"]
fn native_saved_library_restores_chosen_git_without_an_environment_override() {
    native_import(true);
}

fn save_connections(f: &TempTree, xdg: &Path, mirror: &Path, remote: &Path, rev: &str) -> Repo {
    let (other, other_rev) =
        remote_with_two_revisions(b"unselected library", b"unselected later revision");
    let local = f.join("local-samples");
    fs::create_dir(&local).unwrap();
    let row = |remote: &Path, reference: &str, name: &str| LibraryConnection::GitRemote {
        id: native_git::GitSource::parse(remote.as_os_str(), Some(OsStr::new(reference)))
            .unwrap()
            .id,
        name: name.to_owned(),
        remote: bundle_str(remote),
        mirror_root: mirror.to_owned(),
        reference: Some(reference.to_owned()),
    };
    let selected = row(remote, rev, "Selected library");
    let id = selected.id();
    LibraryConnections {
        connections: vec![
            LibraryConnection::LocalFolder {
                id: synvelis_app::provider_id_for_root(&local.canonicalize().unwrap()),
                name: "Local".into(),
                root: local,
            },
            row(&other.root, &other_rev, "Other library"),
            selected,
        ],
        last_selected_id: Some(id),
    }
    .save(&xdg.join("synvelis"))
    .unwrap();
    other
}

fn first_boot_and_exit(cmd: &mut Command, tree: &TempTree) {
    let logs = tree.join("first-process-logs");
    fs::create_dir(&logs).unwrap();
    cmd.env("SYNVELIS_LOG_FILE", &logs)
        .env("SYNVELIS_PROJECT_DIR", tree.join("first-project"));
    let mut driver = TestDriver::spawn_stdio(cmd).expect("start initial native process");
    let (id, _) = wait_for("first process mounted its own Library", || {
        mounted_id(&logs)
    });
    wait_for("first process Library reached ready", || {
        driver
            .observe_windows()
            .unwrap()
            .iter()
            .any(|w| w.id == id && w.ready)
            .then_some(())
    });
    driver.shutdown(ShutdownMode::Graceful).unwrap();
    assert!(driver.wait_exit(Duration::from_secs(15)).unwrap().success());
}

fn native_import(saved_mode: bool) {
    const A: &[u8] = b"native process first clip";
    const B: &[u8] = b"native process newer clip";
    let (repo, rev) = remote_with_two_revisions(A, B);
    let f = TempTree::new("native-git-process");
    let mirror = f.join("mirror-root");
    let project = f.join("song");
    let logs = f.join("logs");
    for dir in [&mirror, &logs] {
        fs::create_dir(dir).unwrap();
    }
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_synvelis-native"));
    let xdg = f.join("user-config");
    cmd.env("XDG_CONFIG_HOME", &xdg);
    cmd.env("SYNVELIS_PROJECT_DIR", &project)
        .env("SYNVELIS_LIBRARY_GIT_REMOTE", &repo.root)
        .env("SYNVELIS_LIBRARY_GIT_MIRROR_ROOT", &mirror)
        .env("SYNVELIS_LIBRARY_GIT_REF", &rev)
        .env("SYNVELIS_ASSET_LIBRARY", "1")
        .env("SYNVELIS_LOG", "info")
        .env("SYNVELIS_LOG_FILE", &logs)
        .env_remove("SYNVELIS_LIBRARY_DIR")
        .env_remove("SYNVELIS_LIBRARY_CACHE_DIR");
    let second = if saved_mode {
        for key in [
            "SYNVELIS_LIBRARY_GIT_REMOTE",
            "SYNVELIS_LIBRARY_GIT_MIRROR_ROOT",
            "SYNVELIS_LIBRARY_GIT_REF",
        ] {
            cmd.env_remove(key);
        }
        let other = save_connections(&f, &xdg, &mirror, &repo.root, &rev);
        let settings = xdg.join("synvelis/library-connections.json");
        let saved = fs::read(&settings).unwrap();
        first_boot_and_exit(&mut cmd, &f);
        assert_eq!(fs::read(&settings).unwrap(), saved);
        // No second write of the preferences and no data from the first
        // process is supplied to the next one; only normal configuration.
        cmd.env("SYNVELIS_PROJECT_DIR", &project)
            .env("SYNVELIS_LOG_FILE", &logs);
        Some(other)
    } else {
        None
    };

    let mut driver = TestDriver::spawn_stdio(&mut cmd).expect("start native product");
    // WindowedIo reports titles only for windows created by the *test*
    // endpoint. This window is product-owned: use its actual reserved
    // window/view pair, then independently require that exact window ready.
    let (w, view) = wait_for("native product's Library window/view identity", || {
        mounted_id(&logs)
    });
    wait_for("matching native Asset Library ready", || {
        driver
            .observe_windows()
            .unwrap()
            .iter()
            .any(|window| window.ready && window.id == w)
            .then_some(())
    });
    let entries = fs::read_dir(&mirror)
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert_eq!(entries.len(), if saved_mode { 2 } else { 1 });
    assert!(
        entries
            .iter()
            .all(|entry| !entry.path().join("repo.git").exists())
    );
    let id = native_git::GitSource::parse(repo.root.as_os_str(), Some(OsStr::new(&rev)))
        .unwrap()
        .id
        .to_tagged();
    let mut seq = 0;
    let mut op = |name: &str, params: Value| {
        seq += 1;
        let body =
            json!({"v":1,"kind":"intent","id":format!("asset-{seq}"),"op":name,"params":params})
                .to_string();
        driver
            .prepare_fixture("ipc_emit", None, json!({"window":w,"body":body}))
            .unwrap();
    };
    let locator = format!("{rev}:take.wav");
    if !saved_mode {
        op(
            "syn.library.action",
            json!({"view_id":view,"action":"provider.select","provider":id}),
        );
    }
    for params in [
        json!({"action":"browse.refresh"}),
        json!({"action":"entry.select","locator":locator}),
        json!({"action":"entry.pin","locator":locator}),
        json!({"action":"import.submit","locator":locator,"import_id":89}),
    ] {
        let mut params = params;
        params["view_id"] = json!(view);
        op("syn.library.action", params);
    }
    let blobs = project.join("media/blobs/sha256");
    let digest = format!("{:x}", Sha256::digest(A));
    let newer = format!("{:x}", Sha256::digest(B));
    wait_for("original pinned source blob published", || {
        op("syn.library.view", json!({"view_id":view}));
        fs::read(blobs.join(&digest))
            .ok()
            .filter(|bytes| bytes == A)
    });
    let project_name = bundle_str(&project);
    wait_for("project save includes exactly one committed asset", || {
        op("syn.library.view", json!({"view_id":view}));
        op("syn.project.save", json!({}));
        let mut reopen = product();
        reopen.project_open(&project_name).ok()?;
        (reopen.workspace().session().project().assets.len() == 1).then_some(())
    });
    driver.shutdown(ShutdownMode::Graceful).unwrap();
    assert!(driver.wait_exit(Duration::from_secs(15)).unwrap().success());
    drop(repo);
    drop(second);
    let mut reopened = product();
    reopened.project_open(&project_name).unwrap();
    assert_eq!(reopened.workspace().session().project().assets.len(), 1);
    assert_eq!(fs::read(blobs.join(digest)).unwrap(), A);
    assert!(!blobs.join(newer).exists());
}
