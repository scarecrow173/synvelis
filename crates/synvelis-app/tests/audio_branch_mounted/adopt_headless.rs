//! Actual mounted adoption through the existing `ViewHost` / `NativeShell`.
use super::super::{
    BackendReport,
    fixture::{
        Fixture, adoption_oracle, assert_adoption_pcm, assert_committed_inventory, consequence,
        fixture_trim_move,
    },
    pcm_fixture::verify_graph_wav,
};
use super::*;
use std::{fs, path::Path};

fn delayed(mounted: &mut Mounted, original: &Intent, id: &str) {
    let mut params = original.params.clone();
    params["command_id"] = json!(id);
    assert!(
        !mounted
            .deliver(Intent::new(id, "rvf.ui.command.v1", params))
            .0
    );
}

fn foreign_window_confirm(mounted: &mut Mounted, original: &Intent) {
    // This is a real second attached shell view, not a guessed origin.
    let window = mounted
        .driver
        .create_window(&WindowSpec::default())
        .unwrap();
    mounted.driver.inject(DriverEvent::Windowed {
        window,
        event: WindowLifecycle::Ready,
    });
    let shell = &mut mounted.shell;
    mounted
        .driver
        .pump(&mut |event, driver| shell.handle(event, driver));
    mounted
        .shell
        .attach_view(
            &mut mounted.driver,
            window,
            &synvelis_app::secondary_view_id(),
            &synvelis_app::secondary_view_targets(),
        )
        .unwrap();
    let mut params = original.params.clone();
    params["command_id"] = json!("foreign-window-confirm");
    mounted.driver.inject(DriverEvent::Windowed {
        window,
        event: WindowLifecycle::Action(Intent::new(
            "foreign-window-confirm",
            "rvf.ui.command.v1",
            params,
        )),
    });
    let shell = &mut mounted.shell;
    mounted
        .driver
        .pump(&mut |event, driver| shell.handle(event, driver));
    assert!(
        mounted
            .driver
            .events_for(window)
            .iter()
            .any(|event| matches!(
                event, Event::Result { id, ok: false, .. } if id == "foreign-window-confirm"
            ))
    );
    mounted.refresh();
    assert!(button(&mounted.screen.borrow(), "audio-branches.confirm").is_some());
}

fn mint_confirm(mounted: &mut Mounted) -> Intent {
    mounted
        .host
        .invoke(
            mounted.host.generation(),
            &ComponentKey("audio-branches.confirm".into()),
        )
        .unwrap();
    mounted.mint()
}

fn compare_candidate(mounted: &mut Mounted, pin: &synvelis_workspace::variant_diff::BranchPin) {
    repin(mounted, pin);
    assert!(mounted.invoke("audio-branches.compare").0);
}

fn preview(mounted: &mut Mounted) {
    let (ok, receipt, intent) = mounted.invoke("audio-branches.preview");
    assert!(
        ok,
        "{}",
        if ok {
            String::new()
        } else {
            mounted.refusal(&intent.id)
        }
    );
    assert_eq!(receipt["status"], "applied");
    assert_eq!(receipt["previewed"], true);
    let state = mounted.screen.borrow();
    let table = consequence(&state).expect("rendered configured consequences");
    assert_eq!(table.columns, ["Field", "Before", "After"]);
    assert!(table.selection.is_none());
    assert_ne!(
        table.rows,
        [] as [Vec<Option<ruviform_ui::view::CellValue>>; 0]
    );
    assert!(button(&state, "audio-branches.confirm").is_some());
    assert!(button(&state, "audio-branches.cancel").is_some());
    assert!(
        label(&state, "audio-branches.pending")
            .unwrap()
            .contains("Signal not measured")
    );
}

fn cancel(mounted: &mut Mounted) {
    let (ok, receipt, _) = mounted.invoke("audio-branches.cancel");
    assert!(ok);
    assert_eq!(receipt["cancelled"], true);
    let state = mounted.screen.borrow();
    assert!(button(&state, "audio-branches.confirm").is_none());
    assert!(consequence(&state).is_none());
    assert!(label(&state, "audio-branches.result").is_some());
}

