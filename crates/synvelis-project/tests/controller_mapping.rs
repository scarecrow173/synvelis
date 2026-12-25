//! AUT-F03-A: actual `ProjectController` authored-controller contract;
//! a mapping is not a device grant or a modulation graph edge.

use ruviform_plugin_core::ParamFlags;
use synvelis_project::{
    AutomationTimeScope, BeatPoint, Command, ContentDigest, ControlGraph, ControlOwner,
    ControllerCcAddress, ControllerMappingId, ControllerMappingSpec, ControllerRange,
    ControllerSourceId, CounterIdGenerator, Error, InMemoryStore, ParamMapping, ParameterRole,
    ParameterTargetId, Project, ProjectController, ProjectId, ProjectOp, ProjectRevision,
    ProjectStore, RelationCoverage, RelationDirection, RelationIndex, RelationKind, RelationQuery,
    RelationState, SCHEMA_VERSION, SnapshotCancel, SnapshotEnvelope, SnapshotResolver,
    TargetCapability, ValueKind, evaluate_control,
};

fn controller() -> ProjectController {
    ProjectController::new(
        Project::new(ProjectId::new(0), "controller"),
        Box::new(CounterIdGenerator::new(1)),
    )
}

fn command(c: &ProjectController, op: ProjectOp) -> Command<ProjectOp> {
    Command {
        expected_revision: c.live_revision(),
        op,
    }
}

fn apply(c: &mut ProjectController, op: ProjectOp) {
    c.apply(command(c, op)).unwrap();
}

fn add_slot(c: &mut ProjectController, name: &str) -> ControllerSourceId {
    let id = ControllerSourceId::new(c.peek_raw_id());
    apply(c, ProjectOp::AddControllerSource { name: name.into() });
    assert_eq!(c.live().control.controller_sources[&id].name, name);
    id
}

fn add_target(c: &mut ProjectController, name: &str, kind: ValueKind) -> ParameterTargetId {
    let id = ParameterTargetId::new(c.peek_raw_id());
    apply(
        c,
        ProjectOp::AddParameterTarget {
            name: name.into(),
            owner: ControlOwner::Project,
            role: ParameterRole::Generic,
            time_scope: AutomationTimeScope::ProjectMusical,
            kind,
            mapping: ParamMapping::Linear,
            capability: None,
            base: 0.5,
        },
    );
    id
}

fn mapping(source: ControllerSourceId, target: ParameterTargetId) -> ControllerMappingSpec {
    ControllerMappingSpec::new(
        source,
        ControllerCcAddress::absolute7(2, 74).unwrap(),
        target,
    )
}

fn add_mapping(c: &mut ProjectController, spec: ControllerMappingSpec) -> ControllerMappingId {
    let id = ControllerMappingId::new(c.peek_raw_id());
    apply(c, ProjectOp::AddControllerMapping { spec });
    assert_eq!(c.live().control.controller_mappings[&id].spec(), spec);
    id
}

fn reject(c: &mut ProjectController, op: ProjectOp) -> Error {
    let live = c.live().clone();
    let revision = c.live_revision();
    let head = c.peek_raw_id();
    let history: Vec<_> = c.history_states().cloned().collect();
    let e = c.apply(command(c, op)).unwrap_err();
    assert_eq!(c.live(), &live);
    assert_eq!(c.live_revision(), revision);
    assert_eq!(c.peek_raw_id(), head);
    assert_eq!(c.history_states().cloned().collect::<Vec<_>>(), history);
    e
}

