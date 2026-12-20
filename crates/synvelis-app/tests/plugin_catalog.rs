//! Product catalog tests. File fixtures are bytes, not executable plugins;
//! observations below model the trusted scan boundary. This is not ABI evidence.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use ruviform_plugin_core::{ArtifactSha256, OwnedPluginDescriptor};
use ruviform_ui::ipc::{ErrorBody, Event, JobState, codes};
use ruviform_ui::{BackendReport, DataRegistry, UiRuntime};
use serde_json::{Value, json};

use synvelis_app::plugin_catalog::{
    CatalogError, PluginCatalog, ScanAdapters, ScanObservation, ScanRejection, ScanStatus,
    ScanTicket,
};
use synvelis_app::{
    AppService, ExplicitPluginArtifact, PluginArtifactFormat, PluginScanRunners, SynvelisApp,
};

const VST3: PluginArtifactFormat = PluginArtifactFormat::Vst3;
const CLAP: PluginArtifactFormat = PluginArtifactFormat::Clap;
const WINDOW: Duration = Duration::from_secs(4);
static NEXT: AtomicU64 = AtomicU64::new(0);

#[cfg(any(target_os = "linux", windows))]
#[path = "plugin_catalog/controlled_real_abi_production.rs"]
mod controlled_real_abi_production;

struct Files(PathBuf);

