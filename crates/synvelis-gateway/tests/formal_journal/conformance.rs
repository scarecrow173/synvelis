//! Issue #659 slice — public conformance evidence for the authorization
//! bind boundary and its external store/oracle/clock dependencies.
//!
//! These are not additional proof harnesses. They pin the production
//! shell at its public observation points with independent, handwritten
//! expectations: `Arc<dyn>` seams, filesystem persistence, and wall time
//! stay outside the pure-model extraction, so their contracts are
//! checked here as executable conformance.

use std::collections::BTreeSet;
use std::fs;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use synvelis_gateway::authorization::{AuthorizationDecision, AuthorizationStage, PolicyEvaluator};
use synvelis_gateway::capability::{
    CapabilityDescriptor, CapabilityId, CapabilityRef, CapabilityVersion, DataAccessSet,
    OperationDomain, PermissionSet,
};
use synvelis_gateway::clock::{ManualClock, PolicyClock, PolicyInstant, SystemClock};
use synvelis_gateway::commit::PolicyAdmin;
use synvelis_gateway::durable_policy::FilePolicyStore;
use synvelis_gateway::fixture::{self, FixtureAdapter, StaticOracle};
use synvelis_gateway::gateway::Gateway;
use synvelis_gateway::grant::{
    ApprovalPolicy, CreateEffect, CreateWithin, Grant, GrantBinding, GrantLimits, OwnerConstraint,
    PlacementConstraint, PolicyEpoch, ResourceAttributes, ResourceFacts, ResourceOracle,
    ResourceScope, ScopedEffects, Validity,
};
use synvelis_gateway::id::{AdapterId, GrantRef, ProactivePermitRef, TaskRef};
use synvelis_gateway::outcome::GatewayError;
use synvelis_gateway::policy::GrantPolicy;
use synvelis_gateway::prepare::{PrepareAuthorizer, PreparedEffects};
use synvelis_gateway::request::{
    CallerIdentity, Consistency, OperationTarget, OriginKind, Principal, PrincipalKind,
    ResourceKind, ResourceRef, TimeDomain, TypedRange,
};
use synvelis_gateway::schema::SchemaVersion;
use synvelis_gateway::snapshot::{MemorySnapshotSource, ProjectOracle, SnapshotSource, attributes};
use synvelis_gateway::store::{
    Activation, AuthorizedTask, GrantRecord, InMemoryPolicyStore, PolicyStore, ProactivePermit,
};
use synvelis_gateway::{
    ContextBudget, ContextProjectionEngine, GatewayOutcome, NoSelectionSource, PrepareBudget,
    PrepareEngine, PreparePolicy, ProposalStore,
};
use synvelis_project::{
    Asset, AssetId, Clip, ClipExtent, ClipId, ClipPlacement, ClipPlayback, Lane, LaneId,
    MusicalDuration, MusicalTick, PlaybackMapping, Project, ProjectId, ProjectRevision, Source,
    SourceFrame, SourceId, SourceRange, SourceState, TimeAnchor, Track, TrackId,
};

const PROJECT_RAW: u128 = 42;
const SOURCE_RAW: u128 = 10;
const TASK_TEXT: &str = "sv659-conformance-task";
const GRANT_TEXT: &str = "sv659-conformance-grant";
const PERMIT_TEXT: &str = "sv659-conformance-permit";
const PRINCIPAL_TEXT: &str = "sv659-agent";

fn project() -> ProjectId {
    ProjectId::new(PROJECT_RAW)
}

fn source() -> ResourceRef {
    ResourceRef::Source(SourceId::new(SOURCE_RAW))
}

fn task_ref() -> TaskRef {
    TaskRef::new(TASK_TEXT).expect("literal task ref")
}

fn grant_ref() -> GrantRef {
    GrantRef::new(GRANT_TEXT).expect("literal grant ref")
}

fn permit_ref() -> ProactivePermitRef {
    ProactivePermitRef::new(PERMIT_TEXT).expect("literal permit ref")
}

fn agent_principal() -> Principal {
    Principal::new(PrincipalKind::Agent, PRINCIPAL_TEXT).expect("literal principal")
}

fn agent_caller() -> CallerIdentity {
    FixtureAdapter::for_testing()
        .agent(PRINCIPAL_TEXT)
        .expect("literal principal")
}

fn cap_ref(id: &str, minor: u32) -> CapabilityRef {
    CapabilityRef {
        id: CapabilityId::new(id).expect("literal capability id"),
        version: CapabilityVersion::new(1, minor),
    }
}

fn fixture_gateway() -> Gateway {
    let mut gw = Gateway::new();
    fixture::install(&mut gw).expect("fixture install");
    gw
}

fn descriptor(gw: &Gateway, id: &str, minor: u32) -> CapabilityDescriptor {
    gw.registry()
        .describe(&cap_ref(id, minor))
        .expect("fixture descriptor")
        .clone()
}

fn bind(
    gw: &mut Gateway,
    wire: &Value,
    caller: CallerIdentity,
) -> synvelis_gateway::request::OperationRequest {
    let parsed = Gateway::parse_wire(wire).expect("wire parses");
    gw.bind(parsed, caller).expect("wire binds")
}

fn transport_wire(task: &str, grant: &str) -> Value {
    json!({
        "request_id": "sv659-bind-transport",
        "capability": {"id": "synvelis.transport.set-position", "version": {"major": 1, "minor": 0}},
        "schema": {"name": "synvelis.transport.set-position.input", "version": {"major": 1, "minor": 0}},
        "project": project().to_tagged(),
        "args": {"action": "play"},
        "consistency": {"kind": "unconditional"},
        "task": task,
        "grant": grant,
    })
}

fn add_note_wire() -> Value {
    json!({
        "request_id": "sv659-bind-add-note",
        "capability": {"id": "synvelis.midi.add-note", "version": {"major": 1, "minor": 1}},
        "schema": {"name": "synvelis.midi.add-note.input", "version": {"major": 1, "minor": 1}},
        "project": project().to_tagged(),
        "target": {"shape": "resource", "kind": "source", "id": SourceId::new(SOURCE_RAW).to_tagged()},
        "args": {"key": 60, "velocity": 100, "position": {"domain": "source-native", "start": 240, "len": 480}},
        "consistency": {"kind": "expected-revision", "revision": 10},
        "task": TASK_TEXT,
        "grant": GRANT_TEXT,
    })
}

fn create_source_wire() -> Value {
    json!({
        "request_id": "sv659-bind-create-source",
        "capability": {"id": "synvelis.midi.create-source", "version": {"major": 1, "minor": 0}},
        "schema": {"name": "synvelis.midi.create-source.input", "version": {"major": 1, "minor": 0}},
        "project": project().to_tagged(),
        "target": {"shape": "create", "parent_kind": "project", "parent": project().to_tagged(), "creates": "source"},
        "args": {"division": 480},
        "consistency": {"kind": "expected-revision", "revision": 10},
        "task": TASK_TEXT,
        "grant": GRANT_TEXT,
    })
}

