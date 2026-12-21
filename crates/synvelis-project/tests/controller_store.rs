//! AC7/AC8/AC9/AC12: atomic commands, undo/redo, schema enforcement,
//! save/reload, and the verified-source reference port.

use synvelis_project::*;

fn controller() -> ProjectController {
    ProjectController::new(
        Project::new(ProjectId::new(0), "p"),
        Box::new(CounterIdGenerator::new(1)),
    )
}

fn cmd(c: &ProjectController, op: ProjectOp) -> Command<ProjectOp> {
    Command {
        expected_revision: c.live_revision(),
        op,
    }
}

#[test]
fn stale_revision_and_invalid_target_are_rejected_atomically() {
    let mut c = controller();
    let rev0 = c.live_revision();
    // Stale expected revision (we are at 0, claim 5).
    let stale = Command {
        expected_revision: ProjectRevision(5),
        op: ProjectOp::AddTrack { name: "t".into() },
    };
    assert!(matches!(c.apply(stale), Err(Error::StaleRevision { .. })));
    assert_eq!(c.live_revision(), rev0);
    assert!(c.live().tracks.is_empty());
    // Invalid target: removing a track that does not exist.
    let bad = cmd(
        &c,
        ProjectOp::RemoveTrack {
            track_id: TrackId::new(999),
        },
    );
    assert!(matches!(c.apply(bad), Err(Error::NotFound(_))));
    assert_eq!(c.live_revision(), rev0); // no partial application
    assert!(c.live().tracks.is_empty());
}

#[test]
fn apply_advances_revision_and_is_atomic() {
    let mut c = controller();
    c.apply(cmd(&c, ProjectOp::AddTrack { name: "a".into() }))
        .unwrap();
    assert_eq!(c.live_revision(), ProjectRevision(1));
    assert_eq!(c.live().tracks.len(), 1);
    // Invalid op: AddLane on missing track — nothing changes.
    let bad = cmd(
        &c,
        ProjectOp::AddLane {
            track_id: TrackId::new(42),
        },
    );
    assert!(c.apply(bad).is_err());
    assert_eq!(c.live_revision(), ProjectRevision(1));
    assert!(c.live().lanes.is_empty());
}

fn routing_connection_fixture() -> (ProjectController, RoutingConnection, SemanticPortId) {
    let mut c = controller();
    c.apply(cmd(
        &c,
        ProjectOp::AddTrack {
            name: "track".into(),
        },
    ))
    .unwrap();
    let track_id = *c.live().tracks.keys().next().unwrap();
    c.apply(cmd(&c, ProjectOp::AddTrackStrip { track_id }))
        .unwrap();
    let existing = c
        .live()
        .routing
        .connections
        .values()
        .next()
        .unwrap()
        .clone();
    c.apply(cmd(
        &c,
        ProjectOp::AddBus {
            kind: BusKind::Return,
            name: "return".into(),
        },
    ))
    .unwrap();
    let bus = c
        .live()
        .routing
        .buses
        .values()
        .find(|bus| bus.kind == BusKind::Return)
        .unwrap();
    let input = c.live().routing.strips[&bus.strip]
        .port_ids
        .iter()
        .copied()
        .find(|id| c.live().routing.ports[id].direction == PortDirection::Input)
        .unwrap();
    (c, existing, input)
}

fn add_main(source: SemanticPortId, destination: SemanticPortId) -> ProjectOp {
    ProjectOp::AddConnection {
        source,
        destination,
        kind: ConnectionKind::Main,
        channel_map: None,
    }
}