fn confirm_once(
    mounted: &mut Mounted,
    set_id: synvelis_project::VariantSetId,
    branch: synvelis_project::BranchId,
    revision: synvelis_project::ProjectRevision,
) -> synvelis_project::variant::AdoptReceipt {
    let confirm = mint_confirm(mounted);
    let (ok, receipt) = mounted.deliver(confirm.clone());
    assert!(ok, "{receipt:?}");
    assert_eq!(receipt["status"], "applied");
    assert_eq!(receipt["adopted"], true);
    let result = &receipt["receipt"];
    assert_eq!(result["variant_set"], json!(set_id));
    assert_eq!(result["branch"], json!(branch));
    assert_eq!(result["before_revision"], json!(revision));
    assert_eq!(result["after_revision"], json!(revision.0 + 1));
    assert_eq!(result["project"]["committed"], true);
    assert_eq!(result["project"]["undo_steps"], 1);
    assert_eq!(
        mounted.info("adopted-info")["revision"],
        json!(revision.0 + 1)
    );
    assert!(button(&mounted.screen.borrow(), "audio-branches.confirm").is_none());
    assert!(label(&mounted.screen.borrow(), "audio-branches.result").is_none());
    delayed(mounted, &confirm, "single-use-confirm");
    assert_eq!(
        mounted.info("replay-info")["revision"],
        json!(revision.0 + 1)
    );
    serde_json::from_value(result.clone()).unwrap()
}

fn run_adopt(f: Fixture, mute: bool) {
    let before_bytes = inventory(&f.bundle);
    let set_id = *f.project.variant_sets.keys().next().unwrap();
    let mut mounted = Mounted::new(f.app);
    let before_info = mounted.info("pre-adoption-info");
    let generation = f.engine.control_generation();
    mounted.select(0);
    compare_candidate(&mut mounted, &f.candidate);
    preview(&mut mounted);
    let table = consequence(&mounted.screen.borrow()).unwrap();
    let fields: Vec<_> = table
        .rows
        .iter()
        .map(|row| row[0].as_ref().unwrap().to_string())
        .collect();
    if mute {
        assert_eq!(fields, ["muted"]);
        assert_eq!(table.rows[0][1].as_ref().unwrap().to_string(), "false");
        assert_eq!(table.rows[0][2].as_ref().unwrap().to_string(), "true");
    } else {
        assert_eq!(fields, ["anchor", "extent", "source_region"]);
    }
    assert_eq!(mounted.info("preview-read-only-info"), before_info);
    assert_eq!(f.engine.control_generation(), generation);
    assert_eq!(inventory(&f.bundle), before_bytes);
    assert_pcm(&f.engine);
    let cancelled_confirm = mint_confirm(&mut mounted);
    cancel(&mut mounted);
    delayed(&mut mounted, &cancelled_confirm, "cancelled-confirm");
    assert_eq!(mounted.info("cancel-read-only-info"), before_info);
    assert_eq!(inventory(&f.bundle), before_bytes);

    preview(&mut mounted);
    let typed = confirm_once(&mut mounted, set_id, f.candidate.branch, f.initial_revision);
    let journal =
        assert_committed_inventory(&f.bundle, &before_bytes, &typed, f.project.project_id);
    assert_adoption_pcm(&f.engine, true, mute);

    assert!(
        mounted
            .deliver(Intent::new("adopt-undo", "syn.project.undo", json!({})))
            .0
    );
    assert_pcm(&f.engine);
    assert!(
        label(&mounted.screen.borrow(), "audio-branches.adopted")
            .unwrap()
            .contains(&f.adopted.branch.to_tagged())
    );
    assert!(
        mounted
            .deliver(Intent::new("adopt-redo", "syn.project.redo", json!({})))
            .0
    );
    assert_adoption_pcm(&f.engine, true, mute);
    assert!(
        label(&mounted.screen.borrow(), "audio-branches.adopted")
            .unwrap()
            .contains(&f.candidate.branch.to_tagged())
    );
    assert_eq!(
        assert_committed_inventory(&f.bundle, &before_bytes, &typed, f.project.project_id),
        journal
    );
    assert!(
        mounted
            .deliver(Intent::new("adopt-save", "syn.project.save", json!({})))
            .0
    );
    verify_saved(
        &Expected {
            bundle: &f.bundle,
            output_root: f.bundle.parent().expect("owned fixture bundle parent"),
            project: &f.project,
            clip: f.clip,
            foreign_clip: f.foreign_clip,
            adopted: f.adopted.branch,
            candidate: f.candidate.branch,
        },
        mute,
        &before_bytes,
        &journal,
    );
}