/// Positive bind contract: the trusted caller is exactly the adapter's
/// attestation, while domain/target/consistency/schema/ref typing come
/// from the registered contract and the wire remains only lookup keys.
#[test]
fn bind_positive_contract_table() {
    let mut gw = fixture_gateway();
    let caller = agent_caller();
    let expected_principal = agent_principal();

    let transport = bind(
        &mut gw,
        &transport_wire(
            "wire-task-name-is-not-authority",
            "wire-grant-name-is-not-authority",
        ),
        caller.clone(),
    );
    assert_eq!(transport.caller().principal(), &expected_principal);
    assert_eq!(transport.caller().principal().kind(), PrincipalKind::Agent);
    assert_eq!(transport.caller().origin(), OriginKind::TestFixture);
    assert_eq!(transport.caller().adapter(), AdapterId::new(0xF1C7_0001));
    assert_eq!(
        transport.capability(),
        &cap_ref("synvelis.transport.set-position", 0)
    );
    assert_eq!(transport.domain(), OperationDomain::RuntimeControl);
    assert_eq!(transport.project(), project());
    assert_eq!(transport.target(), &OperationTarget::None);
    assert_eq!(transport.consistency(), &Consistency::Unconditional);
    assert_eq!(
        transport.input_schema().name,
        "synvelis.transport.set-position.input"
    );
    assert_eq!(transport.input_schema().version, SchemaVersion::new(1, 0));
    assert_eq!(
        transport.task().map(TaskRef::as_str),
        Some("wire-task-name-is-not-authority")
    );
    assert_eq!(
        transport.grant().map(GrantRef::as_str),
        Some("wire-grant-name-is-not-authority")
    );

    let add_note = bind(&mut gw, &add_note_wire(), caller.clone());
    assert_eq!(add_note.caller().principal(), &expected_principal);
    assert_eq!(add_note.domain(), OperationDomain::ProjectMutation);
    assert_eq!(
        add_note.target(),
        &OperationTarget::Resource { resource: source() }
    );
    assert_eq!(
        add_note.consistency(),
        &Consistency::ExpectedRevision {
            revision: ProjectRevision(10),
        }
    );
    assert_eq!(add_note.input_schema().version, SchemaVersion::new(1, 1));
    assert_eq!(add_note.task(), Some(&task_ref()));
    assert_eq!(add_note.grant(), Some(&grant_ref()));

    let create = bind(&mut gw, &create_source_wire(), caller);
    assert_eq!(create.caller().principal(), &expected_principal);
    assert_eq!(create.domain(), OperationDomain::ProjectMutation);
    assert_eq!(
        create.target(),
        &OperationTarget::Create {
            parent: ResourceRef::Project(project()),
            creates: ResourceKind::Source,
        }
    );
    assert_eq!(
        create.consistency(),
        &Consistency::ExpectedRevision {
            revision: ProjectRevision(10),
        }
    );
    assert_eq!(
        create.input_schema().name,
        "synvelis.midi.create-source.input"
    );
}

/// Negative/fail-closed bind contract: each malformed or contradictory
/// wire shape is rejected at the typed boundary named in the independent
/// expectation table.
#[test]
fn bind_negative_contract_table() {
    let caller = agent_caller();

    let wrong_kind = {
        let mut wire = add_note_wire();
        let target = wire
            .get_mut("target")
            .expect("target")
            .as_object_mut()
            .expect("target object");
        target.insert("kind".into(), json!("clip"));
        target.insert(
            "id".into(),
            json!(synvelis_project::ClipId::new(11).to_tagged()),
        );
        let mut gw = fixture_gateway();
        let parsed = Gateway::parse_wire(&wire).expect("wrong-kind wire still parses");
        gw.bind(parsed, caller.clone())
            .expect_err("wrong kind must not bind")
    };
    match wrong_kind.code {
        GatewayError::WrongResourceKind { expected, actual } => {
            assert_eq!(expected, ResourceKind::Source);
            assert_eq!(actual, ResourceKind::Clip);
        }
        other => panic!("expected WrongResourceKind, got {other:?}"),
    }

    let wrong_shape = {
        let mut wire = add_note_wire();
        wire["target"] = json!({"shape": "create", "parent_kind": "project", "parent": project().to_tagged(), "creates": "source"});
        let mut gw = fixture_gateway();
        let parsed = Gateway::parse_wire(&wire).expect("wrong-shape wire still parses");
        gw.bind(parsed, caller.clone())
            .expect_err("wrong shape must not bind")
    };
    match wrong_shape.code {
        GatewayError::TargetShapeMismatch { expected, actual } => {
            assert_eq!(expected, "resource");
            assert_eq!(actual, "create");
        }
        other => panic!("expected TargetShapeMismatch, got {other:?}"),
    }

    let wrong_consistency = {
        let mut wire = transport_wire(TASK_TEXT, GRANT_TEXT);
        wire["consistency"] = json!({"kind": "expected-revision", "revision": 10});
        let mut gw = fixture_gateway();
        let parsed = Gateway::parse_wire(&wire).expect("wrong-consistency wire still parses");
        gw.bind(parsed, caller.clone())
            .expect_err("wrong consistency must not bind")
    };
    match wrong_consistency.code {
        GatewayError::ConsistencyNotAllowed {
            domain,
            consistency,
        } => {
            assert_eq!(domain, OperationDomain::RuntimeControl);
            assert_eq!(consistency.name(), "expected-revision");
        }
        other => panic!("expected ConsistencyNotAllowed, got {other:?}"),
    }

    let schema_violation = {
        let mut wire = add_note_wire();
        wire["args"]["key"] = json!(128);
        let mut gw = fixture_gateway();
        let parsed = Gateway::parse_wire(&wire).expect("schema violation still parses");
        gw.bind(parsed, caller.clone())
            .expect_err("schema violation must not bind")
    };
    match schema_violation.code {
        GatewayError::SchemaViolation { path, reason } => {
            assert_eq!(path, "args.key");
            assert_eq!(reason, "above maximum 127");
        }
        other => panic!("expected SchemaViolation, got {other:?}"),
    }

    let empty_task_ref = {
        let mut wire = transport_wire("", GRANT_TEXT);
        wire["task"] = json!("");
        let mut gw = fixture_gateway();
        let parsed = Gateway::parse_wire(&wire).expect("empty ref still parses structurally");
        gw.bind(parsed, caller)
            .expect_err("empty lookup key must not bind")
    };
    assert!(matches!(
        empty_task_ref.code,
        GatewayError::MalformedRequest { .. }
    ));
}

// ── Evaluation dependency spies ─────────────────────────────

#[derive(Clone, Debug, PartialEq, Eq)]
enum TraceEvent {
    ClockNow(u64),
    Task(String),
    Permit(String),
    Grant(String),
    Epoch,
    Oracle { project: String, resource: String },
    Consume { grant: String, now: u64 },
}

#[derive(Default)]
struct Trace {
    events: Mutex<Vec<TraceEvent>>,
}

impl Trace {
    fn push(&self, event: TraceEvent) {
        self.events.lock().expect("trace poisoned").push(event);
    }

    fn events(&self) -> Vec<TraceEvent> {
        self.events.lock().expect("trace poisoned").clone()
    }
}

struct TracedStore {
    inner: Arc<InMemoryPolicyStore>,
    trace: Arc<Trace>,
}

impl PolicyStore for TracedStore {
    fn grant(&self, id: &GrantRef) -> Option<GrantRecord> {
        self.trace.push(TraceEvent::Grant(id.as_str().to_owned()));
        self.inner.grant(id)
    }

    fn task(&self, id: &TaskRef) -> Option<AuthorizedTask> {
        self.trace.push(TraceEvent::Task(id.as_str().to_owned()));
        self.inner.task(id)
    }

    fn proactive_permit(&self, id: &ProactivePermitRef) -> Option<ProactivePermit> {
        self.trace.push(TraceEvent::Permit(id.as_str().to_owned()));
        self.inner.proactive_permit(id)
    }

    fn policy_epoch(&self) -> PolicyEpoch {
        self.trace.push(TraceEvent::Epoch);
        self.inner.policy_epoch()
    }

    fn try_consume_apply(&self, id: &GrantRef, now: PolicyInstant) -> bool {
        self.trace.push(TraceEvent::Consume {
            grant: id.as_str().to_owned(),
            now: now.raw(),
        });
        self.inner.try_consume_apply(id, now)
    }
}

struct TracedClock {
    inner: ManualClock,
    trace: Arc<Trace>,
}

impl PolicyClock for TracedClock {
    fn now(&self) -> PolicyInstant {
        let now = self.inner.now();
        self.trace.push(TraceEvent::ClockNow(now.raw()));
        now
    }
}

