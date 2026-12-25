//! Mounted, explicitly reviewed Unlearn: existing Project CAS and Undo,
//! with an actual RF mock sample after removal.
use super::*;

fn stale_review_intent(f: &mut Mounted) -> (String, Intent) {
    f.host
        .invoke(
            f.host.generation(),
            &ComponentKey("controller.learn.unlearn-confirm".into()),
        )
        .unwrap();
    // A spec refresh also queues projection notifications; only actual
    // minted command intents are eligible for this stale delivery test.
    let mut queued: Vec<_> = f
        .host
        .drain_events_with_origin()
        .into_iter()
        .filter_map(|queued| match queued.into_parts() {
            pair @ (ViewEvent::Intent { .. }, _) => Some(pair),
            _ => None,
        })
        .collect();
    assert_eq!(queued.len(), 1);
    let (event, origin) = queued.pop().unwrap();
    assert!(origin.unwrap().matches(&f.host));
    let ViewEvent::Intent {
        intent,
        command_id,
        expect_receipt,
    } = event
    else {
        panic!("mounted removal intent");
    };
    (
        command_id.clone(),
        Intent::new(
            command_id.clone(),
            "rvf.ui.command.v1",
            json!({
                "command_id": command_id,
                "expect_receipt": expect_receipt,
                "intent": intent,
            }),
        ),
    )
}

fn reject_stale(f: &mut Mounted, id: &str, intent: Intent) {
    f.dispatch(DriverEvent::Windowed {
        window: f.main,
        event: WindowLifecycle::Action(intent),
    });
    let receipt = f
        .driver
        .events_for(f.main)
        .iter()
        .rev()
        .find_map(|event| match event {
            Event::Result {
                id: actual,
                ok,
                error,
                ..
            } if actual == id => {
                assert!(!ok, "stale review was applied");
                assert!(
                    error
                        .as_ref()
                        .is_some_and(|e| e.message.contains("changed"))
                );
                CommandReceipt::from_result(event)
            }
            _ => None,
        })
        .expect("actual mounted refusal");
    f.host.apply_receipt(&receipt);
    f.refresh();
}

fn source_rows(f: &Mounted) -> Vec<Vec<String>> {
    rows(&f.current(), "controller.map.sources")
}

#[test]
fn mounted_unlearn_rejects_previous_review_and_preserves_runtime_handles_and_undo() {
    let mut f = Mounted::new(DomainFixture::new(AutomationMode::Off));
    let original = f.map_rows();
    let rev = f.map_revision();
    let a = f.a.to_tagged();
    let b = f.b.to_tagged();
    let ma = f.ma.to_tagged();
    let mb = f.mb.to_tagged();
    let source_before = source_rows(&f);
    f.choose("controller.learn.unlearn-mappings", &ma);
    assert!(label(&f.current(), "controller.learn.unlearn-review").contains(&ma));
    assert_eq!(f.map_revision(), rev);
    assert_eq!(f.map_rows(), original);

    let (id, old) = stale_review_intent(&mut f);
    f.choose("controller.learn.unlearn-mappings", &mb);
    reject_stale(&mut f, &id, old);
    assert!(label(&f.current(), "controller.learn.unlearn-review").contains(&mb));
    f.press("controller.learn.unlearn-cancel");
    assert_eq!(f.map_rows(), original);
    assert_eq!(f.map_revision(), rev);

    f.choose("controller.learn.unlearn-mappings", &ma);
    f.press("controller.learn.unlearn-confirm");
    let removed = f.map_rows();
    assert_eq!(removed.len(), original.len() - 1);
    assert!(!removed.iter().any(|row| row[0] == ma));
    assert_eq!(row_for(&removed, &mb), row_for(&original, &mb));
    assert_eq!(f.map_revision(), rev + 1);

    f.instrument(0, f.a);
    let source_after = source_rows(&f);
    assert_eq!(row_for(&source_after, &a)[4], "Unmapped");
    for source in [&a, &b] {
        assert!(row_for(&source_before, source)[2].contains("Open input"));
        assert_eq!(
            row_for(&source_before, source)[2..4],
            row_for(&source_after, source)[2..4]
        );
    }
    assert_eq!(f.map_revision(), rev + 1);
    assert_eq!(f.map_rows(), removed);

    f.press("project.undo");
    assert_eq!(f.map_rows(), original);
    f.press("project.redo");
    assert_eq!(f.map_rows(), removed);
    let final_sources = source_rows(&f);
    for source in [&a, &b] {
        assert_eq!(
            row_for(&source_before, source)[2..4],
            row_for(&final_sources, source)[2..4]
        );
    }
}
