//! Metadata-only v27 authority tests. The fixture does not claim these
//! synthetic receipt facts describe real WAV bytes; actual PCM/CAS are tested
//! by the producer and selected-bundle product fixtures.

use std::collections::BTreeMap;

use synvelis_project::diff::{
    ComparisonDomain, ComparisonDomains, ComparisonEquality, ComparisonIssue, ComparisonSpec,
    ObjectKind, compare_snapshots,
};
use synvelis_project::freeze_wav::FreezeWavFacts;
use synvelis_project::merge::{MergeBudget, MergeInput, MergeOverall, plan_merge};
use synvelis_project::snapshot::{BlobProbe, BlobRead, SnapshotCancel, SnapshotResolver};
use synvelis_project::store::{InMemoryStore, ProjectStore, SCHEMA_VERSION, SnapshotEnvelope};
use synvelis_project::track_freeze::{
    FreezeCutV1, FreezeInputPin, FrozenTrack, freeze_cut_identity,
};
use synvelis_project::{
    AssetId, ClipExtent, ClipPlacement, ClipPlayback, Command, ContentDigest, CounterIdGenerator,
    MediaDuration, MediaTimeValue, PlaybackMapping, Project, ProjectController, ProjectId,
    ProjectOp, SourceFrame, SourceId, SourceRange, SourceState, TimeAnchor, TrackId,
};

fn apply(controller: &mut ProjectController, op: ProjectOp) {
    controller
        .apply(Command {
            expected_revision: controller.live_revision(),
            op,
        })
        .unwrap();
}

fn source(controller: &mut ProjectController, digest: ContentDigest) -> SourceId {
    let asset: AssetId = AssetId::new(controller.peek_raw_id());
    apply(
        controller,
        ProjectOp::RegisterAsset {
            digest: digest.to_string(),
        },
    );
    let source = SourceId::new(controller.peek_raw_id());
    apply(
        controller,
        ProjectOp::RegisterSource {
            asset_id: asset,
            content_digest: digest.to_string(),
        },
    );
    apply(
        controller,
        ProjectOp::SetSourceState {
            source_id: source,
            state: SourceState::Verified,
        },
    );
    source
}

fn projects() -> (Project, Project, TrackId) {
    let mut c = ProjectController::new(
        Project::new(ProjectId::new(1046), "metadata"),
        Box::new(CounterIdGenerator::new(1)),
    );
    let original_digest = ContentDigest::sha256(b"metadata-only original");
    let original_source = source(&mut c, original_digest);
    let derived_digest = ContentDigest::sha256(b"metadata-only derived");
    let derived_source = source(&mut c, derived_digest);
    apply(
        &mut c,
        ProjectOp::AddTrack {
            name: "source".into(),
        },
    );
    let track = *c.live().tracks.keys().next_back().unwrap();
    if c.live().routing.strip_of_track(track).is_none() {
        apply(&mut c, ProjectOp::AddTrackStrip { track_id: track });
    }
    apply(&mut c, ProjectOp::AddLane { track_id: track });
    let lane = *c.live().tracks[&track].lane_ids.last().unwrap();
    apply(
        &mut c,
        ProjectOp::AddClip {
            lane_id: lane,
            source_id: original_source,
            placement: ClipPlacement {
                anchor: TimeAnchor::Absolute(MediaTimeValue::new(0, 1, 48_000).unwrap()),
                extent: ClipExtent::Absolute(MediaDuration::new(16, 1, 48_000).unwrap()),
            },
            playback: ClipPlayback {
                mapping: PlaybackMapping::Natural,
                source_region: SourceRange::try_new(
                    SourceFrame::new(0).unwrap(),
                    SourceFrame::new(16).unwrap(),
                )
                .unwrap(),
            },
        },
    );
    let unfrozen = c.live().clone();
    let strip = unfrozen.routing.strip_of_track(track).unwrap().id;
    let main = unfrozen
        .routing
        .connections
        .values()
        .find(|link| {
            unfrozen
                .routing
                .strip_of_port(&unfrozen.routing.ports[&link.source])
                == Some(strip)
        })
        .unwrap()
        .id;
    let cut = FreezeCutV1 {
        project: unfrozen.project_id,
        track,
        strip,
        main,
        revision: c.live_revision(),
        lowering_version: 1,
        block_frames: 64,
    };
    let inputs = BTreeMap::from([(
        original_source,
        FreezeInputPin {
            digest: original_digest,
            frames: 32,
        },
    )]);
    let output = FreezeWavFacts {
        sample_rate: 48_000,
        channels: 2,
        frames: 16,
        byte_len: 100,
        wav_sha256: *derived_digest.as_bytes(),
        pcm_sha256: [5; 32],
    };
    let (authoring, recipe) = freeze_cut_identity(&unfrozen, &cut, &output, &inputs).unwrap();
    let mut frozen = unfrozen.clone();
    frozen.frozen_tracks.insert(
        track,
        FrozenTrack {
            cut,
            authoring,
            recipe,
            inputs,
            artifact_source: derived_source,
            output,
            artifact_digest: derived_digest,
        },
    );
    frozen.validate_references().unwrap();
    (unfrozen, frozen, track)
}