#[test]
fn direct_duplicate_connection_leaves_the_snapshot_watermark_and_bytes_unchanged() {
    let (mut c, edge, return_input) = routing_connection_fixture();
    c.apply(cmd(
        &c,
        ProjectOp::SetProjectName {
            name: "future name".into(),
        },
    ))
    .unwrap();
    assert!(c.undo().unwrap()); // keep real Redo content present during the rejection
    let reservation = c.draw_raw_id(); // an explicit reservation made before the command
    let next_raw = c.peek_raw_id();
    assert_eq!(next_raw, reservation + 1);
    let mut store = InMemoryStore::new();
    let saved = c.save(&mut store).unwrap();
    let before = store.read_snapshot(&saved.head).unwrap();
    let live = c.live().clone();
    let history: Vec<_> = c.history_states().cloned().collect();
    let revision = c.live_revision();

    let operation = add_main(edge.source, edge.destination);
    let error = Error::Validation(format!(
        "duplicate connection {} -> {}",
        edge.source, edge.destination
    ));
    assert_eq!(c.apply(cmd(&c, operation)), Err(error));
    assert_eq!(c.live(), &live);
    assert_eq!(c.live_revision(), revision);
    assert_eq!(c.saved(), Some(&saved));
    assert_eq!(c.history_states().cloned().collect::<Vec<_>>(), history);
    assert_eq!(
        c.snapshot_id_watermark(),
        next_raw,
        "a rejected edge must not consume an ID"
    );
    assert_eq!(c.save(&mut store).unwrap(), saved);
    assert_eq!(store.read_snapshot(&saved.head).unwrap(), before);

    c.apply(cmd(&c, add_main(edge.source, return_input)))
        .unwrap();
    let issued = RoutingConnectionId::new(next_raw);
    assert_eq!(
        c.live().routing.connections[&issued].destination,
        return_input
    );
}

#[test]
fn composite_can_add_a_replacement_before_removing_the_previous_edge() {
    let (mut c, edge, _) = routing_connection_fixture();
    let next_raw = c.peek_raw_id();
    let revision = c.live_revision();
    let before = c.live().clone();
    c.apply(cmd(
        &c,
        ProjectOp::Composite {
            ops: vec![
                add_main(edge.source, edge.destination),
                ProjectOp::RemoveConnection {
                    connection_id: edge.id,
                },
            ],
        },
    ))
    .unwrap();
    assert_eq!(c.live_revision().0, revision.0 + 1);
    assert!(!c.live().routing.connections.contains_key(&edge.id));
    assert_eq!(
        c.live().routing.connections[&RoutingConnectionId::new(next_raw)].destination,
        edge.destination
    );
    assert!(c.undo().unwrap());
    assert_eq!(c.live(), &before);
}

#[test]
fn main_connection_can_share_endpoints_with_parallel_sends() {
    let (mut c, edge, return_input) = routing_connection_fixture();
    for tap in [SendTap::PostFader, SendTap::PreFader] {
        c.apply(cmd(
            &c,
            ProjectOp::AddSend {
                source: edge.source,
                destination: return_input,
                tap,
                gain_target: None,
            },
        ))
        .unwrap();
    }
    c.apply(cmd(&c, add_main(edge.source, return_input)))
        .unwrap();
    assert_eq!(
        c.live()
            .routing
            .connections
            .values()
            .filter(|conn| { conn.source == edge.source && conn.destination == return_input })
            .count(),
        3
    );
}

#[test]
fn undo_redo_issue_new_revisions_and_keep_saved_intact() {
    let mut c = controller();
    c.apply(cmd(&c, ProjectOp::AddTrack { name: "a".into() }))
        .unwrap();
    let mut store = InMemoryStore::new();
    let saved = c.save(&mut store).unwrap();
    assert_eq!(saved.revision, ProjectRevision(1));

    c.apply(cmd(&c, ProjectOp::AddTrack { name: "b".into() }))
        .unwrap();
    assert_eq!(c.live().tracks.len(), 2);
    assert!(c.undo().unwrap());
    // Content reverted but revision advanced, saved untouched.
    assert_eq!(c.live().tracks.len(), 1);
    assert_eq!(c.live_revision(), ProjectRevision(3));
    assert_eq!(c.saved().unwrap().revision, ProjectRevision(1));

    assert!(c.redo().unwrap());
    assert_eq!(c.live().tracks.len(), 2);
    assert_eq!(c.live_revision(), ProjectRevision(4));

    // A fresh command clears redo.
    assert!(c.undo().unwrap());
    c.apply(cmd(
        &c,
        ProjectOp::SetProjectName {
            name: "renamed".into(),
        },
    ))
    .unwrap();
    assert!(!c.redo().unwrap()); // stack was cleared
    // Empty undo history drains to false.
    while c.undo().unwrap() {}
}

