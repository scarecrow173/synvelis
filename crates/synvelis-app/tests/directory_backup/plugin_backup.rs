//! A plugin locator is opaque. Only the pinned bytes in this bundle can
//! travel with a same-ID backup, even when the original is offline.
use std::fs;

use synvelis_project::{
    ContentDigest, DirectoryBundleStore, ProcessorId,
    plugin_state::{
        PLUGIN_STATE_SCHEMA_VERSION, PluginExternalAssetKind, PluginExternalAssetPin,
        PluginExternalAssetPinEvidence, PluginExternalAssetRef, PluginStateBinding,
        PluginStateExternalDependencyEvidence, PluginStateManifest, PluginStateOutcome,
        PluginStateRecord, PluginStateStore, StateCaptureQuality, digest_hex,
        parse_plugin_state_manifest,
    },
};

use super::{
    Fixture,
    common::tim04_plugin_state::{DESCRIPTOR, STATE_BYTES, insert_processor},
    files, make_app, rename,
};

#[path = "save_as/plugin.rs"]
mod save_as;

const PRESET: &[u8] = b"synthetic preset dependency";
const SAMPLE: &[u8] = b"synthetic sample dependency";

fn pin(
    processor: ProcessorId,
    kind: PluginExternalAssetKind,
    bytes: &[u8],
) -> PluginExternalAssetPinEvidence {
    PluginExternalAssetPinEvidence {
        reference: PluginExternalAssetRef {
            processor,
            kind,
            locator: "factory/library".into(),
        },
        pin: PluginExternalAssetPin::Pinned {
            digest: ContentDigest::sha256(bytes),
        },
    }
}

fn saved_manifest(f: &Fixture) -> PluginStateManifest {
    let mut service = f.service.borrow_mut();
    let app = service.app_mut();
    let processor = insert_processor(app);
    app.project_save().unwrap();
    rename(app, "live only");
    let controller = app.workspace().session().controller();
    let saved = controller.saved().unwrap();
    PluginStateManifest {
        schema_version: PLUGIN_STATE_SCHEMA_VERSION,
        project_id: controller.live().project_id,
        project_revision: saved.revision.0,
        project_head: Some(saved.head.clone()),
        ordering_key: None,
        entries: vec![PluginStateRecord {
            processor_id: processor,
            binding: Some(PluginStateBinding {
                descriptor: DESCRIPTOR.id.into(),
                version: "0.1.0".into(),
                capability_revision: 0,
                host_runtime_instance: "fixture".into(),
                graph_generation: 1,
            }),
            project_revision: saved.revision.0,
            stored_at: "fixture".into(),
            outcome: PluginStateOutcome::Captured {
                quality: StateCaptureQuality::Coordinated,
                blob_digest: ContentDigest::sha256(STATE_BYTES),
                blob_len: STATE_BYTES.len() as u64,
            },
            external_dependencies: PluginStateExternalDependencyEvidence::Referenced {
                assets: vec![
                    pin(processor, PluginExternalAssetKind::Preset, PRESET),
                    pin(processor, PluginExternalAssetKind::Sample, SAMPLE),
                ],
            },
            detail: None,
        }],
    }
}

fn refuses(f: &mut Fixture, reason: &str) {
    let target = f.root.0.join(reason);
    let before = files(&f.source);
    let params = f.params(&target);
    let error = f.backup(params).unwrap_err();
    let details = error.details.unwrap();
    assert_eq!(details["state"], "incomplete");
    assert_eq!(details["reason"], reason);
    assert_eq!(details["destination_created"], false);
    assert!(!target.exists());
    assert_eq!(files(&f.source), before);
}

