//! Authored controller mapping and Bake coexist on the same target.

use synvelis_project::{
    ControllerCcAddress, ControllerMappingId, ControllerMappingSpec, ControllerSourceId,
    DirectoryBundleStore, ProjectStore, SnapshotEnvelope,
};

use super::*;

fn baked_projection(c: &mut ProjectController, root: &Path) -> ParameterTargetId {
    let source = import_stereo(c, root, 512);
    let lane = lane(c);
    add_clip(c, lane, source, 0, 512);
    let fader = ParameterTargetId::new(MASTER_FADER_RAW);
    let strip = c.live().routing.buses[&c.live().routing.master].strip;
    apply(
        c,
        ProjectOp::SetParameterBase {
            target: fader,
            value: 0.5,
        },
    );
    let pan = ParameterTargetId::new(c.peek_raw_id());
    apply(
        c,
        ProjectOp::AddParameterTarget {
            name: "pan".into(),
            owner: ControlOwner::Strip(strip),
            role: ParameterRole::Pan,
            time_scope: AutomationTimeScope::ProjectMusical,
            kind: ValueKind::Continuous,
            mapping: ParamMapping::Linear,
            capability: None,
            base: 0.25,
        },
    );
    let fader_source = assign_step(c, fader, 0.25);
    let pan_source = assign_step(c, pan, 0.25);
    bake(c, fader, fader_source);
    bake(c, pan, pan_source);
    for (target, assignment) in [(fader, fader_source), (pan, pan_source)] {
        let baked = &c.live().baked_automation[&target];
        assert_eq!(baked.assignment(), assignment);
        assert_eq!(baked.frames().start().value(), 80);
        assert_eq!(baked.frames().end().value(), 155);
    }
    fader
}

fn assert_actual_unchanged(c: &ProjectController, root: &Path, name: &str, before: &[Vec<f32>]) {
    let live = rt_pcm(c, root, 64, 73, 2);
    let offline = wav_pcm(c, root, name, 73, 201, 32);
    assert_pcm(&live, 73, 128);
    assert_pcm(&offline, 73, 128);
    assert_eq!(live, before);
    assert_eq!(offline, before);
}

#[test]
fn legacy_baked_bundle_and_same_target_controller_mapping_roundtrip_without_audio_change() {
    let root = scratch("controller-bake-coexist");
    let bundle = root.join("bundle");
    let mut store = DirectoryBundleStore::create(&bundle).unwrap();
    let mut c = controller();
    let target = baked_projection(&mut c, &bundle);
    let original = c.live().clone();
    let fingerprint = routing_fingerprint(&original);
    let before_pcm = rt_pcm(&c, &bundle, 128, 73, 1);
    assert_pcm(&before_pcm, 73, 128);
    assert_actual_unchanged(&c, &bundle, "legacy-before.wav", &before_pcm);

    // Persist the real legacy v29 projection (no v30 fields/grants).
    // The resolver/migration path must not regenerate or rewrite its
    // historical raw snapshot when a later Mapping becomes authored.
    let old_envelope = SnapshotEnvelope {
        schema_version: 29,
        project_id: original.project_id,
        revision: c.live_revision(),
        project: original.clone(),
    };
    let old_bytes = serde_json::to_vec(&old_envelope).unwrap();
    let old_text = std::str::from_utf8(&old_bytes).unwrap();
    assert!(!old_text.contains("controller_sources"));
    assert!(!old_text.contains("controller_mappings"));
    let old_head = store
        .save_cas(
            &original.project_id.to_tagged(),
            None,
            old_envelope.revision,
            &old_bytes,
        )
        .unwrap();
    drop(store);

    let mut store = DirectoryBundleStore::open_existing(bundle.clone()).unwrap();
    let mut migrated = controller();
    migrated.load(&store).unwrap();
    assert_eq!(migrated.live(), &original);
    assert_actual_unchanged(&migrated, &bundle, "legacy-reopened.wav", &before_pcm);

    let slot = ControllerSourceId::new(migrated.peek_raw_id());
    apply(
        &mut migrated,
        ProjectOp::AddControllerSource {
            name: "independent logical input".into(),
        },
    );
    let before_mapping = migrated.live().clone();
    let row = ControllerMappingId::new(migrated.peek_raw_id());
    let address = ControllerCcAddress::absolute7(2, 74).unwrap();
    apply(
        &mut migrated,
        ProjectOp::AddControllerMapping {
            spec: ControllerMappingSpec::new(slot, address, target),
        },
    );
    let mapped = migrated.live().clone();
    assert_eq!(mapped.control.controller_mappings[&row].target, target);
    assert_eq!(mapped.control.controller_mappings[&row].source, slot);
    assert_eq!(mapped.control.controller_mappings[&row].cc, address);
    assert_eq!(mapped.baked_automation, original.baked_automation);
    assert_eq!(mapped.control.targets, original.control.targets);
    assert_eq!(mapped.control.sources, original.control.sources);
    assert_eq!(mapped.control.assignments, original.control.assignments);
    assert_eq!(mapped.control.lanes, original.control.lanes);
    assert_eq!(routing_fingerprint(&mapped), fingerprint);
    assert_actual_unchanged(&migrated, &bundle, "mapped.wav", &before_pcm);
    assert!(migrated.undo().unwrap());
    assert_eq!(migrated.live(), &before_mapping);
    assert_actual_unchanged(&migrated, &bundle, "undo-mapping.wav", &before_pcm);
    assert!(migrated.redo().unwrap());
    assert_eq!(migrated.live(), &mapped);
    assert_actual_unchanged(&migrated, &bundle, "redo-mapping.wav", &before_pcm);

    let saved = migrated.save(&mut store).unwrap();
    assert_ne!(saved.head, old_head);
    assert_eq!(store.read_snapshot(&old_head).unwrap(), old_bytes);
    let current: SnapshotEnvelope =
        serde_json::from_slice(&store.read_snapshot(&saved.head).unwrap()).unwrap();
    assert_eq!(current.schema_version, synvelis_project::SCHEMA_VERSION);
    assert_eq!(current.project, mapped);
    drop(store);
    let store = DirectoryBundleStore::open_existing(bundle.clone()).unwrap();
    let mut reopened = controller();
    reopened.load(&store).unwrap();
    assert_eq!(reopened.live(), &mapped);
    assert_eq!(store.read_snapshot(&old_head).unwrap(), old_bytes);
    assert_eq!(routing_fingerprint(reopened.live()), fingerprint);
    assert_actual_unchanged(&reopened, &bundle, "current-reopened.wav", &before_pcm);
    fs::remove_dir_all(root).unwrap();
}
