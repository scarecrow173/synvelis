//! Existing preview oracles now meet the persisted result and both evaluators.

use std::num::{NonZeroU32, NonZeroU64};

use ruviform_media_core::{MediaTime, TimeBase};
use synvelis_project::{
    ControlGraph, ControlPosition, ReferenceSource,
    control::bake::{BakeApplyError, prepare_bake},
    evaluate_control_at,
};

use super::*;

fn position(frame: i64, rate: u32) -> ControlPosition {
    // Independent fixture: 120 BPM, beat = 2 * frame / sample_rate.
    ControlPosition::at(
        bp(frame * 2, rate),
        MediaTime::new(frame, TimeBase::new(1, rate).unwrap()),
    )
}

fn assert_exact_frames(before: &Project, after: &Project, intent: BakePreviewIntent) {
    let old_plan = ControlGraph::compile(before).unwrap();
    assert!(old_plan.is_stale(after));
    let plan = ControlGraph::compile(after).unwrap();
    let mut scratch = plan.scratch();
    for frame in 0..10 {
        let at = position(frame, intent.sample_rate);
        let old = evaluate_control_at(before, intent.target, at, None).unwrap();
        let found = evaluate_control_at(after, intent.target, at, None).unwrap();
        let compiled = plan
            .eval_rt_at(after, intent.target, at, None, &mut scratch)
            .unwrap();
        assert_eq!(
            found.host_normalized.to_bits(),
            old.host_normalized.to_bits(),
            "frame {frame}"
        );
        assert_eq!(
            compiled.to_bits(),
            old.host_normalized.to_bits(),
            "frame {frame}"
        );
        if intent.frames.contains(SessionFrame::new(frame).unwrap()) {
            assert_eq!(found.reference_source, ReferenceSource::Baked);
            assert_eq!(found.reference.to_bits(), old.host_normalized.to_bits());
            assert_eq!(found.contributions, []);
        } else {
            assert_eq!(found, old, "outside half-open interval at {frame}");
        }
    }
}

fn with_raw_lane(c: &mut ProjectController, intent: &mut BakePreviewIntent) {
    apply(
        c,
        ProjectOp::AddAutomationLane {
            target: intent.target,
        },
    );
    let lane = *c.live().control.lanes.keys().last().unwrap();
    apply(
        c,
        ProjectOp::WriteAutomationRegion {
            lane,
            region: AutomationRegion {
                range: Range::try_new(bp(1, 2), bp(2, 1)).unwrap(),
                interpolation: Interpolation::Step,
                points: vec![AutomationPoint {
                    pos: bp(1, 2),
                    value: 0.375,
                }],
            },
            policy: ConflictPolicy::Reject,
        },
    );
    intent.revision = c.live_revision();
}

#[test]
fn bake_apply_exact_macro_step_square_random_at_captured_grid_without_double_modulation() {
    let kinds = [
        SourceKind::Macro { value: 0.25 },
        SourceKind::StepSeq {
            values: vec![0.25, -0.5],
            step: bp(1, 1),
        },
        SourceKind::Lfo {
            rate: bp(2, 1),
            shape: LfoShape::Square,
            bipolar: true,
        },
        SourceKind::RandomHoldV1 {
            seed: 0,
            hold_frames: NonZeroU64::new(2).unwrap(),
            frames_per_second: NonZeroU32::new(4).unwrap(),
        },
    ];
    for kind in kinds {
        let (mut c, mut intent) = fixture(project(), kind, 0.25, 0.25);
        intent.sample_rate = 4;
        intent.frames = span(2, 7);
        intent.max_points = 5;
        with_raw_lane(&mut c, &mut intent);
        let before = c.live().clone();
        let prepared = prepare_bake(intent, &c, || false).unwrap();
        assert_eq!(
            prepared.baked().region().range,
            Range::try_new(bp(1, 1), bp(7, 2)).unwrap()
        );
        assert_eq!(prepared.baked().region().points.len(), 5);
        assert_eq!(c.live(), &before);
        let command = prepared.into_command(&c).unwrap();
        assert_eq!(c.apply(command).unwrap().0, intent.revision.0 + 1);
        let after = c.live().clone();
        assert_eq!(after.control, before.control);
        assert_eq!(after.sources, before.sources);
        assert_exact_frames(&before, &after, intent);
        assert!(c.undo().unwrap());
        assert_eq!(c.live(), &before);
        assert!(c.redo().unwrap());
        assert_eq!(c.live(), &after);
    }
}

