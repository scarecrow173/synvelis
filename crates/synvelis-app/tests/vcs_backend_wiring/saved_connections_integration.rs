//! Saved Local + two real Git connections, two independent product views.
use super::saved_connections::{Startup, assemble, identify, load_saved};
use super::{Repo, TempTree, bundle_str, native_git, product, remote_with_two_revisions, ui};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::ffi::OsStr;
use std::fs;
use std::path::Path;
use std::sync::Arc;
use synvelis_app::SynvelisApp;
use synvelis_app::library_provider::settings::{LibraryConnection, LibraryConnections};
use synvelis_library::{PrincipalId, ProviderId};
use synvelis_workspace::LibraryBackend;

fn row(repo: &Repo, rev: &str, mirrors: &Path, name: &str) -> LibraryConnection {
    let id = native_git::GitSource::parse(repo.root.as_os_str(), Some(OsStr::new(rev)))
        .unwrap()
        .id;
    LibraryConnection::GitRemote {
        id,
        name: name.into(),
        remote: bundle_str(&repo.root),
        mirror_root: mirrors.to_owned(),
        reference: Some(rev.into()),
    }
}

fn pin(app: &mut SynvelisApp, view: &str, id: ProviderId) -> (String, String) {
    ui::action(
        app,
        view,
        json!({"action":"provider.select","provider":id.to_tagged()}),
    );
    ui::action(app, view, json!({"action":"browse.refresh"}));
    let state = ui::proj(app, view);
    assert_eq!(state["state"]["entries"][0]["display_name"], "take.wav");
    let locator = state["state"]["entries"][0]["locator"].as_str().unwrap();
    ui::action(
        app,
        view,
        json!({"action":"entry.select","locator":locator}),
    );
    ui::action(app, view, json!({"action":"entry.pin","locator":locator}));
    let state = ui::proj(app, view);
    (
        locator.into(),
        state["state"]["pin"]["proof_revision"]
            .as_str()
            .unwrap()
            .to_owned(),
    )
}

fn restored_product(
    registry: synvelis_library::ProviderRegistry,
    selected: Option<ProviderId>,
) -> SynvelisApp {
    let mut app = product();
    app.set_library_backend(LibraryBackend {
        registry: Arc::new(registry),
        principal: PrincipalId::new("user").unwrap(),
        cache: None,
    });
    app.set_library_startup_preferences(selected, None);
    app
}

#[test]
fn saved_library_connections_reopen_distinct_git_sources_and_isolate_selected_views() {
    let (a, ar) = remote_with_two_revisions(b"dry", b"unselected A");
    let (b, br) = remote_with_two_revisions(b"wet", b"unselected B");
    let tmp = TempTree::new("saved-connection-test");
    let local = tmp.join("local");
    let mirror = tmp.join("mirror");
    let bundle = tmp.join("bundle");
    let prefs = tmp.join("preferences");
    for p in [&local, &mirror, &bundle] {
        fs::create_dir(p).unwrap();
    }
    let arow = row(&a, &ar, &mirror, "Dry library");
    let brow = row(&b, &br, &mirror, "Wet library");
    let (aid, bid) = (arow.id(), brow.id());
    assert_ne!(aid, bid);
    let settings = LibraryConnections {
        connections: vec![
            LibraryConnection::LocalFolder {
                id: synvelis_app::provider_id_for_root(&local.canonicalize().unwrap()),
                name: "Samples".into(),
                root: local.clone(),
            },
            arow,
            brow,
        ],
        last_selected_id: Some(aid),
    };
    settings.save(&prefs).unwrap();
    drop(settings);
    let saved = LibraryConnections::load(&prefs).unwrap().unwrap();
    for row in &saved.connections {
        assert_eq!(identify(row).unwrap(), row.id());
    }
    let session = Startup {
        local: Some(&local),
        remote: Some(a.root.as_os_str()),
        mirror: Some(mirror.as_os_str()),
        reference: Some(OsStr::new(&ar)),
        project: Some(&bundle),
    };
    let registry = assemble(&saved, &session).unwrap();
    assert_eq!(
        registry.list().len(),
        3,
        "matching session settings must not add duplicate providers"
    );
    for id in [aid, bid] {
        assert!(
            !mirror
                .join(format!("synvelis-git-{id}"))
                .join("repo.git")
                .exists(),
            "no fetch during startup"
        );
    }
    let mut app = restored_product(registry, saved.selected_id());
    app.project_new(&bundle_str(&bundle), Some("saved-library"))
        .unwrap();
    select_and_import(&mut app, aid, bid, &ar, &br);
    app.project_save().unwrap();
    drop(app);
    drop(a);
    drop(b);
    let mut app = product();
    app.project_open(&bundle_str(&bundle)).unwrap();
    assert_eq!(app.workspace().session().project().assets.len(), 1);
    let blobs = bundle.join("media/blobs/sha256");
    assert_eq!(
        fs::read(blobs.join(format!("{:x}", Sha256::digest(b"wet")))).unwrap(),
        b"wet"
    );
    assert!(!blobs.join(format!("{:x}", Sha256::digest(b"dry"))).exists());
}