#[test]
fn save_reload_preserves_identity_ids_and_revision() {
    let mut c = controller();
    c.apply(cmd(
        &c,
        ProjectOp::RegisterAsset {
            digest: "d1".into(),
        },
    ))
    .unwrap();
    c.apply(cmd(
        &c,
        ProjectOp::RegisterSource {
            asset_id: *c.live().assets.keys().next().unwrap(),
            content_digest: "d1".into(),
        },
    ))
    .unwrap();
    c.apply(cmd(
        &c,
        ProjectOp::RegisterClockEpoch {
            description: "clk".into(),
        },
    ))
    .unwrap();
    let mut store = InMemoryStore::new();
    c.save(&mut store).unwrap();

    let mut c2 = controller();
    c2.load(&store).unwrap();
    assert_eq!(c.live(), c2.live());
    assert_eq!(c.live_revision(), c2.live_revision());
    assert_eq!(c2.saved().unwrap().head, c.saved().unwrap().head);
    // All stable IDs identical.
    assert_eq!(
        c.live().sources.keys().next().unwrap(),
        c2.live().sources.keys().next().unwrap()
    );
    assert_eq!(
        c.live().clock_epochs.keys().next().unwrap(),
        c2.live().clock_epochs.keys().next().unwrap()
    );
    // Undo history cleared after load.
    assert!(!c2.undo().unwrap());
}

#[test]
fn unknown_schema_and_corrupt_snapshots_are_rejected() {
    let mut c = controller();
    c.apply(cmd(&c, ProjectOp::AddTrack { name: "x".into() }))
        .unwrap();
    let mut store = InMemoryStore::new();
    c.save(&mut store).unwrap();

    // Craft an unsupported schema version through the store bytes.
    let head = store.head().unwrap().unwrap();
    let bytes = store.read_snapshot(&head).unwrap();
    let mut env: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    env["schema_version"] = serde_json::json!(99);
    store
        .save("p", ProjectRevision(9), &serde_json::to_vec(&env).unwrap())
        .unwrap();
    let mut c2 = controller();
    assert!(matches!(
        c2.load(&store),
        Err(Error::UnsupportedSchema { found: 99 })
    ));
    // Live state untouched by the failed load.
    assert_eq!(c2.live_revision(), ProjectRevision(0));

    // Unknown top-level field is rejected (deny_unknown_fields).
    let mut env2: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    env2["mystery"] = serde_json::json!(1);
    store
        .save(
            "p",
            ProjectRevision(10),
            &serde_json::to_vec(&env2).unwrap(),
        )
        .unwrap();
    assert!(c2.load(&store).is_err());
    assert_eq!(c2.live_revision(), ProjectRevision(0));

    // Truncated JSON also fails without touching live state.
    store
        .save("p", ProjectRevision(11), &bytes[..bytes.len() / 2])
        .unwrap();
    assert!(c2.load(&store).is_err());
    assert_eq!(c2.live_revision(), ProjectRevision(0));
}

#[test]
fn source_state_is_forward_only_and_carries_no_media() {
    let mut c = controller();
    c.apply(cmd(&c, ProjectOp::RegisterAsset { digest: "d".into() }))
        .unwrap();
    let asset_id = *c.live().assets.keys().next().unwrap();
    c.apply(cmd(
        &c,
        ProjectOp::RegisterSource {
            asset_id,
            content_digest: "d".into(),
        },
    ))
    .unwrap();
    let source_id = *c.live().sources.keys().next().unwrap();
    assert_eq!(c.live().sources[&source_id].state, SourceState::Imported);

    // Skip ahead or backward: rejected.
    assert!(
        c.apply(cmd(
            &c,
            ProjectOp::SetSourceState {
                source_id,
                state: SourceState::Saved,
            }
        ))
        .is_err()
    );
    c.apply(cmd(
        &c,
        ProjectOp::SetSourceState {
            source_id,
            state: SourceState::Verified,
        },
    ))
    .unwrap();
    // States are distinct: Imported != Verified != Committed != Saved.
    assert_ne!(SourceState::Imported, SourceState::Verified);
    assert_ne!(SourceState::Verified, SourceState::Committed);
    assert_ne!(SourceState::Committed, SourceState::Saved);
    // Regression rejected.
    assert!(
        c.apply(cmd(
            &c,
            ProjectOp::SetSourceState {
                source_id,
                state: SourceState::Imported,
            }
        ))
        .is_err()
    );

    // The serialized project contains no media bytes — only the
    // reference fields (ids, digest string, state tag).
    let mut store = InMemoryStore::new();
    c.save(&mut store).unwrap();
    let bytes = store
        .read_snapshot(&store.head().unwrap().unwrap())
        .unwrap();
    let json = String::from_utf8(bytes).unwrap();
    assert!(json.contains("verified"));
    assert!(json.contains("source-"));
    // No byte-array payload is present anywhere in the schema.
    assert!(!json.contains("\"data\""));
}

