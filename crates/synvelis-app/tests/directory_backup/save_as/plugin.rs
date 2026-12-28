use super::super::save_as::wire;
use super::*;
use serde_json::json;
use std::num::NonZeroU64;
use synvelis_project::plugin_state::PluginStateOrderingKey;

const EARLIER: &[u8] = b"superseded opaque bytes";

fn publish(f: &Fixture) -> PluginStateManifest {
    let mut manifest = saved_manifest(f);
    let bundle = DirectoryBundleStore::open_existing(&f.source).unwrap();
    let mut store = bundle.plugin_state_store().unwrap();
    for bytes in [STATE_BYTES, PRESET, SAMPLE, EARLIER] {
        store
            .put_blob(&ContentDigest::sha256(bytes), bytes)
            .unwrap();
    }
    let mut old = manifest.clone();
    old.ordering_key = Some(PluginStateOrderingKey::new(NonZeroU64::MIN));
    old.entries[0].outcome = PluginStateOutcome::Captured {
        quality: StateCaptureQuality::Quiescent,
        blob_digest: ContentDigest::sha256(EARLIER),
        blob_len: EARLIER.len() as u64,
    };
    let earlier = store
        .save_manifest(&serde_json::to_vec(&old).unwrap())
        .unwrap();
    manifest.ordering_key = Some(PluginStateOrderingKey::new(NonZeroU64::new(7).unwrap()));
    store
        .save_manifest(&serde_json::to_vec(&manifest).unwrap())
        .unwrap();
    store.update_head(&earlier).unwrap();
    manifest
}

#[test]
fn save_as_reissues_the_correlated_exact_opaque_manifest_and_copies_only_pinned_bytes() {
    let mut f = Fixture::new(false);
    let mut expected = publish(&f);
    f.service.borrow_mut().app_mut().project_reload().unwrap();
    let before = files(&f.source);
    let dest = f.root.0.join("plugin-fork");
    let scope = wire::request(&mut f.rt, &dest);
    assert!(wire::call(&mut f.rt, "syn.project.save_as.begin", scope.clone()).is_err());
    let job = wire::begin_migration(&mut f.rt, &dest);
    let receipt = wire::wait(&mut f.rt, &f.service, job, "verified-copy");
    assert_eq!(scope, wire::request(&mut f.rt, &dest));
    assert_eq!(receipt["switched"], false);
    assert_eq!(files(&f.source), before);
    assert_ne!(receipt["project_id"], expected.project_id.to_tagged());
    assert_eq!(receipt["saved_revision"], expected.project_revision);
    expected.project_id = serde_json::from_value(receipt["project_id"].clone()).unwrap();
    expected.ordering_key = Some(PluginStateOrderingKey::new(NonZeroU64::MIN));
    wire::call(&mut f.rt, "syn.project.save_as.adopt", json!({"job":job})).unwrap();
    wire::wait(&mut f.rt, &f.service, job, "switched");
    assert_eq!(files(&f.source), before);
    fs::rename(&f.source, f.root.0.join("offline")).unwrap();
    let mut fresh = make_app();
    let info = fresh.project_open(dest.to_str().unwrap()).unwrap();
    assert_eq!(info["project_id"], expected.project_id.to_tagged());
    let store = DirectoryBundleStore::open_existing(&dest)
        .unwrap()
        .plugin_state_read_view();
    let name = store.head().unwrap().unwrap();
    assert_eq!(store.manifest_names().unwrap(), std::slice::from_ref(&name));
    assert_eq!(receipt["plugin_state_manifest"], name);
    assert_eq!(
        parse_plugin_state_manifest(&store.read_manifest(&name).unwrap()).unwrap(),
        expected
    );
    for bytes in [STATE_BYTES, PRESET, SAMPLE] {
        let digest = ContentDigest::sha256(bytes);
        assert_eq!(
            store.read_blob_bounded(&digest, bytes.len()).unwrap(),
            bytes
        );
    }
    assert!(store.read_blob(&ContentDigest::sha256(EARLIER)).is_err());
}

#[test]
fn save_as_never_substitutes_a_saved_manifest_for_an_active_plugin() {
    use crate::common::tim04_plugin_state::{RestoreFaults, TestFactory, compose_and_activate};
    use std::sync::Arc;
    let mut f = Fixture::new(false);
    publish(&f);
    let _engine = compose_and_activate(
        f.service.borrow_mut().app_mut(),
        &f.root.0,
        TestFactory {
            create_count: Arc::default(),
            restored: Arc::default(),
            lifecycle: Arc::default(),
            faults: RestoreFaults::empty(),
        },
    );
    let before = files(&f.source);
    let original = f.service.borrow().app().project_info();
    let dest = f.root.0.join("plugin-fork");
    let mut request = wire::request(&mut f.rt, &dest);
    request["migrate_identity"] = json!(true);
    let refusal = wire::call(&mut f.rt, "syn.project.save_as.begin", request).unwrap_err();
    assert_eq!(refusal.message, "unverified-runtime-plugin-state");
    assert!(!dest.exists());
    assert_eq!(files(&f.source), before);
    assert_eq!(f.service.borrow().app().project_info(), original);
}

#[test]
fn save_as_rejects_stale_opaque_capture_missing_pin_and_late_state_change() {
    let mut f = Fixture::new(false);
    publish(&f);
    let dest = f.root.0.join("plugin-fork");
    let job = wire::begin_migration(&mut f.rt, &dest);
    let stale = wire::wait(&mut f.rt, &f.service, job, "incomplete");
    assert_eq!(stale["reason"], "uncorrelated-live-plugin-state");
    assert!(!dest.exists());
    f.service.borrow_mut().app_mut().project_reload().unwrap();
    let original = f.service.borrow().app().project_info();
    let sample = format!(
        "plugin-state/blobs/{}",
        digest_hex(&ContentDigest::sha256(SAMPLE))
    );
    fs::remove_file(f.source.join(&sample)).unwrap();
    let job = wire::begin_migration(&mut f.rt, &dest);
    let missing = wire::wait(&mut f.rt, &f.service, job, "incomplete");
    assert_eq!(missing["reason"], "missing-plugin-state-dependency");
    assert!(!dest.exists());
    fs::write(f.source.join(&sample), SAMPLE).unwrap();
    let before = files(&f.source);
    let job = wire::begin_migration(&mut f.rt, &dest);
    wire::wait(&mut f.rt, &f.service, job, "verified-copy");
    fs::write(dest.join(&sample), vec![0x77; SAMPLE.len()]).unwrap();
    wire::call(&mut f.rt, "syn.project.save_as.adopt", json!({"job":job})).unwrap();
    let refused = wire::wait(&mut f.rt, &f.service, job, "not-switched");
    assert_eq!(refused["reason"], "destination-content-changed");
    assert_eq!(f.service.borrow().app().project_info(), original);
    assert_eq!(files(&f.source), before);
}
