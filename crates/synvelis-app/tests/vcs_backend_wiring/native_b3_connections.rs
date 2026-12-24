//! Real product process and native window, using semantic IPC actions.
//! The mounted `ViewHost` input/control path has its own headless regression;
//! neither lane substitutes for physical mouse, keyboard or IME testing.
use super::{TempTree, bundle_str, native_git, product, remote_with_two_revisions};
use ruviform_ui_test::{ShutdownMode, TestDriver};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    ffi::OsStr,
    fs,
    path::Path,
    process::Command,
    thread,
    time::{Duration, Instant},
};
use synvelis_app::library_provider::settings::LibraryConnections;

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

struct Native {
    driver: TestDriver,
    window: u64,
    view: String,
    seq: u64,
}
impl Native {
    fn start(cmd: &mut Command, logs: &Path, project: &Path) -> Self {
        fs::create_dir(logs).unwrap();
        cmd.env("SYNVELIS_LOG_FILE", logs)
            .env("SYNVELIS_PROJECT_DIR", project);
        let mut driver = TestDriver::spawn_stdio(cmd).expect("launch native product");
        let (window, view) = wait_for("native Library mounted", || mounted_id(logs));
        wait_for("native Library ready", || {
            driver
                .observe_windows()
                .unwrap()
                .iter()
                .any(|w| w.id == window && w.ready)
                .then_some(())
        });
        Self {
            driver,
            window,
            view,
            seq: 0,
        }
    }

    fn emit(&mut self, op: &str, params: &Value) {
        self.seq += 1;
        let body = json!({"v":1,"kind":"intent","id":format!("b3-ipc-{}", self.seq),"op":op,"params":params}).to_string();
        self.driver
            .prepare_fixture("ipc_emit", None, json!({"window":self.window,"body":body}))
            .unwrap();
    }

    fn edit(&mut self, action: &str, params: &Value) {
        let id = format!("b3-command-{}", self.seq + 1);
        self.emit(
            "rvf.ui.command.v1",
            &json!({
                "command_id":id,"expect_receipt":true,
                "intent":{"kind":"action","target":"synvelis.library.connections",
                    "control_id":format!("library.connections.{action}"),
                    "sequence":self.seq+1,"origin_view":self.view,"action":action,"params":params}
            }),
        );
    }

    fn action(&mut self, mut params: Value) {
        params["view_id"] = json!(self.view);
        self.emit("syn.library.action", &params);
    }

    fn stop(mut self) {
        self.driver.shutdown(ShutdownMode::Graceful).unwrap();
        assert!(
            self.driver
                .wait_exit(Duration::from_secs(15))
                .unwrap()
                .success()
        );
    }
}

