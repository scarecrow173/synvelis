//! Capture the actual dependent Fader/Pan, not its reusable depth source.
use super::*;

fn bake_driver_subrange(
    c: &mut ProjectController,
    driver: ParameterTargetId,
    assignment: ModulationAssignmentId,
) {
    let intent = BakePreviewIntent {
        project: c.live().project_id,
        revision: c.live_revision(),
        target: driver,
        assignment,
        frames: Range::try_new(
            SessionFrame::new(95).unwrap(),
            SessionFrame::new(137).unwrap(),
        )
        .unwrap(),
        sample_rate: 48_000,
        max_points: 42,
    };
    let command = prepare_bake(intent, c, || false)
        .unwrap()
        .into_command(c)
        .unwrap();
    c.apply(command).unwrap();
}

fn capture_dependent_case(driver_already_baked: bool) {
    let root = scratch("depth-target-capture");
    let mut c = controller();
    let source = import_stereo(&mut c, &root, 512);
    let lane = lane(&mut c);
    add_clip(&mut c, lane, source, 0, 512);
    let master = c.live().routing.buses[&c.live().routing.master].strip;
    let fader = ParameterTargetId::new(MASTER_FADER_RAW);
    apply(
        &mut c,
        ProjectOp::SetParameterBase {
            target: fader,
            value: 0.5,
        },
    );
    apply(
        &mut c,
        ProjectOp::SetStripPan {
            strip_id: master,
            pan: 0.25,
        },
    );
    let pan = c
        .live()
        .control
        .targets
        .values()
        .find(|target| {
            target.owner == ControlOwner::Strip(master) && target.role == ParameterRole::Pan
        })
        .unwrap()
        .id;
    let (driver, driver_assignment) = depth_driver(&mut c);
    consume_depth(&mut c, driver, fader, 0.5);
    let fader_assignment = *c.live().control.assignments.keys().next_back().unwrap();
    consume_depth(&mut c, driver, pan, 0.25);
    let pan_assignment = *c.live().control.assignments.keys().next_back().unwrap();
    let original = c.live().clone();
    let live = rt_pcm(&c, &root, 64, 73, 2);
    let offline = wav_pcm(&c, &root, "capture-pre.wav", 73, 201, 32);
    check_single(&live, false);
    check_single(&offline, false);
    assert_eq!(live, offline);
    if driver_already_baked {
        bake_driver_subrange(&mut c, driver, driver_assignment);
        assert_eq!(rt_pcm(&c, &root, 64, 73, 2), live);
    }
    let before_target_capture = c.live().clone();
    for (target, assignment) in [(fader, fader_assignment), (pan, pan_assignment)] {
        let revision = c.live_revision();
        bake(&mut c, target, assignment);
        assert_eq!(c.live_revision().0, revision.0 + 1);
    }
    assert_eq!(c.live().control, original.control);
    assert_eq!(
        c.live().baked_automation.len(),
        if driver_already_baked { 3 } else { 2 }
    );
    let after = c.live().clone();
    let captured_live = rt_pcm(&c, &root, 128, 73, 1);
    let captured_wav = wav_pcm(&c, &root, "capture-post.wav", 73, 201, 64);
    assert_eq!(captured_live, live);
    assert_eq!(captured_wav, offline);

    // Different driver interval from the target's: the target's captured
    // value, not a new depth evaluation or an erased driver, wins inside
    // [80,155). The precapture prefix and postcapture suffix still follow.
    apply(
        &mut c,
        ProjectOp::SetModulationAssignment {
            id: driver_assignment,
            depth: Some(0.25),
            enabled: None,
        },
    );
    let after_edit = c.live().clone();
    let edited_live = rt_pcm(&c, &root, 64, 73, 2);
    let edited_wav = wav_pcm(&c, &root, "captured-driver-edit.wav", 73, 201, 32);
    check_single(&edited_live, true);
    check_single(&edited_wav, true);
    assert_eq!(edited_live, edited_wav);
    assert_ne!(edited_live, captured_live);
    assert_eq!(c.live().baked_automation, after.baked_automation);

    assert!(c.undo().unwrap());
    assert_eq!(c.live(), &after);
    assert!(c.undo().unwrap());
    assert!(c.undo().unwrap());
    assert_eq!(c.live(), &before_target_capture);
    assert_eq!(rt_pcm(&c, &root, 64, 73, 2), live);
    assert!(c.redo().unwrap());
    assert!(c.redo().unwrap());
    assert_eq!(c.live(), &after);
    assert!(c.redo().unwrap());
    assert_eq!(c.live(), &after_edit);
    assert_reopened_pcm(&mut c, &root, &edited_live, &edited_wav);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn capture_of_dynamic_depth_target_is_exact_with_live_and_prebaked_driver() {
    capture_dependent_case(false);
    capture_dependent_case(true);
}
