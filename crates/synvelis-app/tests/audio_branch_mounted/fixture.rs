//! Sealed real synthetic PCM, two distinct placements and one candidate.
use super::*;
use std::{collections::BTreeMap, fs};

use ruviform_ui::view::{ButtonSpec, ComponentSpec, TableSpec};
use synvelis_app::{MainScreenState, SessionEngineConfig, SessionRoutingEngine};
use synvelis_player::{
    EngineConfig, PumpPolicy,
    fixture::{fixture_sample_f32, wav_pcm16},
};
use synvelis_project::{
    ClipId, Project, ProjectRevision, SourceState,
    snapshot::{SnapshotCancel, SnapshotResolver},
    variant::{
        AudioClipAdapter, BranchEditIntent, DirectoryBranchContentStore, VariantScope, add_branch,
        edit_branch, fork_variant_set,
    },
};
use synvelis_workspace::variant_diff::BranchPin;

use super::pcm_fixture::{Scratch, add_clip, add_track, register_audio, verify_graph_wav};

pub(super) struct Fixture {
    pub(super) app: SynvelisApp,
    pub(super) _root: Scratch,
    pub(super) bundle: PathBuf,
    pub(super) clip: ClipId,
    pub(super) foreign_clip: ClipId,
    pub(super) adopted: BranchPin,
    pub(super) candidate: BranchPin,
    pub(super) engine: SessionRoutingEngine,
    pub(super) initial_revision: ProjectRevision,
    pub(super) project: Project,
}

const ENGINE: EngineConfig = EngineConfig {
    sample_rate: 48_000,
    channels: 2,
    block_frames: 64,
};

fn engine(media: PathBuf) -> SessionRoutingEngine {
    SessionRoutingEngine::new(SessionEngineConfig {
        media_root: media,
        engine: ENGINE,
        prefetch: ruviform_media_reader::PrefetchConfig {
            channels: 2,
            sample_rate: 48_000,
            block_frames: 64,
            block_count: 8,
        },
        budget: synvelis_project::BuildBudget {
            max_nodes: 4096,
            max_connections: 16384,
            max_frames: 64,
        },
        mode: synvelis_project::BuildMode::Realtime,
        runtime_instance: synvelis_project::RuntimeInstanceId(1),
        device_clock_epoch: synvelis_project::RuntimeClockEpochRef(1),
        engine_config_generation: 1,
    })
}

fn oracle() -> Vec<Vec<f32>> {
    (0..2)
        .map(|channel| {
            (0..128)
                .map(|frame| {
                    if frame < 50 {
                        0.5 * fixture_sample_f32(channel, frame)
                    } else if (50..100).contains(&frame) {
                        0.5 * fixture_sample_f32(channel, 200 + frame - 50)
                    } else {
                        0.0
                    }
                })
                .collect()
        })
        .collect()
}

pub(super) fn assert_pcm(actual: &SessionRoutingEngine) {
    actual.with_probe_bridge(|bridge| bridge.engine_mut().seek(0));
    let planes = actual.run(2, PumpPolicy::Every(1)).unwrap().pcm;
    let expected = oracle();
    assert_eq!(planes.len(), expected.len());
    for (got, want) in planes.iter().zip(expected) {
        assert_eq!(got.len(), want.len());
        for (a, b) in got.iter().zip(want) {
            assert_eq!(a.to_bits(), b.to_bits());
        }
    }
}

