//! Actual same-ID local directory backup through the product's
//! publication path. The fixture port supplies only synthetic opaque
//! bytes; no plugin instance, ABI or physical endpoint executes.
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

use synvelis_project::{
    CaptureMode, Command, ContentDigest, CounterIdGenerator, PluginRef, ProcessorBinding,
    ProcessorId, Project, ProjectController, ProjectId, ProjectOp, StateQualityPolicy,
    plugin_state::{
        CaptureObservation, PluginStateBinding, PluginStateCapture, PluginStateCaptureError,
        PluginStateExternalDependencyEvidence, PluginStatePort, PluginStateSaveRequest,
        PluginStateSession, PluginStateStore, StateCaptureQuality, digest_hex,
        select_correlated_plugin_state_manifest,
    },
    preset_state::{PluginPresetStateRef, Vst3PresetStateLayout, Vst3PresetStateTarget},
    store::SnapshotEnvelope,
};

use super::{BTreeMap, DirectoryBundleStore, ProjectStore, SavedState, SynvelisApp, backup};

const OLD: &[u8] = b"historical authored opaque bytes";
const NEW: &[u8] = b"current captured opaque bytes";
const EXTRA: &[u8] = b"unreferenced immutable opaque bytes";
static SEQUENCE: AtomicU64 = AtomicU64::new(0);

struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        let parent = synvelis_test_support::test_tmp_dir();
        loop {
            let n = SEQUENCE.fetch_add(1, Ordering::Relaxed);
            let path = parent.join(format!("syn1771-plugin-{}-{n}", std::process::id()));
            match fs::create_dir(&path) {
                Ok(()) => return Self(path),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(e) => panic!("reserve fixture: {e}"),
            }
        }
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn apply(controller: &mut ProjectController, op: ProjectOp) {
    controller
        .apply(Command {
            expected_revision: controller.live_revision(),
            op,
        })
        .unwrap();
}

fn project_fixture(id: ProjectId) -> (ProjectController, Vst3PresetStateTarget) {
    let mut controller = ProjectController::new(
        Project::new(id, "fixture"),
        Box::new(CounterIdGenerator::new(1)),
    );
    apply(
        &mut controller,
        ProjectOp::AddTrack {
            name: "track".into(),
        },
    );
    let track = *controller.live().tracks.keys().next().unwrap();
    apply(
        &mut controller,
        ProjectOp::AddTrackStrip { track_id: track },
    );
    let strip = controller.live().routing.strip_of_track(track).unwrap().id;
    let plugin = PluginRef {
        descriptor: "vst3:opaque-backup-fixture".into(),
        version: "1".into(),
        capability_revision: 7,
    };
    apply(
        &mut controller,
        ProjectOp::InsertProcessor {
            strip_id: strip,
            index: 0,
            name: "fixture".into(),
            binding: ProcessorBinding::Resolved(plugin.clone()),
            sidechain_input: false,
        },
    );
    let (&processor, owner) = controller
        .live()
        .plugin_instances
        .instances
        .iter()
        .next()
        .unwrap();
    let target = Vst3PresetStateTarget {
        project_id: id,
        processor,
        instance: owner.id,
        plugin,
        artifact_digest: ContentDigest::sha256(b"synthetic artifact identity"),
        class_id: [7; 16],
        layout: Vst3PresetStateLayout::Distributed,
    };
    (controller, target)
}

// A test-only port with positive fixture dependency evidence. The real
// PluginStateSession writes the produced manifests, ordering and CAS.
struct FixturePort {
    processor: ProcessorId,
    binding: PluginStateBinding,
    bytes: Vec<u8>,
    dependencies: PluginStateExternalDependencyEvidence,
}
impl PluginStatePort for FixturePort {
    fn describe(&self, processor: ProcessorId) -> Option<PluginStateBinding> {
        (processor == self.processor).then(|| self.binding.clone())
    }

    fn capture(
        &mut self,
        processor: ProcessorId,
        _: CaptureMode,
    ) -> std::result::Result<PluginStateCapture, PluginStateCaptureError> {
        assert_eq!(processor, self.processor);
        Ok(PluginStateCapture {
            blob: self.bytes.clone(),
            achieved: StateCaptureQuality::Quiescent,
            observation: CaptureObservation {
                processing: false,
                stable_boundary: true,
            },
            external_dependencies: self.dependencies.clone(),
            detail: None,
        })
    }

    fn restore(
        &mut self,
        _: ProcessorId,
        _: &[u8],
    ) -> std::result::Result<(), PluginStateCaptureError> {
        panic!("opaque backup must never call a plugin restore port");
    }
}

