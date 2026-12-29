//! Domain-only immutable opaque state; no assertion of plugin ABI or
//! runtime state restoration is made by these tests.

use std::collections::BTreeSet;
use std::path::PathBuf;

use synvelis_project::{
    Command, ContentDigest, CounterIdGenerator, PluginRef, ProcessorBinding, ProcessorId, Project,
    ProjectController, ProjectId, ProjectOp, ProjectRevision,
    plugin_state::{DirectoryPluginStateStore, InMemoryPluginStateStore, PluginStateStore},
    preset_state::{
        MAX_PRESET_STATE_BYTES, PluginPresetStateRef, PreparedPresetStateChange,
        PresetStateBlobError, Vst3PresetStateLayout, Vst3PresetStateTarget,
    },
    routing_fingerprint,
    store::{InMemoryStore, ProjectStore, SCHEMA_VERSION, SnapshotEnvelope},
};

struct Scratch(PathBuf);
impl Scratch {
    fn new(label: &str) -> Self {
        let root = synvelis_test_support::test_tmp_dir()
            .join(format!("preset-state-{label}-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        Self(root)
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn apply(c: &mut ProjectController, op: ProjectOp) {
    c.apply(Command {
        expected_revision: c.live_revision(),
        op,
    })
    .unwrap();
}

fn fixture() -> (ProjectController, Vst3PresetStateTarget) {
    let mut c = ProjectController::new(
        Project::new(ProjectId::new(1), "preset owner"),
        Box::new(CounterIdGenerator::new(1)),
    );
    apply(
        &mut c,
        ProjectOp::AddTrack {
            name: "track".into(),
        },
    );
    let track = *c.live().tracks.keys().next().unwrap();
    apply(&mut c, ProjectOp::AddTrackStrip { track_id: track });
    let strip = c.live().routing.strip_of_track(track).unwrap().id;
    let plugin = PluginRef {
        descriptor: "vst3:fixture".into(),
        version: "1".into(),
        capability_revision: 9,
    };
    apply(
        &mut c,
        ProjectOp::InsertProcessor {
            strip_id: strip,
            index: 0,
            name: "fx".into(),
            binding: ProcessorBinding::Resolved(plugin.clone()),
            sidechain_input: false,
        },
    );
    let (&processor, owner) = c.live().plugin_instances.instances.iter().next().unwrap();
    let instance = owner.id;
    let project_id = c.live().project_id;
    (
        c,
        Vst3PresetStateTarget {
            project_id,
            processor,
            instance,
            plugin,
            artifact_digest: ContentDigest::sha256(b"registered artifact"),
            class_id: [7; 16],
            layout: Vst3PresetStateLayout::Distributed,
        },
    )
}

fn attach(project: &Project, state: PluginPresetStateRef) -> Project {
    let processor = state.target().processor;
    let mut next = project.clone();
    next.plugin_instances
        .instances
        .get_mut(&processor)
        .unwrap()
        .authored_state = Some(state);
    next
}

fn blob_path(root: &std::path::Path, digest: ContentDigest) -> PathBuf {
    root.join("blobs")
        .join(digest.to_string().strip_prefix("sha256:").unwrap())
}

fn legacy_fingerprint(project: &Project) -> u64 {
    // Separate old projection oracle. The optional state path must never
    // perturb this exact pre-v26 representation when references are absent.
    let targets: Vec<_> = project
        .control
        .targets
        .values()
        .map(|t| {
            serde_json::json!({
                "id": t.id, "owner": t.owner, "role": t.role, "time_scope": t.time_scope,
                "kind": t.kind, "mapping": t.mapping, "capability": t.capability, "base": t.base,
            })
        })
        .collect();
    let bytes = serde_json::to_vec(&serde_json::json!({
        "routing": project.routing, "targets": targets, "tracks": project.tracks,
        "lanes": project.lanes, "clips": project.clips, "comp": project.comp,
    }))
    .unwrap();
    bytes
        .into_iter()
        .fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3)
        })
}

#[test]
fn pair_stages_verified_cas_and_distinct_state_images_without_commit() {
    let (mut c, target) = fixture();
    let root = Scratch::new("pair");
    let mut store = DirectoryPluginStateStore::create(&root.0).unwrap();
    let mut snapshots = InMemoryStore::new();
    c.save(&mut snapshots).unwrap();
    let old_project = c.live().clone();
    let revision = c.live_revision();
    let history = c.history_states().count();
    let provenance = c.live_content_provenance().clone();
    let before = PluginPresetStateRef::stage(&mut store, target.clone(), b"old opaque").unwrap();
    let after = PluginPresetStateRef::stage(&mut store, target, b"new opaque").unwrap();
    assert_eq!(before.read_verified(&store).unwrap(), b"old opaque");
    assert_eq!(after.read_verified(&store).unwrap(), b"new opaque");
    assert_ne!(before.digest(), after.digest());
    assert_eq!(store.head().unwrap(), None);
    let prepared =
        PreparedPresetStateChange::prepare(&c, revision, before.clone(), after.clone(), &store)
            .unwrap();
    assert_eq!(prepared.next_revision(), ProjectRevision(revision.0 + 1));
    assert_eq!(
        prepared
            .predecessor()
            .plugin_instances
            .preset_state_digests()
            .collect::<Vec<_>>(),
        [before.digest()]
    );
    assert_eq!(
        prepared
            .candidate()
            .plugin_instances
            .preset_state_digests()
            .collect::<Vec<_>>(),
        [after.digest()]
    );
    assert_eq!(
        routing_fingerprint(&old_project).0,
        legacy_fingerprint(&old_project)
    );
    assert_ne!(
        routing_fingerprint(prepared.predecessor()),
        routing_fingerprint(prepared.candidate())
    );
    assert_ne!(
        routing_fingerprint(prepared.predecessor()),
        routing_fingerprint(&old_project)
    );
    prepared.recheck(&c, &store).unwrap();
    assert_eq!(c.live(), &old_project);
    assert_eq!(c.live_revision(), revision);
    assert_eq!(c.history_states().count(), history);
    assert_eq!(c.live_content_provenance(), &provenance);

    // A same-project/same-revision reload is not the writer that prepared.
    let mut foreign = fixture().0;
    foreign.load(&snapshots).unwrap();
    assert_eq!(foreign.live_revision(), revision);
    assert!(prepared.recheck(&foreign, &store).is_err());

    // Same address changed on disk: no recheck or replacement by preparation.
    let path = blob_path(&root.0, after.digest());
    std::fs::write(&path, b"BAD opaque").unwrap();
    assert!(prepared.recheck(&c, &store).is_err());
    assert!(
        PluginPresetStateRef::stage(&mut store, after.target().clone(), b"new opaque").is_err()
    );
    assert_eq!(std::fs::read(path).unwrap(), b"BAD opaque");
    assert_eq!(store.head().unwrap(), None);
    assert_eq!(c.live(), &old_project);
    assert_eq!(c.history_states().count(), history);
    apply(
        &mut c,
        ProjectOp::SetProjectName {
            name: "edit".into(),
        },
    );
    assert!(prepared.recheck(&c, &store).is_err());
}

#[test]
fn current_schema_and_history_keep_valid_refs_but_rebind_retires_them() {
    let (c, target) = fixture();
    let mut blobs = InMemoryPluginStateStore::new();
    let state = PluginPresetStateRef::stage(&mut blobs, target.clone(), b"opaque").unwrap();
    let with_state = attach(c.live(), state.clone());
    with_state.validate_references().unwrap();
    let mut persisted = ProjectController::new(
        with_state,
        Box::new(CounterIdGenerator::new(c.snapshot_id_watermark())),
    );
    let mut store = InMemoryStore::new();
    persisted.save(&mut store).unwrap();
    let mut reopened = fixture().0;
    reopened.load(&store).unwrap();
    assert_eq!(reopened.live(), persisted.live());
    assert_eq!(
        reopened.retained_preset_state_digests(),
        BTreeSet::from([state.digest()])
    );
    assert_eq!(state.read_verified(&blobs).unwrap(), b"opaque");

    let mut replacement = target.plugin;
    replacement.version = "2".into();
    apply(
        &mut reopened,
        ProjectOp::SetProcessorBinding {
            processor_id: target.processor,
            binding: ProcessorBinding::Resolved(replacement),
        },
    );
    assert!(
        reopened.live().plugin_instances.instances[&target.processor]
            .authored_state
            .is_none()
    );
    // Root remains while only the undo image refers to it.
    assert_eq!(
        reopened.retained_preset_state_digests(),
        BTreeSet::from([state.digest()])
    );
    assert!(reopened.undo().unwrap());
    assert_eq!(
        reopened.live().plugin_instances.instances[&target.processor]
            .authored_state
            .as_ref(),
        Some(&state)
    );
    assert!(reopened.redo().unwrap());
    assert!(
        reopened.live().plugin_instances.instances[&target.processor]
            .authored_state
            .is_none()
    );
    assert_eq!(
        reopened.retained_preset_state_digests(),
        BTreeSet::from([state.digest()])
    );
}

#[test]
fn legacy_v25_body_and_hash_preserved_and_future_ref_in_old_envelope_refused() {
    let (c, target) = fixture();
    let original = c.live().clone();
    let raw = serde_json::to_vec(&original).unwrap();
    assert!(
        !String::from_utf8(raw.clone())
            .unwrap()
            .contains("authored_state")
    );
    let envelope = |project: Project| SnapshotEnvelope {
        schema_version: 25,
        project_id: project.project_id,
        revision: c.live_revision(),
        project,
    };
    let mut store = InMemoryStore::new();
    store
        .save(
            "legacy",
            c.live_revision(),
            &serde_json::to_vec(&envelope(original.clone())).unwrap(),
        )
        .unwrap();
    let mut loaded = fixture().0;
    loaded.load(&store).unwrap();
    assert_eq!(serde_json::to_vec(loaded.live()).unwrap(), raw);
    assert_eq!(
        routing_fingerprint(loaded.live()).0,
        legacy_fingerprint(&original)
    );
    assert_eq!(SCHEMA_VERSION, 34);
    let mut blobs = InMemoryPluginStateStore::new();
    let state = PluginPresetStateRef::stage(&mut blobs, target, b"opaque").unwrap();
    let mut forged = InMemoryStore::new();
    forged
        .save(
            "bad",
            c.live_revision(),
            &serde_json::to_vec(&envelope(attach(&original, state))).unwrap(),
        )
        .unwrap();
    let before = loaded.live().clone();
    assert!(loaded.load(&forged).is_err());
    assert_eq!(loaded.live(), &before);
}

#[test]
fn invalid_owner_artifact_and_blob_sizes_fail_before_transaction() {
    let (c, target) = fixture();
    let mut blobs = InMemoryPluginStateStore::new();
    assert_eq!(
        PluginPresetStateRef::stage(&mut blobs, target.clone(), b"").unwrap_err(),
        PresetStateBlobError::InvalidShape
    );
    let big = vec![0; MAX_PRESET_STATE_BYTES + 1];
    assert_eq!(
        PluginPresetStateRef::stage(&mut blobs, target.clone(), &big).unwrap_err(),
        PresetStateBlobError::InvalidShape
    );
    let good = PluginPresetStateRef::stage(&mut blobs, target.clone(), b"same").unwrap();
    let mut wrong_artifact = target.clone();
    wrong_artifact.artifact_digest = ContentDigest::sha256(b"other binary");
    let candidate = PluginPresetStateRef::stage(&mut blobs, wrong_artifact, b"other").unwrap();
    assert!(
        PreparedPresetStateChange::prepare(&c, c.live_revision(), good.clone(), candidate, &blobs)
            .is_err()
    );
    let mut foreign_target = target.clone();
    foreign_target.project_id = ProjectId::new(99);
    let foreign = PluginPresetStateRef::stage(&mut blobs, foreign_target, b"opaque").unwrap();
    assert!(attach(c.live(), foreign).validate_references().is_err());
    let image = attach(c.live(), good);
    let mut forged = serde_json::to_value(image).unwrap();
    forged["plugin_instances"]["instances"][target.processor.to_tagged()]["authored_state"]["target"]
        ["processor"] = serde_json::json!(ProcessorId::new(999).to_tagged());
    let forged: Project = serde_json::from_value(forged).unwrap();
    assert!(forged.validate_references().is_err());
}

#[test]
fn preset_history_commits_once_and_only_moves_through_prepared_adoption() {
    use synvelis_project::controller::PresetHistoryDirection::{Redo, Undo};
    let (mut c, target) = fixture();
    let mut blobs = InMemoryPluginStateStore::new();
    let before = PluginPresetStateRef::stage(&mut blobs, target.clone(), b"exact before").unwrap();
    let after = PluginPresetStateRef::stage(&mut blobs, target, b"exact after").unwrap();
    let mut snapshots = InMemoryStore::new();
    c.save(&mut snapshots).unwrap();
    let original = c.live().clone();
    let revision = c.live_revision();
    let history_before = c.history_states().count();
    let lease = c.revision_lease();
    let state = |c: &ProjectController| -> ContentDigest {
        c.live()
            .plugin_instances
            .preset_state_digests()
            .next()
            .unwrap()
    };
    let prepared =
        PreparedPresetStateChange::prepare(&c, revision, before.clone(), after.clone(), &blobs)
            .unwrap();
    assert_eq!(c.live(), &original);
    assert!(lease.is_live());
    assert_eq!(
        c.commit_prepared_preset_state(prepared, &blobs).unwrap(),
        ProjectRevision(revision.0 + 1)
    );
    assert!(!lease.is_live());
    assert_eq!(c.history_states().count(), history_before + 1);
    assert_eq!(state(&c), after.digest());
    assert!(c.preset_history_pending(Undo));
    assert!(!c.preset_history_pending(Redo));
    assert_eq!(
        c.retained_preset_state_digests(),
        BTreeSet::from([before.digest(), after.digest()])
    );
    assert!(c.live_content_provenance().saved_state().is_none());
    let prior_content = c.history_states().last().unwrap();
    assert_ne!(prior_content, &original);
    assert_eq!(
        prior_content
            .plugin_instances
            .preset_state_digests()
            .collect::<Vec<_>>(),
        [before.digest()]
    );
    assert!(
        c.history_content_provenance()
            .last()
            .unwrap()
            .saved_state()
            .is_none()
    );
    let live = c.live().clone();
    let revision = c.live_revision();
    assert!(c.undo().is_err());
    assert_eq!(c.live(), &live);
    assert_eq!(c.live_revision(), revision);

    let step = c
        .prepare_preset_history_step(Undo, &blobs)
        .unwrap()
        .unwrap();
    assert_eq!(
        step.candidate()
            .plugin_instances
            .preset_state_digests()
            .collect::<Vec<_>>(),
        [before.digest()]
    );
    assert_eq!(
        c.commit_prepared_preset_history(step, &blobs).unwrap(),
        ProjectRevision(revision.0 + 1)
    );
    assert_eq!(state(&c), before.digest());
    assert!(c.preset_history_pending(Redo));
    assert!(c.redo().is_err());
    let step = c
        .prepare_preset_history_step(Redo, &blobs)
        .unwrap()
        .unwrap();
    assert_eq!(
        c.commit_prepared_preset_history(step, &blobs).unwrap(),
        ProjectRevision(revision.0 + 2)
    );
    assert_eq!(state(&c), after.digest());
    assert_eq!(c.history_states().count(), history_before + 1);
    assert!(c.preset_history_pending(Undo));
    c.save(&mut snapshots).unwrap();
    let mut reopened = fixture().0;
    reopened.load(&snapshots).unwrap();
    assert_eq!(state(&reopened), after.digest());
    // Existing project snapshots persist content, not process-local undo stacks.
    assert!(!reopened.preset_history_pending(Undo));
}

#[test]
fn a_consistent_new_pair_cannot_replace_an_authored_artifact_class_or_layout() {
    use synvelis_project::controller::PresetHistoryDirection::{Redo, Undo};
    let (mut c, target) = fixture();
    let mut blobs = InMemoryPluginStateStore::new();
    let before = PluginPresetStateRef::stage(&mut blobs, target.clone(), b"before").unwrap();
    let after = PluginPresetStateRef::stage(&mut blobs, target.clone(), b"after").unwrap();
    let first = PreparedPresetStateChange::prepare(
        &c,
        c.live_revision(),
        before.clone(),
        after.clone(),
        &blobs,
    )
    .unwrap();
    let revision = c.commit_prepared_preset_state(first, &blobs).unwrap();
    let live = c.live().clone();
    let history: Vec<_> = c.history_states().cloned().collect();
    let lease = c.revision_lease();
    for changed in [
        Vst3PresetStateTarget {
            artifact_digest: ContentDigest::sha256(b"different binary"),
            ..target.clone()
        },
        Vst3PresetStateTarget {
            class_id: [8; 16],
            ..target.clone()
        },
        Vst3PresetStateTarget {
            layout: Vst3PresetStateLayout::Single,
            ..target.clone()
        },
    ] {
        let old = PluginPresetStateRef::stage(&mut blobs, changed.clone(), b"after").unwrap();
        let new = PluginPresetStateRef::stage(&mut blobs, changed, b"new").unwrap();
        assert!(PreparedPresetStateChange::prepare(&c, revision, old, new, &blobs).is_err());
        assert_eq!(c.live(), &live);
        assert_eq!(c.live_revision(), revision);
        assert!(lease.is_live());
        assert!(c.history_states().eq(&history));
    }
    // Reuse the same two immutable blobs on a second, unsaved edge. A
    // digest shared with the live image must survive both history stacks.
    let second =
        PreparedPresetStateChange::prepare(&c, revision, after.clone(), before.clone(), &blobs)
            .unwrap();
    c.commit_prepared_preset_state(second, &blobs).unwrap();
    for (direction, expected) in [
        (Undo, &after),
        (Undo, &before),
        (Redo, &after),
        (Redo, &before),
    ] {
        let step = c
            .prepare_preset_history_step(direction, &blobs)
            .unwrap()
            .unwrap();
        let previous = c.live_revision();
        assert_eq!(
            c.commit_prepared_preset_history(step, &blobs).unwrap(),
            ProjectRevision(previous.0 + 1)
        );
        assert_eq!(
            c.live().plugin_instances.instances[&target.processor]
                .authored_state
                .as_ref(),
            Some(expected)
        );
        assert_eq!(
            c.retained_preset_state_digests(),
            BTreeSet::from([before.digest(), after.digest()])
        );
        assert!(c.live_content_provenance().saved_state().is_none());
        assert!(blobs.head().unwrap().is_none());
    }
}

#[test]
fn failed_precommit_cas_and_stale_history_leave_every_live_witness_unchanged() {
    use synvelis_project::controller::PresetHistoryDirection::Undo;
    let (mut c, target) = fixture();
    let root = Scratch::new("preset-history-fail");
    let mut blobs = DirectoryPluginStateStore::create(&root.0).unwrap();
    let before = PluginPresetStateRef::stage(&mut blobs, target.clone(), b"old bytes").unwrap();
    let after = PluginPresetStateRef::stage(&mut blobs, target, b"new bytes").unwrap();
    let prepare = |c: &ProjectController, store: &DirectoryPluginStateStore| {
        PreparedPresetStateChange::prepare(
            c,
            c.live_revision(),
            before.clone(),
            after.clone(),
            store,
        )
        .unwrap()
    };
    let original = c.live().clone();
    let revision = c.live_revision();
    let count = c.history_states().count();
    let lease = c.revision_lease();
    let prepared = prepare(&c, &blobs);
    let path = blob_path(&root.0, after.digest());
    std::fs::write(&path, b"bad bytes").unwrap();
    assert!(c.commit_prepared_preset_state(prepared, &blobs).is_err());
    assert_eq!(c.live(), &original);
    assert_eq!(c.live_revision(), revision);
    assert_eq!(c.history_states().count(), count);
    assert!(lease.is_live());
    std::fs::write(path, b"new bytes").unwrap();
    c.commit_prepared_preset_state(prepare(&c, &blobs), &blobs)
        .unwrap();

    let step = c
        .prepare_preset_history_step(Undo, &blobs)
        .unwrap()
        .unwrap();
    let live = c.live().clone();
    let revision = c.live_revision();
    let lease = c.revision_lease();
    let old_blob = blob_path(&root.0, before.digest());
    std::fs::write(&old_blob, b"bad bytes").unwrap();
    assert!(c.commit_prepared_preset_history(step, &blobs).is_err());
    assert_eq!(c.live(), &live);
    assert_eq!(c.live_revision(), revision);
    assert!(c.preset_history_pending(Undo));
    assert!(lease.is_live());
    std::fs::write(old_blob, b"old bytes").unwrap();
    let step = c
        .prepare_preset_history_step(Undo, &blobs)
        .unwrap()
        .unwrap();
    apply(
        &mut c,
        ProjectOp::SetProjectName {
            name: "new edit".into(),
        },
    );
    let edited = c.live().clone();
    let revision = c.live_revision();
    assert!(c.commit_prepared_preset_history(step, &blobs).is_err());
    assert_eq!(c.live(), &edited);
    assert_eq!(c.live_revision(), revision);
    assert!(!c.preset_history_pending(Undo));
    assert!(c.undo().unwrap());
    assert!(c.preset_history_pending(Undo));
}

#[path = "preset_state_domain/siblings.rs"]
mod siblings;

fn select_saved_capture(
    c: &mut ProjectController,
    blobs: &mut dyn PluginStateStore,
    before: &PluginPresetStateRef,
) {
    use synvelis_project::{
        controller::history_provenance::{
            ManifestCandidate, ManifestCorrelation, ManifestScanEvidence,
            PluginStateProvenanceAnnotation, PluginStateSaveEvidence, ProvenanceAnnotationOutcome,
        },
        plugin_state::{
            PLUGIN_STATE_SCHEMA_VERSION, PluginStateBinding, PluginStateExternalDependencyEvidence,
            PluginStateManifest, PluginStateOutcome, PluginStateRecord, StateCaptureQuality,
        },
    };
    let target = before.target().clone();
    let revision = c.live_revision();
    let saved = c.save(&mut InMemoryStore::new()).unwrap();
    let bytes = serde_json::to_vec(&PluginStateManifest {
        schema_version: PLUGIN_STATE_SCHEMA_VERSION,
        project_id: target.project_id,
        project_revision: revision.0,
        project_head: Some(saved.head.clone()),
        ordering_key: None,
        entries: vec![PluginStateRecord {
            processor_id: target.processor,
            project_revision: revision.0,
            stored_at: "fixture".into(),
            binding: Some(PluginStateBinding {
                descriptor: target.plugin.descriptor,
                version: target.plugin.version,
                capability_revision: target.plugin.capability_revision,
                host_runtime_instance: "fixture".into(),
                graph_generation: 2,
            }),
            outcome: PluginStateOutcome::Captured {
                quality: StateCaptureQuality::Quiescent,
                blob_digest: before.digest(),
                blob_len: before.byte_len(),
            },
            external_dependencies: PluginStateExternalDependencyEvidence::Unknown,
            detail: None,
        }],
    })
    .unwrap();
    let name = blobs.save_manifest(&bytes).unwrap();
    let outcome = c.annotate_plugin_state_provenance(&PluginStateProvenanceAnnotation {
        project_revision: revision,
        project_head: saved.head,
        outcome: PluginStateSaveEvidence::Published {
            manifest_name: Some(name.clone()),
            manifest_digest: Some(ContentDigest::sha256(&bytes)),
        },
        scan: ManifestScanEvidence::Complete {
            candidates: vec![ManifestCandidate { name, bytes }],
        },
    });
    assert_eq!(outcome, ProvenanceAnnotationOutcome::Applied);
    assert!(matches!(
        c.live_content_provenance().manifest_correlation(),
        ManifestCorrelation::Selected { .. }
    ));
}

#[test]
fn correlated_save_after_preparation_vetoes_both_commits_without_a_revision_change() {
    use synvelis_project::controller::PresetHistoryDirection::Undo;
    let (mut c, target) = fixture();
    let mut blobs = InMemoryPluginStateStore::new();
    let before = PluginPresetStateRef::stage(&mut blobs, target.clone(), b"before").unwrap();
    let after = PluginPresetStateRef::stage(&mut blobs, target.clone(), b"after").unwrap();
    let first = PreparedPresetStateChange::prepare(
        &c,
        c.live_revision(),
        before.clone(),
        after.clone(),
        &blobs,
    )
    .unwrap();
    let revision = c.commit_prepared_preset_state(first, &blobs).unwrap();
    let step = c
        .prepare_preset_history_step(Undo, &blobs)
        .unwrap()
        .unwrap();
    let change =
        PreparedPresetStateChange::prepare(&c, revision, after.clone(), before.clone(), &blobs)
            .unwrap();
    let lease = c.revision_lease();
    let live = c.live().clone();
    let history: Vec<_> = c.history_states().cloned().collect();
    select_saved_capture(&mut c, &mut blobs, &before);
    assert!(c.commit_prepared_preset_state(change, &blobs).is_err());
    assert!(c.commit_prepared_preset_history(step, &blobs).is_err());
    assert!(c.prepare_preset_history_step(Undo, &blobs).is_err());
    assert!(PreparedPresetStateChange::prepare(&c, revision, after, before, &blobs).is_err());
    assert!(lease.is_live());
    assert_eq!(c.live(), &live);
    assert_eq!(c.live_revision(), revision);
    assert!(c.history_states().eq(&history));
}
