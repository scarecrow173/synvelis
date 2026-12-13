//! VCSW-MERGE-01..08: headless independent contract fixtures.

#[path = "fixtures/vcs-w04/mod.rs"]
mod fixture;

use std::collections::BTreeMap;

use fixture::{BASS, DRUMS, NEW_ASSET, NEW_ID, add_asset, add_track, base, capture, rename_track};
use synvelis_project::diff::{
    AmbiguityReason, ChangeKind, ComparisonDomain, ComparisonDomains, ComparisonIssue, ObjectKind,
};
use synvelis_project::merge::{
    MergeBudget, MergeComparison, MergeConflict, MergeError, MergeInput, MergeOverall, MergeSide,
    plan_merge,
};
use synvelis_project::smf::{SmfDocument, SmfFormat, SmfTrack};
use synvelis_project::snapshot::{
    ContentDigest, FixedSnapshotLocator, ImmutableSnapshot, OpaqueStateRef, OpaqueStateStatus,
    ReadOnlyProjectProjection, SnapshotCancel, SnapshotCompleteness, SnapshotOrigin,
    SnapshotResolver, SnapshotValidation,
};
use synvelis_project::{
    CounterIdGenerator, Lane, LaneId, MidiDivision, MidiSource, ProcessorId, ProjectController,
    ProjectId, SourceId, TrackId,
};

fn input<'a>(
    snapshots: &'a [ImmutableSnapshot; 3],
    domains: &[ComparisonDomain],
) -> MergeInput<'a> {
    let [base, ours, theirs] = snapshots;
    MergeInput {
        base,
        ours,
        theirs,
        domains: ComparisonDomains(domains.iter().copied().collect()),
        budget: MergeBudget::default(),
    }
}

#[test]
fn vcsw_merge_01_non_conflicting_changes_and_explicit_scope() {
    let base = base();
    let ours = rename_track(&base, DRUMS, "new drums");
    let mut theirs = rename_track(&base, BASS, "new bass");
    theirs.name = "not in scope".into();
    let snapshots = [&base, &ours, &theirs].map(|p| capture(p, None));
    let plan = plan_merge(&input(&snapshots, &[ComparisonDomain::Arrangement])).unwrap();
    assert_eq!(plan.overall(), MergeOverall::Clean);
    assert!(plan.conflicts().is_empty() && plan.unresolved().is_empty());
    let candidates = plan
        .changes()
        .iter()
        .map(|change| {
            assert_eq!(change.kind, ChangeKind::Modified);
            assert_eq!(change.fields, ["name"]);
            assert_ne!(change.before.unwrap(), change.after.unwrap());
            (change.side, change.object.stable_id.clone())
        })
        .collect::<Vec<_>>();
    assert_eq!(
        candidates,
        [
            (MergeSide::Ours, DRUMS.to_tagged()),
            (MergeSide::Theirs, BASS.to_tagged()),
        ]
    );
    let plan = plan_merge(&input(&snapshots, &[ComparisonDomain::Project])).unwrap();
    assert_eq!(plan.changes().len(), 1);
    assert_eq!(plan.changes()[0].object.kind, ObjectKind::Project);
    assert_eq!(plan.changes()[0].side, MergeSide::Theirs);
    let empty = plan_merge(&input(&snapshots, &[])).unwrap();
    assert_eq!(empty.overall(), MergeOverall::Unknown);
    assert!(empty.changes().is_empty() && empty.conflicts().is_empty());
}

#[test]
fn vcsw_merge_01_disjoint_fields_preserve_canonical_change_kinds() {
    let mut base = base();
    let lanes = [LaneId::new(10), LaneId::new(11)];
    for id in lanes {
        base.lanes.insert(
            id,
            Lane {
                id,
                track_id: DRUMS,
                clip_ids: vec![],
            },
        );
    }
    base.tracks.get_mut(&DRUMS).unwrap().lane_ids = lanes.to_vec();
    base.id_watermark = 12;
    let ours = rename_track(&base, DRUMS, "ours");
    let mut theirs = base.clone();
    theirs.tracks.get_mut(&DRUMS).unwrap().lane_ids.reverse();
    let snapshots = [&base, &ours, &theirs].map(|p| capture(p, None));
    let plan = plan_merge(&input(&snapshots, &[ComparisonDomain::Arrangement])).unwrap();
    assert_eq!(plan.overall(), MergeOverall::Clean);
    assert_eq!(plan.changes().len(), 2);
    assert!(
        plan.changes()
            .iter()
            .all(|change| change.object.stable_id == DRUMS.to_tagged())
    );
    assert_eq!(plan.changes()[0].kind, ChangeKind::Modified);
    assert_eq!(plan.changes()[0].fields, ["name"]);
    assert_eq!(plan.changes()[1].kind, ChangeKind::Reordered);
    assert_eq!(plan.changes()[1].fields, ["lane_ids"]);
}