#[test]
fn directory_backup_requires_every_pinned_plugin_asset_in_the_source_cas() {
    let mut f = Fixture::new(false);
    let manifest = saved_manifest(&f);
    let bundle = DirectoryBundleStore::open_existing(&f.source).unwrap();
    let mut store = bundle.plugin_state_store().unwrap();
    for bytes in [STATE_BYTES, PRESET] {
        store
            .put_blob(&ContentDigest::sha256(bytes), bytes)
            .unwrap();
    }
    let name = store
        .save_manifest(&serde_json::to_vec(&manifest).unwrap())
        .unwrap();
    refuses(&mut f, "missing-plugin-state-dependency");

    let sample = ContentDigest::sha256(SAMPLE);
    let path = f
        .source
        .join("plugin-state/blobs")
        .join(digest_hex(&sample));
    fs::write(&path, vec![0x5a; SAMPLE.len()]).unwrap();
    refuses(&mut f, "corrupt-plugin-state-dependency");
    fs::remove_file(&path).unwrap();
    store.put_blob(&sample, SAMPLE).unwrap();

    let before = files(&f.source);
    let live = f.service.borrow().app().project_info();
    let target = f.root.0.join("verified");
    let params = f.params(&target);
    let receipt = f.backup(params).unwrap();
    assert_eq!(receipt["state"], "verified");
    assert_eq!(receipt["profile"], "opaque-pinned-saved-directory/1");
    assert_eq!(receipt["switched"], false);
    assert_eq!(files(&target), before);
    assert_eq!(files(&f.source), before);
    assert_eq!(f.service.borrow().app().project_info(), live);

    fs::rename(&f.source, f.root.0.join("offline")).unwrap();
    let mut app = make_app();
    let info = app.project_open(target.to_str().unwrap()).unwrap();
    assert_eq!(info["project_id"], manifest.project_id.to_tagged());
    assert_eq!(info["revision"], manifest.project_revision);
    let reopened = DirectoryBundleStore::open_existing(&target).unwrap();
    let state = reopened.plugin_state_read_view();
    assert_eq!(state.head().unwrap(), Some(name.clone()));
    assert_eq!(
        parse_plugin_state_manifest(&state.read_manifest(&name).unwrap()).unwrap(),
        manifest
    );
    for bytes in [STATE_BYTES, PRESET, SAMPLE] {
        let digest = ContentDigest::sha256(bytes);
        assert_eq!(
            state.read_blob_bounded(&digest, bytes.len()).unwrap(),
            bytes
        );
        let file = format!("plugin-state/blobs/{}", digest_hex(&digest));
        assert_eq!(receipt["files"][file]["sha256"], digest.to_string());
    }
}

#[test]
fn directory_backup_refuses_foreign_duplicate_and_unavailable_plugin_assets() {
    use PluginExternalAssetPin::{Live, Unknown, Unpinned, Unresolvable};

    fn reject(mutate: impl FnOnce(&mut Vec<PluginExternalAssetPinEvidence>), reason: &str) {
        let mut f = Fixture::new(false);
        let mut manifest = saved_manifest(&f);
        let PluginStateExternalDependencyEvidence::Referenced { assets } =
            &mut manifest.entries[0].external_dependencies
        else {
            panic!("fixture must reference both pins")
        };
        mutate(assets);
        let bundle = DirectoryBundleStore::open_existing(&f.source).unwrap();
        let mut store = bundle.plugin_state_store().unwrap();
        for bytes in [STATE_BYTES, PRESET, SAMPLE] {
            store
                .put_blob(&ContentDigest::sha256(bytes), bytes)
                .unwrap();
        }
        store
            .save_manifest(&serde_json::to_vec(&manifest).unwrap())
            .unwrap();
        refuses(&mut f, reason);
    }

    reject(
        |assets| assets[1].pin = Unresolvable,
        "unavailable-plugin-state-dependency",
    );
    for pin in [Unpinned, Live, Unknown] {
        reject(
            |assets| assets[1].pin = pin,
            "unsupported-plugin-state-dependencies",
        );
    }
    reject(
        |assets| assets[1].reference.processor = ProcessorId::new(0x1716),
        "foreign-plugin-state-dependency",
    );
    reject(
        |assets| assets[1].reference = assets[0].reference.clone(),
        "invalid-plugin-state-dependency",
    );
    reject(
        |assets| assets[1].reference.locator.clear(),
        "invalid-plugin-state-dependency",
    );
    reject(Vec::clear, "unsupported-plugin-state-dependencies");
}