fn select_and_import(app: &mut SynvelisApp, aid: ProviderId, bid: ProviderId, ar: &str, br: &str) {
    let left = ui::open_view(app);
    let right = ui::open_view(app);
    for view in [&left, &right] {
        let p = ui::proj(app, view);
        assert_eq!(p["state"]["provider"], aid.to_tagged());
        assert_eq!(
            p["state"]["entries"],
            json!([]),
            "restoring selection must not browse"
        );
        assert!(
            p["spec"]
                .to_string()
                .contains("Selected connection: Dry library (git-remote)")
        );
    }
    let (_, left_revision) = pin(app, &left, aid);
    let (loc, right_revision) = pin(app, &right, bid);
    assert_eq!(left_revision, format!("commit:{ar}"));
    assert_eq!(right_revision, format!("commit:{br}"));
    assert!(
        ui::proj(app, &right)["spec"]
            .to_string()
            .contains("Selected connection: Wet library (git-remote)")
    );
    ui::action(
        app,
        &left,
        json!({"action":"provider.select","provider":bid.to_tagged()}),
    );
    let after = ui::proj(app, &left);
    assert!(after["state"]["selected_locator"].is_null());
    assert!(after["state"]["pin"].get("proof_revision").is_none());
    assert_eq!(
        ui::proj(app, &right)["state"]["pin"]["proof_revision"],
        right_revision
    );
    ui::action(
        app,
        &right,
        json!({"action":"import.submit","locator":loc,"import_id":1417}),
    );
    assert_eq!(
        ui::wait_job(app, &ui::import_key(1417))["terminal"]["kind"],
        "committed-live"
    );
}

#[test]
fn saved_library_rejects_rebound_ids_and_cross_connection_mirrors_without_fetch() {
    let (repo, rev) = remote_with_two_revisions(b"sample", b"new");
    let tmp = TempTree::new("saved-connections-rejected");
    let local = tmp.join("local");
    fs::create_dir(&local).unwrap();
    let local_id = synvelis_app::provider_id_for_root(&local.canonicalize().unwrap());
    let normal = LibraryConnection::LocalFolder {
        id: local_id,
        name: "samples".into(),
        root: local.clone(),
    };
    let git = row(&repo, &rev, &local, "git");
    let settings = LibraryConnections {
        connections: vec![normal.clone(), git],
        last_selected_id: None,
    };
    let no_env = Startup {
        local: None,
        remote: None,
        mirror: None,
        reference: None,
        project: None,
    };
    assert_eq!(
        assemble(&settings, &no_env).err(),
        Some(
            "Git mirror root must be an existing absolute directory outside the project and source library"
        )
    );
    assert_eq!(fs::read_dir(&local).unwrap().count(), 0);
    let replaced = LibraryConnections {
        connections: vec![LibraryConnection::LocalFolder {
            id: ProviderId::new(17),
            name: "forged".into(),
            root: local,
        }],
        last_selected_id: None,
    };
    assert!(assemble(&replaced, &no_env).is_err());
    let missing = ProviderId::new(99);
    let valid = LibraryConnections {
        connections: vec![normal],
        last_selected_id: Some(missing),
    };
    let mut app = restored_product(assemble(&valid, &no_env).unwrap(), Some(missing));
    let view = ui::open_view(&mut app);
    let current = ui::proj(&mut app, &view);
    assert!(current["state"]["provider"].is_null());
    assert!(
        current["spec"]
            .to_string()
            .contains("Selected connection: none")
    );
    assert_eq!(current["state"]["entries"], json!([]));
}

#[test]
fn invalid_saved_settings_leave_source_and_project_untouched_and_show_repair_status() {
    let tmp = TempTree::new("saved-connections-unknown");
    let prefs = tmp.join("prefs");
    fs::create_dir(&prefs).unwrap();
    let settings = prefs.join("library-connections.json");
    let appearance = prefs.join("appearance.json");
    fs::write(&appearance, b"untouched appearance").unwrap();
    let unsupported = br#"{"schema":999,"connections":[]}"#;
    fs::write(&settings, unsupported).unwrap();
    let sess = Startup {
        local: None,
        remote: None,
        mirror: None,
        reference: None,
        project: None,
    };
    let reason = load_saved(Some(&prefs), &sess).err().unwrap();
    assert!(reason.contains("unsupported settings version"));
    let mut app = product();
    app.set_library_backend(LibraryBackend {
        registry: Arc::new(synvelis_library::ProviderRegistry::new()),
        principal: PrincipalId::new("user").unwrap(),
        cache: None,
    });
    app.set_library_startup_preferences(None, Some(reason));
    let view = ui::open_view(&mut app);
    let projection = ui::proj(&mut app, &view);
    assert!(projection["state"]["provider"].is_null());
    assert!(
        projection["state"]["fault"]["detail"]
            .as_str()
            .unwrap()
            .contains(reason)
    );
    assert!(projection["spec"].to_string().contains("reopen"));
    assert_eq!(app.workspace().session().project().assets.len(), 0);
    assert_eq!(fs::read(&settings).unwrap(), unsupported);
    assert_eq!(fs::read(&appearance).unwrap(), b"untouched appearance");
}
