//! #1056: persisted identity, tempo/PPQN movement, proposal CAS and undo.
use synvelis_project::{
    Asset, AssetId, Command, CounterIdGenerator, CueId, Error, InMemoryStore, Project,
    ProjectController, ProjectId, ProjectOp, ProjectRevision, ProjectStore, SCHEMA_VERSION,
    SnapshotEnvelope, Source, SourceFrame, SourceId, SourceRange, SourceState,
    cue::{CueAnchor as A, CueExtent as E, CueOrigin as O, CueV1, EditCue},
    diff::{ComparisonEquality, ComparisonSpec, compare_snapshots},
    ppqn::PpqnConversionPolicy,
    snapshot::{SnapshotCancel, SnapshotResolver},
};

fn c() -> ProjectController {
    ProjectController::new(
        Project::new(ProjectId::new(123), "cues"),
        Box::new(CounterIdGenerator::new(1)),
    )
}
fn abs(frame: i64) -> A {
    A::Absolute {
        frame,
        rate: 48_000,
    }
}
fn beat(tick: i64) -> A {
    A::Musical { tick, ppqn: 960 }
}
fn point(anchor: A) -> CueV1 {
    CueV1 {
        label: "take".into(),
        anchor,
        extent: E::Point,
        origin: O::Manual,
    }
}
fn range(anchor: A, end: A) -> CueV1 {
    CueV1 {
        extent: E::Range(end),
        ..point(anchor)
    }
}

#[test]
fn clock_and_musical_anchors_survive_tempo_and_explicit_ppqn_edits() {
    let mut c = c();
    c.insert_cues(
        c.live_revision(),
        &[point(abs(24000)), range(beat(960), beat(1920))],
    )
    .unwrap();
    let view = c.live().project_cues(48_000, 0..100_000).unwrap();
    assert_eq!(
        view.iter().map(|p| p.start).collect::<Vec<_>>(),
        [24000, 24000]
    );
    assert_eq!(view[1].end, Some(48000));
    assert!(view[0].id < view[1].id);
    let mut slower = c.live().clone();
    slower.tempo_map.tempo_events[0].bpm_milli = 60000;
    let later = slower.project_cues(48_000, 0..100_000).unwrap();
    assert_eq!(
        later.iter().map(|p| p.start).collect::<Vec<_>>(),
        [24000, 48000]
    );
    assert_eq!(later[1].end, Some(96000));
    c.apply(Command {
        expected_revision: c.live_revision(),
        op: ProjectOp::SetProjectPpqn {
            old_ppqn: 960,
            new_ppqn: 480,
            policy: PpqnConversionPolicy::Exact,
        },
    })
    .unwrap();
    assert_eq!(c.live().project_cues(48_000, 0..100_000).unwrap(), view);
    assert_eq!(
        c.live().cues[&view[1].id].anchor,
        A::Musical {
            tick: 480,
            ppqn: 480
        }
    );
}

#[test]
fn ordered_half_open_intersection_and_atomic_rejection() {
    let mut c = c();
    c.insert_cues(
        c.live_revision(),
        &[
            point(abs(199)),
            point(abs(200)),
            range(abs(10), abs(100)),
            range(abs(50), abs(120)),
            point(abs(199)),
        ],
    )
    .unwrap();
    let pts = c.live().project_cues(48_000, 100..200).unwrap();
    assert_eq!(
        pts.iter().map(|p| p.start).collect::<Vec<_>>(),
        [50, 199, 199]
    );
    assert_ne!(pts[1].id, pts[2].id);
    let revision = c.live_revision();
    let before = c.live().clone();
    for bad in [
        range(abs(5), abs(5)),
        range(abs(11), abs(10)),
        range(abs(5), beat(6)),
        range(
            abs(1),
            A::Absolute {
                frame: 42,
                rate: 32000,
            },
        ),
        point(A::Absolute { frame: 1, rate: 0 }),
        point(A::Absolute {
            frame: i64::MAX,
            rate: 1,
        }),
        point(A::Musical { tick: 1, ppqn: 480 }),
    ] {
        assert!(c.insert_cues(revision, &[point(abs(3)), bad]).is_err());
        assert_eq!(c.live(), &before);
        assert_eq!(c.live_revision(), revision);
    }
    c.apply(Command {
        expected_revision: revision,
        op: EditCue {
            id: pts[1].id,
            replacement: None,
        },
    })
    .unwrap();
    assert!(!c.live().cues.contains_key(&pts[1].id));
    assert!(c.undo().unwrap());
    assert_eq!(c.live().cues, before.cues);
}