// ---------------------------------------------------------------------
// MD-B: load-time revalidation (issue #50 scope 2)
// ---------------------------------------------------------------------

/// Builds a valid snapshot with one clip on one lane, then lets the
/// caller mutate the serialized project before reloading.
fn snapshot_with_clip(store: &mut InMemoryStore) -> serde_json::Value {
    let mut c = controller();
    c.apply(cmd(&c, ProjectOp::AddTrack { name: "t".into() }))
        .unwrap();
    let track = *c.live().tracks.keys().next().unwrap();
    c.apply(cmd(&c, ProjectOp::AddLane { track_id: track }))
        .unwrap();
    let lane = *c.live().lanes.keys().next().unwrap();
    c.apply(cmd(&c, ProjectOp::RegisterAsset { digest: "d".into() }))
        .unwrap();
    let asset = *c.live().assets.keys().next().unwrap();
    c.apply(cmd(
        &c,
        ProjectOp::RegisterSource {
            asset_id: asset,
            content_digest: "d".into(),
        },
    ))
    .unwrap();
    let source = *c.live().sources.keys().next().unwrap();
    c.apply(cmd(
        &c,
        ProjectOp::AddClip {
            lane_id: lane,
            source_id: source,
            placement: ClipPlacement {
                anchor: TimeAnchor::Absolute(MediaTimeValue::new(0, 1, 48_000).unwrap()),
                extent: ClipExtent::Absolute(MediaDuration::new(48_000, 1, 48_000).unwrap()),
            },
            playback: ClipPlayback {
                source_region: SourceRange::try_new(
                    SourceFrame::ZERO,
                    SourceFrame::new(48_000).unwrap(),
                )
                .unwrap(),
                mapping: PlaybackMapping::Natural,
            },
        },
    ))
    .unwrap();
    c.save(store).unwrap();
    let head = store.head().unwrap().unwrap();
    serde_json::from_slice(&store.read_snapshot(&head).unwrap()).unwrap()
}

/// A snapshot whose persisted tempo map fails to compile is rejected
/// at load — the live project is untouched.
#[test]
fn load_rejects_malformed_tempo_map() {
    let mut store = InMemoryStore::new();
    let mut env = snapshot_with_clip(&mut store);
    // An empty tempo event list cannot compile — this is the honest
    // detection the load path owes a broken snapshot.
    env["project"]["tempo_map"]["tempo_events"] = serde_json::json!([]);
    store
        .save("p", ProjectRevision(20), &serde_json::to_vec(&env).unwrap())
        .unwrap();

    let mut c2 = controller();
    assert!(c2.load(&store).is_err(), "malformed tempo map must fail");
    assert_eq!(c2.live_revision(), ProjectRevision(0));
    assert!(c2.live().clips.is_empty());
}

/// A clip whose persisted contract is unsatisfiable — a source window
/// shorter than the absolute extent demands — is rejected at load even
/// though every individual field deserializes.
#[test]
fn load_rejects_invalid_clip_contract() {
    let mut store = InMemoryStore::new();
    let mut env = snapshot_with_clip(&mut store);
    // Shrink the source window to 100 frames under a 48_000-frame
    // absolute extent: `Natural` playback then consumes more than the
    // window — the contract fails at revalidation.
    let clips = env["project"]["clips"].as_object_mut().unwrap();
    let clip = clips.values_mut().next().unwrap();
    clip["playback"]["source_region"]["end"] = serde_json::json!(100);
    store
        .save("p", ProjectRevision(21), &serde_json::to_vec(&env).unwrap())
        .unwrap();

    let mut c2 = controller();
    assert!(c2.load(&store).is_err(), "broken clip contract must fail");
    assert_eq!(c2.live_revision(), ProjectRevision(0));
    assert!(c2.live().clips.is_empty());
}

