//! Actual mounted selected-clip `ClipGain` authoring, no authored-control preseed.
use super::clip_gain_fixture::{
    Oracle, assert_pcm, fresh_after_mounted_save, musical_clip, revision,
};
use super::freeze_gpui::Mounted;
use super::*;
use ruviform_ui::{
    DriverEvent, WindowLifecycle, behavior::CommandPhase, ipc::Intent, view::ComponentSpec,
};
use serde_json::json;
use synvelis_project::control::clip_gain::target_of;

fn author(mounted: &mut Mounted, clip: synvelis_project::ClipId) {
    mounted.choose_row(0);
    assert!(
        mounted
            .label("clip-gain.selection")
            .contains(&clip.to_tagged())
    );
    assert_eq!(mounted.invoke("clip-gain.create"), CommandPhase::Applied);
    assert!(mounted.label("clip-gain.target").contains("Clip Gain"));
    assert_eq!(
        mounted.submit("clip-gain.create-source.", "0,1,1,480"),
        CommandPhase::Applied
    );
    mounted.select_row("clip-gain.sources", 0);
    assert!(
        mounted
            .label("clip-gain.source")
            .contains("Selected source")
    );
    assert_eq!(
        mounted.submit("clip-gain.attach.", "-0.5,bipolar"),
        CommandPhase::Applied
    );
    assert!(mounted.label("clip-gain.assignment").contains("Assignment"));
    assert!(mounted.label("clip-gain.range-hint").contains("65536"));
}

fn assert_separate_authoring_undo(mounted: &mut Mounted, actual: &SessionRoutingEngine) {
    // Three explicit authoring commands, each with its own undo. No
    // modulation parameter, source or assignment was seeded by the fixture.
    assert_eq!(mounted.invoke("project.undo"), CommandPhase::Accepted);
    assert!(mounted.has("clip-gain.target"));
    assert!(!mounted.has("clip-gain.assignment"));
    assert_pcm(actual, Oracle::Unity);
    assert_eq!(mounted.invoke("project.undo"), CommandPhase::Accepted);
    assert!(mounted.has("clip-gain.target"));
    assert_eq!(mounted.invoke("project.undo"), CommandPhase::Accepted);
    assert!(mounted.has("clip-gain.create"));
    assert!(!mounted.has("clip-gain.target"));
    assert_pcm(actual, Oracle::Unity);
    assert_eq!(mounted.invoke("project.redo"), CommandPhase::Accepted);
    assert!(mounted.has("clip-gain.target"));
    assert_eq!(mounted.invoke("project.redo"), CommandPhase::Accepted);
    assert!(!mounted.has("clip-gain.assignment"));
    assert_eq!(mounted.invoke("project.redo"), CommandPhase::Accepted);
    assert!(mounted.has("clip-gain.assignment"));
    assert_pcm(actual, Oracle::Original);
}

fn prepare_preview(mounted: &mut Mounted) {
    assert_eq!(
        mounted.submit("clip-gain.preview.", "48,52"),
        CommandPhase::Accepted
    );
    assert!(
        mounted
            .label("clip-gain.preview-result")
            .contains("[48, 52)")
    );
    assert!(
        mounted
            .label("clip-gain.preview-result")
            .contains("4 exact frames")
    );
    assert!(mounted.has("clip-gain.apply"));
}

fn apply_offer(mounted: &Mounted) -> String {
    let screen = mounted.screen.borrow();
    let Some(ComponentSpec::Panel(panel)) = screen.clip_gain_panel.as_deref() else {
        panic!("mounted Clip Gain panel")
    };
    panel
        .children
        .iter()
        .find_map(|child| match child {
            ComponentSpec::Button(button) if button.key.0 == "clip-gain.apply" => {
                Some(button.target.clone())
            }
            _ => None,
        })
        .expect("current issued Apply target")
}

fn replay_retired_apply(mounted: &mut Mounted, target: &str) {
    // The payload is the retired serial previously rendered by the actual
    // mounted button, delivered again through the production window ingress.
    // Not a separate admission API, and not a claimed fresh user click.
    let id = "retired-clip-gain-apply";
    let intent = Intent::new(
        id,
        "rvf.ui.command.v1",
        json!({
            "command_id":id,"expect_receipt":true,"intent":{
                "kind":"action","target":target,"control_id":"clip-gain.apply","sequence":1,
                "origin_view":synvelis_app::main_view_id(),"action":"apply"
            }
        }),
    );
    mounted.shell.borrow_mut().handle(
        DriverEvent::Windowed {
            window: mounted.window,
            event: WindowLifecycle::Action(intent),
        },
        mounted.gui.observer_mut().driver_mut(),
    );
    mounted.refresh();
}