fn capture(
    bundle: &DirectoryBundleStore,
    project: &Project,
    saved: &SavedState,
    bytes: &[u8],
    dependencies: PluginStateExternalDependencyEvidence,
    timestamp: &str,
) -> String {
    assert_eq!(project.routing.processors.len(), 1);
    let (&processor, model) = project.routing.processors.iter().next().unwrap();
    let ProcessorBinding::Resolved(plugin) = &model.binding else {
        panic!("fixture binding")
    };
    let port = FixturePort {
        processor,
        binding: PluginStateBinding {
            descriptor: plugin.descriptor.clone(),
            version: plugin.version.clone(),
            capability_revision: plugin.capability_revision,
            host_runtime_instance: format!("fixture-{}", saved.revision.0),
            graph_generation: 1,
        },
        bytes: bytes.to_vec(),
        dependencies,
    };
    let mut session = PluginStateSession::new(port, bundle.plugin_state_store().unwrap());
    session
        .save(&PluginStateSaveRequest {
            project,
            project_revision: saved.revision.0,
            project_head: Some(saved.head.clone()),
            mode: CaptureMode::Quiescent,
            policy: StateQualityPolicy::Standard,
            stored_at: timestamp.into(),
        })
        .unwrap()
        .manifest_name
        .unwrap()
}

struct Fixture {
    source: PathBuf,
    controller: ProjectController,
    first: SavedState,
    first_project: Project,
    current: SavedState,
    old_state: PluginPresetStateRef,
    first_manifest: String,
    current_manifest: String,
    id: ProjectId,
}

impl Fixture {
    fn new(root: &Path, label: &str) -> Self {
        let id = ProjectId::new(0x1771);
        let source = root.join(label);
        let mut bundle = DirectoryBundleStore::create(&source).unwrap();
        let (controller, target) = project_fixture(id);
        let processor = target.processor;
        // The domain accepts a verified immutable authored reference in its
        // saved Project model. We are not asserting a preset Apply or ABI.
        let old_state = PluginPresetStateRef::stage(
            &mut bundle.plugin_state_store().unwrap(),
            target.clone(),
            OLD,
        )
        .unwrap();
        let mut with_state = controller.live().clone();
        with_state
            .plugin_instances
            .instances
            .get_mut(&processor)
            .unwrap()
            .authored_state = Some(old_state.clone());
        with_state.validate_references().unwrap();
        let mut controller = ProjectController::new(
            with_state,
            Box::new(CounterIdGenerator::new(controller.snapshot_id_watermark())),
        );
        let first = controller.save(&mut bundle).unwrap();
        let first_project = controller.live().clone();
        let first_manifest = capture(
            &bundle,
            &first_project,
            &first,
            OLD,
            PluginStateExternalDependencyEvidence::SelfContained,
            "historical",
        );

        // A genuine authored rebind creates a new stable instance and
        // leaves the prior authored CAS reachable in the Saved history.
        let mut new_plugin = target.plugin;
        new_plugin.version = "2".into();
        apply(
            &mut controller,
            ProjectOp::SetProcessorBinding {
                processor_id: processor,
                binding: ProcessorBinding::Resolved(new_plugin),
            },
        );
        apply(
            &mut controller,
            ProjectOp::SetProjectName {
                name: "saved-current".into(),
            },
        );
        assert!(
            controller.live().plugin_instances.instances[&processor]
                .authored_state
                .is_none()
        );
        let current = controller.save(&mut bundle).unwrap();
        let earlier_current = capture(
            &bundle,
            controller.live(),
            &current,
            NEW,
            PluginStateExternalDependencyEvidence::SelfContained,
            "current-first",
        );
        let current_manifest = capture(
            &bundle,
            controller.live(),
            &current,
            NEW,
            PluginStateExternalDependencyEvidence::SelfContained,
            "current-ordered",
        );
        assert_ne!(earlier_current, current_manifest);
        bundle
            .plugin_state_store()
            .unwrap()
            .put_blob(&ContentDigest::sha256(EXTRA), EXTRA)
            .unwrap();
        apply(
            &mut controller,
            ProjectOp::SetProjectName {
                name: "unsaved".into(),
            },
        );
        Self {
            source,
            controller,
            first,
            first_project,
            current,
            old_state,
            first_manifest,
            current_manifest,
            id,
        }
    }

    fn current_project(&self) -> Project {
        let bundle = DirectoryBundleStore::open_existing(&self.source).unwrap();
        let current: SnapshotEnvelope =
            serde_json::from_slice(&bundle.read_snapshot(&self.current.head).unwrap()).unwrap();
        current.project
    }

    fn blob_path(&self, digest: ContentDigest) -> PathBuf {
        self.source
            .join("plugin-state/blobs")
            .join(digest_hex(&digest))
    }
}

fn files(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    fn walk(root: &Path, at: &Path, out: &mut BTreeMap<PathBuf, Vec<u8>>) {
        for entry in fs::read_dir(at).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(root, &path, out);
            } else {
                out.insert(
                    path.strip_prefix(root).unwrap().into(),
                    fs::read(path).unwrap(),
                );
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, root, &mut out);
    out
}

