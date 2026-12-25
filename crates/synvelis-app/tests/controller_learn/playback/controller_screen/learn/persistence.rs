//! Actual mounted ordinary Save and fresh bundle reopen. Runtime grants
//! are not Project data; synthetic media and RF mock ports are local only.
use super::*;
use synvelis_project::Project;

fn assert_no_handles(view: &ViewSpec, expected: &Project) {
    let sources = rows(view, "controller.map.sources");
    assert_eq!(sources.len(), expected.control.controller_sources.len());
    for source in expected.control.controller_sources.keys() {
        let row = row_for(&sources, &source.to_tagged());
        assert_eq!(row[2], "No open input handle");
        assert_eq!(row[3], "No current output observation");
        assert_eq!(row[4], "No current observation");
    }
}

fn assert_fresh_reopen(
    path: &Path,
    expected: &Project,
    revision: u64,
    inspected: ParameterTargetId,
) {
    let mut reopened = app();
    reopened.project_open(path.to_str().unwrap()).unwrap();
    assert_eq!(reopened.workspace().session().project(), expected);
    assert_eq!(reopened.workspace().session().revision().0, revision);
    for &source in expected.control.controller_sources.keys() {
        assert_eq!(
            reopened.controller_slot_status(source),
            ControllerSlotStatus::Unbound
        );
        assert!(reopened.controller_output_info(source).is_none());
    }
    assert!(reopened.controller_observed_clock().is_none());

    reopened
        .op_window_adopt(&json!({"window_id":"w1"}))
        .unwrap();
    reopened
        .op_view_attach(&json!({"view_id":main_view_id(),"window_id":"w1"}))
        .unwrap();
    reopened
        .op_control_subscribe(&json!({"view_id":main_view_id(),"target":inspected.to_tagged()}))
        .unwrap();
    reopened.ui_pump();
    let view = spec(&reopened);
    let mappings = rows(&view, "controller.map.mappings");
    assert_eq!(mappings.len(), expected.control.controller_mappings.len());
    let mut inspected_rows = Vec::new();
    for mapping in expected.control.controller_mappings.values() {
        let row = row_for(&mappings, &mapping.id.to_tagged());
        assert_eq!(row[1], mapping.source.to_tagged());
        assert!(row[3].contains(&mapping.target.to_tagged()));
        if mapping.feedback_address.is_some() {
            assert_eq!(row[7], "No current observation");
        }
        if mapping.target == inspected {
            inspected_rows.push(row.to_vec());
        }
    }
    assert_eq!(rows(&view, "controller.inspector.mappings"), inspected_rows);
    assert!(
        label(&view, "controller.inspector.status")
            .contains(&format!("Project revision {revision} —"))
    );
    assert!(
        label(&view, "controller.map.status")
            .starts_with(&format!("Project revision {revision} —"))
    );
    assert_no_handles(&view, expected);
}

fn authored_rows(f: &Mounted) -> Vec<Vec<String>> {
    f.map_rows()
        .into_iter()
        .map(|row| row[..7].to_vec())
        .collect()
}

#[test]
fn mounted_save_reopen_and_unlearn_preserve_authored_mapping_but_never_runtime_grants() {
    let mut domain = DomainFixture::with_bundle(AutomationMode::Off);
    configure_feedback(&mut domain);
    let mut backend = OutputBackend::new();
    let output = backend.add_port(MidiOutputInfo::new(
        "out-a".into(),
        "feedback port".into(),
        MidiPortOrigin::Virtual,
        MidiPortCapabilities::midi1_unstamped(),
    ));
    let choices = domain
        .app
        .enumerate_controller_outputs("mock-out", &backend)
        .unwrap();
    domain
        .app
        .attach_controller_output(domain.a, &choices[0])
        .unwrap();
    domain.tick(20, None, None);
    assert_eq!(output.sent_count(), 1);
    assert!(output.is_open());

    let mut expected = domain.app.workspace().session().project().clone();
    let path = domain.root.0.clone();
    let mut f = Mounted::new(domain);
    let before = authored_rows(&f);
    let rev = f.map_revision();
    assert!(row_for(&before, &f.ma.to_tagged())[6].contains("CC 75"));
    f.press("project.save");
    assert_fresh_reopen(&path, &expected, rev, f.ta);
    assert_eq!(f.map_revision(), rev);
    assert_eq!(authored_rows(&f), before);
    assert!(f.pa.is_open() && f.pb.is_open() && output.is_open());

    f.choose("controller.learn.unlearn-mappings", &f.ma.to_tagged());
    f.press("controller.learn.unlearn-confirm");
    let removed = expected.control.controller_mappings.remove(&f.ma).unwrap();
    assert_eq!(removed.id, f.ma);
    assert_eq!(f.map_revision(), rev + 1);
    assert_eq!(
        authored_rows(&f),
        vec![row_for(&before, &f.mb.to_tagged()).to_vec()]
    );
    f.press("project.save");
    assert_fresh_reopen(&path, &expected, rev + 1, f.tb);
    assert!(f.pa.is_open() && f.pb.is_open() && output.is_open());

    // Reload the original live App, not only the fresh reader, so the
    // old actual mock endpoints must be retired at the owner boundary.
    f.press("project.reload");
    assert!(f.pa.is_closed() && f.pb.is_closed() && output.is_closed());
    assert_eq!(f.map_revision(), rev + 1);
    assert_eq!(
        authored_rows(&f),
        vec![row_for(&before, &f.mb.to_tagged()).to_vec()]
    );
    assert_no_handles(&f.current(), &expected);
}