#[test]
fn bake_apply_manual_reference_and_other_explicit_assignment_only_exclude_original() {
    let (mut c, mut intent) = fixture(project(), SourceKind::Macro { value: 0.5 }, 0.25, 0.5);
    intent.sample_rate = 4;
    intent.frames = span(2, 4);
    intent.max_points = 2;
    let prepared = prepare_bake(intent, &c, || false).unwrap();
    let command = prepared.into_command(&c).unwrap();
    c.apply(command).unwrap();
    let p = c.live();
    let at = position(2, 4);
    let manual = evaluate_control_at(p, intent.target, at, Some(0.125)).unwrap();
    assert_eq!(manual.reference_source, ReferenceSource::Manual);
    assert_eq!(manual.host_normalized.to_bits(), 0.125_f64.to_bits());
    assert_eq!(manual.contributions, []);
    let new = install_source(&mut c, SourceKind::Macro { value: 1.0 });
    let extra = assign(&mut c, intent.target, new, 0.125, true);
    let p = c.live();
    let found = evaluate_control_at(p, intent.target, at, None).unwrap();
    assert_eq!(found.host_normalized.to_bits(), 0.625_f64.to_bits());
    assert_eq!(found.contributions.len(), 1);
    assert_eq!(found.contributions[0].assignment, extra);
    let plan = ControlGraph::compile(p).unwrap();
    assert_eq!(
        plan.eval_rt_at(p, intent.target, at, None, &mut plan.scratch())
            .unwrap()
            .to_bits(),
        0.625_f64.to_bits()
    );
    // Explicit removal restores the original assignment's normal authority.
    apply(
        &mut c,
        ProjectOp::RemoveBakedAutomation {
            target: intent.target,
        },
    );
    let found = evaluate_control_at(c.live(), intent.target, at, None).unwrap();
    assert_eq!(found.contributions.len(), 2);
    assert_eq!(found.host_normalized.to_bits(), 0.625_f64.to_bits());
}

#[test]
fn bake_apply_refuses_foreign_retired_cancel_budget_and_forged_points() {
    let (mut c, intent) = fixture(project(), SourceKind::Macro { value: 0.5 }, 0.25, 0.5);
    let (foreign, _) = fixture(project(), SourceKind::Macro { value: 0.5 }, 0.25, 0.5);
    let before = c.live().clone();
    let foreign_ticket = prepare_bake(intent, &c, || false).unwrap();
    assert_eq!(
        foreign_ticket.into_command(&foreign).unwrap_err(),
        BakeApplyError::RetiredApproval
    );
    drop(prepare_bake(intent, &c, || false).unwrap());
    assert_eq!(
        prepare_bake(intent, &c, || true).unwrap_err(),
        BakeApplyError::Preview(BakePreviewError::Cancelled)
    );
    assert!(matches!(
        prepare_bake(
            BakePreviewIntent {
                max_points: 3,
                ..intent
            },
            &c,
            || false
        )
        .unwrap_err(),
        BakeApplyError::Preview(BakePreviewError::PointBudget {
            required: 4,
            limit: 3
        })
    ));
    let candidate = prepare_bake(intent, &c, || false).unwrap();
    let mut value = serde_json::to_value(candidate.baked()).unwrap();
    value["region"]["points"][0]["value"] = serde_json::json!(0.875);
    let forged = serde_json::from_value(value).unwrap();
    assert!(
        c.apply(Command {
            expected_revision: intent.revision,
            op: ProjectOp::InstallBakedAutomation {
                target: intent.target,
                region: forged
            }
        })
        .is_err()
    );
    assert_eq!(c.live(), &before);
    assert_eq!(c.live_revision(), intent.revision);
    // Failed/cancelled edits do not resurrect or unexpectedly consume another
    // revision; an actual edit and Undo irrevocably retire its approval.
    apply(
        &mut c,
        ProjectOp::SetProjectName {
            name: "changed".into(),
        },
    );
    assert!(c.undo().unwrap());
    assert_eq!(c.live(), &before);
    assert_eq!(
        candidate.into_command(&c).unwrap_err(),
        BakeApplyError::RetiredApproval
    );
}