struct TracedOracle {
    inner: StaticOracle,
    trace: Arc<Trace>,
}

impl ResourceOracle for TracedOracle {
    fn facts(&self, project: ProjectId, resource: &ResourceRef) -> ResourceFacts {
        self.trace.push(TraceEvent::Oracle {
            project: project.to_tagged(),
            resource: resource_text(resource),
        });
        self.inner.facts(project, resource)
    }
}

fn resource_text(resource: &ResourceRef) -> String {
    match resource {
        ResourceRef::Project(id) => id.to_tagged(),
        ResourceRef::Track(id) => id.to_tagged(),
        ResourceRef::Lane(id) => id.to_tagged(),
        ResourceRef::Clip(id) => id.to_tagged(),
        ResourceRef::Source(id) => id.to_tagged(),
        ResourceRef::Asset(id) => id.to_tagged(),
        ResourceRef::Note(id) => id.to_tagged(),
        ResourceRef::TakeGroup(id) => id.to_tagged(),
        ResourceRef::Comp(id) => id.to_tagged(),
        ResourceRef::ParameterTarget(id) => id.to_tagged(),
        ResourceRef::AutomationLane(id) => id.to_tagged(),
        ResourceRef::Strip(id) => id.to_tagged(),
        ResourceRef::Send(id) => id.to_tagged(),
        ResourceRef::Processor(id) => id.to_tagged(),
        ResourceRef::VariantSet(id) => id.to_tagged(),
        ResourceRef::Branch(id) => id.to_tagged(),
    }
}

fn source_attrs() -> ResourceAttributes {
    ResourceAttributes {
        kind: ResourceKind::Source,
        owner: Some(ResourceRef::Project(project())),
        range: None,
        created_revision: None,
        related: vec![],
    }
}

fn valid_task() -> AuthorizedTask {
    AuthorizedTask {
        task: task_ref(),
        principal: agent_principal(),
        project: project(),
        activation: Activation::UserIssued,
        validity: Validity::default(),
    }
}

fn valid_grant(budget: Option<u64>, ceiling: Option<PolicyEpoch>) -> Grant {
    Grant {
        id: grant_ref(),
        issued_by: Principal::new(PrincipalKind::Human, "sv659-issuer").expect("literal principal"),
        principal: agent_principal(),
        project: project(),
        binding: GrantBinding::Task { task: task_ref() },
        capabilities: BTreeSet::from([cap_ref("synvelis.midi.add-note", 1)]),
        permissions: PermissionSet::of([
            synvelis_gateway::capability::PermissionKind::MutateProject,
        ]),
        data_access: DataAccessSet::of([
            synvelis_gateway::capability::DataAccessClass::MetadataRead,
        ]),
        scope: ResourceScope::Exact {
            resources: BTreeSet::from([source()]),
        },
        create_within: None,
        approval_policy: ApprovalPolicy::DelegatedApply,
        limits: GrantLimits {
            apply_budget: budget,
            job_budget: None,
        },
        validity: Validity::default(),
        epoch_ceiling: ceiling,
        issued_at_revision: Some(ProjectRevision(10)),
    }
}

struct EvalRig {
    inner: Arc<InMemoryPolicyStore>,
    trace: Arc<Trace>,
    policy: GrantPolicy,
    gw: Gateway,
}

fn eval_rig_with_oracle(oracle: StaticOracle) -> EvalRig {
    let inner = Arc::new(InMemoryPolicyStore::new());
    let trace = Arc::new(Trace::default());
    let store = Arc::new(TracedStore {
        inner: inner.clone(),
        trace: trace.clone(),
    });
    let clock = Arc::new(TracedClock {
        inner: ManualClock::new(PolicyInstant::new(10)),
        trace: trace.clone(),
    });
    let oracle = Arc::new(TracedOracle {
        inner: oracle,
        trace: trace.clone(),
    });
    let policy = GrantPolicy::new(store, clock, oracle);
    let gw = fixture_gateway();
    EvalRig {
        inner,
        trace,
        policy,
        gw,
    }
}

fn eval_rig() -> EvalRig {
    let mut oracle = StaticOracle::new();
    oracle.known(project(), source(), source_attrs());
    eval_rig_with_oracle(oracle)
}

fn bind_add_note(gw: &mut Gateway) -> synvelis_gateway::request::OperationRequest {
    bind(gw, &add_note_wire(), agent_caller())
}

fn add_note_descriptor(gw: &Gateway) -> CapabilityDescriptor {
    descriptor(gw, "synvelis.midi.add-note", 1)
}

fn bind_create_source(gw: &mut Gateway) -> synvelis_gateway::request::OperationRequest {
    bind(gw, &create_source_wire(), agent_caller())
}

fn create_source_descriptor(gw: &Gateway) -> CapabilityDescriptor {
    descriptor(gw, "synvelis.midi.create-source", 0)
}

fn project_ref() -> ResourceRef {
    ResourceRef::Project(project())
}

fn project_attrs() -> ResourceAttributes {
    ResourceAttributes {
        kind: ResourceKind::Project,
        owner: None,
        range: None,
        created_revision: None,
        related: vec![],
    }
}

fn create_eval_rig() -> EvalRig {
    let mut oracle = StaticOracle::new();
    oracle.known(project(), project_ref(), project_attrs());
    eval_rig_with_oracle(oracle)
}

fn create_within(parents: OwnerConstraint, kinds: BTreeSet<ResourceKind>) -> CreateWithin {
    CreateWithin {
        parents,
        kinds,
        placement: None,
    }
}

fn issue_create_grant(
    store: &InMemoryPolicyStore,
    within: Option<CreateWithin>,
    budget: Option<u64>,
) {
    let mut grant = valid_grant(budget, None);
    grant.capabilities = BTreeSet::from([cap_ref("synvelis.midi.create-source", 0)]);
    grant.data_access = DataAccessSet::of([]);
    grant.scope = ResourceScope::Exact {
        resources: BTreeSet::new(),
    };
    grant.create_within = within;
    store.issue_task(valid_task());
    store.issue_grant(grant);
}

fn issue_valid_pair(
    store: &InMemoryPolicyStore,
    budget: Option<u64>,
    ceiling: Option<PolicyEpoch>,
) {
    store.issue_task(valid_task());
    store.issue_grant(valid_grant(budget, ceiling));
}

fn deny_reason(decision: &AuthorizationDecision) -> &str {
    match decision {
        AuthorizationDecision::Deny { reason } => reason,
        other => panic!("expected deny, got {other:?}"),
    }
}

/// Scripted positive trace for a real bound mutation at Commit: one
/// task read, one grant read, lazy epoch only because the grant has a
/// ceiling, one exact-resource oracle lookup, one clock-pinned atomic
/// spend, and no fresh failure re-read on success.
#[test]
fn evaluation_dependency_trace_positive_commit() {
    let mut rig = eval_rig();
    issue_valid_pair(&rig.inner, Some(1), Some(PolicyEpoch(0)));
    let req = bind_add_note(&mut rig.gw);
    let desc = add_note_descriptor(&rig.gw);

    let decision = rig.policy.evaluate_commit(&req, &desc);
    assert!(matches!(decision, AuthorizationDecision::PermitForStage));
    assert_eq!(
        rig.trace.events(),
        vec![
            TraceEvent::ClockNow(10),
            TraceEvent::Task(TASK_TEXT.to_owned()),
            TraceEvent::Grant(GRANT_TEXT.to_owned()),
            TraceEvent::ClockNow(10),
            TraceEvent::Epoch,
            TraceEvent::Oracle {
                project: project().to_tagged(),
                resource: SourceId::new(SOURCE_RAW).to_tagged(),
            },
            TraceEvent::ClockNow(10),
            TraceEvent::Consume {
                grant: GRANT_TEXT.to_owned(),
                now: 10,
            },
        ]
    );
    assert_eq!(
        rig.inner
            .grant(&grant_ref())
            .expect("grant")
            .consumed_applies,
        1
    );
}