/// The same revalidation leaves a conforming snapshot loadable — the
/// new checks tighten the oracle, not the contract.
#[test]
fn load_still_accepts_valid_snapshot() {
    let mut store = InMemoryStore::new();
    let env = snapshot_with_clip(&mut store);
    store
        .save("p", ProjectRevision(22), &serde_json::to_vec(&env).unwrap())
        .unwrap();
    let mut c2 = controller();
    c2.load(&store).unwrap();
    assert_eq!(c2.live().clips.len(), 1);
    // The store-level revision names the snapshot file; the envelope's
    // own `revision` field (5 ops applied above) is what loads.
    assert_eq!(c2.live_revision(), ProjectRevision(5));
}

#[test]
fn directory_bundle_save_publishes_head_last() {
    let dir = synvelis_test_support::test_tmp_dir().join(format!(
        "synvelis-f0-{}-{}",
        std::process::id(),
        "bundle"
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let mut store = DirectoryBundleStore::create(&dir).unwrap();
    let mut c = controller();
    c.apply(cmd(&c, ProjectOp::AddTrack { name: "a".into() }))
        .unwrap();
    let saved = c.save(&mut store).unwrap();
    assert!(dir.join("snapshots").join(&saved.head).exists());
    assert_eq!(
        std::fs::read_to_string(dir.join("HEAD")).unwrap(),
        saved.head
    );
    // Two saves keep both immutable snapshots.
    c.apply(cmd(&c, ProjectOp::AddTrack { name: "b".into() }))
        .unwrap();
    let saved2 = c.save(&mut store).unwrap();
    assert!(dir.join("snapshots").join(&saved.head).exists());
    assert!(dir.join("snapshots").join(&saved2.head).exists());
    let _ = std::fs::remove_dir_all(&dir);
}

/// Issue #64: `EvalPlan::is_stale` detects control-model mutations the
/// plan froze at compile — and stays fresh over placement changes the
/// snapshot contract resolves live.
#[test]
#[allow(clippy::too_many_lines)] // sequential acceptance scenario
fn eval_plan_is_stale_tracks_frozen_inputs() {
    let mut c = controller();
    c.apply(cmd(&c, ProjectOp::AddTrack { name: "t".into() }))
        .unwrap();
    let track = *c.live().tracks.keys().next().unwrap();
    c.apply(cmd(&c, ProjectOp::AddLane { track_id: track }))
        .unwrap();
    let lane_id = *c.live().lanes.keys().next().unwrap();
    c.apply(cmd(&c, ProjectOp::RegisterAsset { digest: "d".into() }))
        .unwrap();
    let asset = *c.live().assets.keys().next().unwrap();
    c.apply(cmd(
        &c,
        ProjectOp::RegisterSource {
            asset_id: asset,
            content_digest: "d".into(),
        },
    ))
    .unwrap();
    let source = *c.live().sources.keys().next().unwrap();
    c.apply(cmd(
        &c,
        ProjectOp::AddClip {
            lane_id,
            source_id: source,
            placement: ClipPlacement {
                anchor: TimeAnchor::Musical(MusicalTick::new(0)),
                extent: ClipExtent::Musical(MusicalDuration::new(8 * 960).unwrap()),
            },
            playback: ClipPlayback {
                source_region: SourceRange::try_new(
                    SourceFrame::ZERO,
                    SourceFrame::new(1_000_000).unwrap(),
                )
                .unwrap(),
                mapping: PlaybackMapping::Natural,
            },
        },
    ))
    .unwrap();
    let clip = *c.live().clips.keys().next().unwrap();
    for (owner, base) in [
        (ControlOwner::Clip(clip), 0.5),
        (ControlOwner::Track(track), 0.4),
    ] {
        c.apply(cmd(
            &c,
            ProjectOp::AddParameterTarget {
                name: "p".into(),
                owner,
                role: ParameterRole::Generic,
                time_scope: match owner {
                    ControlOwner::Clip(_) => AutomationTimeScope::ClipLocal,
                    ControlOwner::Note(_) => AutomationTimeScope::NoteLocal,
                    _ => AutomationTimeScope::ProjectMusical,
                },
                kind: ValueKind::Continuous,
                mapping: ParamMapping::Linear,
                capability: None,
                base,
            },
        ))
        .unwrap();
    }
    let clip_target = c
        .live()
        .control
        .targets
        .values()
        .find(|t| t.owner == ControlOwner::Clip(clip))
        .unwrap()
        .id;
    let target = c
        .live()
        .control
        .targets
        .values()
        .find(|t| t.owner == ControlOwner::Track(track))
        .unwrap()
        .id;
    c.apply(cmd(&c, ProjectOp::AddAutomationLane { target }))
        .unwrap();
    let auto_lane = *c.live().control.lanes.keys().next().unwrap();
    c.apply(cmd(
        &c,
        ProjectOp::WriteAutomationRegion {
            lane: auto_lane,
            region: AutomationRegion {
                range: BeatRange::try_new(
                    BeatPoint::new(0, 1).unwrap(),
                    BeatPoint::new(8, 1).unwrap(),
                )
                .unwrap(),
                interpolation: Interpolation::Step,
                points: vec![AutomationPoint {
                    pos: BeatPoint::new(0, 1).unwrap(),
                    value: 0.5,
                }],
            },
            policy: ConflictPolicy::Reject,
        },
    ))
    .unwrap();
    c.apply(cmd(
        &c,
        ProjectOp::AddModulationSource {
            owner: ControlOwner::Track(track),
            kind: SourceKind::Macro { value: 0.25 },
        },
    ))
    .unwrap();
    let src = *c.live().control.sources.keys().next().unwrap();
    c.apply(cmd(
        &c,
        ProjectOp::AddModulationAssignment {
            source: src,
            target,
            depth: 0.1,
            depth_source: Some(clip_target),
            polarity: Polarity::Bipolar,
            transform: Transform::Identity,
            enabled: true,
        },
    ))
    .unwrap();
    let assignment = *c.live().control.assignments.keys().next().unwrap();

    let plan = ControlGraph::compile(c.live()).unwrap();
    assert!(!plan.is_stale(c.live()));

    // Placement moves are resolved live — the frozen inputs are
    // untouched, so the plan stays correct without a recompile.
    c.apply(cmd(
        &c,
        ProjectOp::MoveClip {
            clip_id: clip,
            anchor: TimeAnchor::Musical(MusicalTick::new(4 * 960)),
        },
    ))
    .unwrap();
    assert!(!plan.is_stale(c.live()));
    // The same plan still resolves the moved clip's scope against the
    // new anchor — placement is live, not frozen.
    let mut scratch = plan.scratch();
    assert!(
        plan.eval_rt(
            c.live(),
            clip_target,
            BeatPoint::new(5, 1).unwrap(),
            None,
            &mut scratch
        )
        .is_ok()
    );

    // Frozen inputs, one at a time (recompiled baseline each step).
    c.apply(cmd(&c, ProjectOp::SetParameterBase { target, value: 0.9 }))
        .unwrap();
    assert!(plan.is_stale(c.live()), "base is frozen input");

    let plan = ControlGraph::compile(c.live()).unwrap();
    c.apply(cmd(
        &c,
        ProjectOp::WriteAutomationRegion {
            lane: auto_lane,
            region: AutomationRegion {
                range: BeatRange::try_new(
                    BeatPoint::new(8, 1).unwrap(),
                    BeatPoint::new(12, 1).unwrap(),
                )
                .unwrap(),
                interpolation: Interpolation::Step,
                points: vec![AutomationPoint {
                    pos: BeatPoint::new(8, 1).unwrap(),
                    value: 0.1,
                }],
            },
            policy: ConflictPolicy::Reject,
        },
    ))
    .unwrap();
    assert!(plan.is_stale(c.live()), "merged series is frozen input");

    let plan = ControlGraph::compile(c.live()).unwrap();
    c.apply(cmd(
        &c,
        ProjectOp::SetModulationAssignment {
            id: assignment,
            depth: None,
            enabled: Some(false),
        },
    ))
    .unwrap();
    assert!(plan.is_stale(c.live()), "assignment enable is frozen input");

    let plan = ControlGraph::compile(c.live()).unwrap();
    c.apply(cmd(
        &c,
        ProjectOp::AddParameterTarget {
            name: "q".into(),
            owner: ControlOwner::Project,
            role: ParameterRole::Generic,
            time_scope: AutomationTimeScope::ProjectMusical,
            kind: ValueKind::Continuous,
            mapping: ParamMapping::Linear,
            capability: None,
            base: 0.0,
        },
    ))
    .unwrap();
    assert!(plan.is_stale(c.live()), "target membership is frozen input");

    // A model that no longer compiles is definitionally stale. A
    // genuine depth cycle needs the reverse edge — re-enabling the
    // disabled assignment plus the inserted counter-assignment forms a
    // `target ↔ clip_target` cycle (the op oracle does not check
    // acyclicity, so this state is reachable; here it is constructed
    // by direct mutation to keep the fixture compact).
    let plan = ControlGraph::compile(c.live()).unwrap();
    let mut bad = c.live().clone();
    bad.control
        .assignments
        .get_mut(&assignment)
        .unwrap()
        .enabled = true;
    bad.control.assignments.insert(
        ModulationAssignmentId::new(99),
        ModulationAssignment {
            id: ModulationAssignmentId::new(99),
            source: src,
            target: clip_target,
            depth: 0.1,
            depth_source: Some(target),
            polarity: Polarity::Bipolar,
            transform: Transform::Identity,
            enabled: true,
        },
    );
    assert!(
        ControlGraph::compile(&bad).is_err(),
        "the fixture must fail compilation to exercise the Err arm"
    );
    assert!(
        plan.is_stale(&bad),
        "a rejected recompile means the plan is out of date"
    );
}

fn source_admission_fixture() -> (
    Project,
    ParameterTargetId,
    ModulationSourceId,
    ModulationAssignmentId,
) {
    let mut c = controller();
    c.apply(cmd(
        &c,
        ProjectOp::AddParameterTarget {
            name: "source admission".into(),
            owner: ControlOwner::Project,
            role: ParameterRole::Generic,
            time_scope: AutomationTimeScope::ProjectMusical,
            kind: ValueKind::Continuous,
            mapping: ParamMapping::Linear,
            capability: None,
            base: 0.5,
        },
    ))
    .unwrap();
    let target = c
        .live()
        .control
        .targets
        .values()
        .find(|target| target.name == "source admission")
        .unwrap()
        .id;
    c.apply(cmd(
        &c,
        ProjectOp::AddModulationSource {
            owner: ControlOwner::Project,
            kind: SourceKind::Macro { value: 0.0 },
        },
    ))
    .unwrap();
    let source = *c.live().control.sources.keys().next().unwrap();
    c.apply(cmd(
        &c,
        ProjectOp::AddModulationAssignment {
            source,
            target,
            depth: 0.25,
            depth_source: None,
            polarity: Polarity::Bipolar,
            transform: Transform::Identity,
            enabled: true,
        },
    ))
    .unwrap();
    let assignment = *c.live().control.assignments.keys().next().unwrap();
    (c.live().clone(), target, source, assignment)
}

fn invalidate_source(project: &mut Project, source: ModulationSourceId) {
    project.control.sources.get_mut(&source).unwrap().kind = SourceKind::StepSeq {
        values: Vec::new(),
        step: BeatPoint::new(1, 1).unwrap(),
    };
}

#[test]
fn source_admission_rejects_malformed_enabled_source_before_preparing() {
    let (project, _, source, _) = source_admission_fixture();
    let prior = ControlGraph::compile(&project).unwrap();
    let mut malformed = project.clone();
    invalidate_source(&mut malformed, source);

    assert!(matches!(
        ControlGraph::compile(&malformed),
        Err(Error::Validation(_))
    ));
    assert!(prior.is_stale(&malformed));
    assert!(!prior.is_stale(&project));
}

#[test]
fn source_admission_reports_missing_enabled_source_without_a_plan() {
    let (mut project, target, source, _) = source_admission_fixture();
    project.control.sources.remove(&source).unwrap();

    assert!(matches!(
        ControlGraph::compile(&project),
        Err(Error::NotFound(_))
    ));
    assert!(matches!(
        evaluate_control(&project, target, BeatPoint::ZERO, None),
        Err(Error::NotFound(_))
    ));
}

#[test]
fn source_admission_rejects_malformed_value_only_on_consuming_target() {
    let (mut project, target, source, _) = source_admission_fixture();
    let other = *project
        .control
        .targets
        .keys()
        .find(|id| **id != target)
        .unwrap();
    let before = evaluate_control(&project, other, BeatPoint::ZERO, None).unwrap();
    invalidate_source(&mut project, source);

    assert!(matches!(
        evaluate_control(&project, target, BeatPoint::ZERO, None),
        Err(Error::Validation(_))
    ));
    assert_eq!(
        evaluate_control(&project, other, BeatPoint::ZERO, None).unwrap(),
        before
    );
}

#[test]
fn source_admission_point_query_checks_only_the_selected_step() {
    let (mut project, target, source, _) = source_admission_fixture();
    project.control.sources.get_mut(&source).unwrap().kind = SourceKind::StepSeq {
        values: vec![f64::NAN, 0.25, f64::NAN],
        step: BeatPoint::new(1, 1).unwrap(),
    };

    let valid = evaluate_control(&project, target, BeatPoint::new(1, 1).unwrap(), None).unwrap();
    assert_eq!(valid.contributions[0].raw.to_bits(), 0.25_f64.to_bits());
    assert!(matches!(
        evaluate_control(&project, target, BeatPoint::ZERO, None),
        Err(Error::Validation(_))
    ));
    assert!(matches!(
        ControlGraph::compile(&project),
        Err(Error::Validation(_))
    ));
}

#[test]
fn source_admission_distinguishes_disabled_from_enabled_zero() {
    let (mut project, target, source, assignment) = source_admission_fixture();
    let before = evaluate_control(&project, target, BeatPoint::ZERO, None).unwrap();
    let previous_plan = ControlGraph::compile(&project).unwrap();
    assert_eq!(before.contributions.len(), 1);
    assert_eq!(before.contributions[0].raw.to_bits(), 0.0_f64.to_bits());

    project
        .control
        .assignments
        .get_mut(&assignment)
        .unwrap()
        .enabled = false;
    invalidate_source(&mut project, source);
    let disabled = evaluate_control(&project, target, BeatPoint::ZERO, None).unwrap();
    assert_eq!(
        disabled.contributions,
        [] as [synvelis_project::Contribution; 0]
    );
    assert_eq!(
        disabled.host_normalized.to_bits(),
        before.host_normalized.to_bits()
    );

    for plan in [previous_plan, ControlGraph::compile(&project).unwrap()] {
        let actual = plan
            .eval_rt(&project, target, BeatPoint::ZERO, None, &mut plan.scratch())
            .unwrap();
        assert_eq!(actual.to_bits(), before.host_normalized.to_bits());
    }
}

#[test]
fn live_revision_leases_are_owned_and_never_revive() {
    let mut c = controller();
    let first = c.revision_lease();
    assert!(c.owns_revision_lease(&first));
    assert!(!controller().owns_revision_lease(&first));
    assert!(!c.undo().unwrap());
    assert!(!c.redo().unwrap());
    assert!(
        c.apply(cmd(
            &c,
            ProjectOp::RemoveTrack {
                track_id: TrackId::new(999),
            },
        ))
        .is_err()
    );
    assert!(first.is_live());

    c.apply(cmd(&c, ProjectOp::AddTrack { name: "a".into() }))
        .unwrap();
    assert!(!first.is_live());
    let after_edit = c.revision_lease();
    assert!(c.undo().unwrap());
    assert!(!after_edit.is_live());
    let after_undo = c.revision_lease();
    assert!(c.redo().unwrap());
    assert!(!after_undo.is_live());

    let before_load = c.revision_lease();
    let mut store = InMemoryStore::new();
    assert!(c.load(&store).is_err());
    assert!(before_load.is_live());
    c.save(&mut store).unwrap();
    assert!(c.owns_revision_lease(&before_load));
    let revision = c.live_revision();
    c.load(&store).unwrap();
    assert_eq!(c.live_revision(), revision);
    assert!(!before_load.is_live());
    let last = c.revision_lease();
    assert!(!c.owns_revision_lease(&first));
    drop(c);
    assert!(!last.is_live());
}