#[test]
fn slots_and_mapping_rows_use_stable_ids_without_implicit_replace() {
    let mut c = controller();
    let a = add_slot(&mut c, "controller A");
    let b = add_slot(&mut c, "controller B");
    let gain = add_target(&mut c, "gain", ValueKind::Continuous);
    let toggle = add_target(&mut c, "toggle", ValueKind::Boolean);
    let ga = mapping(a, gain);
    let tb = mapping(b, toggle);
    let m1 = add_mapping(&mut c, ga);
    let m2 = add_mapping(&mut c, tb);

    let plan = ControlGraph::compile(c.live()).unwrap();
    let initial_eval = evaluate_control(c.live(), gain, BeatPoint::ZERO, None).unwrap();

    assert!(matches!(
        reject(
            &mut c,
            ProjectOp::AddControllerMapping {
                spec: mapping(a, toggle)
            }
        ),
        Error::ControllerMappingConflict { .. }
    ));
    assert!(matches!(
        reject(
            &mut c,
            ProjectOp::AddControllerMapping {
                spec: mapping(ControllerSourceId::new(999), gain)
            }
        ),
        Error::NotFound(_)
    ));
    assert!(matches!(
        reject(
            &mut c,
            ProjectOp::AddControllerMapping {
                spec: mapping(a, ParameterTargetId::new(999))
            }
        ),
        Error::NotFound(_)
    ));
    assert!(
        reject(
            &mut c,
            ProjectOp::RenameControllerSource {
                source_id: a,
                name: "  ".into()
            }
        )
        .to_string()
        .contains("label")
    );
    let old = c.live().control.controller_mappings[&m1].clone();
    let stale = Command {
        expected_revision: ProjectRevision(0),
        op: ProjectOp::RemoveControllerMapping {
            mapping_id: m1,
            expected: old.clone(),
        },
    };
    let revision = c.live_revision();
    assert!(matches!(c.apply(stale), Err(Error::StaleRevision { .. })));
    assert_eq!(c.live_revision(), revision);

    let mut changed = ga;
    changed.range = ControllerRange::new(0.9, 0.1).unwrap();
    changed.enabled = false;
    apply(
        &mut c,
        ProjectOp::ReplaceControllerMapping {
            mapping_id: m1,
            expected: old.clone(),
            spec: changed,
        },
    );
    let new = c.live().control.controller_mappings[&m1].clone();
    assert_eq!(new.spec(), changed);
    assert_eq!(c.live().control.controller_mappings[&m2].spec(), tb);
    assert!(matches!(
        reject(
            &mut c,
            ProjectOp::RemoveControllerMapping {
                mapping_id: m1,
                expected: old.clone()
            }
        ),
        Error::ControllerMappingConflict { .. }
    ));

    assert!(c.undo().unwrap());
    assert_eq!(c.live().control.controller_mappings[&m1], old);
    assert!(c.redo().unwrap());
    assert_eq!(c.live().control.controller_mappings[&m1], new);
    assert_eq!(ControlGraph::compile(c.live()).unwrap(), plan);
    assert_eq!(
        evaluate_control(c.live(), gain, BeatPoint::ZERO, None).unwrap(),
        initial_eval
    );

    assert_save_reopen(&mut c, m1, a);
}

fn assert_save_reopen(
    c: &mut ProjectController,
    mapping_id: ControllerMappingId,
    source_id: ControllerSourceId,
) {
    let mut store = InMemoryStore::new();
    let saved = c.save(&mut store).unwrap();
    let bytes = store.read_snapshot(&saved.head).unwrap();
    let raw: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    let row = &raw["project"]["control"]["controller_mappings"][mapping_id.to_tagged()];
    // The persisted row contains only authored logical fields, never
    // physical endpoint handles/grants/session clocks/observations.
    assert_eq!(row.as_object().unwrap().len(), 8);
    assert!(row.get("range").is_some());
    assert_eq!(row["source"], serde_json::json!(source_id));
    let mut reopened = controller();
    reopened.load(&store).unwrap();
    assert_eq!(reopened.live().control, c.live().control);
    assert_eq!(reopened.peek_raw_id(), c.peek_raw_id());
}

#[test]
fn unlearn_slot_and_target_retirement_are_single_undo_steps() {
    let mut c = controller();
    let a = add_slot(&mut c, "a");
    let b = add_slot(&mut c, "b");
    let target = add_target(&mut c, "gain", ValueKind::Continuous);
    let first = add_mapping(&mut c, mapping(a, target));
    let second = add_mapping(&mut c, mapping(b, target));
    let control = c.live().control.clone();
    let prior = c.live_revision();
    apply(&mut c, ProjectOp::RemoveParameterTarget { target });
    assert_eq!(c.live_revision().0, prior.0 + 1);
    assert_eq!(
        c.live().control.controller_mappings,
        std::collections::BTreeMap::new()
    );
    assert_eq!(
        c.live().control.controller_sources,
        control.controller_sources
    );
    assert!(c.undo().unwrap());
    assert_eq!(c.live().control, control);
    apply(&mut c, ProjectOp::RemoveControllerSource { source_id: a });
    assert!(!c.live().control.controller_sources.contains_key(&a));
    assert!(!c.live().control.controller_mappings.contains_key(&first));
    assert_eq!(
        c.live().control.controller_mappings[&second],
        control.controller_mappings[&second]
    );
    assert!(c.undo().unwrap());
    assert_eq!(c.live().control, control);
    apply(
        &mut c,
        ProjectOp::RemoveControllerMapping {
            mapping_id: first,
            expected: control.controller_mappings[&first].clone(),
        },
    );
    let new = add_mapping(&mut c, mapping(a, target));
    assert!(new.raw() > second.raw());
    assert!(!c.live().control.controller_mappings.contains_key(&first));
    assert!(c.undo().unwrap()); // undo new mapping
    assert!(c.undo().unwrap()); // undo unlearn
    assert_eq!(c.live().control, control);
    assert!(c.redo().unwrap());
    assert!(!c.live().control.controller_mappings.contains_key(&first));
    assert!(c.redo().unwrap());
    assert!(c.live().control.controller_mappings.contains_key(&new));
}