struct Expected<'a> {
    bundle: &'a Path,
    output_root: &'a Path,
    project: &'a synvelis_project::Project,
    clip: synvelis_project::ClipId,
    foreign_clip: synvelis_project::ClipId,
    adopted: synvelis_project::BranchId,
    candidate: synvelis_project::BranchId,
}

fn verify_saved(
    expected: &Expected<'_>,
    mute: bool,
    before_bytes: &std::collections::BTreeMap<std::path::PathBuf, Vec<u8>>,
    journal: &Value,
) {
    let set_id = *expected.project.variant_sets.keys().next().unwrap();
    let mut reopened = SynvelisApp::new(BackendReport::available("test", "headless".into()));
    reopened
        .project_open(expected.bundle.to_str().unwrap())
        .unwrap();
    let session = reopened.workspace().session();
    let project = session.project();
    assert_eq!(project.variant_sets[&set_id].adopted, expected.candidate);
    assert_eq!(
        journal["scope_digest"],
        json!(
            synvelis_project::variant::scope_digest(project, &project.variant_sets[&set_id].scope)
                .unwrap()
        )
    );
    assert_eq!(
        project.clips[&expected.foreign_clip],
        expected.project.clips[&expected.foreign_clip]
    );
    assert_eq!(project.sources, expected.project.sources);
    assert_eq!(project.assets, expected.project.assets);
    assert_eq!(
        project.clips[&expected.clip].source_id,
        expected.project.clips[&expected.clip].source_id
    );
    assert_eq!(project.clips[&expected.clip].muted, mute);
    if !mute {
        assert_eq!(
            project.clips[&expected.clip].placement.anchor,
            super::super::TimeAnchor::Musical(super::super::MusicalTick::new(4))
        );
        assert_eq!(
            project.clips[&expected.clip]
                .playback
                .source_region
                .start()
                .value(),
            80
        );
        assert_eq!(
            project.clips[&expected.clip]
                .playback
                .source_region
                .end()
                .value(),
            105
        );
    }
    let before_set = &expected.project.variant_sets[&set_id];
    let after_set = &project.variant_sets[&set_id];
    for (id, branch) in &before_set.branches {
        if *id != expected.adopted && *id != expected.candidate {
            assert_eq!(&after_set.branches[id], branch);
        }
    }
    for (path, bytes) in before_bytes
        .iter()
        .filter(|(path, _)| path.starts_with("media") || path.starts_with("branch-content"))
    {
        assert_eq!(fs::read(expected.bundle.join(path)).unwrap(), *bytes);
    }
    verify_graph_wav(
        session.controller(),
        &expected.bundle.join("media"),
        expected.output_root.join("adopted.wav"),
        if mute { 100 } else { 125 },
        adoption_oracle(true, mute),
        if mute { 1 } else { 2 },
    );
}

#[test]
fn mounted_same_source_mute_preview_cancel_confirm_one_undo_and_reopen() {
    let (f, _same) = fixture_with_unedited("admute");
    run_adopt(f, true);
}

#[test]
fn mounted_same_source_trim_move_adoption_exact_pcm_and_reopen() {
    run_adopt(fixture_trim_move("adtrim"), false);
}