#[test]
fn vcsw_merge_02_both_modified_does_not_pick_a_winner() {
    let base = base();
    let ours = rename_track(&base, DRUMS, "ours");
    for name in ["theirs", "ours"] {
        let theirs = rename_track(&base, DRUMS, name);
        let snapshots = [&base, &ours, &theirs].map(|p| capture(p, None));
        let plan = plan_merge(&input(&snapshots, &[ComparisonDomain::Arrangement])).unwrap();
        assert_eq!(plan.overall(), MergeOverall::Conflicted);
        assert!(
            matches!(plan.conflicts(), [MergeConflict::BothModified(object)]
            if object.stable_id == DRUMS.to_tagged())
        );
        assert_eq!(plan.changes(), []);
    }
}

#[test]
fn vcsw_merge_03_delete_vs_modify_and_common_deletion() {
    let base = base();
    let mut deletion = base.clone();
    deletion.tracks.remove(&DRUMS);
    let edit = rename_track(&base, DRUMS, "edited");
    for (ours, theirs) in [(&deletion, &edit), (&edit, &deletion)] {
        let snapshots = [&base, ours, theirs].map(|p| capture(p, None));
        let plan = plan_merge(&input(&snapshots, &[ComparisonDomain::Arrangement])).unwrap();
        assert_eq!(plan.overall(), MergeOverall::Conflicted);
        assert!(
            matches!(plan.conflicts(), [MergeConflict::DeleteVsModify(object)]
            if object.stable_id == DRUMS.to_tagged())
        );
        assert_eq!(plan.changes(), []);
    }
    let snapshots = [&base, &deletion, &deletion].map(|p| capture(p, None));
    let plan = plan_merge(&input(&snapshots, &[ComparisonDomain::Arrangement])).unwrap();
    assert_eq!(plan.overall(), MergeOverall::Clean);
    assert_eq!(plan.changes().len(), 1);
    assert_eq!(plan.changes()[0].kind, ChangeKind::Removed);
    assert_eq!(plan.changes()[0].after, None);
}

#[test]
fn vcsw_merge_04_ambiguous_creation_lineage_and_cross_project() {
    let base = base();
    let mut new_track = base.clone();
    add_track(&mut new_track, TrackId::new(NEW_ID), "new");
    let snapshots = [&base, &new_track, &new_track].map(|p| capture(p, None));
    let plan = plan_merge(&input(&snapshots, &[ComparisonDomain::Arrangement])).unwrap();
    assert!(
        matches!(plan.conflicts(), [MergeConflict::AmbiguousIdentity(object)]
        if object.stable_id == TrackId::new(NEW_ID).to_tagged())
    );
    assert_eq!(plan.changes(), []);

    let mut new_asset = base.clone();
    add_asset(&mut new_asset);
    let snapshots =
        [&base, &new_track, &new_asset].map(|p| capture(p, Some(&fixture::PresentAsset)));
    let plan = plan_merge(&input(
        &snapshots,
        &[ComparisonDomain::Arrangement, ComparisonDomain::Media],
    ))
    .unwrap();
    assert_eq!(plan.overall(), MergeOverall::Conflicted);
    assert_eq!(plan.changes(), []);
    assert!(
        plan.unresolved()
            .iter()
            .any(|row| row.comparison == MergeComparison::OursTheirs
                && matches!(
                    row.issue,
                    ComparisonIssue::AmbiguousIdentity {
                        reason: AmbiguityReason::CrossKindId,
                        ..
                    }
                ))
    );

    let mut foreign = base.clone();
    foreign.project_id = ProjectId::new(99);
    let snapshots = [&base, &new_track, &foreign].map(|p| capture(p, None));
    let plan = plan_merge(&input(&snapshots, &[ComparisonDomain::Arrangement])).unwrap();
    assert!(
        matches!(plan.conflicts(), [MergeConflict::AmbiguousIdentity(object)]
        if object.kind == ObjectKind::Project)
    );
    assert_eq!(plan.changes(), []);
}