fn candidates(store: &dyn PluginStateStore) -> Vec<(String, Vec<u8>)> {
    store
        .manifest_names()
        .unwrap()
        .into_iter()
        .map(|name| {
            let bytes = store.read_manifest(&name).unwrap();
            (name, bytes)
        })
        .collect()
}

fn assert_reopened_state(f: &Fixture, target: &Path, expected: &Project) {
    let bundle = DirectoryBundleStore::open_existing(target).unwrap();
    let state = bundle.plugin_state_read_view();
    let candidates = candidates(&state);
    assert_eq!(candidates.len(), 3);
    assert_eq!(
        state.head().unwrap().as_deref(),
        Some(f.current_manifest.as_str())
    );
    for (saved, expected_name, expected_bytes) in [
        (&f.first, &f.first_manifest, OLD),
        (&f.current, &f.current_manifest, NEW),
    ] {
        let selection = select_correlated_plugin_state_manifest(
            &candidates,
            f.id,
            saved.revision.0,
            Some(&saved.head),
        )
        .unwrap();
        assert_eq!(selection.name, *expected_name);
        let digest = ContentDigest::sha256(expected_bytes);
        assert_eq!(
            state
                .read_blob_bounded(&digest, expected_bytes.len())
                .unwrap(),
            expected_bytes
        );
        assert_eq!(selection.manifest.entries.len(), 1);
    }
    let envelope: SnapshotEnvelope =
        serde_json::from_slice(&bundle.read_snapshot(&f.first.head).unwrap()).unwrap();
    let authored = envelope
        .project
        .plugin_instances
        .instances
        .values()
        .next()
        .unwrap()
        .authored_state
        .as_ref()
        .unwrap();
    assert_eq!(authored, &f.old_state);
    assert_eq!(authored.read_verified(&state).unwrap(), OLD);
    assert_eq!(
        state.read_blob(&ContentDigest::sha256(EXTRA)).unwrap(),
        EXTRA
    );

    let mut app = SynvelisApp::new(ruviform_ui::BackendReport::available(
        "opaque-backup",
        "fixture".into(),
    ));
    let info = app.project_open(target.to_str().unwrap()).unwrap();
    assert_eq!(info["project_id"], f.id.to_tagged());
    assert_eq!(info["revision"], f.current.revision.0);
    assert_eq!(info["name"], "saved-current");
    assert_eq!(app.workspace().session().project(), expected);
}

#[test]
fn opaque_backup_keeps_current_and_historical_verified_state() {
    let root = Temp::new();
    let f = Fixture::new(&root.0, "source");
    let original = files(&f.source);
    let live = f.controller.live().clone();
    let revision = f.controller.live_revision();
    let history = f.controller.history_states().cloned().collect::<Vec<_>>();
    let target = root.0.join("copied");
    let receipt = backup(&f.source, &target, f.id, &f.current, &|| false)
        .unwrap_or_else(|error| panic!("{error:?}; synthetic fixture entries: {:?}", original.keys().collect::<Vec<_>>()));
    assert_eq!(receipt["state"], "verified");
    assert_eq!(receipt["profile"], "opaque-saved-directory/1");
    assert_eq!(receipt["switched"], false);
    assert_eq!(receipt["head"], f.current.head);
    assert_eq!(files(&target), original);
    assert_eq!(files(&f.source), original);
    assert_eq!(f.controller.live(), &live);
    assert_eq!(f.controller.live_revision(), revision);
    assert_eq!(
        f.controller.history_states().cloned().collect::<Vec<_>>(),
        history
    );
    // Reopen the independently copied state after the original directory
    // is removed from its initial path. Keep expected Project from Saved.
    let expected = f.current_project();
    fs::rename(&f.source, root.0.join("offline")).unwrap();
    assert_reopened_state(&f, &target, &expected);
    let reopened = DirectoryBundleStore::open_existing(&target).unwrap();
    assert_eq!(
        reopened
            .plugin_state_read_view()
            .read_blob(&f.old_state.digest())
            .unwrap(),
        OLD
    );
}

#[test]
fn repeated_opaque_put_preserves_only_the_owned_blob_fixture() {
    let root = Temp::new();
    let store = DirectoryBundleStore::create(root.0.join("source")).unwrap();
    let mut state = store.plugin_state_store().unwrap();
    let digest = ContentDigest::sha256(OLD);
    state.put_blob(&digest, OLD).unwrap();
    state.put_blob(&digest, OLD).unwrap();
    assert_eq!(state.read_blob(&digest).unwrap(), OLD);
    let names: Vec<_> = fs::read_dir(root.0.join("source/plugin-state/blobs"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(names, vec![digest_hex(&digest)]);
}
