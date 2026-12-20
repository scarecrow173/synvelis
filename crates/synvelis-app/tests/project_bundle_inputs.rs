//! Product Project tab → `ViewHost` → `NativeShell` → directory bundle and
//! active project. The driver is headless; no OS keyboard/IME claim.
mod common;

use common::mounted::{MountedFixture, action, fixture, key, results_for};
use ruviform_ui::behavior::CommandPhase;
use ruviform_ui::ipc::Intent;
use serde_json::{Value, json};

fn submit(f: &mut MountedFixture, input: &str, text: &str, accepted: bool) -> Option<Value> {
    let input = key(input);
    let id = f
        .host
        .submit_input(f.host.generation(), &input, text)
        .unwrap();
    f.pump_view_intents();
    f.deliver_to_host();
    let results = results_for(&f.driver, f.window, &id);
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].0, accepted, "{input:?}: {results:?}");
    let phase = if accepted {
        CommandPhase::Applied
    } else {
        CommandPhase::Rejected
    };
    assert_eq!(f.host.observe(&input).unwrap().phase, phase);
    f.push_screen_state();
    results[0].1.as_ref().map(|reply| reply["project"].clone())
}

#[test]
fn main_tab_new_save_open_protects_existing_head_and_unsaved_work() {
    let mut f = fixture();
    let root = synvelis_test_support::test_tmp_dir()
        .join(format!("syn-project-tab-{}", std::process::id()));
    std::fs::create_dir(&root).unwrap();
    let a = root.join("A bundle");
    let b = root.join("B");
    let path = a.to_str().unwrap();

    submit(&mut f, "bundle.open", path, false);
    assert!(!a.exists());
    submit(&mut f, "bundle.name", "  テスト  ", true);
    let made = submit(&mut f, "bundle.new", path, true).unwrap();
    assert_eq!(made["name"], "テスト");
    let original = std::fs::read(a.join("HEAD")).unwrap();
    submit(&mut f, "bundle.new", path, false);
    assert_eq!(std::fs::read(a.join("HEAD")).unwrap(), original);

    action(
        &mut f.shell,
        &mut f.driver,
        f.window,
        Intent::new(
            "edit",
            "syn.project.set_ppqn",
            json!({"old_ppqn":made["ppqn"], "new_ppqn":480, "policy":"exact"}),
        ),
    );
    assert!(results_for(&f.driver, f.window, "edit")[0].0);
    submit(&mut f, "bundle.open", path, false);
    submit(&mut f, "bundle.new", b.to_str().unwrap(), false);
    assert!(!b.exists());
    f.press("project.save");
    assert_ne!(std::fs::read(a.join("HEAD")).unwrap(), original);
    let second = submit(&mut f, "bundle.new", b.to_str().unwrap(), true).unwrap();
    assert_eq!(second["name"], "untitled");
    let restored = submit(&mut f, "bundle.open", path, true).unwrap();
    assert_eq!(restored["name"], "テスト");
    assert_eq!(restored["ppqn"], 480);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn project_forms_reject_unknown_view_fields_and_relative_paths() {
    let mut f = fixture();
    submit(&mut f, "bundle.new", "  ", false);
    submit(&mut f, "bundle.open", "relative", false);
    for (id, view, params) in [
        ("foreign", "view-2", json!({"name":"foreign"})),
        ("extra", "view-1", json!({"name":"bad", "path":"extra"})),
        ("wrong-type", "view-1", json!({"name":42})),
    ] {
        action(
            &mut f.shell,
            &mut f.driver,
            f.window,
            Intent::new(
                id,
                "syn.project.bundle_action",
                json!({"view_id":view, "target":"synvelis.project.bundle", "action":"name", "params":params}),
            ),
        );
        assert!(!results_for(&f.driver, f.window, id)[0].0);
    }
}

#[test]
fn rejected_sidecars_never_switch_the_save_destination() {
    let mut f = fixture();
    let root = synvelis_test_support::test_tmp_dir()
        .join(format!("syn-tab-sidecars-{}", std::process::id()));
    std::fs::create_dir(&root).unwrap();
    let bad = root.join("invalid");
    let live = root.join("live");
    submit(&mut f, "bundle.new", bad.to_str().unwrap(), true);
    submit(&mut f, "bundle.name", "retained", true);
    submit(&mut f, "bundle.new", live.to_str().unwrap(), true);
    for name in ["library-jobs.json", "plugin-docks.json"] {
        let sidecar = bad.join(name);
        let original = std::fs::read(&sidecar).unwrap();
        std::fs::write(&sidecar, b"invalid").unwrap();
        submit(&mut f, "bundle.open", bad.to_str().unwrap(), false);
        f.press("project.save");
        let (true, Some(data)) = common::mounted::last_result(&f.driver, f.window).unwrap() else {
            panic!("the original session must remain writable");
        };
        assert_eq!(data["name"], "retained");
        assert_eq!(std::fs::read(&sidecar).unwrap(), b"invalid");
        std::fs::write(sidecar, original).unwrap();
    }
    std::fs::remove_dir_all(root).unwrap();
}
