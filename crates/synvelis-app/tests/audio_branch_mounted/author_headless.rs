//! Real mounted local authoring: metadata-only CAS and fixed candidate pins.

use super::super::{
    BackendReport,
    fixture::{
        Fixture, assert_authoring_inventory, assert_committed_inventory, assert_foreign_muted_pcm,
        foreign_mute_oracle,
    },
    pcm_fixture::verify_graph_wav,
};
use super::*;
use std::{fs, path::Path};
use synvelis_project::{
    Project, VariantSetId,
    variant::{BranchContentRef, DirectoryBranchContentStore, VariantScope, decode_candidate},
};
use synvelis_workspace::{EnginePort, variant_diff::BranchPin};

fn action(m: &mut Mounted, key: &str) -> (Value, Intent) {
    let (ok, data, intent) = m.invoke(key);
    assert!(
        ok,
        "{}",
        if ok {
            String::new()
        } else {
            m.refusal(&intent.id)
        }
    );
    assert_eq!(data["status"], "applied");
    (data, intent)
}

fn replay(m: &mut Mounted, old: &Intent, id: &str) {
    let mut params = old.params.clone();
    params["command_id"] = json!(id);
    assert!(!m.deliver(Intent::new(id, "rvf.ui.command.v1", params)).0);
}

fn reject_foreign_window(m: &mut Mounted, old: &Intent) {
    let window = m.driver.create_window(&WindowSpec::default()).unwrap();
    m.driver.inject(DriverEvent::Windowed {
        window,
        event: WindowLifecycle::Ready,
    });
    m.driver
        .pump(&mut |event, driver| m.shell.handle(event, driver));
    m.shell
        .attach_view(
            &mut m.driver,
            window,
            &synvelis_app::secondary_view_id(),
            &synvelis_app::secondary_view_targets(),
        )
        .unwrap();
    let id = "foreign-authoring-window";
    let mut params = old.params.clone();
    params["command_id"] = json!(id);
    m.driver.inject(DriverEvent::Windowed {
        window,
        event: WindowLifecycle::Action(Intent::new(id, "rvf.ui.command.v1", params)),
    });
    m.driver
        .pump(&mut |event, driver| m.shell.handle(event, driver));
    assert!(
        m.driver
            .events_for(window)
            .iter()
            .any(|event| matches!(event,Event::Result{id:actual,ok:false,..} if actual==id))
    );
    m.refresh();
    assert!(button(&m.screen.borrow(), "audio-branches.create").is_some());
}

fn project(m: &mut Mounted, id: &str, op: &str) {
    assert!(m.deliver(Intent::new(id, op, json!({}))).0);
}

fn pin_key(pin: &BranchPin) -> String {
    format!("audio-branches.pin.{}", pin.branch.to_tagged())
}

fn create(
    m: &mut Mounted,
    created: bool,
    rev: u64,
) -> (VariantSetId, BranchPin, BranchPin, Intent) {
    let (data, intent) = action(m, "audio-branches.create");
    assert_eq!(data["created"], created);
    assert_eq!(data["revision"], json!(rev));
    assert_eq!(data["undo_steps"], 1);
    let set = serde_json::from_value(data["set"].clone()).unwrap();
    let adopted = serde_json::from_value(data["adopted"].clone()).unwrap();
    let candidate = serde_json::from_value(data["candidate"].clone()).unwrap();
    assert!(label(&m.screen.borrow(), "audio-branches.pinned").is_none());
    assert!(button(&m.screen.borrow(), "audio-branches.compare").is_none());
    (set, adopted, candidate, intent)
}

fn edit(m: &mut Mounted, fixed: &BranchPin, muted: bool, revision: u64) -> (BranchPin, Intent) {
    let (data, _) = action(m, &pin_key(fixed));
    assert_eq!(data["pinned"], json!(fixed));
    let key = if muted {
        "audio-branches.edit-muted"
    } else {
        "audio-branches.edit-audible"
    };
    let (data, old) = action(m, key);
    assert_eq!(data["edited"], true);
    assert_eq!(data["muted"], muted);
    assert_eq!(data["undo_steps"], 1);
    assert_eq!(data["revision"], json!(revision));
    let next: BranchPin = serde_json::from_value(data["candidate"].clone()).unwrap();
    assert_eq!(next.branch, fixed.branch);
    assert_eq!(next.revision.raw(), fixed.revision.raw() + 1);
    assert!(label(&m.screen.borrow(), "audio-branches.pinned").is_none());
    assert!(label(&m.screen.borrow(), "audio-branches.result").is_none());
    assert!(button(&m.screen.borrow(), "audio-branches.confirm").is_none());
    (next, old)
}