/// A missing first authority link stops the chain immediately: grant,
/// oracle, epoch, and consumption are never touched.
#[test]
fn evaluation_dependency_trace_short_circuits_before_unreached_dependencies() {
    let mut rig = eval_rig();
    let req = bind_add_note(&mut rig.gw);
    let desc = add_note_descriptor(&rig.gw);

    let decision = rig.policy.evaluate_commit(&req, &desc);
    assert_eq!(deny_reason(&decision), "no applicable authorization");
    assert_eq!(
        rig.trace.events(),
        vec![
            TraceEvent::ClockNow(10),
            TraceEvent::Task(TASK_TEXT.to_owned()),
        ]
    );
}

/// A revoked bound grant denies before capability/scope evaluation:
/// no epoch read (the revoked dimension precedes it), no resource
/// lookup, and no budget mutation.
#[test]
fn evaluation_dependency_trace_dimension_short_circuit() {
    let mut rig = eval_rig();
    issue_valid_pair(&rig.inner, Some(1), Some(PolicyEpoch(0)));
    rig.inner.revoke_grant(&grant_ref());
    let req = bind_add_note(&mut rig.gw);
    let desc = add_note_descriptor(&rig.gw);

    let decision = rig.policy.evaluate_commit(&req, &desc);
    assert_eq!(deny_reason(&decision), "grant revoked");
    assert_eq!(
        rig.trace.events(),
        vec![
            TraceEvent::ClockNow(10),
            TraceEvent::Task(TASK_TEXT.to_owned()),
            TraceEvent::Grant(GRANT_TEXT.to_owned()),
            TraceEvent::ClockNow(10),
        ]
    );
    assert_eq!(
        rig.inner
            .grant(&grant_ref())
            .expect("grant")
            .consumed_applies,
        0
    );
}

/// A failed atomic spend is explained only through the production
/// shell's fresh re-read: fresh grant state, a fresh clock observation,
/// and the lazy epoch read when the record has a ceiling.
#[test]
fn evaluation_dependency_trace_failed_spend_fresh_reread() {
    let mut rig = eval_rig();
    issue_valid_pair(&rig.inner, Some(0), Some(PolicyEpoch(0)));
    let req = bind_add_note(&mut rig.gw);
    let desc = add_note_descriptor(&rig.gw);

    let decision = rig.policy.evaluate_commit(&req, &desc);
    assert_eq!(deny_reason(&decision), "apply budget exhausted");
    assert_eq!(
        rig.trace.events(),
        vec![
            TraceEvent::ClockNow(10),
            TraceEvent::Task(TASK_TEXT.to_owned()),
            TraceEvent::Grant(GRANT_TEXT.to_owned()),
            TraceEvent::ClockNow(10),
            TraceEvent::Epoch,
            TraceEvent::Oracle {
                project: project().to_tagged(),
                resource: SourceId::new(SOURCE_RAW).to_tagged(),
            },
            TraceEvent::ClockNow(10),
            TraceEvent::Consume {
                grant: GRANT_TEXT.to_owned(),
                now: 10,
            },
            TraceEvent::ClockNow(10),
            TraceEvent::Grant(GRANT_TEXT.to_owned()),
            TraceEvent::Epoch,
        ]
    );
    assert_eq!(
        rig.inner
            .grant(&grant_ref())
            .expect("grant")
            .consumed_applies,
        0
    );
}

/// Preflight permission does not consume the delegated-apply budget;
/// the store trace has no `try_consume_apply` call at all.
#[test]
fn evaluation_dependency_trace_preflight_never_spends() {
    let mut rig = eval_rig();
    issue_valid_pair(&rig.inner, Some(1), Some(PolicyEpoch(0)));
    let req = bind_add_note(&mut rig.gw);
    let desc = add_note_descriptor(&rig.gw);

    let decision = rig
        .policy
        .decide(&req, AuthorizationStage::RequestApply, &desc);
    assert!(matches!(decision, AuthorizationDecision::PermitForStage));
    assert!(
        rig.trace
            .events()
            .iter()
            .all(|event| !matches!(event, TraceEvent::Consume { .. }))
    );
    assert_eq!(
        rig.inner
            .grant(&grant_ref())
            .expect("grant")
            .consumed_applies,
        0
    );
}

/// The public create-target matrix: each structured defect denies with
/// the same non-disclosing reason, stops before the apply-budget gate,
/// and probes the oracle only after the create axis itself exists.
#[test]
fn create_target_public_matrix_fail_closed_without_budget() {
    let permitted = || create_within(OwnerConstraint::Any, BTreeSet::from([ResourceKind::Source]));
    let parent_not_permitted = || {
        create_within(
            OwnerConstraint::OneOf {
                refs: BTreeSet::from([ResourceRef::Project(ProjectId::new(43))]),
            },
            BTreeSet::from([ResourceKind::Source]),
        )
    };
    let kind_not_permitted =
        || create_within(OwnerConstraint::Any, BTreeSet::from([ResourceKind::Clip]));
    let rows: [(&str, Option<CreateWithin>, bool, usize); 4] = [
        ("missing create axis", None, true, 0),
        ("unresolved parent", Some(permitted()), false, 1),
        (
            "parent not permitted",
            Some(parent_not_permitted()),
            true,
            1,
        ),
        ("kind not permitted", Some(kind_not_permitted()), true, 1),
    ];

    for (name, within, parent_known, oracle_calls) in rows {
        let mut oracle = StaticOracle::new();
        if parent_known {
            oracle.known(project(), project_ref(), project_attrs());
        }
        let mut rig = eval_rig_with_oracle(oracle);
        issue_create_grant(&rig.inner, within, Some(1));
        let req = bind_create_source(&mut rig.gw);
        let desc = create_source_descriptor(&rig.gw);

        let decision = rig.policy.evaluate_commit(&req, &desc);
        assert_eq!(
            deny_reason(&decision),
            "creation outside grant constraints",
            "{name}"
        );
        assert_eq!(
            rig.inner
                .grant(&grant_ref())
                .expect("grant")
                .consumed_applies,
            0,
            "{name} must stop before budget consumption"
        );
        assert_eq!(
            rig.trace
                .events()
                .iter()
                .filter(|event| matches!(event, TraceEvent::Oracle { .. }))
                .count(),
            oracle_calls,
            "{name} oracle probe count"
        );
    }
}

/// The positive public target path reaches the normal commit gate and
/// consumes exactly the one delegated apply it authorizes.
#[test]
fn create_target_positive_consumes_commit_budget() {
    let mut rig = create_eval_rig();
    issue_create_grant(
        &rig.inner,
        Some(create_within(
            OwnerConstraint::Any,
            BTreeSet::from([ResourceKind::Source]),
        )),
        Some(1),
    );
    let req = bind_create_source(&mut rig.gw);
    let desc = create_source_descriptor(&rig.gw);

    let decision = rig.policy.evaluate_commit(&req, &desc);
    assert!(matches!(decision, AuthorizationDecision::PermitForStage));
    assert_eq!(
        rig.inner
            .grant(&grant_ref())
            .expect("grant")
            .consumed_applies,
        1
    );
    assert!(
        rig.trace.events().iter().any(|event| matches!(
            event,
            TraceEvent::Oracle { resource, .. } if resource == &project().to_tagged()
        )),
        "the public path must resolve the create parent through the oracle"
    );
}