fn preview_rejections(
    mounted: &mut Mounted,
    actual: &SessionRoutingEngine,
    other: synvelis_project::ClipId,
) {
    let before = revision(actual);
    assert_eq!(
        mounted.submit("clip-gain.preview.", "0,201"),
        CommandPhase::Rejected
    );
    assert!(
        mounted
            .label("clip-gain.feedback")
            .contains("Range must lie within")
    );
    assert_eq!(revision(actual), before);
    prepare_preview(mounted);
    assert_eq!(revision(actual), before);
    assert_eq!(mounted.invoke("clip-gain.cancel"), CommandPhase::Accepted);
    assert!(!mounted.has("clip-gain.apply"));
    assert_eq!(revision(actual), before);
    prepare_preview(mounted);
    let retired = apply_offer(mounted);
    mounted.choose_row(1);
    assert!(
        mounted
            .label("clip-gain.selection")
            .contains(&other.to_tagged())
    );
    assert!(!mounted.has("clip-gain.apply"));
    assert!(mounted.has("clip-gain.create"));
    replay_retired_apply(mounted, &retired);
    assert!(mounted.label("clip-gain.feedback").contains("changed"));
    assert_eq!(revision(actual), before);
    mounted.choose_row(0);
    assert!(!mounted.has("clip-gain.apply"));
    prepare_preview(mounted);
    let retired = apply_offer(mounted);
    // Preview never enters history. Undo therefore removes the preceding
    // actual Attach, and Redo cannot revive a ticket from the old revision.
    assert_eq!(mounted.invoke("project.undo"), CommandPhase::Accepted);
    assert!(!mounted.has("clip-gain.assignment"));
    assert!(!mounted.has("clip-gain.apply"));
    assert_eq!(mounted.invoke("project.redo"), CommandPhase::Accepted);
    assert!(mounted.has("clip-gain.assignment"));
    assert!(!mounted.has("clip-gain.apply"));
    let after_history = revision(actual);
    assert_eq!(after_history.0, before.0 + 2);
    replay_retired_apply(mounted, &retired);
    assert!(mounted.label("clip-gain.feedback").contains("changed"));
    assert_eq!(revision(actual), after_history);
    prepare_preview(mounted);
    // Enter the existing transport playing state while the offer is live.
    // The actual selection survives, but the held write ticket must not.
    mounted.tab(1);
    mounted.invoke("transport.play");
    mounted.tab(0);
    assert!(!mounted.has("clip-gain.apply"));
    assert!(
        mounted
            .label("clip-gain.unavailable")
            .contains("Stop transport")
    );
    mounted.tab(1);
    mounted.invoke("transport.stop");
    mounted.tab(0);
    assert!(!mounted.has("clip-gain.apply"));
    assert_eq!(revision(actual), after_history);
}

#[test]
fn selected_clip_gain_bake_mounted_authoring_preview_undo_and_pcm_reopen() {
    let (root, bundle, mut app) = selected_bundle("mounted Clip Gain");
    let media = bundle.join("media");
    let bytes = wav_pcm16(2, 48000, 512);
    let (original, source) = register_fixture_source(&mut app, &media, &bytes);
    assert_eq!(app.workspace().session().project().ppqn.0, 960);
    let clip = musical_clip(app.workspace_mut().session_mut(), "Selected", source, 4);
    let other = musical_clip(app.workspace_mut().session_mut(), "Other", source, 16);
    let project = app.workspace().session().project();
    assert_eq!(target_of(project, clip), None);
    assert_eq!(target_of(project, other), None);
    assert_eq!(project.control.assignments.len(), 0);
    assert_eq!(project.control.sources.len(), 0);
    let actual = engine(media.clone());
    app.attach_routing_engine(actual.clone());
    op(
        app.workspace_mut().session_mut(),
        ProjectOp::SetProjectName {
            name: "mounted original".into(),
        },
    );
    let mut mounted = Mounted::new(app);
    assert!(mounted.label("clip-gain.selection").contains("Select one"));
    author(&mut mounted, clip);
    assert_pcm(&actual, Oracle::Original);
    assert_separate_authoring_undo(&mut mounted, &actual);
    preview_rejections(&mut mounted, &actual, other);
    let before = revision(&actual);
    prepare_preview(&mut mounted);
    assert_eq!(mounted.invoke("clip-gain.apply"), CommandPhase::Applied);
    assert_eq!(revision(&actual).0, before.0 + 1);
    assert!(mounted.label("clip-gain.baked").contains("4 exact frames"));
    assert_pcm(&actual, Oracle::Original);
    assert_eq!(mounted.invoke("project.undo"), CommandPhase::Accepted);
    assert_eq!(revision(&actual).0, before.0 + 2);
    assert!(!mounted.has("clip-gain.baked"));
    assert_pcm(&actual, Oracle::Original);
    assert_eq!(mounted.invoke("project.redo"), CommandPhase::Accepted);
    assert_eq!(revision(&actual).0, before.0 + 3);
    assert!(mounted.label("clip-gain.baked").contains("4 exact frames"));
    assert!(!mounted.has("clip-gain.apply"));
    assert_eq!(mounted.invoke("clip-gain.remove"), CommandPhase::Applied);
    assert_eq!(revision(&actual).0, before.0 + 4);
    assert!(!mounted.has("clip-gain.baked"));
    assert_pcm(&actual, Oracle::Original);
    assert_eq!(mounted.invoke("project.undo"), CommandPhase::Accepted);
    assert_eq!(revision(&actual).0, before.0 + 5);
    assert!(mounted.label("clip-gain.baked").contains("4 exact frames"));
    assert_eq!(mounted.invoke("project.save"), CommandPhase::Accepted);
    fresh_after_mounted_save(&bundle, &media, &root.0, clip, other, source);
    assert_eq!(fs::read(original).unwrap(), bytes);
}

#[path = "clip_gain_gpui/composite.rs"]
mod composite;
