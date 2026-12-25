//! The explicit bake writer and actual bundle save/reopen, not a mock store.

use ruviform_ui::BackendReport;
use synvelis_app::SynvelisApp;
use synvelis_project::{
    AutomationTimeScope, ControlGraph, ControlOwner, ParamMapping, ParameterRole, Polarity,
    ProjectOp, Range, SessionFrame, SourceKind, Transform, ValueKind,
    control::bake::{BakeApplyError, BakePreviewIntent, prepare_bake},
    is_issuable_raw,
};
use synvelis_workspace::ProjectSession;

fn app() -> SynvelisApp {
    SynvelisApp::new(BackendReport::available("test", "headless".into()))
}

fn apply(s: &mut ProjectSession, op: ProjectOp) {
    s.apply(op, s.revision()).unwrap();
}

fn setup(s: &mut ProjectSession) -> BakePreviewIntent {
    apply(
        s,
        ProjectOp::AddParameterTarget {
            name: "bake bundle target".into(),
            owner: ControlOwner::Project,
            role: ParameterRole::Generic,
            time_scope: AutomationTimeScope::ProjectMusical,
            kind: ValueKind::Continuous,
            mapping: ParamMapping::Linear,
            capability: None,
            base: 0.25,
        },
    );
    let target = *s
        .project()
        .control
        .targets
        .keys()
        .rfind(|id| is_issuable_raw(id.raw()))
        .unwrap();
    apply(
        s,
        ProjectOp::AddModulationSource {
            owner: ControlOwner::Project,
            kind: SourceKind::Macro { value: 0.5 },
        },
    );
    let source = *s.project().control.sources.keys().next_back().unwrap();
    apply(
        s,
        ProjectOp::AddModulationAssignment {
            source,
            target,
            depth: 0.5,
            depth_source: None,
            polarity: Polarity::Bipolar,
            transform: Transform::Identity,
            enabled: true,
        },
    );
    let assignment = *s.project().control.assignments.keys().next_back().unwrap();
    BakePreviewIntent {
        project: s.project().project_id,
        revision: s.revision(),
        target,
        assignment,
        frames: Range::try_new(SessionFrame::new(2).unwrap(), SessionFrame::new(6).unwrap())
            .unwrap(),
        sample_rate: 4,
        max_points: 4,
    }
}

#[test]
fn explicit_bake_one_revision_undo_and_real_bundle_reopen_preserve_sources() {
    let dir = synvelis_test_support::test_tmp_dir()
        .join(format!("sv-aut-f05-bake-save-{}", std::process::id()));
    let path = dir.to_str().unwrap();
    let mut a = app();
    a.project_new(path, Some("Bake result")).unwrap();
    let s = a.workspace_mut().session_mut();
    let intent = setup(s);
    let before = s.project().clone();
    let builds = s.engine().graph_builds();
    let prepared = prepare_bake(intent, s.controller(), || false).unwrap();
    let stale = prepare_bake(intent, s.controller(), || false).unwrap();
    assert_eq!(s.project(), &before);
    let receipt = s.control_confirm_bake(prepared).unwrap();
    assert_eq!(receipt.revision.0, intent.revision.0 + 1);
    assert_eq!(receipt.point_count, 4);
    assert_eq!(receipt.frames, intent.frames);
    assert_eq!(receipt.assignment, intent.assignment);
    assert_eq!(s.engine().graph_builds(), builds + 1);
    let after = s.project().clone();
    assert_eq!(after.control, before.control);
    assert_eq!(
        after.baked_automation[&intent.target]
            .region()
            .points
            .iter()
            .map(|p| p.value.to_bits())
            .collect::<Vec<_>>(),
        vec![0.5_f64.to_bits(); 4]
    );
    assert_eq!(
        s.control_confirm_bake(stale),
        Err(BakeApplyError::RetiredApproval)
    );
    assert!(s.undo().unwrap());
    assert_eq!(s.project(), &before);
    assert!(s.redo().unwrap());
    assert_eq!(s.project(), &after);
    a.project_save().unwrap();
    let mut disk = app();
    disk.project_open(path).unwrap();
    let p = disk.workspace().session().project();
    assert_eq!(p, &after);
    assert_eq!(p.control, before.control);
    let plan = ControlGraph::compile(p).unwrap();
    assert_eq!(
        plan.eval_rt(
            p,
            intent.target,
            receipt.range.start(),
            None,
            &mut plan.scratch()
        )
        .unwrap()
        .to_bits(),
        0.5_f64.to_bits()
    );
    std::fs::remove_dir_all(dir).unwrap();
}