fn controller(project: Project) -> ProjectController {
    let watermark = project.id_watermark;
    ProjectController::new(project, Box::new(CounterIdGenerator::new(watermark)))
}

#[test]
fn schema27_preserves_empty_legacy_bytes_and_refuses_a_legacy_binding() {
    let (old, frozen, _) = projects();
    let raw = serde_json::to_vec(&old).unwrap();
    assert!(
        !String::from_utf8(raw.clone())
            .unwrap()
            .contains("frozen_tracks")
    );
    let mut current = controller(old.clone());
    let envelope = |schema_version, project: Project| SnapshotEnvelope {
        schema_version,
        project_id: project.project_id,
        revision: current.live_revision(),
        project,
    };
    let mut store = InMemoryStore::new();
    store
        .save(
            "old",
            current.live_revision(),
            &serde_json::to_vec(&envelope(26, old.clone())).unwrap(),
        )
        .unwrap();
    current.load(&store).unwrap();
    assert_eq!(serde_json::to_vec(current.live()).unwrap(), raw);
    assert_eq!(SCHEMA_VERSION, 27);
    let revision = current.live_revision();
    let mut bad = InMemoryStore::new();
    bad.save(
        "forged",
        revision,
        &serde_json::to_vec(&SnapshotEnvelope {
            schema_version: 26,
            project_id: frozen.project_id,
            revision,
            project: frozen.clone(),
        })
        .unwrap(),
    )
    .unwrap();
    assert!(current.load(&bad).is_err());
    assert_eq!(current.live_revision(), revision);
    assert_eq!(current.live(), &old);
    let mut valid = InMemoryStore::new();
    valid
        .save(
            "v27",
            revision,
            &serde_json::to_vec(&SnapshotEnvelope {
                schema_version: SCHEMA_VERSION,
                project_id: frozen.project_id,
                revision,
                project: frozen.clone(),
            })
            .unwrap(),
        )
        .unwrap();
    current.load(&valid).unwrap();
    assert_eq!(current.live(), &frozen);
}

struct AllPresent;
impl BlobProbe for AllPresent {
    fn probe(&self, _digest: &str) -> BlobRead {
        BlobRead::Present(vec![0])
    }
}

#[test]
fn frozen_binding_change_is_semantic_and_unimplemented_merge_is_not_clean() {
    let (unfrozen, frozen, _) = projects();
    let mut ours = unfrozen.clone();
    ours.name = "unrelated rename".into();
    let snapshots = [unfrozen, ours, frozen].map(|project| {
        let controller = controller(project);
        SnapshotResolver::new()
            .capture_live(
                &controller,
                controller.live_revision(),
                &SnapshotCancel::new(),
                Some(&AllPresent),
            )
            .unwrap()
    });
    let [base, ours, theirs] = &snapshots;
    let result = compare_snapshots(
        base,
        theirs,
        &ComparisonSpec::new(base.identity.clone(), theirs.identity.clone()),
        &SnapshotCancel::new(),
    )
    .unwrap();
    assert_eq!(result.overall, ComparisonEquality::Different);
    assert!(result.changes.iter().any(|change| {
        change.object.kind == ObjectKind::Project
            && change
                .evidence
                .fields
                .iter()
                .any(|field| field.field.starts_with("frozen_tracks"))
    }));
    let plan = plan_merge(&MergeInput {
        base,
        ours,
        theirs,
        domains: ComparisonDomains([ComparisonDomain::Project].into_iter().collect()),
        budget: MergeBudget::default(),
    })
    .unwrap();
    assert_ne!(plan.overall(), MergeOverall::Clean);
    assert!(plan.unresolved().iter().any(|issue| matches!(
        &issue.issue,
        ComparisonIssue::PartialProjection { detail, .. }
            if detail == "frozen-track-merge-needs-typed-field-application"
    )));
}