fn fresh(bundle: &Path) -> SynvelisApp {
    let mut app = SynvelisApp::new(BackendReport::available("test", "headless".into()));
    app.project_open(bundle.to_str().unwrap()).unwrap();
    app
}

fn check_metadata_only(before: &Project, project: &Project) {
    let mut normalized = project.clone();
    normalized.variant_sets.clone_from(&before.variant_sets);
    normalized.id_watermark = before.id_watermark;
    assert_eq!(&normalized, before);
}

struct Authored {
    set: VariantSetId,
    adopted: BranchPin,
    first: BranchPin,
    candidate: BranchPin,
}

fn check_saved(f: &Fixture, project: &Project, authored: &Authored) {
    check_metadata_only(&f.project, project);
    let set = &project.variant_sets[&authored.set];
    assert_eq!(
        set.scope,
        VariantScope::AudioClip {
            clip: f.foreign_clip
        }
    );
    assert_eq!(set.adopted, authored.adopted.branch);
    assert_eq!(set.branches.len(), 3);
    let store = DirectoryBranchContentStore::for_bundle(&f.bundle);
    let first = &set.branches[&authored.first.branch];
    assert_eq!(first.content.revision(), authored.first.revision);
    assert!(!decode_candidate(&store, &first.content).unwrap().clips[&f.foreign_clip].muted);
    let candidate = &set.branches[&authored.candidate.branch];
    assert_eq!(candidate.parent, Some(authored.adopted.branch));
    assert_eq!(candidate.content.revision(), authored.candidate.revision);
    assert!(matches!(
        candidate.content,
        BranchContentRef::Captured { .. }
    ));
    assert!(decode_candidate(&store, &candidate.content).unwrap().clips[&f.foreign_clip].muted);
}

// Fork and Add are both explicit, followed by three independent typed
// metadata edits of exactly the added candidate. No pin survives a commit.
fn author_sequence(m: &mut Mounted, initial: u64) -> Authored {
    m.select(1); // actual ordinary clip with no set; other clip is already branched
    let (set, adopted, first, old_fork) = create(m, true, initial + 1);
    replay(m, &old_fork, "replayed-fork");
    let (again, parent, candidate, old_add) = create(m, false, initial + 2);
    assert_eq!(again, set);
    assert_eq!(parent, adopted);
    assert_ne!(first.branch, candidate.branch);
    replay(m, &old_add, "replayed-add");
    let (muted, old_edit) = edit(m, &candidate, true, initial + 3);
    replay(m, &old_edit, "replayed-edit");
    let (audible, _) = edit(m, &muted, false, initial + 4);
    let (muted_again, _) = edit(m, &audible, true, initial + 5);
    Authored {
        set,
        adopted,
        first,
        candidate: muted_again,
    }
}

fn undo_redo_authoring(m: &mut Mounted, f: &Fixture, authored: &Authored) {
    let key = pin_key(&authored.candidate);
    // Three distinct mute/unmute/mute history units, then Add, then Fork.
    for (n, rev) in (1..=3).rev().enumerate() {
        project(m, &format!("undo-edit-{n}"), "syn.project.undo");
        assert!(
            button(&m.screen.borrow(), &key)
                .unwrap()
                .label
                .ends_with(&format!("rev {rev}"))
        );
        assert_pcm(&f.engine);
    }
    project(m, "undo-add", "syn.project.undo");
    assert!(button(&m.screen.borrow(), &key).is_none());
    assert!(button(&m.screen.borrow(), &pin_key(&authored.first)).is_some());
    project(m, "undo-create", "syn.project.undo");
    assert!(button(&m.screen.borrow(), "audio-branches.create").is_some());
    assert!(label(&m.screen.borrow(), "audio-branches.adopted").is_none());
    for n in 0..5 {
        project(m, &format!("redo-author-{n}"), "syn.project.redo");
        assert_pcm(&f.engine);
    }
    assert!(
        button(&m.screen.borrow(), &key)
            .unwrap()
            .label
            .ends_with("rev 4")
    );
}