#[test]
fn vcsw_merge_05_opaque_plugin_is_not_resolved_by_digest_equality() {
    // Same degraded manifest pattern as VCS-02: no plugin host is needed.
    let base = capture(&base(), None);
    let mut ours = base.clone();
    let processor_id = ProcessorId::new(7);
    ours.opaque_state.push(OpaqueStateRef {
        processor_id,
        descriptor: Some("PRIVATE-PLUGIN-DESCRIPTOR".into()),
        status: OpaqueStateStatus::Unknown,
    });
    ours.completeness = SnapshotCompleteness::Partial;
    ours.validation = SnapshotValidation::Degraded;
    let snapshots = [base.clone(), ours.clone(), ours];
    let plan = plan_merge(&input(&snapshots, &[ComparisonDomain::Routing])).unwrap();
    assert_eq!(plan.overall(), MergeOverall::Conflicted);
    assert_eq!(
        plan.conflicts(),
        [MergeConflict::OpaquePluginState(processor_id)]
    );
    assert_eq!(plan.changes(), []);
    assert!(plan.unresolved().iter().any(|row| matches!(
        row.issue,
        ComparisonIssue::MissingOpaqueState {
            status: OpaqueStateStatus::Unknown,
            ..
        }
    )));
    let clean = plan_merge(&input(
        &[base.clone(), base.clone(), base],
        &[ComparisonDomain::Routing],
    ))
    .unwrap();
    assert_ne!(
        plan.digest(),
        clean.digest(),
        "manifest observations affect the plan"
    );
}

#[test]
fn vcsw_merge_06_missing_asset_and_unknown_evidence_are_distinct() {
    let mut base = base();
    add_asset(&mut base);
    let theirs = rename_track(&base, BASS, "otherwise clean");
    let present = capture(&base, Some(&fixture::PresentAsset));
    let missing = capture(&base, Some(&fixture::MissingAsset));
    let unknown = capture(&base, None);
    let theirs = capture(&theirs, Some(&fixture::PresentAsset));
    let domains = [ComparisonDomain::Media, ComparisonDomain::Arrangement];
    let plan = plan_merge(&input(
        &[present.clone(), missing, theirs.clone()],
        &domains,
    ))
    .unwrap();
    assert_eq!(plan.overall(), MergeOverall::Conflicted);
    assert_eq!(plan.conflicts(), [MergeConflict::MissingAsset(NEW_ASSET)]);
    assert_eq!(plan.changes(), []);
    let plan = plan_merge(&input(&[present, unknown, theirs], &domains)).unwrap();
    assert_eq!(plan.overall(), MergeOverall::Unknown);
    assert!(plan.conflicts().is_empty() && plan.changes().is_empty());
    assert!(plan.unresolved().iter().any(|row| matches!(
        row.issue,
        ComparisonIssue::UnresolvedSource {
            asset_id: NEW_ASSET,
            ..
        }
    )));
}

#[test]
fn vcsw_merge_06_digest_only_edits_are_not_mislabeled_as_field_overlap() {
    let mut base = base();
    let id = SourceId::new(NEW_ID);
    base.id_watermark = NEW_ID + 1;
    base.midi_sources.insert(
        id,
        MidiSource {
            id,
            division: MidiDivision::ppqn(480).unwrap(),
            notes: BTreeMap::new(),
        },
    );
    base.smf_documents.insert(
        id,
        SmfDocument {
            format: SmfFormat::Format0,
            division: 480,
            tracks: vec![SmfTrack::default()],
            provenance: None,
        },
    );
    let head = |division| {
        let mut project = base.clone();
        project.smf_documents.get_mut(&id).unwrap().division = division;
        project.midi_sources.get_mut(&id).unwrap().division = MidiDivision::ppqn(division).unwrap();
        project
    };
    let snapshots = [&base, &head(240), &head(960)].map(|p| capture(p, None));
    let plan = plan_merge(&input(&snapshots, &[ComparisonDomain::Media])).unwrap();
    assert_eq!(plan.overall(), MergeOverall::Conflicted);
    assert!(plan.conflicts().iter().any(|conflict| matches!(
        conflict, MergeConflict::UnknownChange(object) if object.kind == ObjectKind::SmfDocument
    )));
    assert!(!plan.conflicts().iter().any(|conflict| matches!(
        conflict, MergeConflict::BothModified(object) if object.kind == ObjectKind::SmfDocument
    )));
    assert_eq!(plan.changes(), []);
}

#[test]
fn vcsw_merge_07_schema_projection_and_uncovered_changes_are_not_clean() {
    let project = base();
    let base = capture(&project, None);
    let mut old = base.clone();
    old.identity.schema_version = 5;
    old.identity.digest = ContentDigest::sha256(b"hypothetical pre-routing envelope");
    old.projection = ReadOnlyProjectProjection::new(5, project.clone());
    let domains = [ComparisonDomain::Routing];
    let mismatch =
        plan_merge(&input(&[base.clone(), old.clone(), base.clone()], &domains)).unwrap();
    assert_eq!(mismatch.conflicts(), [MergeConflict::SchemaMismatch]);
    assert_eq!(mismatch.changes(), []);
    let mut projection = base.clone();
    projection.identity.projection_version += 1;
    let mismatch = plan_merge(&input(&[base.clone(), projection, base.clone()], &domains)).unwrap();
    assert_eq!(mismatch.conflicts(), [MergeConflict::UnsupportedProjection]);
    let mut old_edit = old.clone();
    old_edit.identity.digest = ContentDigest::sha256(b"another pre-routing envelope");
    let partial = plan_merge(&input(&[old.clone(), old_edit, old], &domains)).unwrap();
    assert_eq!(partial.conflicts(), [MergeConflict::UnsupportedProjection]);
    assert!(partial.unresolved().iter().any(|row| matches!(
        row.issue,
        ComparisonIssue::PartialProjection {
            domain: ComparisonDomain::Routing,
            ..
        }
    )));
    let mut render_policy = project;
    render_policy.render_policy = Some(serde_json::json!({"future-policy": true}));
    let changed = capture(&render_policy, None);
    let partial = plan_merge(&input(
        &[base.clone(), changed, base],
        &[ComparisonDomain::Project],
    ))
    .unwrap();
    assert_eq!(partial.conflicts(), [MergeConflict::UnsupportedProjection]);
    assert_eq!(partial.changes(), []);
}