pub(super) fn fixture(name: &str) -> Fixture {
    let root = Scratch(synvelis_test_support::test_tmp_dir().join(format!(
        "sv1899-{name}-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    )));
    let bundle = root.0.join("project");
    let mut app = SynvelisApp::new_with_local_bundle_imports(BackendReport::available(
        "test",
        "headless".into(),
    ));
    app.project_new(bundle.to_str().unwrap(), Some(name))
        .unwrap();
    let media = bundle.join("media");
    let (source, _original) = register_audio(&mut app, &media, &wav_pcm16(2, 48_000, 512));
    apply_op(
        &mut app,
        ProjectOp::SetSourceState {
            source_id: source,
            state: SourceState::Committed,
        },
    );
    let (_, lane) = add_track(&mut app, "Compare this clip");
    let (_, foreign_lane) = add_track(&mut app, "Other clip");
    let clip = add_clip(&mut app, lane, source, 0, 0);
    let foreign_clip = add_clip(&mut app, foreign_lane, source, 2, 200);
    let mut store = DirectoryBranchContentStore::new(bundle.join("branch-content"));
    let controller = app.workspace_mut().session_mut().controller_mut();
    let adapter = AudioClipAdapter::new();
    let fork = fork_variant_set(
        controller,
        &adapter,
        &mut store,
        &SnapshotResolver::new(),
        VariantScope::AudioClip { clip },
        &SnapshotCancel::new(),
    )
    .unwrap();
    let candidate = controller.live().variant_sets[&fork.variant_set].branches[&fork.candidate]
        .content
        .revision();
    edit_branch(
        controller,
        &adapter,
        &mut store,
        &BranchEditIntent {
            variant_set: fork.variant_set,
            branch: fork.candidate,
            expected_branch_revision: candidate,
            op: ProjectOp::SetClipMuted {
                clip_id: clip,
                muted: true,
            },
        },
    )
    .unwrap();
    let set = &controller.live().variant_sets[&fork.variant_set];
    let pin = |branch| BranchPin {
        branch,
        revision: set.branches[&branch].content.revision(),
    };
    let adopted = pin(fork.adopted);
    let candidate = pin(fork.candidate);
    let actual = engine(media.clone());
    app.attach_routing_engine(actual.clone());
    apply_op(
        &mut app,
        ProjectOp::SetProjectName {
            name: "sealed audio branches".into(),
        },
    );
    app.project_save().unwrap();
    let session = app.workspace().session();
    let initial_revision = session.revision();
    let project = session.project().clone();
    assert_eq!(
        actual.source_map().unwrap().project_revision,
        initial_revision
    );
    assert_pcm(&actual);
    verify_graph_wav(
        session.controller(),
        &media,
        root.0.join("baseline.wav"),
        100,
        oracle(),
        2,
    );
    Fixture {
        app,
        _root: root,
        bundle,
        clip,
        foreign_clip,
        adopted,
        candidate,
        engine: actual,
        initial_revision,
        project,
    }
}

pub(super) fn inventory(bundle: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    fn walk(root: &Path, folder: &Path, files: &mut BTreeMap<PathBuf, Vec<u8>>) {
        for entry in fs::read_dir(folder).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            if entry.file_type().unwrap().is_dir() {
                walk(root, &path, files);
            } else {
                assert!(entry.file_type().unwrap().is_file());
                files.insert(
                    path.strip_prefix(root).unwrap().to_owned(),
                    fs::read(path).unwrap(),
                );
            }
        }
    }
    let mut files = BTreeMap::new();
    walk(bundle, bundle, &mut files);
    files
}

pub(super) fn label(state: &MainScreenState, id: &str) -> Option<String> {
    fn find(node: &ComponentSpec, id: &str) -> Option<String> {
        match node {
            ComponentSpec::Label(label) if label.key.0 == id => Some(label.text.clone()),
            ComponentSpec::Panel(panel) => panel.children.iter().find_map(|child| find(child, id)),
            _ => None,
        }
    }
    find(state.audio_branches.as_deref()?, id)
}

pub(super) fn button(state: &MainScreenState, id: &str) -> Option<ButtonSpec> {
    let ComponentSpec::Panel(panel) = state.audio_branches.as_deref()? else {
        return None;
    };
    panel.children.iter().find_map(|child| match child {
        ComponentSpec::Button(button) if button.key.0 == id => Some(button.clone()),
        _ => None,
    })
}

pub(super) fn first_change(state: &MainScreenState) -> Option<TableSpec> {
    let ComponentSpec::Panel(panel) = state.audio_branches.as_deref()? else {
        return None;
    };
    panel.children.iter().find_map(|child| match child {
        ComponentSpec::Table(table) if table.key.0 == "audio-branches.first-change" => {
            Some(table.clone())
        }
        _ => None,
    })
}

// A second alternative captures the adopted clip unchanged. All authoring
// here happens before mounting, through the existing test fixture only.
pub(super) fn fixture_with_unedited(name: &str) -> (Fixture, BranchPin) {
    let mut f = fixture(name);
    let set = *f.project.variant_sets.keys().next().unwrap();
    let mut store = DirectoryBranchContentStore::new(f.bundle.join("branch-content"));
    let controller = f.app.workspace_mut().session_mut().controller_mut();
    let added = add_branch(
        controller,
        &AudioClipAdapter::new(),
        &mut store,
        &SnapshotResolver::new(),
        set,
        f.adopted.branch,
        &SnapshotCancel::new(),
    )
    .unwrap();
    let unedited = BranchPin {
        branch: added.branch,
        revision: controller.live().variant_sets[&set].branches[&added.branch]
            .content
            .revision(),
    };
    // The existing engine correctly reused its earlier render graph for
    // non-render metadata changes. Build the fixture's new initial
    // engine after all branch authoring (before mounting), as fixture()
    // does, so its observed graph is pinned to the sealed project.
    let actual = engine(f.bundle.join("media"));
    f.app.attach_routing_engine(actual.clone());
    f.engine = actual;
    apply_op(
        &mut f.app,
        ProjectOp::SetProjectName {
            name: "sealed three audio branches".into(),
        },
    );
    f.app.project_save().unwrap();
    let session = f.app.workspace().session();
    f.initial_revision = session.revision();
    f.project = session.project().clone();
    assert_eq!(f.project.variant_sets[&set].branches.len(), 3);
    assert_eq!(
        f.engine.source_map().unwrap().project_revision,
        f.initial_revision
    );
    assert_pcm(&f.engine);
    (f, unedited)
}

pub(super) fn adoption_oracle(edited: bool, mute: bool) -> Vec<Vec<f32>> {
    (0..2)
        .map(|channel| {
            (0..128)
                .map(|frame| {
                    let original = if !edited && frame < 50 {
                        0.5 * fixture_sample_f32(channel, frame)
                    } else if edited && !mute && (100..125).contains(&frame) {
                        0.5 * fixture_sample_f32(channel, 80 + frame - 100)
                    } else {
                        0.0
                    };
                    let foreign = if (50..100).contains(&frame) {
                        0.5 * fixture_sample_f32(channel, 200 + frame - 50)
                    } else {
                        0.0
                    };
                    original + foreign
                })
                .collect()
        })
        .collect()
}

pub(super) fn assert_adoption_pcm(actual: &SessionRoutingEngine, edited: bool, mute: bool) {
    actual.with_probe_bridge(|bridge| bridge.engine_mut().seek(0));
    let got = actual.run(2, PumpPolicy::Every(1)).unwrap().pcm;
    let want = adoption_oracle(edited, mute);
    assert_eq!(got.len(), want.len());
    for (got, want) in got.iter().zip(want) {
        assert_eq!(got.len(), want.len());
        for (a, b) in got.iter().zip(want) {
            assert_eq!(a.to_bits(), b.to_bits());
        }
    }
}

// The existing AudioClip adapter authoring happens before the product
// panel mounts; this fixture is a trim + source-window + move candidate.
pub(super) fn fixture_trim_move(name: &str) -> Fixture {
    fixture_trim_move_with_window(name, 80)
}

pub(super) fn fixture_trim_move_with_window(name: &str, source_start: i64) -> Fixture {
    let mut f = fixture(name);
    let set = *f.project.variant_sets.keys().next().unwrap();
    let mut store = DirectoryBranchContentStore::new(f.bundle.join("branch-content"));
    let controller = f.app.workspace_mut().session_mut().controller_mut();
    for op in [
        ProjectOp::SetClipMuted {
            clip_id: f.clip,
            muted: false,
        },
        ProjectOp::SetClipExtent {
            clip_id: f.clip,
            extent: ClipExtent::Musical(MusicalDuration::new(1).unwrap()),
        },
        ProjectOp::SetClipPlayback {
            clip_id: f.clip,
            playback: ClipPlayback {
                mapping: PlaybackMapping::Natural,
                source_region: SourceRange::try_new(
                    SourceFrame::new(source_start).unwrap(),
                    SourceFrame::new(source_start + 25).unwrap(),
                )
                .unwrap(),
            },
        },
        ProjectOp::MoveClip {
            clip_id: f.clip,
            anchor: TimeAnchor::Musical(MusicalTick::new(4)),
        },
    ] {
        let revision = controller.live().variant_sets[&set].branches[&f.candidate.branch]
            .content
            .revision();
        edit_branch(
            controller,
            &AudioClipAdapter::new(),
            &mut store,
            &BranchEditIntent {
                variant_set: set,
                branch: f.candidate.branch,
                expected_branch_revision: revision,
                op,
            },
        )
        .unwrap();
    }
    f.candidate.revision = controller.live().variant_sets[&set].branches[&f.candidate.branch]
        .content
        .revision();
    let actual = engine(f.bundle.join("media"));
    f.app.attach_routing_engine(actual.clone());
    f.engine = actual;
    apply_op(
        &mut f.app,
        ProjectOp::SetProjectName {
            name: "sealed trim move candidate".into(),
        },
    );
    f.app.project_save().unwrap();
    f.initial_revision = f.app.workspace().session().revision();
    f.project = f.app.workspace().session().project().clone();
    assert_pcm(&f.engine);
    f
}

pub(super) fn consequence(state: &MainScreenState) -> Option<TableSpec> {
    let ComponentSpec::Panel(panel) = state.audio_branches.as_deref()? else {
        return None;
    };
    panel.children.iter().find_map(|child| match child {
        ComponentSpec::Table(table) if table.key.0 == "audio-branches.adopt-consequence" => {
            Some(table.clone())
        }
        _ => None,
    })
}

pub(super) fn assert_committed_inventory(
    bundle: &Path,
    before: &BTreeMap<PathBuf, Vec<u8>>,
    receipt: &synvelis_project::variant::AdoptReceipt,
    project_id: synvelis_project::ProjectId,
) -> serde_json::Value {
    use synvelis_project::{ContentDigest, variant::RuntimePublishState};
    assert!(matches!(
        &receipt.runtime.state,
        RuntimePublishState::Pending { .. }
    ));
    let path = Path::new(
        receipt
            .runtime
            .detail
            .as_ref()
            .expect("actual journal record path"),
    );
    let relative = path
        .strip_prefix(bundle)
        .expect("journal inside selected bundle");
    assert!(relative.starts_with("runtime-publish"));
    let after = inventory(bundle);
    // The existing gateway journals one immutable Pending request after
    // CAS. No Saved revision or original bytes are modified.
    assert!(!before.contains_key(relative));
    let record: serde_json::Value = serde_json::from_slice(&after[relative]).unwrap();
    assert_eq!(record["project_id"], serde_json::json!(project_id));
    assert_eq!(
        record["variant_set"],
        serde_json::json!(receipt.variant_set)
    );
    assert_eq!(record["branch"], serde_json::json!(receipt.branch));
    assert_eq!(
        record["revision"],
        serde_json::json!(receipt.after_revision)
    );
    assert_eq!(record["state"], "pending");
    assert!(
        record["detail"]
            .as_str()
            .unwrap()
            .contains("runtime activation deferred")
    );
    let key = serde_json::to_vec(&serde_json::json!({
        "project_id": project_id,
        "revision": receipt.after_revision.0,
        "variant_set": receipt.variant_set,
        "branch": receipt.branch,
        "scope_digest": record["scope_digest"],
    }))
    .unwrap();
    let digest = ContentDigest::sha256(&key);
    assert_eq!(
        relative,
        Path::new("runtime-publish")
            .join(format!("{}.json", synvelis_project::digest_hex(&digest)))
    );
    for (path, bytes) in before {
        assert_eq!(
            &after[path],
            bytes,
            "previous bytes unchanged: {}",
            path.display()
        );
    }
    let mut frozen = 0;
    for (path, bytes) in after
        .iter()
        .filter(|(path, _)| !before.contains_key(*path) && path.as_path() != relative)
    {
        // The adoption may freeze the old Live branch into the immutable
        // branch store. No other extra file is justified.
        let digest = ContentDigest::sha256(bytes);
        assert_eq!(
            path,
            &Path::new("branch-content").join(synvelis_project::digest_hex(&digest))
        );
        frozen += 1;
    }
    assert!(frozen <= 1);
    record
}

pub(super) fn foreign_mute_oracle() -> Vec<Vec<f32>> {
    let mut expected = oracle();
    for channel in &mut expected {
        channel[50..100].fill(0.0);
    }
    expected
}

pub(super) fn assert_foreign_muted_pcm(actual: &SessionRoutingEngine) {
    actual.with_probe_bridge(|bridge| bridge.engine_mut().seek(0));
    let planes = actual.run(2, PumpPolicy::Every(1)).unwrap().pcm;
    let expected = foreign_mute_oracle();
    assert_eq!(planes.len(), expected.len());
    for (got, want) in planes.iter().zip(expected) {
        assert_eq!(got.len(), want.len());
        for (a, b) in got.iter().zip(want) {
            assert_eq!(a.to_bits(), b.to_bits());
        }
    }
}

// Candidate authoring may only add correctly content-addressed immutable
// bytes. No prior original, branch payload, Saved or other file changes.
pub(super) fn assert_authoring_inventory(
    bundle: &Path,
    before: &BTreeMap<PathBuf, Vec<u8>>,
) -> BTreeMap<PathBuf, Vec<u8>> {
    let after = inventory(bundle);
    for (path, bytes) in before {
        assert_eq!(
            &after[path],
            bytes,
            "previous bytes unchanged: {}",
            path.display()
        );
    }
    for (path, bytes) in after.iter().filter(|(path, _)| !before.contains_key(*path)) {
        let digest = synvelis_project::ContentDigest::sha256(bytes);
        assert_eq!(
            path,
            &Path::new("branch-content").join(synvelis_project::digest_hex(&digest))
        );
    }
    after
}