/// A grant placement bound is fail-closed when the public create
/// operation carries no placement range. Placement shape coverage is
/// outside this slice; this row pins only the missing-range boundary.
#[test]
fn create_target_missing_required_placement_denies_without_budget() {
    let mut rig = create_eval_rig();
    let mut within = create_within(OwnerConstraint::Any, BTreeSet::from([ResourceKind::Source]));
    within.placement = Some(PlacementConstraint {
        arg: "position".to_owned(),
        bound: TypedRange {
            domain: TimeDomain::ProjectMusical,
            start: 0,
            len: 960,
        },
    });
    issue_create_grant(&rig.inner, Some(within), Some(1));
    let req = bind_create_source(&mut rig.gw);
    let desc = create_source_descriptor(&rig.gw);

    let decision = rig.policy.evaluate_commit(&req, &desc);
    assert_eq!(deny_reason(&decision), "creation outside grant constraints");
    assert_eq!(
        rig.inner
            .grant(&grant_ref())
            .expect("grant")
            .consumed_applies,
        0
    );
}

/// The effect-aware public authorization path uses the same create axis
/// after the target preflight: a valid target passes first, then the
/// handwritten typed `CreateEffect` rows decide the effect verdict.
#[test]
fn create_effect_public_path_matches_target_axis_contract() {
    let mut rig = create_eval_rig();
    issue_create_grant(
        &rig.inner,
        Some(create_within(
            OwnerConstraint::Any,
            BTreeSet::from([ResourceKind::Source]),
        )),
        Some(1),
    );
    let req = bind_create_source(&mut rig.gw);
    let desc = create_source_descriptor(&rig.gw);
    let rows = [(ResourceKind::Clip, false), (ResourceKind::Source, true)];

    for (creates, expected_permit) in rows {
        let effects = ScopedEffects {
            creates: vec![CreateEffect {
                parent: project_ref(),
                creates,
                range: None,
            }],
            ..ScopedEffects::default()
        };
        let decision =
            rig.policy
                .evaluate_effects(&req, AuthorizationStage::RequestApply, &desc, &effects);
        if expected_permit {
            assert!(
                matches!(decision, AuthorizationDecision::PermitForStage),
                "typed create effect for {creates:?} must be admitted"
            );
        } else {
            assert_eq!(
                deny_reason(&decision),
                "creation outside grant constraints",
                "typed create effect for {creates:?} must use the same opaque denial"
            );
        }
    }
    assert_eq!(
        rig.inner
            .grant(&grant_ref())
            .expect("grant")
            .consumed_applies,
        0,
        "RequestApply effect authorization must not consume budget"
    );
}

fn proactive_task() -> AuthorizedTask {
    AuthorizedTask {
        task: task_ref(),
        principal: agent_principal(),
        project: project(),
        activation: Activation::Proactive {
            permit: permit_ref(),
        },
        validity: Validity::default(),
    }
}

fn valid_permit() -> ProactivePermit {
    ProactivePermit {
        id: permit_ref(),
        principal: agent_principal(),
        project: project(),
        condition: "sv659 proactive fixture".to_owned(),
        validity: Validity::default(),
    }
}

/// A proactive activation adds exactly one permit lookup between the
/// task and grant observations; all later dependency ordering is the
/// same production shell path as the user-issued positive trace.
#[test]
fn evaluation_dependency_trace_proactive_permit_chain() {
    let mut rig = eval_rig();
    rig.inner.issue_task(proactive_task());
    rig.inner.issue_proactive_permit(valid_permit());
    rig.inner
        .issue_grant(valid_grant(Some(1), Some(PolicyEpoch(0))));
    let req = bind_add_note(&mut rig.gw);
    let desc = add_note_descriptor(&rig.gw);

    let decision = rig.policy.evaluate_commit(&req, &desc);
    assert!(matches!(decision, AuthorizationDecision::PermitForStage));
    assert_eq!(
        rig.trace.events(),
        vec![
            TraceEvent::ClockNow(10),
            TraceEvent::Task(TASK_TEXT.to_owned()),
            TraceEvent::Permit(PERMIT_TEXT.to_owned()),
            TraceEvent::Grant(GRANT_TEXT.to_owned()),
            TraceEvent::ClockNow(10),
            TraceEvent::Epoch,
            TraceEvent::Oracle {
                project: project().to_tagged(),
                resource: SourceId::new(SOURCE_RAW).to_tagged(),
            },
            TraceEvent::ClockNow(10),
            TraceEvent::Consume {
                grant: GRANT_TEXT.to_owned(),
                now: 10,
            },
        ]
    );
}

/// A dead proactive permit closes the authority chain before the grant
/// lookup: execution-grant existence is never probed and no downstream
/// dependency runs.
#[test]
fn evaluation_dependency_trace_dead_permit_short_circuits_before_grant() {
    let mut rig = eval_rig();
    rig.inner.issue_task(proactive_task());
    let mut permit = valid_permit();
    permit.validity.expires_at = Some(PolicyInstant::new(9));
    rig.inner.issue_proactive_permit(permit);
    rig.inner
        .issue_grant(valid_grant(Some(1), Some(PolicyEpoch(0))));
    let req = bind_add_note(&mut rig.gw);
    let desc = add_note_descriptor(&rig.gw);

    let decision = rig.policy.evaluate_commit(&req, &desc);
    assert_eq!(deny_reason(&decision), "no applicable authorization");
    assert_eq!(
        rig.trace.events(),
        vec![
            TraceEvent::ClockNow(10),
            TraceEvent::Task(TASK_TEXT.to_owned()),
            TraceEvent::Permit(PERMIT_TEXT.to_owned()),
        ]
    );
    assert_eq!(
        rig.inner
            .grant(&grant_ref())
            .expect("grant")
            .consumed_applies,
        0
    );
}

// ── Store equivalence ───────────────────────────────────────

fn grant_for_store(
    id: &str,
    expires_at: Option<u64>,
    ceiling: Option<PolicyEpoch>,
    budget: Option<u64>,
) -> Grant {
    Grant {
        id: GrantRef::new(id).expect("literal grant ref"),
        issued_by: Principal::new(PrincipalKind::Human, "store-test-issuer")
            .expect("literal principal"),
        principal: agent_principal(),
        project: project(),
        binding: GrantBinding::Task { task: task_ref() },
        capabilities: BTreeSet::new(),
        permissions: PermissionSet::new(),
        data_access: DataAccessSet::new(),
        scope: ResourceScope::Exact {
            resources: BTreeSet::new(),
        },
        create_within: None,
        approval_policy: ApprovalPolicy::DelegatedApply,
        limits: GrantLimits {
            apply_budget: budget,
            job_budget: None,
        },
        validity: Validity {
            expires_at: expires_at.map(PolicyInstant::new),
            revoked: false,
        },
        epoch_ceiling: ceiling,
        issued_at_revision: None,
    }
}

fn task_view(task: Option<AuthorizedTask>) -> String {
    match task {
        None => "miss".to_owned(),
        Some(task) => format!(
            "hit:{}:{}:{}:{}:{}",
            task.task.as_str(),
            task.principal.id(),
            task.project.raw(),
            matches!(task.activation, Activation::UserIssued),
            task.validity.revoked,
        ),
    }
}

fn permit_view(permit: Option<ProactivePermit>) -> String {
    match permit {
        None => "miss".to_owned(),
        Some(permit) => format!(
            "hit:{}:{}:{}:{}",
            permit.id.as_str(),
            permit.principal.id(),
            permit.project.raw(),
            permit.validity.revoked,
        ),
    }
}

fn grant_view(record: Option<GrantRecord>) -> String {
    match record {
        None => "miss".to_owned(),
        Some(record) => format!(
            "hit:{}:consumed={}:revoked={}:expires={:?}:ceiling={:?}:budget={:?}",
            record.grant.id.as_str(),
            record.consumed_applies,
            record.grant.validity.revoked,
            record.grant.validity.expires_at.map(PolicyInstant::raw),
            record.grant.epoch_ceiling.map(|e| e.0),
            record.grant.limits.apply_budget,
        ),
    }
}