struct RecordFreeze(FrozenTrack);
impl synvelis_project::Operation for RecordFreeze {
    fn validate(&self, project: &Project) -> Result<(), synvelis_project::Error> {
        self.0.validate_for(project)
    }
    fn apply(
        &self,
        project: &mut Project,
        _ids: &mut dyn synvelis_project::IdGenerator,
    ) -> Result<(), synvelis_project::Error> {
        project
            .frozen_tracks
            .insert(self.0.cut.track, self.0.clone());
        Ok(())
    }
}

// Directory audio/opaque plugin blobs have separate stores. This domain test
// covers the two revision-owned references; the app test exercises real audio.
#[test]
fn v26_preset_reference_survives_v27_freeze_history_and_reopen() {
    use synvelis_project::plugin_state::InMemoryPluginStateStore;
    use synvelis_project::preset_state::{
        PluginPresetStateRef, Vst3PresetStateLayout, Vst3PresetStateTarget,
    };
    use synvelis_project::{PluginRef, ProcessorBinding};

    let (original, frozen, track) = projects();
    let binding = frozen.frozen_tracks[&track].clone();
    let mut c = controller(original);
    apply(
        &mut c,
        ProjectOp::AddTrack {
            name: "separate preset".into(),
        },
    );
    let fx_track = *c.live().tracks.keys().next_back().unwrap();
    assert_ne!(fx_track, track);
    if c.live().routing.strip_of_track(fx_track).is_none() {
        apply(&mut c, ProjectOp::AddTrackStrip { track_id: fx_track });
    }
    let strip = c.live().routing.strip_of_track(fx_track).unwrap().id;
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
    let (&processor, instance) = c.live().plugin_instances.instances.iter().next().unwrap();
    let target = Vst3PresetStateTarget {
        project_id: c.live().project_id,
        processor,
        instance: instance.id,
        plugin,
        artifact_digest: ContentDigest::sha256(b"registered preset artifact"),
        class_id: [7; 16],
        layout: Vst3PresetStateLayout::Distributed,
    };
    let mut blobs = InMemoryPluginStateStore::new();
    let state =
        PluginPresetStateRef::stage(&mut blobs, target, b"immutable opaque preset").unwrap();
    let mut legacy = c.live().clone();
    legacy
        .plugin_instances
        .instances
        .get_mut(&processor)
        .unwrap()
        .authored_state = Some(state.clone());
    legacy.validate_references().unwrap();
    let revision = c.live_revision();
    let mut store = InMemoryStore::new();
    store
        .save(
            "legacy-v26",
            revision,
            &serde_json::to_vec(&SnapshotEnvelope {
                schema_version: 26,
                project_id: legacy.project_id,
                revision,
                project: legacy.clone(),
            })
            .unwrap(),
        )
        .unwrap();
    c.load(&store).unwrap();
    assert_eq!(c.live(), &legacy);
    // Loading advances the controller generation even for unchanged content.
    let reopened_revision = c.live_revision();
    assert!(reopened_revision > revision);
    c.apply(Command {
        expected_revision: reopened_revision,
        op: RecordFreeze(binding.clone()),
    })
    .unwrap();
    c.save(&mut store).unwrap();
    let before = c.live().clone();
    assert!(c.undo().unwrap());
    assert_eq!(c.live(), &legacy);
    assert!(c.redo().unwrap());
    assert_eq!(c.live(), &before);
    c.load(&store).unwrap();
    assert_eq!(c.live(), &before);
    assert_eq!(c.live().frozen_tracks[&track], binding);
    assert_eq!(
        c.retained_preset_state_digests(),
        [state.digest()].into_iter().collect()
    );
    assert_eq!(
        state.read_verified(&blobs).unwrap(),
        b"immutable opaque preset"
    );
}
