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

fn mounted_libraries(logs: &Path) -> Vec<(u64, String, String)> {
    let mut mounts = Vec::new();
    if let Ok(files) = fs::read_dir(logs) {
        for file in files.flatten() {
            let Ok(text) = fs::read_to_string(file.path()) else {
                continue;
            };
            for line in text.lines() {
                let Ok(entry) = serde_json::from_str::<Value>(line) else {
                    continue;
                };
                let fields = &entry["fields"];
                if fields["message"] != "asset library window reserved" {
                    continue;
                }
                if let (Some(window), Some(view), Some(epoch)) = (
                    fields["window"]
                        .as_str()
                        .and_then(|w| w.strip_prefix('w'))
                        .and_then(|n| n.parse().ok()),
                    fields["view_id"].as_str(),
                    fields["attach_epoch"].as_str(),
                ) {
                    mounts.push((window, view.to_owned(), epoch.to_owned()));
                }
            }
        }
    }
    mounts.sort_unstable();
    mounts.dedup();
    mounts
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

fn prepare_saved_mode(cmd: &mut Command, f: &TempTree, repo: &Repo, rev: &str) -> Repo {
    let xdg = f.join("user-config");
    let mirror = f.join("mirror-root");
    let project = f.join("song");
    let logs = f.join("logs");
    for key in [
        "SYNVELIS_LIBRARY_GIT_REMOTE",
        "SYNVELIS_LIBRARY_GIT_MIRROR_ROOT",
        "SYNVELIS_LIBRARY_GIT_REF",
    ] {
        cmd.env_remove(key);
    }
    let other = save_connections(f, &xdg, &mirror, &repo.root, rev);
    let settings = xdg.join("synvelis/library-connections.json");
    let saved = fs::read(&settings).unwrap();
    first_boot_and_exit(cmd, f);
    assert_eq!(fs::read(&settings).unwrap(), saved);
    // No second write of the preferences and no data from the first
    // process is supplied to the next one; only normal configuration.
    cmd.env("SYNVELIS_PROJECT_DIR", &project)
        .env("SYNVELIS_LOG_FILE", &logs);
    other
}

fn ready_library(driver: &mut TestDriver, logs: &Path) -> (u64, String) {
    // WindowedIo reports titles only for windows created by the *test*
    // endpoint. This window is product-owned: use its actual reserved
    // window/view pair, then independently require that exact window ready.
    let (w, view) = wait_for("native product's Library window/view identity", || {
        mounted_id(logs)
    });
    wait_for("matching native Asset Library ready", || {
        driver
            .observe_windows()
            .unwrap()
            .iter()
            .any(|window| window.ready && window.id == w)
            .then_some(())
    });
    (w, view)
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
    let second = saved_mode.then(|| prepare_saved_mode(&mut cmd, &f, &repo, &rev));

    let mut driver = TestDriver::spawn_stdio(&mut cmd).expect("start native product");
    let (w, view) = ready_library(&mut driver, &logs);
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

fn send_native_op(driver: &mut TestDriver, seq: &mut u64, window: u64, name: &str, params: &Value) {
    *seq += 1;
    let body = json!({
        "v":1,"kind":"intent","id":format!("two-library-{}",*seq),"op":name,"params":params
    })
    .to_string();
    driver
        .prepare_fixture("ipc_emit", None, json!({"window":window,"body":body}))
        .unwrap();
}

#[path = "../common/native_x11.rs"]
mod native_x11;

fn real_library_windows() -> Vec<String> {
    native_x11::visible_windows()
        .into_iter()
        .filter(|window| window.width == 1100 && window.height == 720)
        .map(|window| window.id)
        .collect()
}

fn save_two_connections(
    f: &TempTree,
    repo_a: &Repo,
    rev_a: &str,
    repo_b: &Repo,
    rev_b: &str,
) -> (synvelis_library::ProviderId, synvelis_library::ProviderId) {
    let mirror = f.join("mirror-root");
    let xdg = f.join("user-config");
    let local = f.join("local-samples");
    let row = |repo: &Repo, reference: &str, name: &str| LibraryConnection::GitRemote {
        id: native_git::GitSource::parse(repo.root.as_os_str(), Some(OsStr::new(reference)))
            .unwrap()
            .id,
        name: name.into(),
        remote: bundle_str(&repo.root),
        mirror_root: mirror.clone(),
        reference: Some(reference.into()),
    };
    let a = row(repo_a, rev_a, "Library A");
    let b = row(repo_b, rev_b, "Library B");
    let id_a = a.id();
    let id_b = b.id();
    LibraryConnections {
        connections: vec![
            LibraryConnection::LocalFolder {
                id: synvelis_app::provider_id_for_root(&local.canonicalize().unwrap()),
                name: "Local".into(),
                root: local,
            },
            a,
            b,
        ],
        last_selected_id: Some(id_a),
    }
    .save(&xdg.join("synvelis"))
    .unwrap();
    (id_a, id_b)
}

type LibraryMount = (u64, String, String);

fn open_two_library_windows(
    driver: &mut TestDriver,
    seq: &mut u64,
    logs: &Path,
) -> (LibraryMount, LibraryMount) {
    let first = wait_for("initial native Library host identity", || {
        mounted_libraries(logs).into_iter().next()
    });
    wait_for("first Library Ready", || {
        driver
            .observe_windows()
            .unwrap()
            .iter()
            .any(|w| w.id == first.0 && w.ready)
            .then_some(())
    });
    send_native_op(
        driver,
        seq,
        first.0,
        "syn.library.visual",
        &json!({"action":"open"}),
    );
    let second = wait_for("runtime-created Library host identity", || {
        mounted_libraries(logs).into_iter().find(|m| m.0 != first.0)
    });
    assert_ne!(first.1, second.1, "distinct logical view");
    assert_ne!(first.2, second.2, "distinct attach-epoch namespace");
    wait_for("both Library windows Ready at once", || {
        let windows = driver.observe_windows().unwrap();
        (windows.iter().any(|w| w.id == first.0 && w.ready)
            && windows.iter().any(|w| w.id == second.0 && w.ready))
        .then_some(())
    });
    let os_windows = wait_for("two actual visible X11 Library windows", || {
        let ids = real_library_windows();
        (ids.len() == 2).then_some(ids)
    });
    assert_ne!(os_windows[0], os_windows[1]);
    (first, second)
}

fn wait_for_saved_import(
    driver: &mut TestDriver,
    seq: &mut u64,
    library: &LibraryMount,
    project: &Path,
    bytes: &[u8],
    asset_count: usize,
    label: &str,
) {
    let blob = project
        .join("media/blobs/sha256")
        .join(format!("{:x}", Sha256::digest(bytes)));
    let project_name = bundle_str(project);
    wait_for(label, || {
        send_native_op(
            driver,
            seq,
            library.0,
            "syn.library.view",
            &json!({"view_id":library.1}),
        );
        send_native_op(driver, seq, library.0, "syn.project.save", &json!({}));
        let mut reopen = product();
        reopen.project_open(&project_name).ok()?;
        (reopen.workspace().session().project().assets.len() == asset_count
            && fs::read(&blob).ok().as_deref() == Some(bytes))
        .then_some(())
    });
}

fn assert_saved_pair(project: &Path, pinned: [&[u8]; 2], newer: [&[u8]; 2]) {
    let project_name = bundle_str(project);
    let blobs = project.join("media/blobs/sha256");
    let mut reopened = product();
    reopened.project_open(&project_name).unwrap();
    assert_eq!(reopened.workspace().session().project().assets.len(), 2);
    for bytes in pinned {
        let digest = format!("{:x}", Sha256::digest(bytes));
        assert_eq!(fs::read(blobs.join(digest)).unwrap(), bytes);
    }
    for bytes in newer {
        assert!(!blobs.join(format!("{:x}", Sha256::digest(bytes))).exists());
    }
}

#[test]
#[ignore = "requires real X11; run under xvfb-run with uitest and xwininfo"]
fn native_two_library_windows_keep_distinct_pins_and_one_project() {
    const A: &[u8] = b"library A pinned source";
    const B: &[u8] = b"library B pinned source";
    const NEW_A: &[u8] = b"library A newer source";
    const NEW_B: &[u8] = b"library B newer source";
    let (repo_a, rev_a) = remote_with_two_revisions(A, NEW_A);
    let (repo_b, rev_b) = remote_with_two_revisions(B, NEW_B);
    let f = TempTree::new("native-two-libraries");
    let mirror = f.join("mirror-root");
    let xdg = f.join("user-config");
    let project = f.join("project");
    let logs = f.join("logs");
    let local = f.join("local-samples");
    for dir in [&mirror, &logs, &local] {
        fs::create_dir(dir).unwrap();
    }
    let (id_a, id_b) = save_two_connections(&f, &repo_a, &rev_a, &repo_b, &rev_b);
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_synvelis-native"));
    cmd.env("XDG_CONFIG_HOME", &xdg)
        .env("SYNVELIS_PROJECT_DIR", &project)
        .env("SYNVELIS_ASSET_LIBRARY", "1")
        .env("SYNVELIS_LOG", "info")
        .env("SYNVELIS_LOG_FORMAT", "jsonl")
        .env("SYNVELIS_LOG_FILE", &logs)
        .env_remove("SYNVELIS_LIBRARY_DIR")
        .env_remove("SYNVELIS_LIBRARY_CACHE_DIR")
        .env_remove("SYNVELIS_LIBRARY_GIT_REMOTE")
        .env_remove("SYNVELIS_LIBRARY_GIT_MIRROR_ROOT")
        .env_remove("SYNVELIS_LIBRARY_GIT_REF");
    let mut driver = TestDriver::spawn_stdio(&mut cmd).expect("one native product process");
    let mut seq = 0;
    let (first, second) = open_two_library_windows(&mut driver, &mut seq, &logs);
    let loc_a = format!("{rev_a}:take.wav");
    let loc_b = format!("{rev_b}:take.wav");
    for ((window, view, _), provider, locator) in [
        (&first, id_a.to_tagged(), &loc_a),
        (&second, id_b.to_tagged(), &loc_b),
    ] {
        for mut params in [
            json!({"action":"provider.select","provider":provider}),
            json!({"action":"browse.refresh"}),
            json!({"action":"entry.select","locator":locator}),
            json!({"action":"entry.pin","locator":locator}),
        ] {
            params["view_id"] = json!(view);
            send_native_op(
                &mut driver,
                &mut seq,
                *window,
                "syn.library.action",
                &params,
            );
        }
    }
    // Both windows were live and pinned before either import. The
    // second window's selection must not overwrite the first's locator
    // or provider. Close the first window after submitting its job,
    // not the project (the surviving Library owns no duplicate job).
    send_native_op(
        &mut driver,
        &mut seq,
        first.0,
        "syn.library.action",
        &json!({"view_id":first.1,"action":"import.submit","locator":loc_a,"import_id":901}),
    );
    driver.request_close(first.0).unwrap();
    wait_for("first Library closed but second still ready", || {
        let windows = driver.observe_windows().unwrap();
        (!windows.iter().any(|w| w.id == first.0)
            && windows.iter().any(|w| w.id == second.0 && w.ready))
        .then_some(())
    });
    wait_for_saved_import(
        &mut driver,
        &mut seq,
        &second,
        &project,
        A,
        1,
        "first independent import committed with origin gone",
    );
    send_native_op(
        &mut driver,
        &mut seq,
        second.0,
        "syn.library.action",
        &json!({"view_id":second.1,"action":"import.submit","locator":loc_b,"import_id":902}),
    );
    wait_for_saved_import(
        &mut driver,
        &mut seq,
        &second,
        &project,
        B,
        2,
        "second independent import committed",
    );
    driver.shutdown(ShutdownMode::Graceful).unwrap();
    assert!(driver.wait_exit(Duration::from_secs(15)).unwrap().success());
    drop(repo_a);
    drop(repo_b);
    assert_saved_pair(&project, [A, B], [NEW_A, NEW_B]);
}
