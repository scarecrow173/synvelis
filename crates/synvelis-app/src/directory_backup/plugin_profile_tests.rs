//! Actual same-ID local directory backup through the product's
//! publication path. The fixture port supplies only synthetic opaque
//! bytes; no plugin instance, ABI or physical endpoint executes.
use std::{
    cell::Cell,
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

use synvelis_project::{
    CaptureMode, Command, ContentDigest, CounterIdGenerator, PluginRef, ProcessorBinding,
    ProcessorId, Project, ProjectController, ProjectId, ProjectOp, StateQualityPolicy,
    plugin_state::{
        CaptureObservation, PluginExternalAssetKind, PluginExternalAssetPin,
        PluginExternalAssetPinEvidence, PluginExternalAssetRef, PluginStateBinding,
        PluginStateCapture, PluginStateCaptureError, PluginStateExternalDependencyEvidence,
        PluginStatePort, PluginStateSaveRequest, PluginStateSession, PluginStateStore,
        StateCaptureQuality, digest_hex, select_correlated_plugin_state_manifest,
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
        let parent = fs::canonicalize(synvelis_test_support::test_tmp_dir()).unwrap();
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
    let receipt = backup(&f.source, &target, f.id, &f.current, &|| false).unwrap_or_else(|error| {
        panic!(
            "{error:?}; synthetic fixture entries: {:?}",
            original.keys().collect::<Vec<_>>()
        )
    });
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

fn refuses(f: &Fixture, target: &Path, reason: &str) {
    let before = files(&f.source);
    let live = f.controller.live().clone();
    let revision = f.controller.live_revision();
    let problem = backup(&f.source, target, f.id, &f.current, &|| false).unwrap_err();
    assert_eq!(problem.reason, reason);
    assert!(!target.join("HEAD").exists());
    assert_eq!(files(&f.source), before);
    assert_eq!(f.controller.live(), &live);
    assert_eq!(f.controller.live_revision(), revision);
}

#[test]
fn opaque_backup_refuses_missing_and_corrupt_historical_blob() {
    let root = Temp::new();
    let f = Fixture::new(&root.0, "source");
    let historical = f.blob_path(f.old_state.digest());
    fs::remove_file(&historical).unwrap();
    refuses(
        &f,
        &root.0.join("missing-historical"),
        "missing-plugin-state-blob",
    );

    // Reinsert the ordinary archived bytes through the actual state store,
    // then compare against a same-length inconsistent archive fixture.
    DirectoryBundleStore::open_existing(&f.source)
        .unwrap()
        .plugin_state_store()
        .unwrap()
        .put_blob(&f.old_state.digest(), OLD)
        .unwrap();
    fs::write(&historical, vec![0x41; OLD.len()]).unwrap();
    refuses(
        &f,
        &root.0.join("corrupt-historical"),
        "content-verification-failed",
    );
    assert_eq!(fs::read(historical).unwrap(), vec![0x41; OLD.len()]);
}

#[test]
fn opaque_backup_refuses_unknown_dependencies_and_wrong_historical_selection() {
    let root = Temp::new();
    let unknown = Fixture::new(&root.0, "unknown");
    let bundle = DirectoryBundleStore::open_existing(&unknown.source).unwrap();
    capture(
        &bundle,
        &unknown.current_project(),
        &unknown.current,
        NEW,
        PluginStateExternalDependencyEvidence::Unknown,
        "later-unknown",
    );
    refuses(
        &unknown,
        &root.0.join("unknown-copy"),
        "unsupported-plugin-state-dependencies",
    );

    // Both state blobs are real, valid content addresses. A newer capture
    // correlated to the historical snapshot with today's bytes still
    // cannot replace the exact authored historical state witnessed there.
    let wrong = Fixture::new(&root.0, "wrong");
    let bundle = DirectoryBundleStore::open_existing(&wrong.source).unwrap();
    capture(
        &bundle,
        &wrong.first_project,
        &wrong.first,
        NEW,
        PluginStateExternalDependencyEvidence::SelfContained,
        "historical-wrong-capture",
    );
    refuses(
        &wrong,
        &root.0.join("wrong-copy"),
        "unsupported-authored-plugin-state",
    );
}

fn with_historical_pin(root: &Path) -> (Fixture, String) {
    let f = Fixture::new(root, "source");
    let bundle = DirectoryBundleStore::open_existing(&f.source).unwrap();
    let digest = ContentDigest::sha256(EXTRA);
    let pinned = capture(
        &bundle,
        &f.first_project,
        &f.first,
        OLD,
        PluginStateExternalDependencyEvidence::Referenced {
            assets: vec![PluginExternalAssetPinEvidence {
                reference: PluginExternalAssetRef {
                    processor: f.old_state.target().processor,
                    kind: PluginExternalAssetKind::ImpulseResponse,
                    locator: "historical impulse".into(),
                },
                pin: PluginExternalAssetPin::Pinned { digest },
            }],
        },
        "historical-pinned",
    );
    (f, pinned)
}

#[test]
fn opaque_backup_checks_pins_even_on_superseded_historical_captures() {
    let root = Temp::new();
    let (f, pinned) = with_historical_pin(&root.0);
    let digest = ContentDigest::sha256(EXTRA);
    let target = root.0.join("copy");
    let receipt = backup(&f.source, &target, f.id, &f.current, &|| false).unwrap();
    assert_eq!(receipt["profile"], "opaque-pinned-saved-directory/1");
    assert_eq!(files(&target), files(&f.source));
    let copied = DirectoryBundleStore::open_existing(&target).unwrap();
    let state = copied.plugin_state_read_view();
    let selected = select_correlated_plugin_state_manifest(
        &candidates(&state),
        f.id,
        f.first.revision.0,
        Some(&f.first.head),
    )
    .unwrap();
    assert_eq!(selected.name, pinned);
    assert_eq!(f.old_state.read_verified(&state).unwrap(), OLD);
    assert_eq!(state.read_blob(&digest).unwrap(), EXTRA);

    let bundle = DirectoryBundleStore::open_existing(&f.source).unwrap();
    capture(
        &bundle,
        &f.first_project,
        &f.first,
        OLD,
        PluginStateExternalDependencyEvidence::SelfContained,
        "historical-later",
    );
    fs::remove_file(f.blob_path(digest)).unwrap();
    refuses(
        &f,
        &root.0.join("incomplete"),
        "missing-plugin-state-dependency",
    );
}

#[test]
fn opaque_backup_rechecks_plugin_bytes_at_reopen() {
    for (source, bytes) in [(true, EXTRA), (false, EXTRA), (false, OLD)] {
        let root = Temp::new();
        let (f, _) = with_historical_pin(&root.0);
        let target = root.0.join("copy");
        let at = if source { &f.source } else { &target };
        let blob = at
            .join("plugin-state/blobs")
            .join(digest_hex(&ContentDigest::sha256(bytes)));
        let changed = Cell::new(false);
        let result = backup(&f.source, &target, f.id, &f.current, &|| {
            if target.join("HEAD").is_file() && !changed.replace(true) {
                fs::write(&blob, vec![0x42; bytes.len()]).unwrap();
            }
            false
        });
        assert!(changed.get());
        let Err(failure) = result else {
            panic!("verified a changed plugin object at {blob:?}")
        };
        assert!(failure.destination_created);
        assert_eq!(failure.reason, "content-changed");
        assert_eq!(fs::read(blob).unwrap(), vec![0x42; bytes.len()]);
    }
}

#[test]
fn opaque_backup_refuses_foreign_saved_manifest() {
    let root = Temp::new();
    let f = Fixture::new(&root.0, "source");
    let foreign = root.0.join("foreign");
    let mut store = DirectoryBundleStore::create(&foreign).unwrap();
    let (mut controller, _) = project_fixture(ProjectId::new(0x1772));
    let saved = controller.save(&mut store).unwrap();
    let name = capture(
        &store,
        controller.live(),
        &saved,
        NEW,
        PluginStateExternalDependencyEvidence::SelfContained,
        "other-project",
    );
    let published = store.plugin_state_read_view().read_manifest(&name).unwrap();
    let source = DirectoryBundleStore::open_existing(&f.source).unwrap();
    source
        .plugin_state_store()
        .unwrap()
        .publish_manifest(&published)
        .unwrap();
    refuses(
        &f,
        &root.0.join("foreign-copy"),
        "foreign-plugin-state-manifest",
    );
}

#[test]
fn opaque_backup_rechecks_pointer_before_saved_head_and_cancel_stays_incomplete() {
    let root = Temp::new();
    let f = Fixture::new(&root.0, "source");
    let original = files(&f.source);
    let target = root.0.join("pointer-changed");
    let changed = Cell::new(false);
    let failure = backup(&f.source, &target, f.id, &f.current, &|| {
        if target.join("plugin-state/HEAD").is_file() && !changed.replace(true) {
            // Ordinary state store operation; Project Saved HEAD is still
            // fixed. It must not produce a partly observed backup receipt.
            DirectoryBundleStore::open_existing(&f.source)
                .unwrap()
                .plugin_state_store()
                .unwrap()
                .update_head(&f.first_manifest)
                .unwrap();
        }
        false
    })
    .unwrap_err();
    assert!(changed.get());
    assert!(
        matches!(
            failure.reason,
            "content-changed" | "plugin-state-source-changed" | "content-verification-failed"
        ),
        "{failure:?}"
    );
    assert!(!target.join("HEAD").exists());
    assert_eq!(
        fs::read(f.source.join("HEAD")).unwrap(),
        original[Path::new("HEAD")]
    );

    // Pointer update was the only intentional fixture mutation.
    DirectoryBundleStore::open_existing(&f.source)
        .unwrap()
        .plugin_state_store()
        .unwrap()
        .update_head(&f.current_manifest)
        .unwrap();
    assert_eq!(files(&f.source), original);

    let target = root.0.join("cancelled");
    let failure = backup(&f.source, &target, f.id, &f.current, &|| {
        target.join("plugin-state/HEAD").is_file()
    })
    .unwrap_err();
    assert_eq!(failure.reason, "cancelled");
    assert!(!target.join("HEAD").exists());
    assert_eq!(files(&f.source), original);
}

#[test]
fn opaque_saved_profile_is_not_admitted_as_new_identity_save_as() {
    let root = Temp::new();
    let f = Fixture::new(&root.0, "source");
    let original = files(&f.source);
    let source = super::open_backup_source(&f.source).unwrap();
    let Err(failure) = super::plan(
        &source,
        f.id,
        &f.current,
        Some(f.controller.live()),
        &|| false,
    ) else {
        panic!("new-identity preparation inherited opaque state");
    };
    assert_eq!(failure.reason, "unsupported-project-profile");
    assert_eq!(files(&f.source), original);
}

#[test]
fn opaque_backup_never_accepts_unresolved_previous_staging_entries() {
    let root = Temp::new();
    let f = Fixture::new(&root.0, "source");
    let previous = f.source.join("plugin-state/blobs/older-stage.fixture");
    fs::write(&previous, b"previous retained fixture").unwrap();
    refuses(
        &f,
        &root.0.join("unknown-stage-copy"),
        "unsupported-entry-or-limit",
    );
    assert_eq!(fs::read(previous).unwrap(), b"previous retained fixture");
}