fn script_initial_misses<S: PolicyAdmin>(store: &S, out: &mut Vec<String>) {
    let missing_task = TaskRef::new("missing-task").expect("literal ref");
    let missing_permit = ProactivePermitRef::new("missing-permit").expect("literal ref");
    let missing_grant = GrantRef::new("missing-grant").expect("literal ref");
    out.push(format!(
        "initial-task={}",
        task_view(store.task(&missing_task))
    ));
    out.push(format!(
        "initial-permit={}",
        permit_view(store.proactive_permit(&missing_permit))
    ));
    out.push(format!(
        "initial-grant={}",
        grant_view(store.grant(&missing_grant))
    ));
    out.push(format!("initial-epoch={}", store.policy_epoch().0));
}

fn script_task_and_permit<S: PolicyAdmin>(store: &S, out: &mut Vec<String>) {
    store.issue_task(valid_task()).expect("issue task");
    out.push(format!(
        "issued-task={}",
        task_view(store.task(&task_ref()))
    ));
    store.revoke_task(&task_ref()).expect("revoke task");
    out.push(format!(
        "revoked-task={}",
        task_view(store.task(&task_ref()))
    ));

    let permit = ProactivePermit {
        id: permit_ref(),
        principal: agent_principal(),
        project: project(),
        condition: "store equivalence fixture".to_owned(),
        validity: Validity::default(),
    };
    store.issue_permit(permit).expect("issue permit");
    out.push(format!(
        "issued-permit={}",
        permit_view(store.proactive_permit(&permit_ref()))
    ));
    store.revoke_permit(&permit_ref()).expect("revoke permit");
    out.push(format!(
        "revoked-permit={}",
        permit_view(store.proactive_permit(&permit_ref()))
    ));
}

fn script_live_grant<S: PolicyAdmin>(store: &S, out: &mut Vec<String>) {
    let live = GrantRef::new("store-live").expect("literal ref");
    store
        .issue_grant(grant_for_store("store-live", None, None, Some(1)))
        .expect("issue live grant");
    out.push(format!("live-before={}", grant_view(store.grant(&live))));
    out.push(format!(
        "live-spend-1={}",
        store.try_consume_apply(&live, PolicyInstant::new(1))
    ));
    out.push(format!("live-after-1={}", grant_view(store.grant(&live))));
    out.push(format!(
        "live-spend-2={}",
        store.try_consume_apply(&live, PolicyInstant::new(2))
    ));
    out.push(format!("live-after-2={}", grant_view(store.grant(&live))));
}

fn script_failure_grants<S: PolicyAdmin>(store: &S, out: &mut Vec<String>) {
    let revoked = GrantRef::new("store-revoked").expect("literal ref");
    store
        .issue_grant(grant_for_store("store-revoked", None, None, None))
        .expect("issue revoked grant");
    store.revoke_grant(&revoked).expect("revoke grant");
    out.push(format!(
        "revoked-state={}",
        grant_view(store.grant(&revoked))
    ));
    out.push(format!(
        "revoked-spend={}",
        store.try_consume_apply(&revoked, PolicyInstant::new(1))
    ));

    let expired = GrantRef::new("store-expired").expect("literal ref");
    store
        .issue_grant(grant_for_store("store-expired", Some(5), None, None))
        .expect("issue expired grant");
    out.push(format!(
        "expired-state={}",
        grant_view(store.grant(&expired))
    ));
    out.push(format!(
        "expired-spend-at-5={}",
        store.try_consume_apply(&expired, PolicyInstant::new(5))
    ));
    out.push(format!(
        "expired-spend-at-6={}",
        store.try_consume_apply(&expired, PolicyInstant::new(6))
    ));

    let superseded = GrantRef::new("store-superseded").expect("literal ref");
    store
        .issue_grant(grant_for_store(
            "store-superseded",
            None,
            Some(PolicyEpoch(0)),
            None,
        ))
        .expect("issue superseded grant");
    out.push(format!(
        "epoch-advanced={}",
        store.advance_epoch().expect("advance epoch").0
    ));
    out.push(format!(
        "superseded-state={}",
        grant_view(store.grant(&superseded))
    ));
    out.push(format!(
        "superseded-spend={}",
        store.try_consume_apply(&superseded, PolicyInstant::new(7))
    ));
}

fn run_store_script<S: PolicyAdmin>(store: &S) -> Vec<String> {
    let mut out = Vec::new();
    script_initial_misses(store, &mut out);
    script_task_and_permit(store, &mut out);
    script_live_grant(store, &mut out);
    script_failure_grants(store, &mut out);
    out
}

fn store_state_snapshot<S: PolicyAdmin>(store: &S) -> Vec<String> {
    [
        task_view(store.task(&task_ref())),
        permit_view(store.proactive_permit(&permit_ref())),
        grant_view(store.grant(&GrantRef::new("store-live").expect("literal ref"))),
        grant_view(store.grant(&GrantRef::new("store-revoked").expect("literal ref"))),
        grant_view(store.grant(&GrantRef::new("store-expired").expect("literal ref"))),
        grant_view(store.grant(&GrantRef::new("store-superseded").expect("literal ref"))),
        format!("epoch={}", store.policy_epoch().0),
    ]
    .into_iter()
    .collect()
}

/// The in-memory and durable-file stores execute the same sequential
/// miss/hit, issue/revoke, epoch, successful spend, and four failure
/// scripts with the same observable trace; reopening the file store
/// preserves the same observable state.
#[test]
fn memory_and_file_stores_are_observably_equivalent_across_reopen() {
    let memory = InMemoryPolicyStore::new();
    let memory_trace = run_store_script(&memory);
    let memory_state = store_state_snapshot(&memory);

    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system clock after epoch")
        .as_nanos();
    let path = synvelis_test_support::test_tmp_dir().join(format!(
        "synvelis-sv659-store-conformance-{}-{nonce}.log",
        std::process::id(),
    ));
    let (file_store, open_report) = FilePolicyStore::open(&path).expect("open file store");
    assert_eq!(open_report.unreadable_records, 0);
    let file_trace = run_store_script(&file_store);
    let file_state_before_close = store_state_snapshot(&file_store);
    drop(file_store);

    let (reopened, reopen_report) = FilePolicyStore::open(&path).expect("reopen file store");
    let file_state_after_reopen = store_state_snapshot(&reopened);
    drop(reopened);
    let _ = fs::remove_file(&path);

    assert_eq!(memory_trace, file_trace);
    assert_eq!(memory_state, file_state_before_close);
    assert_eq!(memory_state, file_state_after_reopen);
    assert_eq!(reopen_report.unreadable_records, 0);
}

// ── Project oracle and clocks ───────────────────────────────

fn small_project() -> Project {
    let mut p = Project::new(project(), "sv659-oracle-fixture");
    let track = TrackId::new(3);
    let lane = LaneId::new(4);
    let clip = ClipId::new(11);
    let asset = AssetId::new(5);
    let source_id = SourceId::new(SOURCE_RAW);
    p.tracks.insert(
        track,
        Track {
            id: track,
            name: "oracle-track".to_owned(),
            lane_ids: vec![lane],
        },
    );
    p.lanes.insert(
        lane,
        Lane {
            id: lane,
            track_id: track,
            clip_ids: vec![clip],
        },
    );
    p.assets.insert(
        asset,
        Asset {
            id: asset,
            digest: "sha256:sv659-asset".to_owned(),
        },
    );
    p.sources.insert(
        source_id,
        Source {
            id: source_id,
            asset_id: asset,
            content_digest: "sha256:sv659-source".to_owned(),
            state: SourceState::Verified,
        },
    );
    p.clips.insert(
        clip,
        Clip {
            id: clip,
            lane_id: lane,
            source_id,
            placement: ClipPlacement {
                anchor: TimeAnchor::Musical(MusicalTick::new(120)),
                extent: ClipExtent::Musical(MusicalDuration::new(240).expect("literal duration")),
            },
            playback: ClipPlayback {
                source_region: SourceRange::try_new(
                    SourceFrame::new(0).expect("literal frame"),
                    SourceFrame::new(48_000).expect("literal frame"),
                )
                .expect("valid source range"),
                mapping: PlaybackMapping::Natural,
            },
            muted: false,
        },
    );
    p
}