#[test]
fn relation_queries_report_authored_edges_bidirectionally_and_keep_graph_unchanged() {
    let mut c = controller();
    let slot = add_slot(&mut c, "slot");
    let target = add_target(&mut c, "threshold", ValueKind::Stepped { steps: 3 });
    let graph = ControlGraph::compile(c.live()).unwrap();
    let spec = mapping(slot, target);
    let row = add_mapping(&mut c, spec);
    let query = |c: &ProjectController, anchor, direction, disabled| {
        RelationIndex::build(c.live(), c.live_revision()).query(&RelationQuery {
            anchor,
            direction,
            max_depth: 2,
            max_edges: 16,
            include_disabled: disabled,
            expected_revision: c.live_revision(),
        })
    };
    let out = query(&c, slot.into(), RelationDirection::Outgoing, false);
    let inbound = query(&c, target.into(), RelationDirection::Incoming, false);
    assert_eq!(out.coverage, RelationCoverage::Complete);
    assert_eq!(out.project_revision, c.live_revision());
    assert_eq!(out.relations.len(), 2);
    for (source, dest) in [(slot.into(), row.into()), (row.into(), target.into())] {
        for reply in [&out, &inbound] {
            assert!(
                reply
                    .relations
                    .iter()
                    .any(|r| r.kind == RelationKind::ExternalControlDrives
                        && r.source == source
                        && r.target == dest
                        && r.state == RelationState::Enabled
                        && r.assignment_id.is_none())
            );
        }
    }
    assert_eq!(
        spec.range
            .map_value(63, &c.live().control.targets[&target])
            .unwrap()
            .to_bits(),
        0.5f64.to_bits()
    );
    let mut disabled = spec;
    disabled.enabled = false;
    let expected = c.live().control.controller_mappings[&row].clone();
    apply(
        &mut c,
        ProjectOp::ReplaceControllerMapping {
            mapping_id: row,
            expected,
            spec: disabled,
        },
    );
    assert_eq!(
        query(&c, slot.into(), RelationDirection::Outgoing, false).relations,
        [] as [synvelis_project::ControlRelation; 0]
    );
    let disabled = query(&c, slot.into(), RelationDirection::Outgoing, true);
    assert_eq!(disabled.relations.len(), 2);
    assert!(
        disabled
            .relations
            .iter()
            .all(|r| r.state == RelationState::Disabled)
    );
    assert_eq!(
        query(
            &c,
            ControllerSourceId::new(999).into(),
            RelationDirection::Outgoing,
            true
        )
        .coverage,
        RelationCoverage::Unavailable
    );
    assert_eq!(ControlGraph::compile(c.live()).unwrap(), graph);
}