#[test]
fn bake_apply_rejects_occupied_target_and_invalid_dangling_snapshot() {
    let (mut c, mut intent) = fixture(project(), SourceKind::Macro { value: 0.5 }, 0.25, 0.5);
    let first = prepare_bake(intent, &c, || false).unwrap();
    let stale = prepare_bake(intent, &c, || false).unwrap();
    let command = first.into_command(&c).unwrap();
    c.apply(command).unwrap();
    assert_eq!(
        stale.into_command(&c).unwrap_err(),
        BakeApplyError::RetiredApproval
    );
    intent.revision = c.live_revision();
    assert_eq!(
        prepare_bake(intent, &c, || false).unwrap_err(),
        BakeApplyError::AlreadyBaked
    );
    let mut damaged = c.live().clone();
    damaged.control.assignments.remove(&intent.assignment);
    assert!(ControlGraph::compile(&damaged).is_err());
    assert!(synvelis_project::control::bake::validate_baked_automation(&damaged).is_err());
}
#[test]
fn bake_authority_changes_identity_but_existing_branch_merge_fails_closed() {
    use synvelis_project::{
        controller::ProjectRevision,
        diff::{
            ComparisonBudget, ComparisonDomain, ComparisonDomains, ComparisonIssue, ComparisonSpec,
            DIFF_POLICY_VERSION, ObjectKind, compare_snapshots,
        },
        merge::{MergeBudget, MergeConflict, MergeInput, plan_merge},
        snapshot::{SnapshotCancel, SnapshotResolver},
    };
    let (mut c, intent) = fixture(project(), SourceKind::Macro { value: 0.5 }, 0.25, 0.5);
    let prior = c.live().clone();
    let prepared = prepare_bake(intent, &c, || false).unwrap();
    let command = prepared.into_command(&c).unwrap();
    c.apply(command).unwrap();
    let resolve = |p: &Project, revision| {
        SnapshotResolver::new()
            .capture_project(p, ProjectRevision(revision), &SnapshotCancel::new(), None)
            .unwrap()
    };
    let before = resolve(&prior, 1);
    let after = resolve(c.live(), 2);
    assert_ne!(before.identity.digest, after.identity.digest);
    let domains = ComparisonDomains([ComparisonDomain::Project].into_iter().collect());
    let spec = ComparisonSpec {
        before: before.identity.clone(),
        after: after.identity.clone(),
        policy_version: DIFF_POLICY_VERSION,
        domains: domains.clone(),
        budget: ComparisonBudget::default(),
    };
    let delta = compare_snapshots(&before, &after, &spec, &SnapshotCancel::new()).unwrap();
    assert!(delta.changes.iter().any(|change| {
        change.object.kind == ObjectKind::Project
            && change
                .evidence
                .fields
                .iter()
                .any(|f| f.field.starts_with("baked_automation"))
    }));
    let plan = plan_merge(&MergeInput {
        base: &before,
        ours: &after,
        theirs: &before,
        domains,
        budget: MergeBudget::default(),
    })
    .unwrap();
    assert!(
        plan.conflicts()
            .contains(&MergeConflict::UnsupportedProjection)
    );
    assert!(plan.unresolved().iter().any(|row| matches!(&row.issue,
        ComparisonIssue::PartialProjection { detail, .. }
        if detail == "baked-automation-merge-needs-typed-field-application")));
    assert_eq!(plan.changes(), []);
}

#[test]
fn schema_v28_default_migrates_exactly_and_cannot_claim_new_bake_authority() {
    use synvelis_project::{InMemoryStore, ProjectStore, SCHEMA_VERSION, SnapshotEnvelope};
    let (mut c, intent) = fixture(project(), SourceKind::Macro { value: 0.5 }, 0.25, 0.5);
    let original = c.live().clone();
    let store = |project: Project, version| {
        let mut store = InMemoryStore::new();
        let envelope = SnapshotEnvelope {
            schema_version: version,
            project_id: project.project_id,
            revision: intent.revision,
            project,
        };
        store
            .save(
                "bake-v29",
                intent.revision,
                &serde_json::to_vec(&envelope).unwrap(),
            )
            .unwrap();
        store
    };
    assert_eq!(SCHEMA_VERSION, 34);
    assert!(
        serde_json::to_value(&original)
            .unwrap()
            .get("baked_automation")
            .is_none()
    );
    let mut migrated = controller(project());
    migrated.load(&store(original.clone(), 28)).unwrap();
    assert_eq!(migrated.live(), &original);
    let prepared = prepare_bake(intent, &c, || false).unwrap();
    let command = prepared.into_command(&c).unwrap();
    c.apply(command).unwrap();
    let baked = c.live().clone();
    assert!(
        !serde_json::to_string(&baked.baked_automation)
            .unwrap()
            .contains("clip_scope")
    );
    let rev_before = migrated.live_revision();
    assert!(migrated.load(&store(baked.clone(), 28)).is_err());
    assert_eq!(migrated.live(), &original);
    assert_eq!(migrated.live_revision(), rev_before);
    migrated.load(&store(baked.clone(), 29)).unwrap();
    assert_eq!(migrated.live(), &baked);
}