#[test]
fn mounted_audio_create_add_mute_unmute_are_distinct_metadata_undo_and_only_confirm_changes_pcm() {
    let mut f = fixture("author");
    let before = inventory(&f.bundle);
    let generation = f.engine.control_generation();
    let builds = f.engine.graph_builds();
    let map = f.engine.source_map().unwrap();
    let app = std::mem::replace(
        &mut f.app,
        SynvelisApp::new(BackendReport::available("test", "headless".into())),
    );
    let mut m = Mounted::new(app);
    let authored = author_sequence(&mut m, f.initial_revision.0);
    assert_eq!(
        m.info("author-rev")["revision"],
        json!(f.initial_revision.0 + 5)
    );
    assert_eq!(f.engine.control_generation(), generation);
    assert_eq!(f.engine.graph_builds(), builds);
    assert_eq!(f.engine.source_map().unwrap(), map);
    assert_pcm(&f.engine);
    let payloads = assert_authoring_inventory(&f.bundle, &before);
    assert!(payloads.len() > before.len());
    undo_redo_authoring(&mut m, &f, &authored);
    assert_eq!(inventory(&f.bundle), payloads);

    project(&mut m, "save-alternatives", "syn.project.save");
    let reopened = fresh(&f.bundle);
    check_saved(&f, reopened.workspace().session().project(), &authored);
    let saved = inventory(&f.bundle);
    action(&mut m, &pin_key(&authored.candidate));
    action(&mut m, "audio-branches.compare");
    action(&mut m, "audio-branches.preview");
    assert_pcm(&f.engine);
    assert_eq!(inventory(&f.bundle), saved);
    let (receipt, old) = action(&mut m, "audio-branches.confirm");
    let receipt: synvelis_project::variant::AdoptReceipt =
        serde_json::from_value(receipt["receipt"].clone()).unwrap();
    assert_eq!(receipt.project.undo_steps, 1);
    assert_eq!(receipt.branch, authored.candidate.branch);
    assert_eq!(receipt.variant_set, authored.set);
    assert_committed_inventory(&f.bundle, &saved, &receipt, f.project.project_id);
    replay(&mut m, &old, "replayed-author-confirm");
    assert_foreign_muted_pcm(&f.engine);
    project(&mut m, "undo-adopt", "syn.project.undo");
    assert_pcm(&f.engine);
    project(&mut m, "redo-adopt", "syn.project.redo");
    assert_foreign_muted_pcm(&f.engine);
    project(&mut m, "save-adopt", "syn.project.save");
    let reopened = fresh(&f.bundle);
    let session = reopened.workspace().session();
    let project = session.project();
    assert!(project.clips[&f.foreign_clip].muted);
    assert_eq!(project.clips[&f.clip], f.project.clips[&f.clip]);
    assert_eq!(project.sources, f.project.sources);
    assert_eq!(project.assets, f.project.assets);
    assert_eq!(
        project.variant_sets[&authored.set].adopted,
        authored.candidate.branch
    );
    for (path, bytes) in payloads
        .iter()
        .filter(|(path, _)| path.starts_with("media") || path.starts_with("branch-content"))
    {
        assert_eq!(fs::read(f.bundle.join(path)).unwrap(), *bytes);
    }
    verify_graph_wav(
        session.controller(),
        &f.bundle.join("media"),
        f.bundle.parent().unwrap().join("author-final.wav"),
        100,
        foreign_mute_oracle(),
        1,
    );
}