#[test]
fn schema_v30_roundtrips_and_legacy_cannot_claim_controller_rows() {
    let mut c = controller();
    assert_eq!(SCHEMA_VERSION, 33);
    let original = c.live().clone();
    let versioned = |project: Project, version: u32| {
        let mut store = InMemoryStore::new();
        let envelope = SnapshotEnvelope {
            schema_version: version,
            project_id: project.project_id,
            revision: ProjectRevision(0),
            project,
        };
        let bytes = serde_json::to_vec(&envelope).unwrap();
        store
            .save(&envelope.project_id.to_tagged(), ProjectRevision(0), &bytes)
            .unwrap();
        (store, bytes)
    };
    let (legacy, legacy_bytes) = versioned(original.clone(), 29);
    let snapshot = SnapshotResolver::new()
        .resolve_saved_head(&legacy, original.project_id, &SnapshotCancel::new(), None)
        .unwrap();
    assert_eq!(snapshot.identity.schema_version, 29);
    assert_eq!(
        snapshot.identity.digest,
        ContentDigest::sha256(&legacy_bytes)
    );
    let mut restored = controller();
    restored.load(&legacy).unwrap();
    assert_eq!(restored.live(), &original);
    let slot = add_slot(&mut c, "source");
    let target = add_target(&mut c, "parameter", ValueKind::Continuous);
    add_mapping(&mut c, mapping(slot, target));
    let mapped = c.live().clone();
    for version in 5..30 {
        let (smuggled, _) = versioned(mapped.clone(), version);
        assert!(restored.load(&smuggled).is_err());
        assert_eq!(restored.live(), &original);
    }
    let (modern, _) = versioned(mapped.clone(), 30);
    restored.load(&modern).unwrap();
    assert_eq!(restored.live(), &mapped);
    let row = mapped.control.controller_mappings.values().next().unwrap();
    let tagged = serde_json::to_string(&row.id).unwrap();
    let value = serde_json::to_string(row).unwrap();
    let one = format!("{tagged}:{value}");
    let map = serde_json::to_string(&mapped.control).unwrap();
    assert_eq!(map.matches(&one).count(), 1);
    let duplicate = map.replace(&one, &format!("{one},{one}"));
    assert!(serde_json::from_str::<synvelis_project::ControlModel>(&duplicate).is_err());
    // Malformed map keys, missing targets and conflicting address rows
    // are not accepted merely because a JSON document parses.
    let mut invalid = mapped.clone();
    invalid.control.controller_sources.clear();
    assert!(invalid.validate_references().is_err());
    let mut invalid = mapped;
    let row = invalid
        .control
        .controller_mappings
        .values()
        .next()
        .unwrap()
        .clone();
    invalid
        .control
        .controller_mappings
        .insert(ControllerMappingId::new(999), row);
    assert!(invalid.validate_references().is_err());
}

#[test]
fn readonly_target_rejects_new_or_redirected_mapping_but_existing_row_can_disable() {
    let mut c = controller();
    let slot = add_slot(&mut c, "slot");
    let target = add_target(&mut c, "external-readback", ValueKind::Continuous);
    let row = add_mapping(&mut c, mapping(slot, target));
    let next_id = c.peek_raw_id();
    let mut drift = c.live().clone();
    drift.control.targets.get_mut(&target).unwrap().capability = Some(TargetCapability {
        param_id: 1,
        flags_bits: ParamFlags::READONLY.bits(),
        min_value: 0.0,
        max_value: 1.0,
        default_value: 0.0,
    });
    drift.validate_references().unwrap();
    let mut c = ProjectController::new(drift, Box::new(CounterIdGenerator::new(next_id)));
    let b = add_slot(&mut c, "another");
    assert!(matches!(
        reject(
            &mut c,
            ProjectOp::AddControllerMapping {
                spec: mapping(b, target)
            }
        ),
        Error::WriteRejected { .. }
    ));
    let before = c.live().control.controller_mappings[&row].clone();
    let mut changed = before.spec();
    changed.source = b;
    assert!(matches!(
        reject(
            &mut c,
            ProjectOp::ReplaceControllerMapping {
                mapping_id: row,
                expected: before.clone(),
                spec: changed
            }
        ),
        Error::WriteRejected { .. }
    ));
    let mut disabled = before.spec();
    disabled.enabled = false;
    apply(
        &mut c,
        ProjectOp::ReplaceControllerMapping {
            mapping_id: row,
            expected: before,
            spec: disabled,
        },
    );
    assert!(!c.live().control.controller_mappings[&row].enabled);
}