#[test]
fn source_and_revision_pins_precede_adoption_double_click_is_stale() {
    let mut p = Project::new(ProjectId::new(1), "take");
    let asset_id = AssetId::new(1);
    let source_id = SourceId::new(2);
    p.assets.insert(
        asset_id,
        Asset {
            id: asset_id,
            digest: "aa".into(),
        },
    );
    p.sources.insert(
        source_id,
        Source {
            id: source_id,
            asset_id,
            content_digest: "aa".into(),
            state: SourceState::Verified,
        },
    );
    let mut c = ProjectController::new(p, Box::new(CounterIdGenerator::new(3)));
    let rev = c.live_revision();
    let propose = |digest: &str| CueV1 {
        origin: O::Analysis {
            source_id,
            source_digest: digest.into(),
            span: SourceRange::try_new(
                SourceFrame::new(20).unwrap(),
                SourceFrame::new(40).unwrap(),
            )
            .unwrap(),
            algorithm: "quiet/v1".into(),
            revision: rev,
        },
        ..range(abs(31), abs(51))
    };
    assert!(c.insert_cues(rev, &[propose("bb")]).is_err());
    let selection = [propose("aa")];
    c.insert_cues(rev, &selection).unwrap();
    assert!(matches!(
        c.insert_cues(rev, &selection),
        Err(Error::StaleRevision { .. })
    ));
    assert_eq!(c.live().cues.len(), 1);
    c.undo().unwrap();
    assert!(c.live().cues.is_empty());
    c.apply(Command {
        expected_revision: c.live_revision(),
        op: ProjectOp::AddTempoEvent {
            tick: 10,
            bpm_milli: 100_000,
        },
    })
    .unwrap();
    assert!(c.insert_cues(c.live_revision(), &selection).is_err());
}

#[test]
fn v17_is_empty_v18_preserves_undo_and_diff_exposes_identity() {
    let mut c = c();
    let mut store = InMemoryStore::new();
    let mut old = c.live().clone();
    old.id_watermark = 1;
    let envelope = SnapshotEnvelope {
        project_id: old.project_id,
        revision: ProjectRevision(0),
        schema_version: 17,
        project: old,
    };
    let bytes = serde_json::to_vec(&envelope).unwrap();
    assert!(
        serde_json::from_slice::<serde_json::Value>(&bytes).unwrap()["project"]
            .get("cues")
            .is_none()
    );
    store
        .save(&envelope.project_id.to_tagged(), ProjectRevision(0), &bytes)
        .unwrap();
    c.load(&store).unwrap();
    assert!(c.live().cues.is_empty());
    c.insert_cues(c.live_revision(), &[point(abs(11))]).unwrap();
    let capture = |c: &ProjectController| {
        SnapshotResolver::new()
            .capture_project(c.live(), c.live_revision(), &SnapshotCancel::new(), None)
            .unwrap()
    };
    let a = capture(&c);
    c.insert_cues(c.live_revision(), &[range(abs(10), abs(20))])
        .unwrap();
    let b = capture(&c);
    let spec = ComparisonSpec::new(a.identity.clone(), b.identity.clone());
    let cs = compare_snapshots(&a, &b, &spec, &SnapshotCancel::new()).unwrap();
    assert_eq!(cs.overall, ComparisonEquality::Different);
    assert_eq!(b.identity.schema_version, SCHEMA_VERSION);
    assert!(
        cs.changes
            .iter()
            .flat_map(|v| &v.evidence.fields)
            .any(|f| f.field.contains(&CueId::new(2).to_tagged()))
    );
    c.undo().unwrap();
    c.save(&mut store).unwrap();
    c.load(&store).unwrap();
    assert_eq!(c.live().cues, a.projection.project().cues);
}

#[test]
fn prior_schema_and_malformed_anchors_cannot_replace_live_state() {
    let mut c = c();
    let before = c.live().clone();
    for (schema_version, cue) in [
        (17, point(abs(42))),
        (SCHEMA_VERSION, range(abs(5), abs(5))),
    ] {
        let mut project = before.clone();
        project.cues.insert(CueId::new(1), cue);
        project.id_watermark = 2;
        let envelope = SnapshotEnvelope {
            project_id: before.project_id,
            revision: ProjectRevision(5),
            schema_version,
            project,
        };
        let mut store = InMemoryStore::new();
        store
            .save(
                &before.project_id.to_tagged(),
                envelope.revision,
                &serde_json::to_vec(&envelope).unwrap(),
            )
            .unwrap();
        assert!(c.load(&store).is_err());
        assert_eq!(c.live(), &before);
        assert_eq!(c.live_revision(), ProjectRevision(0));
    }
}

#[test]
fn cue_only_fork_cannot_claim_clean_merge_when_legacy_apply_would_drop_it() {
    use synvelis_project::{
        diff::{ComparisonDomain, ComparisonDomains, ComparisonIssue},
        merge::{MergeBudget, MergeConflict, MergeInput, MergeOverall, plan_merge},
    };
    let mut c = c();
    let capture = |c: &ProjectController| {
        SnapshotResolver::new()
            .capture_project(c.live(), c.live_revision(), &SnapshotCancel::new(), None)
            .unwrap()
    };
    let base = capture(&c);
    c.insert_cues(c.live_revision(), &[point(abs(11))]).unwrap();
    let changed = capture(&c);
    for (ours, theirs) in [(&changed, &base), (&base, &changed)] {
        let plan = plan_merge(&MergeInput {
            base: &base,
            ours,
            theirs,
            domains: ComparisonDomains([ComparisonDomain::Project].into_iter().collect()),
            budget: MergeBudget::default(),
        })
        .unwrap();
        assert_ne!(plan.overall(), MergeOverall::Clean);
        assert_eq!(plan.conflicts(), [MergeConflict::UnsupportedProjection]);
        assert_eq!(plan.changes(), []);
        assert!(plan.unresolved().iter().any(|row| matches!(
            &row.issue,
            ComparisonIssue::PartialProjection {
                domain: ComparisonDomain::Project,
                detail,
            } if detail == "cue-merge-needs-typed-field-application"
        )));
    }
}