#[test]
fn mounted_audio_authoring_refuses_stale_foreign_adopted_missing_and_running() {
    let f = fixture("author-refuse");
    let before = inventory(&f.bundle);
    let (relative, bytes) = before
        .iter()
        .find(|(path, _)| path.starts_with("media/blobs/sha256"))
        .unwrap();
    let original = f.bundle.join(relative);
    let mut m = Mounted::new(f.app);
    m.select(1);
    // Mount-minted Create cannot target another selection.
    m.host
        .invoke(
            m.host.generation(),
            &ComponentKey("audio-branches.create".into()),
        )
        .unwrap();
    let old = m.mint();
    reject_foreign_window(&mut m, &old);
    m.select(0);
    replay(&mut m, &old, "stale-create-other-clip");
    m.select(1);
    fs::remove_file(&original).unwrap();
    assert!(!m.invoke("audio-branches.create").0);
    fs::write(&original, bytes).unwrap();
    assert!(
        m.deliver(Intent::new(
            "play",
            "syn.transport.set",
            json!({"playing":true})
        ))
        .0
    );
    assert!(!m.invoke("audio-branches.create").0);
    assert!(
        m.deliver(Intent::new(
            "stop",
            "syn.transport.set",
            json!({"playing":false})
        ))
        .0
    );
    assert_eq!(m.info("no-create")["revision"], json!(f.initial_revision.0));
    assert_eq!(inventory(&f.bundle), before);
    m.select(0);
    assert!(
        button(
            &m.screen.borrow(),
            &format!("audio-branches.pin.{}", f.adopted.branch.to_tagged())
        )
        .is_none()
    );
    action(&mut m, &pin_key(&f.candidate));
    let mut corrupt = bytes.clone();
    corrupt[0] ^= 1;
    fs::write(&original, &corrupt).unwrap();
    assert!(!m.invoke("audio-branches.edit-audible").0);
    fs::write(&original, bytes).unwrap();
    assert_eq!(m.info("no-edit")["revision"], json!(f.initial_revision.0));
    assert_eq!(inventory(&f.bundle), before);
    assert_pcm(&f.engine);
}

#[test]
fn mounted_audio_create_refuses_existing_overlapping_scope_and_open_recording_lane() {
    use super::super::apply_op;
    use synvelis_project::{
        MusicalRange, MusicalTick, ProjectOp, SnapshotCancel, SnapshotResolver,
        variant::{ArrangementAdapter, ArrangementDomainMask, fork_variant_set},
    };
    use synvelis_recording::{RecordingOp, SynvelisOp};

    let mut f = fixture("overlap");
    let lane = f.project.clips[&f.foreign_clip].lane_id;
    let track = f.project.lanes[&lane].track_id;
    let mut store = DirectoryBranchContentStore::for_bundle(&f.bundle);
    fork_variant_set(
        f.app.workspace_mut().session_mut().controller_mut(),
        &ArrangementAdapter::new(),
        &mut store,
        &SnapshotResolver::new(),
        VariantScope::Arrangement {
            tracks: vec![track],
            time: MusicalRange::try_new(MusicalTick::new(0), MusicalTick::new(10)).unwrap(),
            fields: ArrangementDomainMask {
                clips: true,
                notes: false,
            },
        },
        &SnapshotCancel::new(),
    )
    .unwrap();
    let revision = f.app.workspace().session().revision();
    let bytes = inventory(&f.bundle);
    let mut m = Mounted::new(f.app);
    m.select(0);
    m.host
        .invoke(
            m.host.generation(),
            &ComponentKey("audio-branches.create".into()),
        )
        .unwrap();
    let wrong = m.mint();
    m.select(1);
    assert!(button(&m.screen.borrow(), "audio-branches.create").is_none());
    replay(&mut m, &wrong, "overlapping-scope");
    assert_eq!(m.info("unchanged-overlap")["revision"], json!(revision));
    assert_eq!(inventory(&f.bundle), bytes);

    // Existing typed recording registry operations, no physical capture
    // claim. An Open session with registered lane must prevent creation.
    let mut f = fixture("author-rec");
    let lane = f.project.clips[&f.foreign_clip].lane_id;
    apply_op(
        &mut f.app,
        ProjectOp::RegisterClockEpoch {
            description: "authoring guard".into(),
        },
    );
    let session = f.app.workspace_mut().session_mut();
    let epoch = *session.project().clock_epochs.keys().next_back().unwrap();
    session
        .apply(
            SynvelisOp::Recording(RecordingOp::CreateSession {
                name: "active fixture".into(),
            }),
            session.revision(),
        )
        .unwrap();
    let id = *session
        .project()
        .recording
        .sessions
        .keys()
        .next_back()
        .unwrap();
    session
        .apply(
            SynvelisOp::Recording(RecordingOp::OpenSession { session_id: id }),
            session.revision(),
        )
        .unwrap();
    session
        .apply(
            SynvelisOp::Recording(RecordingOp::RegisterStream {
                session_id: id,
                lane_id: lane,
                clock_epoch_id: epoch,
            }),
            session.revision(),
        )
        .unwrap();
    let revision = session.revision();
    let bytes = inventory(&f.bundle);
    let mut m = Mounted::new(f.app);
    m.select(1);
    assert!(!m.invoke("audio-branches.create").0);
    assert_eq!(m.info("unchanged-recording")["revision"], json!(revision));
    assert_eq!(inventory(&f.bundle), bytes);
}