/// `ProjectOracle` facts for a small fixture are checked against an
/// independent handwritten table and an independently populated
/// `StaticOracle`: Known/Unresolved, project mismatch, exact resources,
/// ownership/range, and clip→source→asset related facts.
#[test]
fn project_oracle_matches_independent_handwritten_expectations() {
    let state = small_project();
    let oracle = ProjectOracle::of(state);
    let clip = ResourceRef::Clip(ClipId::new(11));
    let source_ref = source();
    let asset = ResourceRef::Asset(AssetId::new(5));
    let lane = ResourceRef::Lane(LaneId::new(4));
    let project_ref = ResourceRef::Project(project());

    let expected_clip = ResourceAttributes {
        kind: ResourceKind::Clip,
        owner: Some(lane),
        range: Some(TypedRange {
            domain: TimeDomain::ProjectMusical,
            start: 120,
            len: 240,
        }),
        created_revision: None,
        related: vec![source_ref],
    };
    let expected_source = ResourceAttributes {
        kind: ResourceKind::Source,
        owner: Some(project_ref),
        range: None,
        created_revision: None,
        related: vec![asset],
    };
    let expected_project = ResourceAttributes {
        kind: ResourceKind::Project,
        owner: None,
        range: None,
        created_revision: None,
        related: vec![],
    };

    let mut independent = StaticOracle::new();
    independent.known(project(), clip, expected_clip.clone());
    independent.known(project(), source_ref, expected_source.clone());
    independent.known(project(), project_ref, expected_project.clone());

    for resource in [clip, source_ref, project_ref] {
        assert_eq!(
            oracle.facts(project(), &resource),
            independent.facts(project(), &resource),
            "independent twin differs for {resource:?}",
        );
        assert!(matches!(
            oracle.facts(project(), &resource),
            ResourceFacts::Known(_)
        ));
    }
    assert_eq!(
        oracle.facts(project(), &clip),
        ResourceFacts::Known(expected_clip)
    );
    assert_eq!(
        oracle.facts(project(), &source_ref),
        ResourceFacts::Known(expected_source)
    );

    let foreign_project = ProjectId::new(PROJECT_RAW + 1);
    for resource in [clip, source_ref, project_ref] {
        assert_eq!(
            oracle.facts(foreign_project, &resource),
            ResourceFacts::Unresolved,
            "project mismatch must be fail-closed for {resource:?}",
        );
    }
    assert_eq!(
        oracle.facts(project(), &ResourceRef::Clip(ClipId::new(999))),
        ResourceFacts::Unresolved
    );
    assert_eq!(
        oracle.facts(project(), &ResourceRef::Asset(AssetId::new(999))),
        ResourceFacts::Unresolved
    );
}

/// `ManualClock` is a deterministic scripted instant source. The test
/// pins exact positions only; it deliberately makes no monotonicity
/// claim about any external time source.
#[test]
fn manual_clock_replays_scripted_instants_exactly() {
    let clock = ManualClock::new(PolicyInstant::new(10));
    assert_eq!(clock.now(), PolicyInstant::new(10));
    clock.set(PolicyInstant::new(20));
    assert_eq!(clock.now(), PolicyInstant::new(20));
    clock.advance(5);
    assert_eq!(clock.now(), PolicyInstant::new(25));
    clock.set(PolicyInstant::new(3));
    assert_eq!(clock.now(), PolicyInstant::new(3));
}

/// `SystemClock` type-integrates as a `PolicyClock` and returns an
/// instant. No ordering or monotonicity property is asserted here.
#[test]
fn system_clock_smoke_type_integration_only() {
    let clock: Arc<dyn PolicyClock> = Arc::new(SystemClock);
    let instant = clock.now();
    assert!(instant.raw() > 0);
}

// ── Real prepared-effects authorization conformance ─────────

struct RecordingPrepareAuthorizer {
    inner: PreparePolicy,
    effects: Mutex<Vec<(PreparedEffects, Arc<dyn ResourceOracle>)>>,
    emissions: Mutex<
        Vec<(
            BTreeSet<synvelis_gateway::capability::DataAccessClass>,
            bool,
        )>,
    >,
}

impl RecordingPrepareAuthorizer {
    fn new(store: Arc<dyn PolicyStore>, clock: Arc<dyn PolicyClock>) -> Self {
        Self {
            inner: PreparePolicy::new(store, clock),
            effects: Mutex::new(Vec::new()),
            emissions: Mutex::new(Vec::new()),
        }
    }

    fn effect_calls(&self) -> Vec<PreparedEffects> {
        self.effects
            .lock()
            .expect("recorded effects poisoned")
            .iter()
            .map(|(prepared, _)| prepared.clone())
            .collect()
    }

    fn fact_oracles(&self) -> Vec<Arc<dyn ResourceOracle>> {
        self.effects
            .lock()
            .expect("recorded effects poisoned")
            .iter()
            .map(|(_, facts)| facts.clone())
            .collect()
    }

    fn emission_calls(
        &self,
    ) -> Vec<(
        BTreeSet<synvelis_gateway::capability::DataAccessClass>,
        bool,
    )> {
        self.emissions
            .lock()
            .expect("recorded emissions poisoned")
            .clone()
    }
}

impl PrepareAuthorizer for RecordingPrepareAuthorizer {
    fn authorize_effects(
        &self,
        req: &synvelis_gateway::request::OperationRequest,
        capability: &CapabilityDescriptor,
        prepared: &PreparedEffects,
        facts: Arc<dyn ResourceOracle>,
    ) -> AuthorizationDecision {
        self.effects
            .lock()
            .expect("recorded effects poisoned")
            .push((prepared.clone(), facts.clone()));
        self.inner
            .authorize_effects(req, capability, prepared, facts)
    }

    fn authorize_emission(
        &self,
        req: &synvelis_gateway::request::OperationRequest,
        capability: &CapabilityDescriptor,
        classes: &BTreeSet<synvelis_gateway::capability::DataAccessClass>,
        external: bool,
    ) -> AuthorizationDecision {
        self.emissions
            .lock()
            .expect("recorded emissions poisoned")
            .push((classes.clone(), external));
        self.inner
            .authorize_emission(req, capability, classes, external)
    }
}

struct PrepareLatestOracle {
    source: Arc<MemorySnapshotSource>,
}

impl ResourceOracle for PrepareLatestOracle {
    fn facts(&self, project: ProjectId, resource: &ResourceRef) -> ResourceFacts {
        let Some(revision) = self.source.latest_revision(project) else {
            return ResourceFacts::Unresolved;
        };
        let Some(state) = self.source.pin(project, revision) else {
            return ResourceFacts::Unresolved;
        };
        match attributes(&state, resource) {
            Some(attrs) => ResourceFacts::Known(attrs),
            None => ResourceFacts::Unresolved,
        }
    }
}

fn clip() -> ResourceRef {
    ResourceRef::Clip(ClipId::new(11))
}