impl Files {
    fn new() -> Self {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let key = NEXT.fetch_add(1, Ordering::Relaxed);
        let path =
            synvelis_test_support::test_tmp_dir().join(format!("syn-plugin-catalog-{nonce}-{key}"));
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn artifact(&self, format: PluginArtifactFormat, name: &str) -> ExplicitPluginArtifact {
        let path = self.0.join(name);
        fs::write(&path, name.as_bytes()).unwrap();
        ExplicitPluginArtifact { format, path }
    }
}

impl Drop for Files {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn adapters() -> ScanAdapters {
    ScanAdapters {
        vst3: Some("fixture-vst3/1".to_owned()),
        clap: Some("fixture-clap/1".to_owned()),
    }
}

fn verified(ticket: &ScanTicket, ids: &[&str]) -> ScanObservation {
    ScanObservation::Verified {
        digest: ticket.digest().clone(),
        adapter_rev: ticket.adapter_revision().to_owned(),
        descriptors: ids
            .iter()
            .map(|id| OwnedPluginDescriptor {
                id: (*id).into(),
                name: format!("Class {id}"),
                vendor: "Fixture".into(),
                version: "1".into(),
                features: vec!["audio-effect".into()],
            })
            .collect(),
    }
}

fn begin(
    c: &mut PluginCatalog,
    artifacts: Vec<ExplicitPluginArtifact>,
    now: Instant,
) -> Vec<ScanTicket> {
    c.begin(artifacts, &adapters(), now, now + WINDOW).unwrap()
}

fn seed_two(c: &mut PluginCatalog, files: &Files, now: Instant) -> u64 {
    let t = begin(
        c,
        vec![
            files.artifact(VST3, "old-vst3"),
            files.artifact(CLAP, "old-clap"),
        ],
        now,
    );
    assert_eq!(c.status(&t[0]), Some(&ScanStatus::Pending));
    assert_eq!(t[0].format(), VST3);
    assert_eq!(t[1].format(), CLAP);
    assert_eq!(
        t[1].digest().as_str(),
        "5346e1fbf82ba98778e1048ba32e7237a91661073eaa42c6e1ccbd47018c1b1c"
    );
    c.complete(&t[1], verified(&t[1], &["old-clap"]), now)
        .unwrap();
    c.complete(&t[0], verified(&t[0], &["old-vst3"]), now)
        .unwrap();
    assert!(c.entries().is_empty(), "verification is not confirmation");
    let generation = t[0].generation();
    c.confirm(generation).expect("explicit user confirmation");
    assert_eq!(c.confirmed_generation(), Some(generation));
    assert_eq!(
        c.entries()
            .iter()
            .map(|v| v.descriptor.id.as_str())
            .collect::<Vec<_>>(),
        vec!["old-vst3", "old-clap"]
    );
    generation
}

#[test]
fn failure_in_three_class_candidate_keeps_old_two_and_retry_is_explicit() {
    let now = Instant::now();
    let files = Files::new();
    let mut c = PluginCatalog::default();
    let old = seed_two(&mut c, &files, now);
    let old_rows = c.entries().to_vec();
    let selected = vec![
        files.artifact(VST3, "one-bundle-module"),
        files.artifact(CLAP, "new-clap"),
    ];
    let bad = begin(&mut c, selected.clone(), now);
    c.complete(&bad[0], verified(&bad[0], &["new-1", "new-2"]), now)
        .unwrap();
    c.complete(&bad[1], ScanObservation::Rejected, now).unwrap();
    assert_eq!(
        c.status(&bad[1]),
        Some(&ScanStatus::Rejected(ScanRejection::AdapterRejected))
    );
    assert_eq!(
        c.confirm(bad[0].generation()),
        Err(CatalogError::NotVerified)
    );
    assert_eq!(c.entries(), old_rows.as_slice());
    assert_eq!(c.confirmed_generation(), Some(old));
    assert_eq!(
        c.complete(&bad[1], verified(&bad[1], &["new-3"]), now),
        Err(CatalogError::Stale)
    );
    let good = begin(&mut c, selected, now);
    assert_eq!(good[0].generation(), bad[0].generation() + 1);
    c.complete(&good[1], verified(&good[1], &["new-3"]), now)
        .unwrap();
    assert_eq!(
        c.complete(&bad[0], verified(&bad[0], &["old-delayed"]), now),
        Err(CatalogError::Stale)
    );
    c.complete(&good[0], verified(&good[0], &["new-1", "new-2"]), now)
        .unwrap();
    c.confirm(good[0].generation()).unwrap();
    assert_eq!(
        c.entries()
            .iter()
            .map(|v| v.descriptor.id.as_str())
            .collect::<Vec<_>>(),
        vec!["new-1", "new-2", "new-3"]
    );
    assert_eq!(
        c.entries()[0].ticket.approved_path(),
        c.entries()[1].ticket.approved_path()
    );
    assert_eq!(
        c.entries()[0].ticket.digest(),
        c.entries()[1].ticket.digest()
    );
}

#[test]
fn duplicate_uid_from_different_bytes_is_not_a_partial_publish() {
    let files = Files::new();
    let now = Instant::now();
    let mut c = PluginCatalog::default();
    let old = seed_two(&mut c, &files, now);
    let t = begin(
        &mut c,
        vec![
            files.artifact(VST3, "file-a"),
            files.artifact(VST3, "file-b"),
        ],
        now,
    );
    assert_ne!(t[0].digest(), t[1].digest());
    for ticket in &t {
        c.complete(ticket, verified(ticket, &["same-class"]), now)
            .unwrap();
    }
    assert_eq!(
        c.confirm(t[0].generation()),
        Err(CatalogError::DuplicatePluginId)
    );
    assert_eq!(c.confirmed_generation(), Some(old));
    assert_eq!(c.entries().len(), 2);
}

#[test]
fn stale_timeout_and_cancel_never_overwrite_a_newer_candidate() {
    let files = Files::new();
    let now = Instant::now();
    let mut c = PluginCatalog::default();
    let selected = files.artifact(VST3, "module");
    let a = begin(&mut c, vec![selected.clone()], now).remove(0);
    let b = begin(&mut c, vec![selected.clone()], now).remove(0);
    assert_eq!(
        c.complete(&a, verified(&a, &["late-a"]), now),
        Err(CatalogError::Stale)
    );
    assert_eq!(c.status(&b), Some(&ScanStatus::Pending));
    c.complete(&b, verified(&b, &["also-late"]), now + WINDOW)
        .unwrap();
    assert_eq!(c.status(&b), Some(&ScanStatus::TimedOut));
    assert_eq!(c.confirm(b.generation()), Err(CatalogError::NotVerified));
    let c_ticket = begin(&mut c, vec![selected.clone()], now).remove(0);
    c.expire(now + WINDOW);
    assert_eq!(c.status(&c_ticket), Some(&ScanStatus::TimedOut));
    let d = begin(&mut c, vec![selected], now).remove(0);
    c.complete(&d, verified(&d, &["candidate"]), now).unwrap();
    c.cancel(d.generation()).unwrap();
    assert_eq!(c.status(&d), Some(&ScanStatus::Cancelled));
    assert_eq!(
        c.complete(&d, verified(&d, &["after-cancel"]), now),
        Err(CatalogError::Stale)
    );
    assert_eq!(c.confirm(d.generation()), Err(CatalogError::NotVerified));
    assert_eq!(c.entries(), []);
}

#[test]
fn artifact_identity_is_rechecked_at_result_and_at_confirmation() {
    let files = Files::new();
    let now = Instant::now();
    let mut c = PluginCatalog::default();
    let old = seed_two(&mut c, &files, now);
    let artifact = files.artifact(VST3, "changing-vst3");
    let a = begin(&mut c, vec![artifact.clone()], now).remove(0);
    fs::write(a.approved_path(), b"changed after generation").unwrap();
    c.complete(&a, verified(&a, &["a"]), now).unwrap();
    assert_eq!(
        c.status(&a),
        Some(&ScanStatus::Rejected(ScanRejection::ArtifactChanged))
    );

    let b = begin(&mut c, vec![artifact.clone()], now).remove(0);
    c.complete(&b, verified(&b, &["b"]), now).unwrap();
    fs::write(b.approved_path(), b"changed after successful scan").unwrap();
    assert_eq!(
        c.confirm(b.generation()),
        Err(CatalogError::Artifact(ScanRejection::ArtifactChanged))
    );
    let d = begin(&mut c, vec![artifact], now).remove(0);
    fs::remove_file(d.approved_path()).unwrap();
    c.complete(&d, verified(&d, &["d"]), now).unwrap();
    assert_eq!(
        c.status(&d),
        Some(&ScanStatus::Rejected(ScanRejection::MissingArtifact))
    );
    assert_eq!(c.confirmed_generation(), Some(old));
}

#[test]
fn forged_provenance_and_invalid_class_lists_stay_rejected() {
    let now = Instant::now();
    let files = Files::new();
    let mut catalog = PluginCatalog::default();
    let selected = files.artifact(CLAP, "fixture");
    let revision_ticket = begin(&mut catalog, vec![selected.clone()], now).remove(0);
    let ScanObservation::Verified {
        digest,
        descriptors,
        ..
    } = verified(&revision_ticket, &["a"])
    else {
        unreachable!()
    };
    catalog
        .complete(
            &revision_ticket,
            ScanObservation::Verified {
                digest,
                adapter_rev: "other-rev".into(),
                descriptors,
            },
            now,
        )
        .unwrap();
    assert_eq!(
        catalog.status(&revision_ticket),
        Some(&ScanStatus::Rejected(ScanRejection::ProvenanceMismatch))
    );

    let digest_ticket = begin(&mut catalog, vec![selected.clone()], now).remove(0);
    let ScanObservation::Verified {
        adapter_rev,
        descriptors,
        ..
    } = verified(&digest_ticket, &["b"])
    else {
        unreachable!()
    };
    catalog
        .complete(
            &digest_ticket,
            ScanObservation::Verified {
                digest: ArtifactSha256::new("0".repeat(64)).unwrap(),
                adapter_rev,
                descriptors,
            },
            now,
        )
        .unwrap();
    assert_eq!(
        catalog.status(&digest_ticket),
        Some(&ScanStatus::Rejected(ScanRejection::ProvenanceMismatch))
    );

    for rows in [&[][..], &["dupe", "dupe"], &[""], &["nonprintable\nclass"]] {
        let classes_ticket = begin(&mut catalog, vec![selected.clone()], now).remove(0);
        catalog
            .complete(&classes_ticket, verified(&classes_ticket, rows), now)
            .unwrap();
        assert_eq!(
            catalog.status(&classes_ticket),
            Some(&ScanStatus::Rejected(ScanRejection::InvalidDescriptors))
        );
    }
    assert!(catalog.confirmed_generation().is_none());
}

fn call(rt: &mut UiRuntime, op: &str, params: Value) -> Result<Value, ErrorBody> {
    rt.dispatch_op("catalog-test", op, params)
        .into_iter()
        .find_map(|e| match e {
            Event::Result {
                ok: true,
                data: Some(body),
                ..
            } => Some(Ok(body)),
            Event::Result {
                ok: false,
                error: Some(error),
                ..
            } => Some(Err(error)),
            _ => None,
        })
        .expect("one typed reply")
}

#[test]
fn product_without_isolation_fails_closed_without_mutating_project_or_catalog() {
    let files = Files::new();
    let now = Instant::now();
    let mut app = SynvelisApp::new(BackendReport::available("test", "0".to_owned()));
    seed_two(app.plugin_catalog_mut(), &files, now);
    let mut rt = UiRuntime::new(DataRegistry::new());
    rt.register_service(AppService::new(app)).unwrap();
    let prior_project = call(&mut rt, "syn.project.info", json!({})).unwrap();
    let prior_catalog = call(&mut rt, "syn.plugin.catalog.state", json!({})).unwrap();
    assert_eq!(prior_catalog["entries"].as_array().unwrap().len(), 2);
    assert!(
        !prior_catalog
            .to_string()
            .contains(files.0.to_string_lossy().as_ref())
    );
    assert_eq!(prior_catalog["scanner"], "unavailable");
    for choices in [
        json!([]),
        json!([{"format":"vst3","path":""}]),
        json!([{"format":"vst3","path":"relative"}]),
        json!([{"format":"au","path":files.0.join("unselected")}]),
    ] {
        assert_eq!(
            call(
                &mut rt,
                "syn.plugin.catalog.scan",
                json!({"artifacts":choices})
            )
            .unwrap_err()
            .code,
            codes::INVALID_PARAMS
        );
    }
    let unselected = files.0.join("not-on-disk.vst3");
    assert_eq!(
        call(
            &mut rt,
            "syn.plugin.catalog.scan",
            json!({"artifacts":[{"format":"vst3","path":unselected}]})
        )
        .unwrap_err()
        .code,
        codes::UNAVAILABLE
    );
    assert!(!unselected.exists());
    assert_eq!(
        call(&mut rt, "syn.plugin.catalog.complete", json!({}))
            .unwrap_err()
            .code,
        codes::UNKNOWN_OP
    );
    assert_eq!(
        call(&mut rt, "syn.project.info", json!({})).unwrap(),
        prior_project
    );
    assert_eq!(
        call(&mut rt, "syn.plugin.catalog.state", json!({})).unwrap(),
        prior_catalog
    );
}

#[test]
fn product_state_poll_reports_elapsed_pending_without_expiring_finished_rows() {
    let files = Files::new();
    let started = Instant::now().checked_sub(WINDOW * 2).unwrap();
    for (age, pending) in [(Duration::ZERO, "pending"), (WINDOW * 2, "timed-out")] {
        let mut app = SynvelisApp::new(BackendReport::available("test", "0".to_owned()));
        let catalog = app.plugin_catalog_mut();
        let confirmed = seed_two(catalog, &files, started);
        let batch_start = Instant::now().checked_sub(age).unwrap();
        let selected = vec![
            files.artifact(VST3, "ready"),
            files.artifact(CLAP, "silent"),
            files.artifact(VST3, "failed"),
        ];
        let deadline = if age.is_zero() {
            batch_start + Duration::from_secs(60)
        } else {
            batch_start + WINDOW
        };
        let tickets = catalog
            .begin(selected, &adapters(), batch_start, deadline)
            .unwrap();
        catalog
            .complete(&tickets[0], verified(&tickets[0], &["ready"]), batch_start)
            .unwrap();
        catalog
            .complete(&tickets[2], ScanObservation::Rejected, batch_start)
            .unwrap();

        let mut rt = UiRuntime::new(DataRegistry::new());
        rt.register_service(AppService::new(app)).unwrap();
        let project = call(&mut rt, "syn.project.info", json!({})).unwrap();
        let state = call(&mut rt, "syn.plugin.catalog.state", json!({})).unwrap();
        let rows = &state["candidate"]["results"];
        assert_eq!(rows[0]["result"]["state"], "verified");
        assert_eq!(rows[1]["result"]["state"], pending);
        assert_eq!(rows[2]["result"]["state"], "rejected");
        assert_eq!(state["confirmed_generation"], confirmed);
        assert_eq!(state["entries"][0]["class"]["id"], "old-vst3");
        assert_eq!(state["entries"][1]["class"]["id"], "old-clap");
        assert_eq!(state["scanner"], "unavailable");
        assert_eq!(
            call(&mut rt, "syn.project.info", json!({})).unwrap(),
            project
        );
    }
}

fn plugins_tab_index(host: &ruviform_ui::view::ViewHost) -> usize {
    use ruviform_ui::view::{ComponentKey, ComponentSpec};
    let key = |s: &str| ComponentKey(s.to_owned());
    let ComponentSpec::Panel(root) = &host.spec().unwrap().root else {
        panic!("main screen panel")
    };
    let ComponentSpec::Tabs(tabs) = root
        .children
        .iter()
        .find(|child| child.key() == &key("screen.tabs"))
        .unwrap()
    else {
        panic!("tab strip")
    };
    tabs.tabs
        .iter()
        .position(|tab| tab.key == key("tab.plugins"))
        .unwrap()
}

#[test]
fn mounted_plugins_tab_keeps_confirmed_and_candidate_metadata_separate_on_update() {
    use ruviform_ui::view::{CellValue, ComponentKey, ViewHost};
    use synvelis_app::{main_screen_spec, mount_main_view};

    let key = |s: &str| ComponentKey(s.to_owned());
    let cell = |host: &ViewHost, table: &str, row: usize, column: usize| {
        let node = host.a11y_node(&key(table)).expect("mounted table");
        node.children[row + 1].children[column].value.clone()
    };
    let text = |s: &str| Some(CellValue::Text(s.to_owned()));
    let files = Files::new();
    let now = Instant::now();
    let mut app = SynvelisApp::new(BackendReport::available("test", "0".to_owned()));
    let state = app.main_screen_cell();
    let mut host = mount_main_view(&app.attach_epoch_allocator(), &state.borrow()).unwrap();
    let original_project = app.project_info();
    let index = plugins_tab_index(&host);
    host.select_tab(host.generation(), &key("screen.tabs"), index)
        .unwrap();
    assert_eq!(
        host.a11y_node(&key("plugins.confirmed.status"))
            .unwrap()
            .value,
        text("No confirmed catalog")
    );

    let first_generation = seed_two(app.plugin_catalog_mut(), &files, now);
    let selected = [
        files.artifact(CLAP, "private-name-a"),
        files.artifact(VST3, "private-name-b"),
    ];
    let fresh = app
        .plugin_catalog_mut()
        .begin(
            selected.to_vec(),
            &adapters(),
            now,
            now + Duration::from_secs(60),
        )
        .unwrap();
    app.plugin_catalog_mut()
        .complete(&fresh[1], verified(&fresh[1], &["only-a-candidate"]), now)
        .unwrap();
    app.ui_pump();
    host.update(main_screen_spec(&state.borrow()), host.generation())
        .unwrap();
    assert_eq!(cell(&host, "plugins.candidate", 0, 2), text("pending"));
    assert_eq!(cell(&host, "plugins.candidate", 1, 2), text("verified"));
    assert_eq!(cell(&host, "plugins.confirmed", 0, 1), text("old-vst3"));
    assert_eq!(cell(&host, "plugins.confirmed", 1, 1), text("old-clap"));
    assert_eq!(
        app.plugin_catalog().confirmed_generation(),
        Some(first_generation)
    );

    let start = Instant::now().checked_sub(WINDOW * 2).unwrap();
    let expired = begin(app.plugin_catalog_mut(), selected.to_vec(), start);
    app.plugin_catalog_mut()
        .complete(
            &expired[1],
            verified(&expired[1], &["only-a-candidate"]),
            start,
        )
        .unwrap();
    app.ui_pump();
    host.update(main_screen_spec(&state.borrow()), host.generation())
        .unwrap();
    assert_eq!(cell(&host, "plugins.candidate", 0, 2), text("timed-out"));
    assert_eq!(cell(&host, "plugins.candidate", 1, 2), text("verified"));
    let node = host.a11y_node(&key("plugins.candidate")).unwrap();
    let shown = serde_json::to_string(&node).unwrap();
    assert!(!shown.contains("private-name"));
    assert!(!shown.contains(files.0.to_str().unwrap()));
    assert_eq!(
        app.plugin_catalog().status(&expired[0]),
        Some(&ScanStatus::Pending)
    );
    assert!(
        host.select_row(host.generation(), &key("plugins.candidate"), 0)
            .is_err()
    );

    app.plugin_catalog_mut()
        .cancel(expired[0].generation())
        .unwrap();
    app.ui_pump();
    host.update(main_screen_spec(&state.borrow()), host.generation())
        .unwrap();
    assert_eq!(app.project_info(), original_project);
    assert_eq!(cell(&host, "plugins.candidate", 1, 2), text("cancelled"));
    assert_eq!(cell(&host, "plugins.confirmed", 0, 1), text("old-vst3"));
}

#[test]
fn mounted_plugins_tab_bounds_large_catalogs_without_claiming_all_rows_were_shown() {
    use ruviform_ui::view::{CellValue, ComponentKey};
    use synvelis_app::mount_main_view;

    let files = Files::new();
    let mut app = SynvelisApp::new(BackendReport::available("test", "0".to_owned()));
    let now = Instant::now();
    let catalog = app.plugin_catalog_mut();
    let ticket = begin(
        catalog,
        vec![files.artifact(CLAP, "large-private.dll")],
        now,
    )
    .remove(0);
    let ids = (0..18).map(|n| format!("class-{n}")).collect::<Vec<_>>();
    let borrowed = ids.iter().map(String::as_str).collect::<Vec<_>>();
    catalog
        .complete(&ticket, verified(&ticket, &borrowed), now)
        .unwrap();
    catalog.confirm(ticket.generation()).unwrap();

    let state = app.main_screen_cell();
    let host = mount_main_view(&app.attach_epoch_allocator(), &state.borrow()).unwrap();
    let label = host
        .a11y_node(&ComponentKey("plugins.confirmed.status".to_owned()))
        .unwrap();
    assert_eq!(
        label.value,
        Some(CellValue::Text(
            "Confirmed catalog 1: showing 16 of 18 classes".to_owned()
        ))
    );
    let table = host
        .a11y_node(&ComponentKey("plugins.confirmed".to_owned()))
        .unwrap();
    assert_eq!(
        table.children.len(),
        17,
        "header and sixteen visible classes"
    );
    assert_eq!(
        table.children[16].children[1].value,
        Some(CellValue::Text("class-15".to_owned()))
    );
    assert_eq!(
        app.plugin_catalog().entries().len(),
        18,
        "display cap must not trim the catalog"
    );
}