#[test]
fn semantic_diff_sees_mapping_rows_but_unsupported_merge_never_claims_application() {
    use synvelis_project::{
        diff::{
            ComparisonBudget, ComparisonDomain, ComparisonDomains, ComparisonIssue, ComparisonSpec,
            DIFF_POLICY_VERSION, ObjectKind, compare_snapshots,
        },
        merge::{MergeBudget, MergeConflict, MergeInput, plan_merge},
    };
    let mut c = controller();
    let target = add_target(&mut c, "gain", ValueKind::Continuous);
    let resolver = SnapshotResolver::new();
    let before = resolver
        .capture_project(c.live(), c.live_revision(), &SnapshotCancel::new(), None)
        .unwrap();
    let slot = add_slot(&mut c, "controller");
    let row = add_mapping(&mut c, mapping(slot, target));
    let after = resolver
        .capture_project(c.live(), c.live_revision(), &SnapshotCancel::new(), None)
        .unwrap();
    assert_ne!(before.identity.digest, after.identity.digest);
    let domains = ComparisonDomains([ComparisonDomain::Control].into_iter().collect());
    let spec = ComparisonSpec {
        before: before.identity.clone(),
        after: after.identity.clone(),
        policy_version: DIFF_POLICY_VERSION,
        domains: domains.clone(),
        budget: ComparisonBudget::default(),
    };
    let diff = compare_snapshots(&before, &after, &spec, &SnapshotCancel::new()).unwrap();
    let full_inventory = synvelis_project::all_semantic_objects(c.live());
    for (kind, id) in [
        (ObjectKind::ControllerSource, slot.to_tagged()),
        (ObjectKind::ControllerMapping, row.to_tagged()),
    ] {
        assert!(
            diff.changes
                .iter()
                .any(|change| change.object.kind == kind && change.object.stable_id == id)
        );
        let object = full_inventory
            .iter()
            .find(|o| o.kind == kind && o.stable_id == id)
            .unwrap();
        assert!(
            synvelis_project::canonical_entity_value(c.live(), object)
                .unwrap()
                .is_some()
        );
    }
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
    assert!(plan.unresolved().iter().any(|row|matches!(&row.issue,ComparisonIssue::PartialProjection{detail,..} if detail=="controller-mapping-merge-needs-typed-application")));
    assert_eq!(
        plan.changes(),
        &[] as &[synvelis_project::merge::MergedChange]
    );
}

#[test]
fn older_candidate_bytes_keep_identity_and_cannot_claim_mapping_state() {
    use synvelis_project::variant::{
        BranchContentRef, BranchContentStore, BranchRevision, InMemoryBranchContentStore,
        StripDomainMask, StripField, VariantScope, decode_candidate, scope_digest,
    };
    let mut c = controller();
    let old = c.live().clone();
    let scope = VariantScope::StripFields {
        strip: old.routing.buses[&old.routing.master].strip,
        fields: StripDomainMask([StripField::Fader].into_iter().collect()),
    };
    let prior_scope = scope_digest(&old, &scope).unwrap();
    let mut store = InMemoryBranchContentStore::default();
    let bytes = serde_json::to_vec(&old).unwrap();
    let digest = ContentDigest::sha256(&bytes);
    store.put(&digest, &bytes).unwrap();
    let legacy = BranchContentRef::Captured {
        revision: BranchRevision::new(1),
        payload_digest: digest,
        scope_digest: prior_scope,
        schema_version: 29,
    };
    let decoded = decode_candidate(&store, &legacy).unwrap();
    assert_eq!(decoded, old);
    assert_eq!(scope_digest(&decoded, &scope).unwrap(), prior_scope);
    assert_eq!(store.get(&digest).unwrap().unwrap(), bytes);
    let slot = add_slot(&mut c, "slot");
    let target = add_target(&mut c, "target", ValueKind::Continuous);
    add_mapping(&mut c, mapping(slot, target));
    let prior_scope = scope_digest(c.live(), &scope).unwrap();
    let bytes = serde_json::to_vec(c.live()).unwrap();
    let digest = ContentDigest::sha256(&bytes);
    store.put(&digest, &bytes).unwrap();
    let forged = BranchContentRef::Captured {
        revision: BranchRevision::new(1),
        payload_digest: digest,
        scope_digest: prior_scope,
        schema_version: 29,
    };
    assert!(decode_candidate(&store, &forged).is_err());
    let current = BranchContentRef::Captured {
        revision: BranchRevision::new(1),
        payload_digest: digest,
        scope_digest: prior_scope,
        schema_version: 30,
    };
    let decoded = decode_candidate(&store, &current).unwrap();
    assert_eq!(&decoded, c.live());
    assert_eq!(scope_digest(&decoded, &scope).unwrap(), prior_scope);
    assert_eq!(store.get(&digest).unwrap().unwrap(), bytes);
}
