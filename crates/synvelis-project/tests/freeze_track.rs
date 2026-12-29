//! Project selection is independent of blob availability. The selected-bundle
//! App test drives the same cut and oracle through actual WAV and engine I/O.
use std::collections::BTreeMap;

use synvelis_project::freeze_wav::FreezeWavFacts;
use synvelis_project::store::InMemoryStore;
use synvelis_project::track_freeze::{
    FreezeCutV1, FreezeInputPin, FrozenTrack, freeze_cut_identity,
};
use synvelis_project::{
    AssetId, Command, ContentDigest, CounterIdGenerator, Error, ParameterTargetId, PluginRef,
    ProcessorBinding, Project, ProjectController, ProjectId, ProjectOp, SourceFrame, SourceId,
    SourceRange, SourceState,
};

#[path = "fixtures/freeze_track.rs"]
mod oracle;

use oracle::apply;

fn register(c: &mut ProjectController, digest: ContentDigest) -> SourceId {
    let asset_id = AssetId::new(c.peek_raw_id());
    apply(
        c,
        ProjectOp::RegisterAsset {
            digest: digest.to_string(),
        },
    );
    let source_id = SourceId::new(c.peek_raw_id());
    apply(
        c,
        ProjectOp::RegisterSource {
            asset_id,
            content_digest: digest.to_string(),
        },
    );
    apply(
        c,
        ProjectOp::SetSourceState {
            source_id,
            state: SourceState::Verified,
        },
    );
    source_id
}

fn fixture() -> (ProjectController, FrozenTrack, ParameterTargetId) {
    let mut c = ProjectController::new(
        Project::new(ProjectId::new(1046), "selection"),
        Box::new(CounterIdGenerator::new(1)),
    );
    // Synthetic media addresses. Only the decoded sample identity is an
    // independent claim about the real output in the App fixture.
    let digest = ContentDigest::sha256(b"original");
    let source = register(&mut c, digest);
    let artifact_digest = ContentDigest::sha256(b"derived");
    let artifact_source = register(&mut c, artifact_digest);
    let (track, fader) = oracle::add_cut(&mut c, source);
    let project = c.live();
    let cut = FreezeCutV1 {
        project: project.project_id,
        track,
        strip: project.routing.strip_of_track(track).unwrap().id,
        main: *project.routing.connections.keys().next().unwrap(),
        revision: c.live_revision(),
        lowering_version: 1,
        block_frames: 64,
    };
    let inputs = BTreeMap::from([(source, FreezeInputPin { digest, frames: 16 })]);
    let output = FreezeWavFacts {
        sample_rate: 48_000,
        channels: 2,
        frames: 66,
        byte_len: 44 + 66 * 8,
        wav_sha256: *artifact_digest.as_bytes(),
        pcm_sha256: oracle::raw_pcm_digest(),
    };
    let (authoring, recipe) = freeze_cut_identity(project, &cut, &output, &inputs).unwrap();
    let binding = FrozenTrack {
        cut,
        authoring,
        recipe,
        inputs,
        artifact_source,
        output,
        artifact_digest,
    };
    let mut selected = project.clone();
    selected.frozen_tracks.insert(track, binding.clone());
    selected.validate_references().unwrap();
    let ids = Box::new(CounterIdGenerator::new(selected.id_watermark));
    (
        ProjectController::new_at_revision(selected, c.live_revision(), ids),
        binding,
        fader,
    )
}

#[test]
fn retained_media_does_not_reselect_a_released_or_superseded_cut() {
    let (mut c, binding, fader) = fixture();
    apply(
        &mut c,
        ProjectOp::SetParameterBase {
            target: fader,
            value: 0.5,
        },
    );
    binding.validate_selected_for(c.live()).unwrap();
    assert!(c.undo().unwrap());
    binding.validate_selected_for(c.live()).unwrap();
    assert!(c.redo().unwrap());
    let mut store = InMemoryStore::new();
    c.save(&mut store).unwrap();
    c.load(&store).unwrap();
    let track = binding.cut.track;
    let saved = &c.live().frozen_tracks[&track];
    assert_eq!(saved, &binding);
    let expected: ContentDigest =
        "sha256:2851433c45228656823aec1edf9483e97580ba1f41dcc1f55836cf0b965862d0"
            .parse()
            .unwrap();
    assert_eq!(saved.output.pcm_sha256, *expected.as_bytes());

    let mut released = c.live().clone();
    released.frozen_tracks.remove(&track);
    released.validate_references().unwrap();
    binding.validate_for(&released).unwrap();
    assert!(binding.validate_selected_for(&released).is_err());

    // Same source, digest, authoring and recipe. Only the selected revision differs.
    let mut later = binding.clone();
    later.cut.revision = c.live_revision();
    assert_ne!(later.cut.revision, binding.cut.revision);
    released.frozen_tracks.insert(track, later.clone());
    released.validate_references().unwrap();
    later.validate_selected_for(&released).unwrap();
    assert!(binding.validate_selected_for(&released).is_err());
}

#[test]
fn selected_cut_still_rejects_unverified_inputs_processor_changes_and_window_edits() {
    let (mut c, binding, _) = fixture();
    let before = c.live().clone();
    let revision = c.live_revision();
    for version in ["1", "2"] {
        let op = ProjectOp::InsertProcessor {
            strip_id: binding.cut.strip,
            index: 0,
            name: "fx".into(),
            binding: ProcessorBinding::Resolved(PluginRef {
                descriptor: "vst3:fixture".into(),
                version: version.into(),
                capability_revision: 1,
            }),
            sidechain_input: true,
        };
        assert!(matches!(
            c.apply(Command {
                expected_revision: revision,
                op
            }),
            Err(Error::Validation(_))
        ));
        assert_eq!(c.live_revision(), revision);
        assert_eq!(c.live(), &before);
    }
    let mut changed = before.clone();
    let source = *binding.inputs.keys().next().unwrap();
    changed.sources.get_mut(&source).unwrap().state = SourceState::Imported;
    assert!(binding.validate_selected_for(&changed).is_err());

    let mut short = binding.output;
    short.frames -= 1;
    assert!(freeze_cut_identity(&before, &binding.cut, &short, &binding.inputs).is_err());
    let mut shifted = before;
    let clip = shifted.clips.values_mut().next().unwrap();
    clip.playback.source_region =
        SourceRange::try_new(SourceFrame::new(2).unwrap(), SourceFrame::new(6).unwrap()).unwrap();
    assert!(binding.validate_selected_for(&shifted).is_err());
}