fn prepare_project_fixture() -> Project {
    let mut project_state = Project::new(project(), "sv659-prepare-fixture");
    project_state.id_watermark = 1_000;
    let track = TrackId::new(3);
    let lane = LaneId::new(4);
    let source_id = SourceId::new(SOURCE_RAW);
    project_state.tracks.insert(
        track,
        Track {
            id: track,
            name: "track".to_owned(),
            lane_ids: vec![lane],
        },
    );
    project_state.lanes.insert(
        lane,
        Lane {
            id: lane,
            track_id: track,
            clip_ids: vec![ClipId::new(11)],
        },
    );
    project_state.assets.insert(
        AssetId::new(5),
        Asset {
            id: AssetId::new(5),
            digest: "sha256:asset5".to_owned(),
        },
    );
    project_state.sources.insert(
        source_id,
        Source {
            id: source_id,
            asset_id: AssetId::new(5),
            content_digest: "sha256:source10".to_owned(),
            state: SourceState::Verified,
        },
    );
    project_state.clips.insert(
        ClipId::new(11),
        Clip {
            id: ClipId::new(11),
            lane_id: lane,
            source_id,
            placement: ClipPlacement {
                anchor: TimeAnchor::Musical(MusicalTick::new(120)),
                extent: ClipExtent::Musical(MusicalDuration::new(240).expect("nonzero duration")),
            },
            playback: ClipPlayback {
                source_region: SourceRange::try_new(
                    SourceFrame::new(0).expect("zero frame"),
                    SourceFrame::new(48_000).expect("nonzero frame"),
                )
                .expect("valid source range"),
                mapping: PlaybackMapping::Natural,
            },
            muted: false,
        },
    );
    project_state
}

fn prepare_grant() -> Grant {
    let mut grant = valid_grant(Some(2), None);
    grant.capabilities = BTreeSet::from([
        cap_ref("synvelis.operation.prepare", 0),
        cap_ref("synvelis.clip.mute", 0),
    ]);
    grant.data_access = DataAccessSet::of([
        synvelis_gateway::capability::DataAccessClass::MetadataRead,
        synvelis_gateway::capability::DataAccessClass::ExternalDisclosure,
    ]);
    grant.scope = ResourceScope::Exact {
        resources: BTreeSet::from([clip()]),
    };
    grant
}

fn prepare_wire() -> Value {
    json!({
        "request_id": "sv659-prepare-scope-effects",
        "capability": {"id": "synvelis.operation.prepare", "version": {"major": 1, "minor": 0}},
        "schema": {"name": "synvelis.operation.prepare.input", "version": {"major": 1, "minor": 0}},
        "project": project().to_tagged(),
        "args": {"operation": {
            "capability": {"id": "synvelis.clip.mute", "version": {"major": 1, "minor": 0}},
            "target": {"shape": "resource", "kind": "clip", "id": ClipId::new(11).to_tagged()},
            "args": {"muted": true},
        }},
        "consistency": {"kind": "expected-revision", "revision": 10},
        "task": TASK_TEXT,
        "grant": GRANT_TEXT,
    })
}

struct PreparedConformanceRig {
    engine: Arc<PrepareEngine>,
    gateway: Gateway,
    authorizer: Arc<RecordingPrepareAuthorizer>,
}

fn prepared_conformance_rig() -> PreparedConformanceRig {
    let store = Arc::new(InMemoryPolicyStore::new());
    store.issue_task(valid_task());
    store.issue_grant(prepare_grant());
    let clock: Arc<dyn PolicyClock> = Arc::new(ManualClock::new(PolicyInstant::new(1_000)));
    let source = Arc::new(MemorySnapshotSource::new());
    source.commit(project(), ProjectRevision(10), prepare_project_fixture());
    let oracle: Arc<dyn ResourceOracle> = Arc::new(PrepareLatestOracle {
        source: source.clone(),
    });
    let context = Arc::new(ContextProjectionEngine::new(
        source,
        Arc::new(NoSelectionSource),
        Arc::new(GrantPolicy::new(
            store.clone(),
            clock.clone(),
            oracle.clone(),
        )),
        clock.clone(),
        ContextBudget::default(),
    ));
    let proposals = Arc::new(ProposalStore::new(clock.clone(), 60_000, 30_000, 16));
    let gateway_policy = GrantPolicy::new(store.clone(), clock.clone(), oracle);
    let authorizer = Arc::new(RecordingPrepareAuthorizer::new(store, clock));
    let engine = Arc::new(PrepareEngine::new(
        context,
        authorizer.clone(),
        PrepareBudget::default(),
        proposals,
    ));
    let mut gateway = Gateway::with_evaluator(Box::new(gateway_policy));
    engine
        .install(&mut gateway)
        .expect("prepare engine installs");
    PreparedConformanceRig {
        engine,
        gateway,
        authorizer,
    }
}

/// The public `synvelis.operation.prepare` path feeds the real derived
/// effect metadata into `evaluate_effects`. The expectations here are
/// handwritten from the operation contract: the provisional gate sees
/// the target's impact set, the derived gate sees exactly the clip
/// write, and the retained record is the same metadata the commit path
/// will consume. This test is conformance evidence, not a proof oracle.
#[test]
fn prepared_effects_metadata_feeds_public_authorization_path() {
    let mut rig = prepared_conformance_rig();
    let outcome = rig
        .gateway
        .handle(&prepare_wire(), agent_caller())
        .expect("clip mute preparation succeeds");
    let GatewayOutcome::Completed { result } = outcome else {
        panic!("prepare must complete synchronously");
    };
    let proposal = result["proposal"].as_str().expect("proposal id").to_owned();

    let calls = rig.authorizer.effect_calls();
    assert_eq!(calls.len(), 2, "provisional and derived gates both run");
    let clip_ref = clip();
    let provisional = &calls[0];
    assert_eq!(provisional.scoped.reads, vec![clip_ref]);
    assert_eq!(provisional.scoped.writes, Vec::new());
    assert_eq!(provisional.scoped.creates, Vec::new());
    assert_eq!(provisional.scoped.deletes, Vec::new());
    assert_eq!(provisional.scoped.unsupported, Vec::<String>::new());
    assert_eq!(
        provisional.capabilities,
        vec![cap_ref("synvelis.clip.mute", 0)]
    );

    let derived = &calls[1];
    assert_eq!(derived.scoped.reads, vec![clip_ref]);
    assert_eq!(derived.scoped.writes, vec![clip_ref]);
    assert_eq!(derived.scoped.creates, Vec::new());
    assert_eq!(derived.scoped.deletes, Vec::new());
    assert_eq!(derived.scoped.disclosures, Vec::new());
    assert_eq!(derived.scoped.external_transfers, 0);
    assert_eq!(derived.scoped.unsupported, Vec::<String>::new());
    assert_eq!(derived.after_states, Vec::new());
    assert_eq!(derived.capabilities, vec![cap_ref("synvelis.clip.mute", 0)]);

    let record = rig
        .engine
        .prepared(&synvelis_gateway::id::ProposalRef::new(&proposal).expect("proposal ref"))
        .expect("retained prepared record");
    let writes: Vec<_> = record
        .prepared
        .effects
        .iter()
        .filter(|effect| effect.kind == synvelis_gateway::capability::EffectKind::Write)
        .collect();
    assert_eq!(writes.len(), 1);
    assert_eq!(writes[0].resource, clip_ref);
    assert_eq!(
        writes[0].before.as_ref().expect("before").kind,
        ResourceKind::Clip
    );
    assert_eq!(
        writes[0].after.as_ref().expect("after").kind,
        ResourceKind::Clip
    );
    assert_eq!(
        writes[0].before_detail.as_ref().expect("before detail")["muted"],
        json!(false)
    );
    assert_eq!(
        writes[0].after_detail.as_ref().expect("after detail")["muted"],
        json!(true)
    );

    let oracles = rig.authorizer.fact_oracles();
    assert_eq!(oracles.len(), 2);
    for oracle in oracles {
        let facts = oracle.facts(project(), &clip_ref);
        let ResourceFacts::Known(attrs) = facts else {
            panic!("pinned oracle must resolve the base clip");
        };
        assert_eq!(attrs.kind, ResourceKind::Clip);
        assert_eq!(attrs.owner, Some(ResourceRef::Lane(LaneId::new(4))));
        assert_eq!(
            oracle.facts(project(), &ResourceRef::Clip(ClipId::new(999))),
            ResourceFacts::Unresolved
        );
    }

    assert_eq!(
        rig.authorizer.emission_calls(),
        vec![(
            BTreeSet::from([synvelis_gateway::capability::DataAccessClass::MetadataRead]),
            true,
        )]
    );
}
