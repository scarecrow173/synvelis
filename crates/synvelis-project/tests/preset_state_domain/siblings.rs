//! A first capture on B can appear after A's Undo image was recorded.
use super::*;
use synvelis_project::controller::{
    PresetHistoryDirection::{Redo, Undo},
    history_provenance::HistoryContentProvenance,
};

#[derive(Clone, Copy)]
enum PriorB {
    Manifest(&'static [u8]),
    Authored(&'static [u8]),
}

// A's prior image can have a correlated save about B before B has
// an authored reference. Only the exact capture on B qualifies B0.
fn after_undo_b(
    store: &mut dyn PluginStateStore,
    prior: PriorB,
) -> (ProjectController, PluginPresetStateRef) {
    let (mut c, a) = fixture();
    let strip_id = c
        .live()
        .routing
        .strip_of_track(*c.live().tracks.keys().next().unwrap())
        .unwrap()
        .id;
    apply(
        &mut c,
        ProjectOp::InsertProcessor {
            strip_id,
            index: 1,
            name: "fx".into(),
            binding: ProcessorBinding::Resolved(a.plugin.clone()),
            sidechain_input: false,
        },
    );
    let (&processor, owner) = c
        .live()
        .plugin_instances
        .instances
        .iter()
        .find(|(id, _)| **id != a.processor)
        .unwrap();
    let b = Vst3PresetStateTarget {
        processor,
        instance: owner.id,
        ..a.clone()
    };
    let old_a = PluginPresetStateRef::stage(store, a.clone(), b"A0").unwrap();
    let old_b = PluginPresetStateRef::stage(store, b.clone(), b"B0").unwrap();
    let mut project = attach(c.live(), old_a.clone());
    if let PriorB::Authored(bytes) = prior {
        project = attach(
            &project,
            PluginPresetStateRef::stage(store, b.clone(), bytes).unwrap(),
        );
    }
    let mut c = ProjectController::new(
        project,
        Box::new(CounterIdGenerator::new(c.snapshot_id_watermark())),
    );
    if let PriorB::Manifest(bytes) = prior {
        let captured = PluginPresetStateRef::stage(store, b.clone(), bytes).unwrap();
        select_saved_capture(&mut c, store, &captured);
    }
    for (old, target, bytes) in [(old_a, a, b"A1"), (old_b.clone(), b, b"B1")] {
        let new = PluginPresetStateRef::stage(store, target, bytes).unwrap();
        let edit =
            PreparedPresetStateChange::prepare(&c, c.live_revision(), old, new, store).unwrap();
        c.commit_prepared_preset_state(edit, store).unwrap();
    }
    let undo = c.prepare_preset_history_step(Undo, store).unwrap().unwrap();
    c.commit_prepared_preset_history(undo, store).unwrap();
    assert!(c.preset_history_pending(Undo) && c.preset_history_pending(Redo));
    (c, old_b)
}

#[test]
fn older_undo_preserves_b_without_claiming_its_enriched_image_was_saved() {
    let mut store = InMemoryPluginStateStore::new();
    let (mut c, b) = after_undo_b(&mut store, PriorB::Manifest(b"B0"));
    let original = c.undo_candidate().unwrap().clone();
    let saved = c.history_content_provenance().next().unwrap().clone();
    assert!(saved.saved_state().is_some());
    assert!(
        original.plugin_instances.instances[&b.target().processor]
            .authored_state
            .is_none()
    );
    let candidate = attach(&original, b);
    let current = c.live().clone();
    let step = c
        .prepare_preset_history_step(Undo, &store)
        .unwrap()
        .unwrap();
    assert_eq!(step.candidate(), &candidate);
    assert_eq!(c.undo_candidate(), Some(&original));
    assert_eq!(c.history_content_provenance().next(), Some(&saved));
    let revision = c.commit_prepared_preset_history(step, &store).unwrap();
    assert_eq!(c.live(), &candidate);
    assert_eq!(
        c.live_content_provenance(),
        &HistoryContentProvenance::unsaved(&candidate, revision)
    );
    let redo = c
        .prepare_preset_history_step(Redo, &store)
        .unwrap()
        .unwrap();
    assert_eq!(redo.candidate(), &current);
    c.commit_prepared_preset_history(redo, &store).unwrap();
    assert_eq!(c.live(), &current);
}

fn assert_corrupt_blob<T>(result: Result<T, synvelis_project::Error>) {
    let Err(synvelis_project::Error::Validation(reason)) = result else {
        panic!("expected a preset CAS validation error");
    };
    assert_eq!(reason, PresetStateBlobError::Integrity.to_string());
}

#[test]
fn retained_blob_corruption_after_preparation_preserves_both_stacks() {
    let root = Scratch::new("retained-sibling");
    let mut store = DirectoryPluginStateStore::create(&root.0).unwrap();
    let (mut c, b) = after_undo_b(&mut store, PriorB::Manifest(b"B0"));
    let lease = c.revision_lease();
    let live = c.live().clone();
    let history: Vec<_> = c.history_states().cloned().collect();
    let provenance: Vec<_> = c.history_content_provenance().cloned().collect();
    let revision = c.live_revision();
    let step = c
        .prepare_preset_history_step(Undo, &store)
        .unwrap()
        .unwrap();
    let blob = blob_path(&root.0, b.digest());
    std::fs::write(&blob, b"XX").unwrap();
    assert_corrupt_blob(c.commit_prepared_preset_history(step, &store));
    assert_corrupt_blob(c.prepare_preset_history_step(Undo, &store));
    assert!(lease.is_live());
    assert_eq!(c.live_revision(), revision);
    assert_eq!(c.live(), &live);
    assert!(c.history_states().eq(&history));
    assert!(c.history_content_provenance().eq(&provenance));
    assert_eq!(std::fs::read(blob).unwrap(), b"XX");
}

#[test]
fn redo_rechecks_the_already_carried_sibling_blob() {
    let root = Scratch::new("retained-redo");
    let mut store = DirectoryPluginStateStore::create(&root.0).unwrap();
    let (mut c, b) = after_undo_b(&mut store, PriorB::Manifest(b"B0"));
    let undo = c
        .prepare_preset_history_step(Undo, &store)
        .unwrap()
        .unwrap();
    c.commit_prepared_preset_history(undo, &store).unwrap();
    let redo = c
        .prepare_preset_history_step(Redo, &store)
        .unwrap()
        .unwrap();
    let lease = c.revision_lease();
    std::fs::write(blob_path(&root.0, b.digest()), b"XX").unwrap();
    assert_corrupt_blob(c.commit_prepared_preset_history(redo, &store));
    assert!(lease.is_live());
    assert_corrupt_blob(c.prepare_preset_history_step(Redo, &store));
}

#[test]
fn fresh_apply_rechecks_the_retained_sibling_blob() {
    let root = Scratch::new("retained-apply");
    let mut store = DirectoryPluginStateStore::create(&root.0).unwrap();
    let (mut c, b) = after_undo_b(&mut store, PriorB::Manifest(b"B0"));
    let a = c
        .live()
        .plugin_instances
        .instances
        .iter()
        .find(|(id, _)| **id != b.target().processor)
        .unwrap()
        .1
        .authored_state
        .clone()
        .unwrap();
    let next = PluginPresetStateRef::stage(&mut store, a.target().clone(), b"A2").unwrap();
    let change = |c: &ProjectController| {
        PreparedPresetStateChange::prepare(c, c.live_revision(), a.clone(), next.clone(), &store)
    };
    let edit = change(&c).unwrap();
    let lease = c.revision_lease();
    std::fs::write(blob_path(&root.0, b.digest()), b"XX").unwrap();
    assert_corrupt_blob(c.commit_prepared_preset_state(edit, &store));
    assert!(lease.is_live());
    assert_corrupt_blob(change(&c));
}

#[test]
fn neither_a_conflicting_save_nor_an_authored_sibling_can_be_overwritten() {
    for prior in [
        PriorB::Manifest(b"different B"),
        PriorB::Authored(b"different B"),
    ] {
        let mut store = InMemoryPluginStateStore::new();
        let (c, _) = after_undo_b(&mut store, prior);
        assert!(matches!(
            c.prepare_preset_history_step(Undo, &store),
            Err(synvelis_project::Error::Validation(_))
        ));
        assert!(c.preset_history_pending(Undo) && c.preset_history_pending(Redo));
    }
}