#[test]
fn mounted_adoption_rejects_retired_foreign_and_missing_or_changed_original() {
    let (f, unedited) = fixture_with_unedited("adrefuse");
    let before = inventory(&f.bundle);
    let (path, bytes) = before
        .iter()
        .find(|(path, _)| path.starts_with("media/blobs/sha256"))
        .unwrap();
    let original = f.bundle.join(path);
    let mut mounted = Mounted::new(f.app);
    let info = mounted.info("before-refusals");
    let generation = f.engine.control_generation();
    mounted.select(0);
    compare_candidate(&mut mounted, &unedited);
    assert!(!mounted.invoke("audio-branches.preview").0);
    assert!(button(&mounted.screen.borrow(), "audio-branches.confirm").is_none());
    compare_candidate(&mut mounted, &f.candidate);
    preview(&mut mounted);
    let retired = mint_confirm(&mut mounted);
    foreign_window_confirm(&mut mounted, &retired);
    // Select the different actual placement while a preview is pending.
    mounted.select(1);
    assert!(button(&mounted.screen.borrow(), "audio-branches.create").is_some());
    assert!(button(&mounted.screen.borrow(), "audio-branches.confirm").is_none());
    delayed(&mut mounted, &retired, "foreign-selection-confirm");
    mounted.select(0);
    assert!(button(&mounted.screen.borrow(), "audio-branches.confirm").is_none());
    delayed(&mut mounted, &retired, "old-selection-confirm");
    compare_candidate(&mut mounted, &f.candidate);

    // A real missing original at Preview must fail without granting a ticket.
    fs::remove_file(&original).unwrap();
    assert!(!mounted.invoke("audio-branches.preview").0);
    assert!(button(&mounted.screen.borrow(), "audio-branches.confirm").is_none());
    fs::write(&original, bytes).unwrap();

    // Successful Preview does not authorize changed original bytes at Confirm.
    preview(&mut mounted);
    let stale_media = mint_confirm(&mut mounted);
    let mut corrupt = bytes.clone();
    *corrupt.last_mut().unwrap() ^= 1;
    fs::write(&original, &corrupt).unwrap();
    assert!(!mounted.deliver(stale_media.clone()).0);
    assert!(button(&mounted.screen.borrow(), "audio-branches.confirm").is_none());
    fs::write(&original, bytes).unwrap();
    delayed(&mut mounted, &stale_media, "restored-original-old-confirm");

    // No direct service action or caller-supplied approval can substitute
    // for an actually rendered Confirm.
    assert!(
        !mounted
            .deliver(Intent::new(
                "external-confirm",
                "syn.arrangement.audio-branches.action",
                json!({"approval":"fake"})
            ))
            .0
    );
    assert_eq!(mounted.info("after-media-refusals"), info);
    assert_eq!(inventory(&f.bundle), before);
    assert_eq!(f.engine.control_generation(), generation);
    assert_pcm(&f.engine);

    // A real Project revision boundary retires the fixed review.
    preview(&mut mounted);
    let old_revision = mint_confirm(&mut mounted);
    assert!(
        mounted
            .deliver(Intent::new(
                "change-revision",
                "syn.project.undo",
                json!({})
            ))
            .0
    );
    assert!(button(&mounted.screen.borrow(), "audio-branches.confirm").is_none());
    delayed(&mut mounted, &old_revision, "revision-changed-confirm");
    assert!(
        mounted
            .deliver(Intent::new(
                "restore-revision",
                "syn.project.redo",
                json!({})
            ))
            .0
    );
    delayed(&mut mounted, &old_revision, "revision-restored-old-confirm");
    assert_pcm(&f.engine);
    assert_eq!(inventory(&f.bundle), before);
}

#[test]
fn mounted_adoption_refuses_candidate_window_outside_verified_original() {
    // The existing candidate model can name source geometry without an
    // actual frame-length observation. The mounted adoption profile may
    // not treat that metadata as a playable original.
    let f = super::super::fixture::fixture_trim_move_with_window("adwindow", 600);
    let before = inventory(&f.bundle);
    let mut mounted = Mounted::new(f.app);
    let info = mounted.info("before-outside-window");
    let generation = f.engine.control_generation();
    mounted.select(0);
    compare_candidate(&mut mounted, &f.candidate);
    let (ok, _, intent) = mounted.invoke("audio-branches.preview");
    assert!(!ok);
    assert!(
        mounted
            .refusal(&intent.id)
            .contains("source window exceeds the verified original")
    );
    assert!(button(&mounted.screen.borrow(), "audio-branches.confirm").is_none());
    assert_eq!(mounted.info("after-outside-window"), info);
    assert_eq!(f.engine.control_generation(), generation);
    assert_pcm(&f.engine);
    assert_eq!(inventory(&f.bundle), before);
}