#[test]
#[allow(clippy::too_many_lines)] // ordered durable settings and process restart scenario
#[ignore = "requires a real X11 native process; run under xvfb-run with the uitest feature"]
fn native_saved_connection_editor_starts_empty_saves_and_reopens_git_default() {
    const OLD: &[u8] = b"B3 saved git earlier sample";
    const NEW: &[u8] = b"B3 saved git later sample";
    let (repo, rev) = remote_with_two_revisions(OLD, NEW);
    let (other, other_rev) =
        remote_with_two_revisions(b"other repository same path", b"other new revision");
    let f = TempTree::new("native-b3-settings");
    let mirror = f.join("mirror");
    let local = f.join("local");
    let xdg = f.join("user");
    let prefs = xdg.join("synvelis");
    let settings = prefs.join("library-connections.json");
    let project = f.join("song");
    fs::create_dir(&mirror).unwrap();
    fs::create_dir(&local).unwrap();
    fs::write(local.join("take.wav"), b"wrong local bytes").unwrap();
    let git_id = native_git::GitSource::parse(repo.root.as_os_str(), Some(OsStr::new(&rev)))
        .unwrap()
        .id;
    let other_id =
        native_git::GitSource::parse(other.root.as_os_str(), Some(OsStr::new(&other_rev)))
            .unwrap()
            .id;
    let local_id = synvelis_app::provider_id_for_root(&local.canonicalize().unwrap());

    let mut cmd = Command::new(env!("CARGO_BIN_EXE_synvelis-native"));
    cmd.env("XDG_CONFIG_HOME", &xdg)
        .env("SYNVELIS_ASSET_LIBRARY", "1")
        .env("SYNVELIS_LOG", "info");
    for key in [
        "SYNVELIS_LIBRARY_GIT_REMOTE",
        "SYNVELIS_LIBRARY_GIT_MIRROR_ROOT",
        "SYNVELIS_LIBRARY_GIT_REF",
        "SYNVELIS_LIBRARY_DIR",
        "SYNVELIS_LIBRARY_CACHE_DIR",
    ] {
        cmd.env_remove(key);
    }
    let mut first = Native::start(&mut cmd, &f.join("first-logs"), &f.join("first-song"));
    assert!(!settings.exists());
    first.edit("new_local", &json!({}));
    first.edit("name", &json!({"value":"Discard me"}));
    first.edit("cancel", &json!({}));
    first.edit("new_local", &json!({}));
    first.edit("name", &json!({"value":"Local samples"}));
    first.edit("source", &json!({"value":bundle_str(&local)}));
    assert!(!settings.exists());
    first.edit("save", &json!({}));
    wait_for("saved first logical connection", || {
        let saved = LibraryConnections::load(&prefs).ok()??;
        (saved.connections.len() == 1
            && saved.connections[0].id() == local_id
            && saved.connections[0].name() == "Local samples")
            .then_some(())
    });
    first.edit("new_git", &json!({}));
    first.edit("name", &json!({"value":"Pinned Git samples"}));
    first.edit("source", &json!({"value":bundle_str(&repo.root)}));
    first.edit("mirror", &json!({"value":bundle_str(&mirror)}));
    first.edit("reference", &json!({"value":rev}));
    first.edit("save", &json!({}));
    wait_for("saved Git and Local rows", || {
        let saved = LibraryConnections::load(&prefs).ok()??;
        (saved.connections.len() == 2 && saved.connections.iter().any(|row| row.id() == git_id))
            .then_some(())
    });
    first.edit("new_git", &json!({}));
    first.edit("name", &json!({"value":"Other Git samples"}));
    first.edit("source", &json!({"value":bundle_str(&other.root)}));
    first.edit("mirror", &json!({"value":bundle_str(&mirror)}));
    first.edit("reference", &json!({"value":other_rev}));
    first.edit("save", &json!({}));
    wait_for(
        "all three connections are saved from the empty editor",
        || {
            let saved = LibraryConnections::load(&prefs).ok()??;
            (saved.connections.len() == 3
                && saved.connections.iter().any(|row| row.id() == other_id))
            .then_some(())
        },
    );
    first.edit("set_default", &json!({"id":git_id}));
    wait_for("Git default saved", || {
        (LibraryConnections::load(&prefs).ok()??.selected_id() == Some(git_id)).then_some(())
    });
    first.edit("edit", &json!({"id":git_id}));
    first.edit("name", &json!({"value":"Renamed Git"}));
    first.edit("save", &json!({}));
    wait_for("rename retains Git identity and default", || {
        let saved = LibraryConnections::load(&prefs).ok()??;
        (saved.selected_id() == Some(git_id)
            && saved
                .connections
                .iter()
                .any(|row| row.id() == git_id && row.name() == "Renamed Git"))
        .then_some(())
    });
    let owned = mirror.join(format!("synvelis-git-{}", git_id.to_tagged()));
    assert!(
        !owned.join("repo.git").exists(),
        "editing does not acquire remote data"
    );
    first.stop();
    let before = fs::read(&settings).unwrap();

    // Use only saved settings in another production process; default
    // selection must reach the real import path with no explicit select.
    let mut second = Native::start(&mut cmd, &f.join("second-logs"), &project);
    assert_eq!(fs::read(&settings).unwrap(), before);
    let locator = format!("{rev}:take.wav");
    for params in [
        json!({"action":"browse.refresh"}),
        json!({"action":"entry.select","locator":locator}),
        json!({"action":"entry.pin","locator":locator}),
        json!({"action":"import.submit","locator":locator,"import_id":1417}),
    ] {
        second.action(params);
    }
    let blobs = project.join("media/blobs/sha256");
    let digest = format!("{:x}", Sha256::digest(OLD));
    let newer = format!("{:x}", Sha256::digest(NEW));
    wait_for("saved default imports the exact pinned blob", || {
        second.emit("syn.library.view", &json!({"view_id":second.view}));
        fs::read(blobs.join(&digest))
            .ok()
            .filter(|bytes| bytes == OLD)
    });
    let project_name = bundle_str(&project);
    wait_for("saved project has one asset", || {
        second.emit("syn.library.view", &json!({"view_id":second.view}));
        second.emit("syn.project.save", &json!({}));
        let mut reopened = product();
        reopened.project_open(&project_name).ok()?;
        (reopened.workspace().session().project().assets.len() == 1).then_some(())
    });
    second.edit("remove", &json!({"id":local_id}));
    wait_for("removed Local settings only", || {
        let saved = LibraryConnections::load(&prefs).ok()??;
        (saved.connections.len() == 2 && saved.selected_id() == Some(git_id)).then_some(())
    });
    assert_eq!(
        fs::read(local.join("take.wav")).unwrap(),
        b"wrong local bytes"
    );
    second.edit("remove", &json!({"id":other_id}));
    wait_for("removed unselected Git settings only", || {
        let saved = LibraryConnections::load(&prefs).ok()??;
        (saved.connections.len() == 1 && saved.connections[0].id() == git_id).then_some(())
    });
    let other_mirror = mirror.join(format!("synvelis-git-{}", other_id.to_tagged()));
    assert!(other_mirror.join("owner-v1").is_file());
    assert!(other.root.join("take.wav").is_file());
    second.stop();
    drop(repo);
    drop(other);
    let mut reopened = product();
    reopened.project_open(&project_name).unwrap();
    assert_eq!(reopened.workspace().session().project().assets.len(), 1);
    assert_eq!(fs::read(blobs.join(&digest)).unwrap(), OLD);
    assert!(!blobs.join(&newer).exists());
}