#[test]
fn baked_snapshot_rejects_duplicate_target_keys_before_any_last_wins_decode() {
    let (mut c, intent) = fixture(project(), SourceKind::Macro { value: 0.5 }, 0.25, 0.5);
    let command = prepare_bake(intent, &c, || false)
        .unwrap()
        .into_command(&c)
        .unwrap();
    c.apply(command).unwrap();
    let wire = serde_json::to_string(c.live()).unwrap();
    let map = serde_json::to_string(&c.live().baked_automation).unwrap();
    let entry = map.strip_prefix('{').unwrap().strip_suffix('}').unwrap();
    let duplicate = wire.replacen(
        &format!("\"baked_automation\":{map}"),
        &format!("\"baked_automation\":{{{entry},{entry}}}"),
        1,
    );
    assert_ne!(duplicate, wire);
    let error = serde_json::from_str::<Project>(&duplicate).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("duplicate baked automation target"),
        "{error}"
    );
}

#[test]
fn a_baked_depth_driver_is_not_admitted_as_a_fixed_project_macro() {
    let (mut c, mut dependent, driver) = with_depth_driver(ValueKind::Continuous);
    let source = install_source(&mut c, SourceKind::Macro { value: 0.5 });
    let assignment = assign(&mut c, driver, source, 0.25, true);
    dependent.revision = c.live_revision();
    assert!(dependent.preview(&c, || false).is_ok());
    let driver_intent = BakePreviewIntent {
        target: driver,
        assignment,
        ..dependent
    };
    let command = prepare_bake(driver_intent, &c, || false)
        .unwrap()
        .into_command(&c)
        .unwrap();
    c.apply(command).unwrap();
    dependent.revision = c.live_revision();
    assert_eq!(
        dependent.preview(&c, || false),
        Err(BakePreviewError::UnsupportedAssignment)
    );
}

#[test]
fn baked_points_stay_musical_after_tempo_edit_and_original_resumes_at_end() {
    let (mut c, intent) = fixture(
        project(),
        SourceKind::StepSeq {
            values: vec![0.0, 1.0],
            step: bp(1, 2),
        },
        0.25,
        0.5,
    );
    let intent = BakePreviewIntent {
        frames: span(2, 4),
        sample_rate: 4,
        max_points: 2,
        ..intent
    };
    let command = prepare_bake(intent, &c, || false)
        .unwrap()
        .into_command(&c)
        .unwrap();
    c.apply(command).unwrap();
    let baked = c.live().baked_automation[&intent.target].clone();
    apply(
        &mut c,
        ProjectOp::AddTempoEvent {
            tick: 960,
            bpm_milli: 60_000,
        },
    );
    assert_eq!(c.live().baked_automation[&intent.target], baked);
    // Beat 1.5 used to be 0.75s. Under the new tempo it is 1s, but the
    // authored result is still fixed to the exact musical point.
    let base = TimeBase::new(1, 4).unwrap();
    let inside = ControlPosition::at(bp(3, 2), MediaTime::new(4, base));
    let outside = ControlPosition::at(bp(2, 1), MediaTime::new(6, base));
    let got = evaluate_control_at(c.live(), intent.target, inside, None).unwrap();
    assert_eq!(got.reference_source, ReferenceSource::Baked);
    assert_eq!(got.host_normalized.to_bits(), 0.75_f64.to_bits());
    let got = evaluate_control_at(c.live(), intent.target, outside, None).unwrap();
    assert_eq!(got.reference_source, ReferenceSource::Base);
    assert_eq!(got.host_normalized.to_bits(), 0.25_f64.to_bits());
    assert_eq!(got.contributions.len(), 1);
}