#[test]
fn vcsw_merge_08_read_only_oracle_deterministic_digest_and_budgets() {
    let project = base();
    let controller = ProjectController::new(project.clone(), Box::new(CounterIdGenerator::new(4)));
    let resolver = SnapshotResolver::new();
    let capture_live = || {
        resolver
            .capture_live(
                &controller,
                controller.live_revision(),
                &SnapshotCancel::new(),
                None,
            )
            .unwrap()
    };
    let mut base = capture_live();
    base.origin = SnapshotOrigin::VcsCommitted;
    base.identity.source = base.origin;
    base.identity.locator = FixedSnapshotLocator::VcsCommitted {
        repository_id: "PRIVATE-REPOSITORY".into(),
        fixed_revision: "PRIVATE-FIXED-REVISION".into(),
        project_path: "PRIVATE-PROJECT-PATH".into(),
    };
    let snapshots = [
        base,
        capture(&rename_track(&project, DRUMS, "PRIVATE-TRACK-NAME"), None),
        capture(&rename_track(&project, BASS, "theirs"), None),
    ];
    let projection_bytes =
        |snap: &ImmutableSnapshot| serde_json::to_vec(snap.projection.project()).unwrap();
    let before = snapshots
        .each_ref()
        .map(|snap| (snap.identity.clone(), projection_bytes(snap)));
    let mut request = input(&snapshots, &[ComparisonDomain::Arrangement]);
    let first = plan_merge(&request).unwrap();
    assert_ne!(first.changes().len(), 0);
    assert_eq!(first, plan_merge(&request).unwrap());
    assert_eq!(
        first.identities(),
        &before.clone().map(|(identity, _)| identity)
    );
    assert_eq!(format!("{request:?}"), "MergeInput([redacted])");
    assert_eq!(format!("{first:?}"), "MergePlan([redacted])");
    for (budget, expected) in [
        (
            MergeBudget {
                max_input_bytes: 64,
                ..MergeBudget::default()
            },
            "max_input_bytes",
        ),
        (
            MergeBudget {
                max_entities: 0,
                ..MergeBudget::default()
            },
            "max_entities",
        ),
        (
            MergeBudget {
                max_rows: 1,
                ..MergeBudget::default()
            },
            "max_rows",
        ),
        (
            MergeBudget {
                max_plan_bytes: 64,
                ..MergeBudget::default()
            },
            "max_plan_bytes",
        ),
    ] {
        request.budget = budget;
        assert_eq!(
            plan_merge(&request),
            Err(MergeError::BudgetExceeded { limit: expected })
        );
    }
    let swapped = [
        snapshots[0].clone(),
        snapshots[2].clone(),
        snapshots[1].clone(),
    ];
    assert_ne!(
        first.digest(),
        plan_merge(&input(&swapped, &[ComparisonDomain::Arrangement]))
            .unwrap()
            .digest()
    );
    assert_eq!(
        before,
        snapshots
            .each_ref()
            .map(|snap| (snap.identity.clone(), projection_bytes(snap)))
    );
    assert_eq!(controller.live_revision().0, 0);
    assert_eq!(controller.live(), &project);
    assert_eq!(capture_live().identity.digest, snapshots[0].identity.digest);
}

#[test]
fn vcsw_merge_08_bounds_deep_input_before_diff_even_outside_scope() {
    let base = capture(&base(), None);
    let mut project = base.projection.project().clone();
    let deep = (0..200).fold(serde_json::Value::Null, |child, _| {
        serde_json::Value::Array(vec![child])
    });
    project.render_policy = Some(deep);
    let mut deep = base.clone();
    deep.projection = ReadOnlyProjectProjection::new(deep.identity.schema_version, project);
    let snapshots = [base.clone(), base, deep];
    let plan = plan_merge(&input(&snapshots, &[ComparisonDomain::Arrangement]));
    assert_eq!(
        plan,
        Err(MergeError::BudgetExceeded {
            limit: "max_input_depth"
        })
    );
}
