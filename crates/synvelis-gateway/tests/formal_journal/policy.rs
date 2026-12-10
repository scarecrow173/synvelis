//! Issue #601 slice 2 — `GrantPolicy` property suite.
//!
//! Target contracts (product source of truth:
//! `crates/synvelis-gateway/src/policy.rs`, `src/authorization.rs`):
//!
//! - Every decision stays in the closed `AuthorizationDecision` set
//!   (`PermitForStage` / `ApprovalRequired` / `Deny`), and every deny
//!   reason stays in the documented contract string set
//!   (`DENY_REASONS` below — `pub(crate)` literals copied by value).
//! - An agent caller whose authority chain fails at any link —
//!   unresolved refs, principal/project mismatch, dead validity,
//!   dead/missing proactive permit, or binding mismatch — uniformly
//!   receives `Deny { reason: "no applicable authorization" }`:
//!   existence-blind, across all eight stages.
//! - A trusted human with a matching descriptor is `PermitForStage`
//!   at every stage (and under `evaluate_commit`/`evaluate_effects`);
//!   a descriptor mismatch denies *before* the human short-circuit.
//! - `DelegatedApply` + `Commit` consumes `apply_budget` monotonically:
//!   each `PermitForStage` spends exactly one unit, exhaustion denies
//!   `apply budget exhausted`, and `try_consume_apply` agrees.
//! - Preflight (`RequestApply`, `evaluate_effects` at non-Commit
//!   stages, and every `Deny`) never moves `consumed_applies`.
//! - `evaluate_commit` is the same evaluation as `decide(Commit)` —
//!   two identical rigs observe identical decisions.
//! - Scope coverage is invariant under repeated evaluation and
//!   resource overlap/deduplication; unresolved or uncovered
//!   resources deny `target outside grant scope`, create defects deny
//!   `creation outside grant constraints`, unclassifiable effects
//!   deny `unverifiable effects`, and disclosures/transfers outside
//!   `data_access` deny `data access outside grant`.
//!
//! Bounds: a fresh `InMemoryPolicyStore` + `ManualClock` +
//! `StaticOracle` + fixture `Gateway` per generated case (no
//! cross-case budget/state contamination); budgets ≤ 5; ≤ budget+2
//! commit iterations per case; case counts kept small since each
//! case builds a full rig. Requests enter through the real
//! `parse_wire` + `bind` path — `OperationRequest`'s constructor is
//! private, so trusted `FixtureAdapter` seals supply the caller.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use proptest::prelude::*;
use serde_json::{Value, json};
use synvelis_gateway::authorization::{AuthorizationDecision, AuthorizationStage, PolicyEvaluator};
use synvelis_gateway::capability::{
    Availability, CapabilityDescriptor, CapabilityId, CapabilityRef, CapabilityVersion,
    DataAccessClass, DataAccessSet, EffectKind, EffectSet, ExecutionContract, OperationDomain,
    PermissionKind, PermissionSet, TargetContract,
};
use synvelis_gateway::clock::{ManualClock, PolicyClock, PolicyInstant};
use synvelis_gateway::fixture::{self, FixtureAdapter, StaticOracle};
use synvelis_gateway::gateway::Gateway;
use synvelis_gateway::grant::{
    ApprovalPolicy, CreateWithin, DynamicScope, Grant, GrantBinding, GrantLimits, OwnerConstraint,
    PolicyEpoch, ResourceAttributes, ResourceFacts, ResourceScope, ScopedEffects, Validity,
};
use synvelis_gateway::id::{AdapterId, GrantRef, ProactivePermitRef, TaskRef};
use synvelis_gateway::policy::{
    CreateAxisDenial, GrantPolicy, create_axis_denial, exact_resource_coverage,
    exact_scope_membership, grant_allows_capability, resource_kind_membership,
};
use synvelis_gateway::request::{
    CallerIdentity, OperationRequest, Principal, PrincipalKind, ResourceKind, ResourceRef,
};
use synvelis_gateway::schema::{SchemaRef, SchemaVersion, ValueSchema};
use synvelis_gateway::store::{
    Activation, AuthorizedTask, GrantRecord, InMemoryPolicyStore, PolicyStore, ProactivePermit,
};
use synvelis_project::{ProjectId, ProjectRevision, SourceId};

use crate::strategies::arb_ref_text;

/// The documented deny-reason contract — `pub(crate)` literals in
/// `src/policy.rs`, copied by value so a rename drifts loudly.
const DENY_REASONS: &[&str] = &[
    "capability descriptor mismatch",
    "no applicable authorization",
    "target outside grant scope",
    "creation outside grant constraints",
    "grant revoked",
    "grant expired",
    "policy version superseded",
    "capability outside grant",
    "required permissions outside grant",
    "data access outside grant",
    "apply is not permitted under a suggest-mode grant",
    "apply budget exhausted",
    "unverifiable effects",
];

const NO_AUTH: &str = "no applicable authorization";
const OUTSIDE_SCOPE: &str = "target outside grant scope";
const OUTSIDE_CREATE: &str = "creation outside grant constraints";
const BUDGET_EXHAUSTED: &str = "apply budget exhausted";
const DESCRIPTOR_MISMATCH: &str = "capability descriptor mismatch";
const DATA_ACCESS_OUTSIDE: &str = "data access outside grant";
const UNVERIFIABLE: &str = "unverifiable effects";
const REVOKED: &str = "grant revoked";

const GRANT_DIMENSION_REASONS: [&str; 6] = [
    "grant revoked",
    "grant expired",
    "policy version superseded",
    "capability outside grant",
    "required permissions outside grant",
    "data access outside grant",
];

const ALL_STAGES: [AuthorizationStage; 8] = [
    AuthorizationStage::DiscoverCapability,
    AuthorizationStage::ReadContext,
    AuthorizationStage::PrepareProposal,
    AuthorizationStage::RequestApply,
    AuthorizationStage::Commit,
    AuthorizationStage::StartRuntimeOperation,
    AuthorizationStage::StartAsyncOperation,
    AuthorizationStage::ReadOperationResult,
];

/// The adapter id `FixtureAdapter::for_testing()` seals callers with.
const TEST_ADAPTER_RAW: u128 = 0xF1C7_0001;

/// A project distinct from `spine.project` for mismatch defects.
fn other_project(spine: &Spine) -> ProjectId {
    let other = ProjectId::new(0);
    if spine.project == other {
        ProjectId::new(1)
    } else {
        other
    }
}

/// Asserts the decision is a member of the closed set and any deny
/// reason belongs to the contract string set.
fn assert_closed(decision: &AuthorizationDecision) {
    match decision {
        AuthorizationDecision::PermitForStage | AuthorizationDecision::ApprovalRequired => {}
        AuthorizationDecision::Deny { reason } => assert!(
            DENY_REASONS.contains(&reason.as_str()),
            "deny reason outside contract set: {reason:?}"
        ),
    }
}

/// Decision equality that does not rely on `PartialEq` derives.
fn same_decision(a: &AuthorizationDecision, b: &AuthorizationDecision) -> bool {
    match (a, b) {
        (AuthorizationDecision::PermitForStage, AuthorizationDecision::PermitForStage)
        | (AuthorizationDecision::ApprovalRequired, AuthorizationDecision::ApprovalRequired) => {
            true
        }
        (
            AuthorizationDecision::Deny { reason: ra },
            AuthorizationDecision::Deny { reason: rb },
        ) => ra == rb,
        _ => false,
    }
}

// ── Rig ─────────────────────────────────────────────────────

struct Rig {
    store: Arc<InMemoryPolicyStore>,
    observed: Arc<ObservedStore>,
    policy: GrantPolicy,
    gw: Gateway,
}

struct ObservedStore {
    inner: Arc<InMemoryPolicyStore>,
    spend_calls: AtomicUsize,
}

impl PolicyStore for ObservedStore {
    fn grant(&self, id: &GrantRef) -> Option<GrantRecord> {
        self.inner.grant(id)
    }

    fn task(&self, id: &TaskRef) -> Option<AuthorizedTask> {
        self.inner.task(id)
    }

    fn proactive_permit(&self, id: &ProactivePermitRef) -> Option<ProactivePermit> {
        self.inner.proactive_permit(id)
    }

    fn policy_epoch(&self) -> PolicyEpoch {
        self.inner.policy_epoch()
    }

    fn try_consume_apply(&self, id: &GrantRef, now: PolicyInstant) -> bool {
        self.spend_calls.fetch_add(1, Ordering::Relaxed);
        self.inner.try_consume_apply(id, now)
    }
}

/// A clock whose every observation advances by one instant. It lets a
/// connection test cross an expiry boundary after the pre-read but before
/// the atomic commit spend, without rewriting the grant record.
struct AdvancingClock {
    next: AtomicU64,
}

impl AdvancingClock {
    fn new(start: u64) -> Self {
        Self {
            next: AtomicU64::new(start),
        }
    }
}

impl PolicyClock for AdvancingClock {
    fn now(&self) -> PolicyInstant {
        PolicyInstant::new(self.next.fetch_add(1, Ordering::Relaxed))
    }
}

/// State changes the test store injects at the consumption boundary,
/// modeling a concurrent store mutation landing after the decision read.
#[derive(Clone, Copy, Default)]
struct SpendInterference {
    revoke: bool,
    advance_epoch: bool,
    exhaust_budget: bool,
}

struct InterferingStore {
    inner: Arc<InMemoryPolicyStore>,
    grant: GrantRef,
    interference: SpendInterference,
}

impl PolicyStore for InterferingStore {
    fn grant(&self, id: &GrantRef) -> Option<GrantRecord> {
        self.inner.grant(id)
    }

    fn task(&self, id: &TaskRef) -> Option<AuthorizedTask> {
        self.inner.task(id)
    }

    fn proactive_permit(&self, id: &ProactivePermitRef) -> Option<ProactivePermit> {
        self.inner.proactive_permit(id)
    }

    fn policy_epoch(&self) -> PolicyEpoch {
        self.inner.policy_epoch()
    }

    fn try_consume_apply(&self, id: &GrantRef, now: PolicyInstant) -> bool {
        if id == &self.grant {
            if self.interference.revoke {
                self.inner.revoke_grant(id);
            }
            if self.interference.advance_epoch {
                self.inner.update_policy();
            }
            if self.interference.exhaust_budget {
                self.inner.note_consumption(id);
            }
        }
        self.inner.try_consume_apply(id, now)
    }
}

/// Fresh store/clock/oracle/gateway per case — no cross-case state.
fn rig(now: u64, build: impl FnOnce(&mut StaticOracle)) -> Rig {
    let store = Arc::new(InMemoryPolicyStore::new());
    let clock = Arc::new(ManualClock::new(PolicyInstant::new(now)));
    let mut oracle = StaticOracle::new();
    build(&mut oracle);
    let oracle = Arc::new(oracle);
    let observed = Arc::new(ObservedStore {
        inner: store.clone(),
        spend_calls: AtomicUsize::new(0),
    });
    let policy = GrantPolicy::new(observed.clone(), clock.clone(), oracle.clone());
    let mut gw = Gateway::with_evaluator(Box::new(GrantPolicy::new(store.clone(), clock, oracle)));
    fixture::install(&mut gw).expect("fixture install");
    Rig {
        store,
        observed,
        policy,
        gw,
    }
}

/// The generated identity spine a case is built around.
#[derive(Debug)]
struct Spine {
    project: ProjectId,
    principal: String,
    task: String,
    grant: String,
    now: u64,
}

fn arb_spine() -> impl Strategy<Value = Spine> {
    (
        any::<u128>(),
        arb_ref_text(),
        arb_ref_text(),
        arb_ref_text(),
        1u64..10_000,
    )
        .prop_map(|(project, principal, task, grant, now)| Spine {
            project: ProjectId::new(project),
            principal,
            task,
            grant,
            now,
        })
}

fn fixed_budget_spine() -> Spine {
    Spine {
        project: ProjectId::new(42),
        principal: "agent".to_owned(),
        task: "task".to_owned(),
        grant: "grant".to_owned(),
        now: 0,
    }
}

fn agent_caller(spine: &Spine) -> CallerIdentity {
    FixtureAdapter::for_testing()
        .agent(spine.principal.clone())
        .expect("generated principal id is valid")
}

fn human_caller(id: &str) -> CallerIdentity {
    FixtureAdapter::for_testing()
        .human(id.to_owned())
        .expect("generated principal id is valid")
}

fn agent_principal(spine: &Spine) -> Principal {
    Principal::new(PrincipalKind::Agent, spine.principal.clone())
        .expect("generated principal id is valid")
}

/// A principal id guaranteed to differ from the spine's.
fn other_principal(spine: &Spine) -> Principal {
    let id = if spine.principal == "other-agent" {
        "other-2"
    } else {
        "other-agent"
    };
    Principal::new(PrincipalKind::Agent, id).expect("literal id")
}

/// A task ref guaranteed to differ from the spine's.
fn other_task_ref(spine: &Spine) -> TaskRef {
    let tag = if spine.task == "task-other" {
        "task-other2"
    } else {
        "task-other"
    };
    TaskRef::new(tag).expect("literal ref")
}

fn task_ref(spine: &Spine) -> TaskRef {
    TaskRef::new(spine.task.clone()).expect("generated ref is valid")
}

fn grant_ref(spine: &Spine) -> GrantRef {
    GrantRef::new(spine.grant.clone()).expect("generated ref is valid")
}

fn cap_ref(id: &str, minor: u32) -> CapabilityRef {
    CapabilityRef {
        id: CapabilityId::new(id.to_owned()).expect("fixture capability ids are valid"),
        version: CapabilityVersion::new(1, minor),
    }
}

/// The production `BTreeSet` shell preserves the four bounded
/// capability-membership rows. The Kani harness proves the extracted
/// typed membership core over its finite projection; this test connects
/// that projection back to the real container used by `GrantPolicy`.
#[test]
fn grant_capability_btree_shell_matches_bounded_truth_table() {
    let required = cap_ref("c", 0);
    let cases = [
        (BTreeSet::new(), false),
        (BTreeSet::from([cap_ref("c", 0)]), true),
        (BTreeSet::from([cap_ref("c", 1)]), false),
        (BTreeSet::from([cap_ref("c", 0), cap_ref("c", 1)]), true),
    ];
    for (granted, expected) in cases {
        assert_eq!(grant_allows_capability(&granted, &required), expected);
    }
}

/// The production `BTreeSet` shell preserves the Exact-scope
/// membership rows. The bounded proof covers the typed iterator
/// projection; this deterministic test connects that projection back
/// to the real container used by `GrantPolicy` without claiming
/// anything about `BTreeSet` internals.
#[test]
fn exact_resource_btree_shell_matches_bounded_truth_table() {
    let member = ResourceRef::Source(SourceId::new(9));
    let absent = ResourceRef::Source(SourceId::new(11));
    let cases = [
        (BTreeSet::new(), false, false),
        (BTreeSet::from([member]), true, false),
        (BTreeSet::from([absent]), false, true),
        (BTreeSet::from([member, absent]), true, true),
    ];
    for (resources, member_expected, absent_expected) in cases {
        assert_eq!(exact_scope_membership(&resources, &member), member_expected);
        assert_eq!(exact_scope_membership(&resources, &absent), absent_expected);
    }

    let scope = BTreeSet::from([member]);
    let attrs = source_attrs();
    for (facts, resource, expected) in [
        (ResourceFacts::Known(attrs.clone()), member, true),
        (ResourceFacts::Known(attrs), absent, false),
        (ResourceFacts::Unresolved, member, false),
        (ResourceFacts::Unresolved, absent, false),
    ] {
        assert_eq!(
            exact_resource_coverage(&facts, &scope, &resource).is_some(),
            expected
        );
    }
}

/// The production `BTreeSet` shell preserves the bounded resource-kind
/// rows. The Kani harness proves the typed iterator projection; this
/// deterministic test connects that projection to the container used
/// by `CreateWithin::kinds` without claiming anything about tree internals.
#[test]
fn resource_kind_btree_shell_matches_bounded_truth_table() {
    let source = ResourceKind::Source;
    let clip = ResourceKind::Clip;
    let cases = [
        (BTreeSet::new(), false, false),
        (BTreeSet::from([source]), true, false),
        (BTreeSet::from([clip]), false, true),
        (BTreeSet::from([source, clip]), true, true),
    ];
    for (kinds, source_expected, clip_expected) in cases {
        assert_eq!(
            resource_kind_membership(kinds.iter(), &source),
            source_expected
        );
        assert_eq!(resource_kind_membership(kinds.iter(), &clip), clip_expected);
    }
}

/// Deterministic finite oracle for the pure create axis. This is the
/// same truth table the bounded Kani harness proves for the no-placement
/// projection; placement rows are included here as connection evidence,
/// while full placement-shape verification remains outside this slice.
#[test]
fn create_axis_denial_matches_independent_truth_table() {
    let mut saw_success = false;
    let mut saw_missing = false;
    let mut saw_unresolved = false;
    let mut saw_parent = false;
    let mut saw_kind = false;
    let mut saw_placement = false;

    for bits in 0_u8..64 {
        let has_create_within = bits & 1 != 0;
        let parent_known = bits & 2 != 0;
        let parent_allowed = bits & 4 != 0;
        let kind_allowed = bits & 8 != 0;
        let placement_required = bits & 16 != 0;
        let placement_allowed = bits & 32 != 0;
        let mut resolution_probed = false;
        let mut parent_probed = false;
        let mut kind_probed = false;
        let mut placement_probed = false;

        let actual = create_axis_denial(
            has_create_within,
            || {
                resolution_probed = true;
                parent_known
            },
            || {
                parent_probed = true;
                parent_allowed
            },
            || {
                kind_probed = true;
                kind_allowed
            },
            placement_required,
            || {
                placement_probed = true;
                placement_allowed
            },
        );
        let expected = if !has_create_within {
            Some(CreateAxisDenial::MissingCreateWithin)
        } else if !parent_known {
            Some(CreateAxisDenial::ParentUnresolved)
        } else if !parent_allowed {
            Some(CreateAxisDenial::ParentNotPermitted)
        } else if !kind_allowed {
            Some(CreateAxisDenial::KindNotPermitted)
        } else if placement_required && !placement_allowed {
            Some(CreateAxisDenial::PlacementNotPermitted)
        } else {
            None
        };
        assert_eq!(actual, expected, "bits {bits:06b}");
        assert_eq!(resolution_probed, has_create_within);
        assert_eq!(parent_probed, has_create_within && parent_known);
        assert_eq!(
            kind_probed,
            has_create_within && parent_known && parent_allowed
        );
        assert_eq!(
            placement_probed,
            has_create_within
                && parent_known
                && parent_allowed
                && kind_allowed
                && placement_required
        );

        saw_success |= actual.is_none();
        saw_missing |= actual == Some(CreateAxisDenial::MissingCreateWithin);
        saw_unresolved |= actual == Some(CreateAxisDenial::ParentUnresolved);
        saw_parent |= actual == Some(CreateAxisDenial::ParentNotPermitted);
        saw_kind |= actual == Some(CreateAxisDenial::KindNotPermitted);
        saw_placement |= actual == Some(CreateAxisDenial::PlacementNotPermitted);
    }

    assert!(saw_success);
    assert!(saw_missing);
    assert!(saw_unresolved);
    assert!(saw_parent);
    assert!(saw_kind);
    assert!(saw_placement);
}

fn commit_spend_failure_connection_case(
    expires_mid_evaluation: bool,
    epoch_ceiling: Option<PolicyEpoch>,
    interference: SpendInterference,
    expected: &str,
) {
    let spine = fixed_budget_spine();
    let mut rig = rig(0, |_| {});
    issue_task(&rig.store, &spine);
    let capability = cap_ref("synvelis.transport.set-position", 0);
    let mut grant = wide_grant(
        &spine,
        capability,
        ResourceScope::Exact {
            resources: BTreeSet::new(),
        },
        ApprovalPolicy::DelegatedApply,
        Some(1),
    );
    if expires_mid_evaluation {
        // authorize_agent observes 0, the dimension check observes 1
        // (still inclusive-live), and the commit spend observes 2.
        grant.validity.expires_at = Some(PolicyInstant::new(1));
    }
    grant.epoch_ceiling = epoch_ceiling;
    rig.store.issue_grant(grant);

    let req = bind_ok(
        &mut rig,
        &transport_wire(&spine, true, true),
        agent_caller(&spine),
    );
    let desc = descriptor_of(&rig, "synvelis.transport.set-position", 0);
    let clock: Arc<dyn PolicyClock> = if expires_mid_evaluation {
        Arc::new(AdvancingClock::new(0))
    } else {
        Arc::new(ManualClock::new(PolicyInstant::new(0)))
    };
    let store = Arc::new(InterferingStore {
        inner: rig.store.clone(),
        grant: grant_ref(&spine),
        interference,
    });
    let policy = GrantPolicy::new(store, clock, Arc::new(StaticOracle::new()));

    let decision = policy.evaluate_commit(&req, &desc);
    assert_closed(&decision);
    assert_eq!(deny_reason(&decision), expected);
}

/// The public commit entry point must wait for the atomic spend result.
/// When it rejects, the reason comes from a fresh record read, with
/// authorization-loss dimensions ordered before the budget fallback.
#[test]
fn commit_spend_failure_uses_fresh_read_reason_order() {
    commit_spend_failure_connection_case(
        true,
        Some(PolicyEpoch(0)),
        SpendInterference {
            revoke: true,
            advance_epoch: true,
            exhaust_budget: false,
        },
        "grant revoked",
    );
    commit_spend_failure_connection_case(
        true,
        Some(PolicyEpoch(0)),
        SpendInterference {
            revoke: false,
            advance_epoch: true,
            exhaust_budget: false,
        },
        "grant expired",
    );
    commit_spend_failure_connection_case(
        false,
        Some(PolicyEpoch(0)),
        SpendInterference {
            revoke: false,
            advance_epoch: true,
            exhaust_budget: true,
        },
        "policy version superseded",
    );
    commit_spend_failure_connection_case(
        false,
        None,
        SpendInterference {
            revoke: false,
            advance_epoch: false,
            exhaust_budget: true,
        },
        "apply budget exhausted",
    );
}

/// Live task bound to the spine's principal/project.
fn issue_task(store: &InMemoryPolicyStore, spine: &Spine) {
    store.issue_task(AuthorizedTask {
        task: task_ref(spine),
        principal: agent_principal(spine),
        project: spine.project,
        activation: Activation::UserIssued,
        validity: Validity::default(),
    });
}

/// A grant covering every fixture capability's declared dimensions —
/// wide enough that a bound case permits unless a specific dimension
/// is defected away.
fn wide_grant(
    spine: &Spine,
    capability: CapabilityRef,
    scope: ResourceScope,
    approval: ApprovalPolicy,
    budget: Option<u64>,
) -> Grant {
    Grant {
        id: grant_ref(spine),
        issued_by: Principal::new(PrincipalKind::Human, "issuer").expect("literal id"),
        principal: agent_principal(spine),
        project: spine.project,
        binding: GrantBinding::Task {
            task: task_ref(spine),
        },
        capabilities: BTreeSet::from([capability]),
        permissions: PermissionSet::of([
            PermissionKind::ReadContext,
            PermissionKind::DiscloseContext,
            PermissionKind::MutateProject,
            PermissionKind::ControlTransport,
            PermissionKind::RunJob,
            PermissionKind::ExternalAction,
        ]),
        data_access: DataAccessSet::of([
            DataAccessClass::MetadataRead,
            DataAccessClass::MediaBytesRead,
            DataAccessClass::StructuredContentRead,
            DataAccessClass::DerivedDataRead,
            DataAccessClass::WorkspaceSelectionRead,
            DataAccessClass::ExternalDisclosure,
            DataAccessClass::ProviderTransfer,
        ]),
        scope,
        create_within: None,
        approval_policy: approval,
        limits: GrantLimits {
            apply_budget: budget,
            job_budget: None,
        },
        validity: Validity::default(),
        epoch_ceiling: None,
        issued_at_revision: Some(ProjectRevision(10)),
    }
}

/// Issues the aligned task+grant pair for a bound agent case.
fn issue_bound(
    store: &InMemoryPolicyStore,
    spine: &Spine,
    capability: CapabilityRef,
    scope: ResourceScope,
    approval: ApprovalPolicy,
    budget: Option<u64>,
) {
    issue_task(store, spine);
    store.issue_grant(wide_grant(spine, capability, scope, approval, budget));
}

fn source_attrs() -> ResourceAttributes {
    ResourceAttributes {
        kind: ResourceKind::Source,
        owner: None,
        range: None,
        created_revision: Some(ProjectRevision(1)),
        related: vec![],
    }
}

// ── Wire builders (all bind-legal for their capability) ──────

fn transport_wire(spine: &Spine, task: bool, grant: bool) -> Value {
    let mut req = json!({
        "request_id": "req-t1",
        "capability": {"id": "synvelis.transport.set-position", "version": {"major": 1, "minor": 0}},
        "schema": {"name": "synvelis.transport.set-position.input", "version": {"major": 1, "minor": 0}},
        "project": spine.project.to_tagged(),
        "args": {"action": "play"},
        "consistency": {"kind": "unconditional"},
    });
    let obj = req.as_object_mut().expect("wire object");
    if task {
        obj.insert("task".into(), Value::String(spine.task.clone()));
    }
    if grant {
        obj.insert("grant".into(), Value::String(spine.grant.clone()));
    }
    req
}

fn add_note_wire(spine: &Spine, target: &ResourceRef) -> Value {
    let ResourceRef::Source(source) = target else {
        unreachable!("add-note wires target sources");
    };
    json!({
        "request_id": "req-a1",
        "capability": {"id": "synvelis.midi.add-note", "version": {"major": 1, "minor": 1}},
        "schema": {"name": "synvelis.midi.add-note.input", "version": {"major": 1, "minor": 1}},
        "project": spine.project.to_tagged(),
        "target": {"shape": "resource", "kind": "source", "id": source.to_tagged()},
        "args": {"key": 60, "velocity": 100, "position": {"domain": "source-native", "start": 240, "len": 480}},
        "consistency": {"kind": "expected-revision", "revision": 10},
        "task": spine.task,
        "grant": spine.grant,
    })
}

fn create_source_wire(spine: &Spine) -> Value {
    json!({
        "request_id": "req-c1",
        "capability": {"id": "synvelis.midi.create-source", "version": {"major": 1, "minor": 0}},
        "schema": {"name": "synvelis.midi.create-source.input", "version": {"major": 1, "minor": 0}},
        "project": spine.project.to_tagged(),
        "target": {"shape": "create", "parent_kind": "project", "parent": spine.project.to_tagged(), "creates": "source"},
        "args": {"division": 480},
        "consistency": {"kind": "expected-revision", "revision": 10},
        "task": spine.task,
        "grant": spine.grant,
    })
}

fn bind_ok(rig: &mut Rig, wire: &Value, caller: CallerIdentity) -> OperationRequest {
    let parsed = Gateway::parse_wire(wire).expect("generated wire must parse");
    rig.gw
        .bind(parsed, caller)
        .expect("generated request must bind")
}

fn descriptor_of(rig: &Rig, id: &str, minor: u32) -> CapabilityDescriptor {
    rig.gw
        .registry()
        .describe(&cap_ref(id, minor))
        .expect("fixture capability is registered")
        .clone()
}

fn deny_reason(decision: &AuthorizationDecision) -> &str {
    match decision {
        AuthorizationDecision::Deny { reason } => reason,
        other => panic!("expected deny, got {other:?}"),
    }
}

// ── Properties ──────────────────────────────────────────────

/// Every link-failure mode that must collapse to the uniform
/// existence-blind deny (AHG-007 / GT-004).
#[derive(Clone, Copy, Debug)]
enum UnboundDefect {
    NoTaskRef,
    NoGrantRef,
    TaskPrincipalMismatch,
    TaskProjectMismatch,
    TaskRevoked,
    TaskExpired,
    PermitMissing,
    PermitDead,
    GrantMissing,
    GrantPrincipalMismatch,
    GrantProjectMismatch,
    GrantBoundOtherTask,
    GrantBoundOtherSession,
    PermitPrincipalMismatch,
    PermitProjectMismatch,
    TaskMissing,
}

const UNBOUND_DEFECTS: [UnboundDefect; 16] = [
    UnboundDefect::NoTaskRef,
    UnboundDefect::NoGrantRef,
    UnboundDefect::TaskPrincipalMismatch,
    UnboundDefect::TaskProjectMismatch,
    UnboundDefect::TaskRevoked,
    UnboundDefect::TaskExpired,
    UnboundDefect::PermitMissing,
    UnboundDefect::PermitDead,
    UnboundDefect::GrantMissing,
    UnboundDefect::GrantPrincipalMismatch,
    UnboundDefect::GrantProjectMismatch,
    UnboundDefect::GrantBoundOtherTask,
    UnboundDefect::GrantBoundOtherSession,
    UnboundDefect::PermitPrincipalMismatch,
    UnboundDefect::PermitProjectMismatch,
    UnboundDefect::TaskMissing,
];

/// A validity that is dead at every generated `now` (`now >= 1`).
fn dead_validity() -> Validity {
    Validity {
        expires_at: Some(PolicyInstant::new(0)),
        revoked: false,
    }
}

/// The aligned grant used by unbound-agent defect cases.
fn aligned_grant(spine: &Spine) -> Grant {
    wide_grant(
        spine,
        cap_ref("synvelis.transport.set-position", 0),
        ResourceScope::Exact {
            resources: BTreeSet::new(),
        },
        ApprovalPolicy::DelegatedApply,
        None,
    )
}

fn proactive(spine: &Spine) -> ProactivePermit {
    ProactivePermit {
        id: ProactivePermitRef::new("p").expect("literal ref"),
        principal: agent_principal(spine),
        project: spine.project,
        condition: "n/a".to_owned(),
        validity: Validity::default(),
    }
}

fn task_and_permit(
    spine: &Spine,
    defect: Option<UnboundDefect>,
    proactive_success: bool,
) -> (Option<AuthorizedTask>, Option<ProactivePermit>) {
    use UnboundDefect as Defect;
    let mut task = AuthorizedTask {
        task: task_ref(spine),
        principal: agent_principal(spine),
        project: spine.project,
        activation: Activation::UserIssued,
        validity: Validity::default(),
    };
    let mut permit = None;
    match defect {
        Some(Defect::TaskMissing) => return (None, None),
        Some(Defect::TaskPrincipalMismatch) => task.principal = other_principal(spine),
        Some(Defect::TaskProjectMismatch) => task.project = other_project(spine),
        Some(Defect::TaskRevoked) => task.validity.revoked = true,
        Some(Defect::TaskExpired) => task.validity = dead_validity(),
        Some(
            Defect::PermitMissing
            | Defect::PermitDead
            | Defect::PermitPrincipalMismatch
            | Defect::PermitProjectMismatch,
        )
        | None
            if defect.is_some() || proactive_success =>
        {
            let mut issued = proactive(spine);
            task.activation = Activation::Proactive {
                permit: issued.id.clone(),
            };
            match defect {
                Some(Defect::PermitDead) => issued.validity = dead_validity(),
                Some(Defect::PermitPrincipalMismatch) => issued.principal = other_principal(spine),
                Some(Defect::PermitProjectMismatch) => issued.project = other_project(spine),
                _ => {}
            }
            if !matches!(defect, Some(Defect::PermitMissing)) {
                permit = Some(issued);
            }
        }
        _ => {}
    }
    (Some(task), permit)
}

fn grant_with_defect(mut grant: Grant, spine: &Spine, defect: UnboundDefect) -> Option<Grant> {
    match defect {
        UnboundDefect::GrantMissing => return None,
        UnboundDefect::GrantPrincipalMismatch => grant.principal = other_principal(spine),
        UnboundDefect::GrantProjectMismatch => grant.project = other_project(spine),
        UnboundDefect::GrantBoundOtherTask => {
            grant.binding = GrantBinding::Task {
                task: other_task_ref(spine),
            };
        }
        UnboundDefect::GrantBoundOtherSession => {
            grant.binding = GrantBinding::Session {
                adapter: AdapterId::new(TEST_ADAPTER_RAW.wrapping_add(1)),
            };
        }
        _ => {}
    }
    Some(grant)
}

/// Builds the store state for one unbound-agent defect. The task/
/// grant records always exist under the spine's refs unless the
/// defect removes them, so resolution reaches exactly the injected
/// failing link.
fn issue_unbound(store: &InMemoryPolicyStore, spine: &Spine, defect: UnboundDefect) {
    let (task, permit) = task_and_permit(spine, Some(defect), false);
    if let Some(task) = task {
        store.issue_task(task);
    }
    if let Some(permit) = permit {
        store.issue_proactive_permit(permit);
    }
    if let Some(grant) = grant_with_defect(aligned_grant(spine), spine, defect) {
        store.issue_grant(grant);
    }
}

/// Deterministic finite explicit-state oracle for the public
/// `GrantPolicy::evaluate_effects` composition. One atomic action is one
/// complete evaluation over an immutable store/oracle/clock snapshot; no
/// budget, revocation, or store mutation interleaves inside that action.
///
/// The finite state is the Exact-scope mask over two resources (4 rows),
/// one explicit target resource (4 rows: either in-scope candidate, known
/// outside, or unresolved), one optional resource in each read/write/delete
/// position (5^3 rows: absent plus the same four resource rows), the
/// unsupported flag, external-disclosure presence × grant allowance, and
/// provider-transfer presence × grant allowance. The 64,000 rows are
/// checked against a handwritten expectation that does not call the
/// production scoped-effects helper. Multi-resource cardinality, Dynamic
/// scope, related traversal, creates/placement, effect derivation, and
/// concurrent budget/revoke ordering remain outside this oracle.
#[allow(clippy::too_many_lines)] // exhaustive finite matrix stays in one oracle for auditability
#[test]
fn scoped_effects_public_explicit_state_oracle() {
    let spine = fixed_budget_spine();
    let member_a = ResourceRef::Source(SourceId::new(9));
    let member_b = ResourceRef::Source(SourceId::new(10));
    let known_outside = ResourceRef::Source(SourceId::new(11));
    let unresolved = ResourceRef::Source(SourceId::new(12));
    let resource_for = |choice: u8| match choice {
        0 => None,
        1 => Some(member_a),
        2 => Some(member_b),
        3 => Some(known_outside),
        4 => Some(unresolved),
        _ => unreachable!("five resource rows"),
    };
    let covered = |choice: u8, scope_mask: u8| match choice {
        0 => true,
        1 => scope_mask & 1 != 0,
        2 => scope_mask & 2 != 0,
        3 | 4 => false,
        _ => unreachable!("five resource rows"),
    };

    let mut cases = 0_usize;
    let mut permits = 0_usize;
    let mut unverifiable = 0_usize;
    let mut outside_scope = 0_usize;
    let mut data_access = 0_usize;

    for scope_mask in 0_u8..4 {
        for disclosure_allowed in [false, true] {
            for transfer_allowed in [false, true] {
                let mut rig = rig(spine.now, |oracle| {
                    oracle.known(spine.project, member_a, source_attrs());
                    oracle.known(spine.project, member_b, source_attrs());
                    oracle.known(spine.project, known_outside, source_attrs());
                });
                let mut scope_resources = BTreeSet::new();
                if scope_mask & 1 != 0 {
                    scope_resources.insert(member_a);
                }
                if scope_mask & 2 != 0 {
                    scope_resources.insert(member_b);
                }
                let capability = cap_ref("synvelis.midi.add-note", 1);
                let mut grant = wide_grant(
                    &spine,
                    capability,
                    ResourceScope::Exact {
                        resources: scope_resources,
                    },
                    ApprovalPolicy::DelegatedApply,
                    Some(1),
                );
                let mut classes = vec![
                    DataAccessClass::MetadataRead,
                    DataAccessClass::MediaBytesRead,
                    DataAccessClass::StructuredContentRead,
                    DataAccessClass::DerivedDataRead,
                    DataAccessClass::WorkspaceSelectionRead,
                ];
                if disclosure_allowed {
                    classes.push(DataAccessClass::ExternalDisclosure);
                }
                if transfer_allowed {
                    classes.push(DataAccessClass::ProviderTransfer);
                }
                grant.data_access = DataAccessSet::of(classes);
                issue_task(&rig.store, &spine);
                rig.store.issue_grant(grant);
                let requests = [member_a, member_b, known_outside, unresolved]
                    .into_iter()
                    .map(|target| {
                        bind_ok(
                            &mut rig,
                            &add_note_wire(&spine, &target),
                            agent_caller(&spine),
                        )
                    })
                    .collect::<Vec<_>>();
                let desc = descriptor_of(&rig, "synvelis.midi.add-note", 1);

                for target in 1_u8..5 {
                    let req = &requests[usize::from(target - 1)];
                    for read in 0_u8..5 {
                        for write in 0_u8..5 {
                            for delete in 0_u8..5 {
                                for unsupported in [false, true] {
                                    for disclose in [false, true] {
                                        for transfer in [false, true] {
                                            let effects = ScopedEffects {
                                                unsupported: unsupported
                                                    .then(|| "opaque".to_owned())
                                                    .into_iter()
                                                    .collect(),
                                                reads: resource_for(read).into_iter().collect(),
                                                writes: resource_for(write).into_iter().collect(),
                                                deletes: resource_for(delete).into_iter().collect(),
                                                creates: vec![],
                                                disclosures: disclose
                                                    .then_some(DataAccessClass::ExternalDisclosure)
                                                    .into_iter()
                                                    .collect(),
                                                external_transfers: u32::from(transfer),
                                            };
                                            let expected = if !covered(target, scope_mask) {
                                                Some(OUTSIDE_SCOPE)
                                            } else if unsupported {
                                                Some(UNVERIFIABLE)
                                            } else if ![read, write, delete]
                                                .into_iter()
                                                .all(|choice| covered(choice, scope_mask))
                                            {
                                                Some(OUTSIDE_SCOPE)
                                            } else if (disclose && !disclosure_allowed)
                                                || (transfer && !transfer_allowed)
                                            {
                                                Some(DATA_ACCESS_OUTSIDE)
                                            } else {
                                                None
                                            };

                                            let decision = rig.policy.evaluate_effects(
                                                req,
                                                AuthorizationStage::RequestApply,
                                                &desc,
                                                &effects,
                                            );
                                            assert_closed(&decision);
                                            cases += 1;
                                            match (expected, &decision) {
                                                (None, AuthorizationDecision::PermitForStage) => {
                                                    permits += 1;
                                                }
                                                (
                                                    Some(reason),
                                                    AuthorizationDecision::Deny { reason: actual },
                                                ) if actual == reason => {
                                                    if reason == UNVERIFIABLE {
                                                        unverifiable += 1;
                                                    } else if reason == OUTSIDE_SCOPE {
                                                        outside_scope += 1;
                                                    } else {
                                                        data_access += 1;
                                                    }
                                                }
                                                _ => panic!(
                                                    "explicit-state row mismatch: scope={scope_mask:02b} target={target} read={read} write={write} delete={delete} unsupported={unsupported} disclose={disclose}/{disclosure_allowed} transfer={transfer}/{transfer_allowed}; expected {expected:?}, got {decision:?}"
                                                ),
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                assert_eq!(rig.observed.spend_calls.load(Ordering::Relaxed), 0);
            }
        }
    }

    assert_eq!(cases, 64_000);
    assert!(permits > 0, "positive rows must be reachable");
    assert!(unverifiable > 0, "unsupported rows must be reachable");
    assert!(outside_scope > 0, "scope-denial rows must be reachable");
    assert!(data_access > 0, "data-access rows must be reachable");
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    /// (b) Every authority-chain failure collapses to the uniform
    /// existence-blind deny, at every stage.
    #[test]
    fn unbound_agent_gets_uniform_no_auth(spine in arb_spine()) {
        for defect in UNBOUND_DEFECTS {
            let mut rig = rig(spine.now, |_| {});
            issue_unbound(&rig.store, &spine, defect);
            let wire = transport_wire(
                &spine,
                !matches!(defect, UnboundDefect::NoTaskRef),
                !matches!(defect, UnboundDefect::NoGrantRef),
            );
            let req = bind_ok(&mut rig, &wire, agent_caller(&spine));
            let desc = descriptor_of(&rig, "synvelis.transport.set-position", 0);
            for stage in ALL_STAGES {
                let decision = rig.policy.decide(&req, stage, &desc);
                assert_closed(&decision);
                prop_assert_eq!(deny_reason(&decision), NO_AUTH, "stage={:?}, defect={:?}", stage, defect);
            }
            let commit = rig.policy.evaluate_commit(&req, &desc);
            prop_assert_eq!(deny_reason(&commit), NO_AUTH);
            prop_assert_eq!(rig.observed.spend_calls.load(Ordering::Relaxed), 0);
            if let Some(record) = rig.store.grant(&grant_ref(&spine)) {
                prop_assert_eq!(record.consumed_applies, 0);
            }
        }
    }

    /// (c) A trusted human is permitted at every stage — including
    /// the commit and effect-aware entry points — with no budget
    /// consumption ever possible.
    #[test]
    fn human_permitted_at_every_stage(spine in arb_spine()) {
        let mut rig = rig(spine.now, |_| {});
        let req = bind_ok(&mut rig, &transport_wire(&spine, true, true), human_caller("user-1"));
        let desc = descriptor_of(&rig, "synvelis.transport.set-position", 0);
        let effects = [
            ScopedEffects::default(),
            ScopedEffects {
                unsupported: vec!["opaque".to_owned()],
                ..ScopedEffects::default()
            },
        ];
        for stage in ALL_STAGES {
            let decision = rig.policy.decide(&req, stage, &desc);
            assert_closed(&decision);
            prop_assert!(matches!(decision, AuthorizationDecision::PermitForStage));
            for effects in &effects {
                let with_effects = rig.policy.evaluate_effects(&req, stage, &desc, effects);
                assert_closed(&with_effects);
                prop_assert!(matches!(with_effects, AuthorizationDecision::PermitForStage));
            }
        }
        prop_assert!(matches!(
            rig.policy.evaluate_commit(&req, &desc),
            AuthorizationDecision::PermitForStage
        ));
        prop_assert_eq!(rig.observed.spend_calls.load(Ordering::Relaxed), 0);
    }

    /// (pin) Descriptor mismatch denies before the human
    /// short-circuit — for agent and human callers alike.
    #[test]
    fn descriptor_mismatch_denies_first(spine in arb_spine()) {
        let mut rig = rig(spine.now, |_| {});
        issue_bound(
            &rig.store,
            &spine,
            cap_ref("synvelis.transport.set-position", 0),
            ResourceScope::Exact {
                resources: BTreeSet::new(),
            },
            ApprovalPolicy::DelegatedApply,
            None,
        );
        // A descriptor naming a different registered capability —
        // id mismatch, not just version drift.
        let both = descriptor_of(&rig, "synvelis.midi.add-note", 1);
        let mut wrong = both.clone();
        wrong.version = CapabilityVersion::new(1, 0);
        let mut drifted = descriptor_of(&rig, "synvelis.transport.set-position", 0);
        drifted.version = CapabilityVersion::new(1, 7);
        let effects = [
            ScopedEffects::default(),
            ScopedEffects {
                unsupported: vec!["opaque".to_owned()],
                ..ScopedEffects::default()
            },
        ];
        for caller in [agent_caller(&spine), human_caller("user-1")] {
            let req = bind_ok(&mut rig, &transport_wire(&spine, true, true), caller);
            for desc in [&wrong, &drifted, &both] {
                for stage in ALL_STAGES {
                    let decision = rig.policy.decide(&req, stage, desc);
                    assert_closed(&decision);
                    prop_assert_eq!(deny_reason(&decision), DESCRIPTOR_MISMATCH);
                    for effects in &effects {
                        let decision = rig.policy.evaluate_effects(&req, stage, desc, effects);
                        prop_assert_eq!(deny_reason(&decision), DESCRIPTOR_MISMATCH);
                    }
                }
                let decision = rig.policy.evaluate_commit(&req, desc);
                prop_assert_eq!(deny_reason(&decision), DESCRIPTOR_MISMATCH);
            }
        }
        prop_assert_eq!(rig.observed.spend_calls.load(Ordering::Relaxed), 0);
    }

    /// (d) DelegatedApply commit consumes budget monotonically:
    /// each permit spends exactly one unit, exhaustion denies with
    /// the contract reason, and the store's spend check agrees.
    #[test]
    fn delegated_apply_commit_spend_is_monotone(
        spine in arb_spine(),
        budget in prop::option::weighted(0.7, 0u64..=5),
    ) {
        let mut rig = rig(spine.now, |_| {});
        issue_bound(
            &rig.store,
            &spine,
            cap_ref("synvelis.transport.set-position", 0),
            ResourceScope::Exact {
                resources: BTreeSet::new(),
            },
            ApprovalPolicy::DelegatedApply,
            budget,
        );
        let req = bind_ok(&mut rig, &transport_wire(&spine, true, true), agent_caller(&spine));
        let desc = descriptor_of(&rig, "synvelis.transport.set-position", 0);
        let commits = budget.map_or(6, |b| usize::try_from(b).unwrap_or(8) + 2).min(8);
        let mut permits = 0u64;
        for _ in 0..commits {
            let decision = rig.policy.evaluate_commit(&req, &desc);
            assert_closed(&decision);
            let consumed = rig
                .store
                .grant(&grant_ref(&spine))
                .expect("grant issued")
                .consumed_applies;
            match &decision {
                AuthorizationDecision::PermitForStage => {
                    permits += 1;
                    prop_assert_eq!(consumed, permits, "each permit spends exactly one unit");
                }
                AuthorizationDecision::Deny { reason } => {
                    prop_assert_eq!(reason.as_str(), BUDGET_EXHAUSTED);
                    prop_assert_eq!(consumed, permits, "deny must not move consumption");
                }
                AuthorizationDecision::ApprovalRequired => {
                    prop_assert!(false, "delegated apply never asks for approval");
                }
            }
            if let Some(b) = budget {
                prop_assert!(consumed <= b, "consumption never exceeds budget");
            }
        }
        if let Some(b) = budget {
            prop_assert_eq!(permits, b, "permits saturate the budget exactly");
            // The store-level spend check agrees the budget is gone.
            prop_assert!(!rig
                .store
                .try_consume_apply(&grant_ref(&spine), PolicyInstant::new(spine.now)));
        }
    }

    /// (e) Preflight never spends: non-Commit stages and
    /// `evaluate_effects` leave `consumed_applies` at zero, and a
    /// deny decision (post-revoke) spends nothing either.
    #[test]
    fn preflight_and_deny_never_spend(spine in arb_spine()) {
        let source = ResourceRef::Source(SourceId::new(9));
        let mut rig = rig(spine.now, |oracle| {
            oracle.known(spine.project, source, source_attrs());
        });
        issue_bound(
            &rig.store,
            &spine,
            cap_ref("synvelis.transport.set-position", 0),
            ResourceScope::Exact {
                resources: BTreeSet::from([source]),
            },
            ApprovalPolicy::DelegatedApply,
            Some(1),
        );
        let req = bind_ok(&mut rig, &transport_wire(&spine, true, true), agent_caller(&spine));
        let desc = descriptor_of(&rig, "synvelis.transport.set-position", 0);
        let covered = ScopedEffects {
            reads: vec![source],
            ..ScopedEffects::default()
        };
        for stage in ALL_STAGES {
            if stage == AuthorizationStage::Commit {
                continue;
            }
            assert_closed(&rig.policy.decide(&req, stage, &desc));
            assert_closed(&rig.policy.evaluate_effects(&req, stage, &desc, &covered));
        }
        let consumed = || {
            rig.store
                .grant(&grant_ref(&spine))
                .expect("grant issued")
                .consumed_applies
        };
        prop_assert_eq!(consumed(), 0, "preflight moved the apply budget");
        // A deny decision — after the grant is revoked — spends nothing.
        rig.store.revoke_grant(&grant_ref(&spine));
        let denied = rig.policy.evaluate_commit(&req, &desc);
        assert_closed(&denied);
        prop_assert_eq!(deny_reason(&denied), REVOKED);
        prop_assert_eq!(consumed(), 0, "deny decision consumed budget");
    }

    /// (f) `evaluate_commit` is the same evaluation as
    /// `decide(Commit)`: two identical rigs observe identical
    /// decisions and identical spend.
    #[test]
    fn commit_entry_points_agree(
        spine in arb_spine(),
        budget in prop::option::of(0u64..=4),
    ) {
        let mut rigs = (
            rig(spine.now, |_| {}),
            rig(spine.now, |_| {}),
        );
        for r in [&mut rigs.0, &mut rigs.1] {
            issue_bound(
                &r.store,
                &spine,
                cap_ref("synvelis.transport.set-position", 0),
                ResourceScope::Exact {
                    resources: BTreeSet::new(),
                },
                ApprovalPolicy::DelegatedApply,
                budget,
            );
        }
        let caller = agent_caller(&spine);
        let req_a = bind_ok(&mut rigs.0, &transport_wire(&spine, true, true), caller.clone());
        let req_b = bind_ok(&mut rigs.1, &transport_wire(&spine, true, true), caller);
        let desc_a = descriptor_of(&rigs.0, "synvelis.transport.set-position", 0);
        let desc_b = descriptor_of(&rigs.1, "synvelis.transport.set-position", 0);
        let via_commit = rigs.0.policy.evaluate_commit(&req_a, &desc_a);
        let via_decide = rigs.1.policy.decide(&req_b, AuthorizationStage::Commit, &desc_b);
        assert_closed(&via_commit);
        assert_closed(&via_decide);
        prop_assert!(same_decision(&via_commit, &via_decide));
        let spent = |r: &Rig| {
            r.store
                .grant(&grant_ref(&spine))
                .expect("grant issued")
                .consumed_applies
        };
        prop_assert_eq!(spent(&rigs.0), spent(&rigs.1));
    }

    /// (a) Decision set stays closed across every approval policy —
    /// each stage produces Permit/ApprovalRequired/Deny with a
    /// contract reason.
    #[test]
    fn decisions_stay_in_closed_set(
        spine in arb_spine(),
        approval in prop::sample::select(vec![
            ApprovalPolicy::Suggest,
            ApprovalPolicy::ApproveToApply,
            ApprovalPolicy::DelegatedApply,
        ]),
    ) {
        let mut rig = rig(spine.now, |_| {});
        issue_bound(
            &rig.store,
            &spine,
            cap_ref("synvelis.transport.set-position", 0),
            ResourceScope::Exact {
                resources: BTreeSet::new(),
            },
            approval,
            Some(0),
        );
        let req = bind_ok(&mut rig, &transport_wire(&spine, true, true), agent_caller(&spine));
        let desc = descriptor_of(&rig, "synvelis.transport.set-position", 0);
        for stage in ALL_STAGES {
            assert_closed(&rig.policy.decide(&req, stage, &desc));
        }
    }

    /// (g-1) An unresolved or scope-uncovered target uniformly denies
    /// `target outside grant scope` — existence-blind.
    #[test]
    fn unresolved_or_uncovered_target_denies(
        spine in arb_spine(),
        oracle_knows in any::<bool>(),
    ) {
        let target = ResourceRef::Source(SourceId::new(9));
        let other = ResourceRef::Source(SourceId::new(10));
        let mut rig = rig(spine.now, |oracle| {
            if oracle_knows {
                oracle.known(spine.project, target, source_attrs());
            }
        });
        // Scope covers `other` — never the target — so coverage fails
        // whether or not the oracle resolves the target.
        issue_bound(
            &rig.store,
            &spine,
            cap_ref("synvelis.midi.add-note", 1),
            ResourceScope::Exact {
                resources: BTreeSet::from([other]),
            },
            ApprovalPolicy::DelegatedApply,
            Some(2),
        );
        let req = bind_ok(&mut rig, &add_note_wire(&spine, &target), agent_caller(&spine));
        let desc = descriptor_of(&rig, "synvelis.midi.add-note", 1);
        for stage in ALL_STAGES {
            let decision = rig.policy.decide(&req, stage, &desc);
            assert_closed(&decision);
            prop_assert_eq!(deny_reason(&decision), OUTSIDE_SCOPE);
        }
    }

    /// (g-2) Create-target defects deny `creation outside grant
    /// constraints`: no `create_within`, unresolvable parent,
    /// disallowed parent, or disallowed created kind.
    #[test]
    fn create_target_defects_deny(spine in arb_spine(), defect in 0u8..4) {
        let parent = ResourceRef::Project(spine.project);
        let mut rig = rig(spine.now, |oracle| {
            if defect != 1 {
                oracle.known(
                    spine.project,
                    parent,
                    ResourceAttributes {
                        kind: ResourceKind::Project,
                        owner: None,
                        range: None,
                        created_revision: Some(ProjectRevision(0)),
                        related: vec![],
                    },
                );
            }
        });
        let capability = cap_ref("synvelis.midi.create-source", 0);
        issue_task(&rig.store, &spine);
        let mut grant = wide_grant(
            &spine,
            capability,
            ResourceScope::Exact {
                resources: BTreeSet::new(),
            },
            ApprovalPolicy::DelegatedApply,
            None,
        );
        grant.create_within = match defect {
            0 => None,
            1 => Some(CreateWithin {
                parents: OwnerConstraint::Any,
                kinds: BTreeSet::from([ResourceKind::Source]),
                placement: None,
            }),
            2 => Some(CreateWithin {
                parents: OwnerConstraint::OneOf {
                    refs: BTreeSet::from([ResourceRef::Source(SourceId::new(77))]),
                },
                kinds: BTreeSet::from([ResourceKind::Source]),
                placement: None,
            }),
            _ => Some(CreateWithin {
                parents: OwnerConstraint::Any,
                kinds: BTreeSet::from([ResourceKind::Clip]),
                placement: None,
            }),
        };
        rig.store.issue_grant(grant);
        let req = bind_ok(&mut rig, &create_source_wire(&spine), agent_caller(&spine));
        let desc = descriptor_of(&rig, "synvelis.midi.create-source", 0);
        let decision = rig.policy.decide(&req, AuthorizationStage::RequestApply, &desc);
        assert_closed(&decision);
        prop_assert_eq!(deny_reason(&decision), OUTSIDE_CREATE);
    }

    /// (g-3) Unclassifiable effects never auto-permit; disclosures
    /// and provider transfers outside `data_access` deny; an
    /// uncovered effect read denies scope — the effect pass rechecks
    /// what the operation actually touches.
    #[test]
    fn effects_recheck_actual_resources_and_classes(
        spine in arb_spine(),
        defect in prop::sample::select(vec![
            "unsupported",
            "disclosure",
            "transfer",
            "uncovered",
            "uncovered-write",
        ]),
    ) {
        let covered_source = ResourceRef::Source(SourceId::new(9));
        let stray = ResourceRef::Source(SourceId::new(11));
        let mut rig = rig(spine.now, |oracle| {
            oracle.known(spine.project, covered_source, source_attrs());
            // `stray` exists in the project but outside the grant.
            oracle.known(spine.project, stray, source_attrs());
        });
        let mut grant = wide_grant(
            &spine,
            cap_ref("synvelis.transport.set-position", 0),
            ResourceScope::Exact {
                resources: BTreeSet::from([covered_source]),
            },
            ApprovalPolicy::DelegatedApply,
            None,
        );
        // Narrow data access so a disclosure/transfer can exceed it.
        grant.data_access = DataAccessSet::of([DataAccessClass::MetadataRead]);
        issue_task(&rig.store, &spine);
        rig.store.issue_grant(grant);
        let req = bind_ok(&mut rig, &transport_wire(&spine, true, true), agent_caller(&spine));
        let desc = descriptor_of(&rig, "synvelis.transport.set-position", 0);
        let effects = match defect {
            "unsupported" => ScopedEffects {
                unsupported: vec!["opaque".to_owned()],
                ..ScopedEffects::default()
            },
            "disclosure" => ScopedEffects {
                disclosures: vec![DataAccessClass::ExternalDisclosure],
                ..ScopedEffects::default()
            },
            "transfer" => ScopedEffects {
                external_transfers: 1,
                ..ScopedEffects::default()
            },
            "uncovered-write" => ScopedEffects {
                reads: vec![covered_source],
                writes: vec![stray],
                ..ScopedEffects::default()
            },
            _ => ScopedEffects {
                reads: vec![covered_source, stray],
                ..ScopedEffects::default()
            },
        };
        let expected = match defect {
            "unsupported" => UNVERIFIABLE,
            "uncovered" | "uncovered-write" => OUTSIDE_SCOPE,
            _ => DATA_ACCESS_OUTSIDE,
        };
        let decision = rig.policy.evaluate_effects(
            &req,
            AuthorizationStage::RequestApply,
            &desc,
            &effects,
        );
        assert_closed(&decision);
        prop_assert_eq!(deny_reason(&decision), expected);
    }

    /// (g-4) Scope coverage is invariant under repeated evaluation
    /// and resource overlap/deduplication: duplicated effect members
    /// decide identically to the deduplicated set, and repeated
    /// non-commit evaluations are stable.
    #[test]
    fn coverage_stable_under_repeat_and_dedup(spine in arb_spine()) {
        let source = ResourceRef::Source(SourceId::new(9));
        let mut rig = rig(spine.now, |oracle| {
            oracle.known(spine.project, source, source_attrs());
        });
        issue_bound(
            &rig.store,
            &spine,
            cap_ref("synvelis.midi.add-note", 1),
            ResourceScope::Exact {
                resources: BTreeSet::from([source]),
            },
            ApprovalPolicy::DelegatedApply,
            Some(4),
        );
        let req = bind_ok(&mut rig, &add_note_wire(&spine, &source), agent_caller(&spine));
        let desc = descriptor_of(&rig, "synvelis.midi.add-note", 1);
        let duplicated = ScopedEffects {
            reads: vec![source, source, source],
            writes: vec![source],
            ..ScopedEffects::default()
        };
        let deduplicated = ScopedEffects {
            reads: vec![source],
            writes: vec![source],
            ..ScopedEffects::default()
        };
        let stage = AuthorizationStage::PrepareProposal;
        let d1 = rig.policy.evaluate_effects(&req, stage, &desc, &duplicated);
        let d2 = rig.policy.evaluate_effects(&req, stage, &desc, &deduplicated);
        assert_closed(&d1);
        assert_closed(&d2);
        prop_assert!(same_decision(&d1, &d2), "overlap changed the verdict");
        let first = rig.policy.decide(&req, stage, &desc);
        let second = rig.policy.decide(&req, stage, &desc);
        assert_closed(&first);
        prop_assert!(same_decision(&first, &second), "re-evaluation drifted");
    }

    /// Each defect denies without spending; later defects must not change its reason.
    #[test]
    fn grant_dimension_denies_stay_in_contract(spine in arb_spine()) {
        for (first, expected) in GRANT_DIMENSION_REASONS.into_iter().enumerate() {
            let single = 1_u8 << first;
            let suffix = 0b11_1111 & (!0_u8 << first);
            for defects in [Some(single), (single != suffix).then_some(suffix)].into_iter().flatten() {
                let has_defect = |bit: u8| defects & (1_u8 << bit) != 0;
                let mut rig = rig(spine.now, |_| {});
                issue_task(&rig.store, &spine);
                let mut grant = wide_grant(
                    &spine,
                    cap_ref("synvelis.midi.add-note", 1),
                    ResourceScope::Exact {
                        resources: BTreeSet::new(),
                    },
                    ApprovalPolicy::DelegatedApply,
                    Some(4),
                );
                grant.validity.revoked = has_defect(0);
                if has_defect(1) {
                    grant.validity.expires_at = Some(PolicyInstant::new(0));
                }
                if has_defect(2) {
                    rig.store.update_policy();
                    grant.epoch_ceiling = Some(PolicyEpoch(0));
                }
                if has_defect(3) {
                    grant.capabilities = BTreeSet::from([cap_ref("synvelis.midi.add-note", 0)]);
                }
                if has_defect(4) {
                    grant.permissions = PermissionSet::of([PermissionKind::ReadContext]);
                }
                if has_defect(5) {
                    grant.data_access = DataAccessSet::of([DataAccessClass::DerivedDataRead]);
                }
                let id = grant.id.clone();
                rig.store.issue_grant(grant);
                let consumed = |store: &InMemoryPolicyStore| {
                    store.grant(&id).expect("issued grant").consumed_applies
                };
                let before = consumed(&rig.store);
                let req = bind_ok(
                    &mut rig,
                    &add_note_wire(&spine, &ResourceRef::Source(SourceId::new(9))),
                    agent_caller(&spine),
                );
                let desc = descriptor_of(&rig, "synvelis.midi.add-note", 1);
                let decision = rig.policy.decide(&req, AuthorizationStage::RequestApply, &desc);
                prop_assert_eq!(deny_reason(&decision), expected, "defects={:#08b}", defects);
                let decision = rig.policy.evaluate_commit(&req, &desc);
                prop_assert_eq!(deny_reason(&decision), expected, "defects={:#08b}", defects);
                prop_assert_eq!(rig.observed.spend_calls.load(Ordering::Relaxed), 0);
                prop_assert_eq!(consumed(&rig.store), before);
            }
        }
    }
}

/// A deterministic Exact-scope write defect: the target itself is
/// covered, but the real derived write names a known resource
/// outside the grant. This is the public mutation oracle for the
/// scoped-effects ordering seam.
#[test]
fn effects_uncovered_write_denies_exact_scope() {
    let spine = fixed_budget_spine();
    let covered_source = ResourceRef::Source(SourceId::new(9));
    let stray = ResourceRef::Source(SourceId::new(11));
    let mut rig = rig(0, |oracle| {
        oracle.known(spine.project, covered_source, source_attrs());
        oracle.known(spine.project, stray, source_attrs());
    });
    let mut grant = wide_grant(
        &spine,
        cap_ref("synvelis.transport.set-position", 0),
        ResourceScope::Exact {
            resources: BTreeSet::from([covered_source]),
        },
        ApprovalPolicy::DelegatedApply,
        None,
    );
    grant.data_access = DataAccessSet::of([DataAccessClass::MetadataRead]);
    issue_task(&rig.store, &spine);
    rig.store.issue_grant(grant);
    let req = bind_ok(
        &mut rig,
        &transport_wire(&spine, true, true),
        agent_caller(&spine),
    );
    let desc = descriptor_of(&rig, "synvelis.transport.set-position", 0);
    let effects = ScopedEffects {
        reads: vec![covered_source],
        writes: vec![stray],
        ..ScopedEffects::default()
    };
    for stage in [AuthorizationStage::RequestApply, AuthorizationStage::Commit] {
        let decision = rig.policy.evaluate_effects(&req, stage, &desc, &effects);
        assert_closed(&decision);
        assert_eq!(deny_reason(&decision), OUTSIDE_SCOPE);
    }
}

// ── GP-P11 repeat/dedup explicit-state oracle ───────────────

/// Registers the test-only `synvelis.test.bulk-note` capability — a
/// `ProjectMutation` with a `ResourceSet` target contract, which no
/// fixture capability declares. The oracle needs multi-resource
/// targets so target-side dedup is exercised through the real
/// `parse_wire` + `bind` path; registration goes through the same
/// public `schemas_mut`/`register_capability` administrative seam a
/// host would use.
fn install_bulk_note(gw: &mut Gateway) {
    for name in [
        "synvelis.test.bulk-note.input",
        "synvelis.test.bulk-note.output",
    ] {
        gw.schemas_mut()
            .register(
                name,
                SchemaVersion::new(1, 0),
                ValueSchema::Object {
                    fields: BTreeMap::new(),
                    deny_unknown: false,
                },
            )
            .expect("bulk-note schema registers");
    }
    gw.register_capability(
        CapabilityDescriptor {
            id: CapabilityId::new("synvelis.test.bulk-note").expect("literal capability id"),
            version: CapabilityVersion::new(1, 0),
            domain: OperationDomain::ProjectMutation,
            input_schema: SchemaRef::new("synvelis.test.bulk-note.input", 1, 0),
            output_schema: SchemaRef::new("synvelis.test.bulk-note.output", 1, 0),
            target: TargetContract::ResourceSet {
                kind: ResourceKind::Source,
            },
            effect_bound: EffectSet::of([EffectKind::Read, EffectKind::Write]),
            required_permissions: PermissionSet::of([PermissionKind::MutateProject]),
            data_access: DataAccessSet::of([DataAccessClass::MetadataRead]),
            execution: ExecutionContract::Sync,
            availability: Availability::Available,
        },
        None,
    )
    .expect("bulk-note capability registers");
}

/// The tagged id string a `ResourceSet` wire entry carries — every
/// oracle resource is a `Source` so `bind_target`'s kind check passes.
fn source_tagged(resource: &ResourceRef) -> String {
    let ResourceRef::Source(source) = resource else {
        unreachable!("oracle ids are sources");
    };
    source.to_tagged()
}

fn bulk_note_wire(spine: &Spine, request_id: &str, ids: &[ResourceRef]) -> Value {
    json!({
        "request_id": request_id,
        "capability": {"id": "synvelis.test.bulk-note", "version": {"major": 1, "minor": 0}},
        "schema": {"name": "synvelis.test.bulk-note.input", "version": {"major": 1, "minor": 0}},
        "project": spine.project.to_tagged(),
        "target": {"shape": "resource-set", "kind": "source", "ids": ids.iter().map(source_tagged).collect::<Vec<_>>()},
        "args": {},
        "consistency": {"kind": "expected-revision", "revision": 10},
        "task": spine.task,
        "grant": spine.grant,
    })
}

/// First-occurrence deduplication — the canonical form the oracle
/// compares duplicated inputs against.
fn dedup_resources(resources: &[ResourceRef]) -> Vec<ResourceRef> {
    let mut seen = BTreeSet::new();
    resources
        .iter()
        .copied()
        .filter(|resource| seen.insert(*resource))
        .collect()
}

/// The handwritten scope model the oracle expectation reasons over —
/// deliberately independent of the production coverage helpers.
#[derive(Clone, Copy, Debug)]
enum OracleScope {
    /// Exact mask over the three covered candidates.
    Exact { mask: u8 },
    /// Dynamic membership with a distinct-member cap (`None` = uncapped).
    Dynamic { max_members: Option<u32> },
}

/// One bound request pair plus the resources its target contributes
/// to the touched set and the descriptor evaluations run under.
struct OracleRequest {
    duplicated: OperationRequest,
    deduplicated: OperationRequest,
    base: Vec<ResourceRef>,
    descriptor: CapabilityDescriptor,
}

/// Whether `resource` passes the static (non-cardinality) scope
/// constraints under `model`. `covered` lists the three resources the
/// fixture oracle reports as kind-`Source` members; `kind_mismatch`
/// (oracle kind `Clip`) and `unresolved` are never statically covered.
fn oracle_static_covered(
    model: OracleScope,
    resource: &ResourceRef,
    covered: &[ResourceRef; 3],
) -> bool {
    match model {
        OracleScope::Exact { mask } => covered
            .iter()
            .enumerate()
            .any(|(index, member)| member == resource && mask & (1_u8 << index) != 0),
        OracleScope::Dynamic { .. } => covered.contains(resource),
    }
}

/// One oracle row's handwritten expectation plus which defect classes
/// fired — the flags feed reachability accounting only.
struct OracleRow {
    decision: AuthorizationDecision,
    uncovered: bool,
    over_cap: bool,
}

/// The handwritten expectation for one row: `PermitForStage` at every
/// stage under `DelegatedApply` with an unbounded budget, or
/// `Deny { "target outside grant scope" }` when any *distinct* touched
/// resource fails static coverage or the distinct covered count
/// exceeds a Dynamic `max_members`. Reasoning is over the deduplicated
/// touched set — the property under test is that production agrees.
fn oracle_expect(
    model: OracleScope,
    touched: &BTreeSet<ResourceRef>,
    covered: &[ResourceRef; 3],
) -> OracleRow {
    let mut uncovered = false;
    let mut covered_count = 0_u32;
    for resource in touched {
        if oracle_static_covered(model, resource, covered) {
            covered_count += 1;
        } else {
            uncovered = true;
        }
    }
    let over_cap = matches!(
        model,
        OracleScope::Dynamic {
            max_members: Some(max)
        } if covered_count > max
    );
    OracleRow {
        decision: if uncovered || over_cap {
            AuthorizationDecision::Deny {
                reason: OUTSIDE_SCOPE.to_owned(),
            }
        } else {
            AuthorizationDecision::PermitForStage
        },
        uncovered,
        over_cap,
    }
}

/// Deterministic finite explicit-state oracle for GP-P11
/// (`coverage_stable_under_repeat_and_dedup`). One atomic action is one
/// complete `GrantPolicy::evaluate_effects` call over an immutable
/// store/oracle/clock snapshot; no budget, revocation, or store
/// mutation interleaves inside that action.
///
/// The finite state is: 11 scope rows (8 Exact masks over three
/// covered candidates plus 3 Dynamic `max_members` caps over the same
/// candidates), 17 target rows (16 `ResourceSet` sequences over five
/// oracle resources — duplicates preserved through `bind` — plus one
/// `None`-target runtime control), and 96 effect rows (6 read × 4
/// write × 4 delete choices over the same five resources). That is
/// 17,952 rows × 8 stages × 3 evaluations = 430,848 evaluations, each
/// checked against a handwritten expectation that never calls the
/// production coverage helpers.
///
/// Per row the oracle asserts: (1) two evaluations of the duplicated
/// input agree (repeat stability); (2) the duplicated and
/// deduplicated inputs decide identically (dedup invariance across
/// both the `ResourceSet` target and the read/write/delete effect
/// positions); and (3) the decision equals the handwritten
/// expectation. Commit-stage permits spend exactly one budget unit
/// per evaluation; every other stage spends none.
///
/// The Dynamic counter is shared across target and effects within one
/// evaluation, so rows where the target alone stays under the cap but
/// target+effects jointly exceed it prove the counters compose. The
/// five oracle resources are `member_a`, `member_b`, `member_d` —
/// known `Source`-kind members created before issuance;
/// `kind_mismatch` — known but oracle-kind `Clip`, statically
/// uncovered under both scope kinds; `unresolved` — unresolved. Exact
/// masks cover subsets of the three members only, so `kind_mismatch`
/// and `unresolved` are uncovered under every Exact row as well.
///
/// Excluded (the slice-41 boundary stands): serde internals,
/// raw-JSON duplicate keys, deep/huge JSON, Dynamic dimensions other
/// than `max_members` (`owners`/`range`/`include_future`/`move_args`),
/// Snapshot scope, related-resource traversal, creates/placement,
/// effect derivation, budget/revoke concurrency, liveness, and any
/// whole-product guarantee. The `visited` set inside
/// `check_resources` is a performance detail; the decision-relevant
/// dedup is `ScopeCounters::counted`, which the Dynamic rows
/// exercise directly.
#[allow(clippy::too_many_lines)] // exhaustive finite matrix stays in one oracle for auditability
#[test]
fn coverage_repeat_dedup_public_explicit_state_oracle() {
    let spine = fixed_budget_spine();
    let member_a = ResourceRef::Source(SourceId::new(9));
    let member_b = ResourceRef::Source(SourceId::new(10));
    let member_d = ResourceRef::Source(SourceId::new(13));
    let kind_mismatch = ResourceRef::Source(SourceId::new(11));
    let unresolved = ResourceRef::Source(SourceId::new(12));
    let covered = [member_a, member_b, member_d];

    // ResourceSet id sequences — duplicates survive `bind_target`
    // into `OperationTarget::ResourceSet.resources`.
    let target_seqs: [&[ResourceRef]; 16] = [
        &[member_a],
        &[member_b],
        &[member_d],
        &[kind_mismatch],
        &[unresolved],
        &[member_a, member_a],
        &[kind_mismatch, kind_mismatch],
        &[member_a, member_b],
        &[member_a, member_d],
        &[member_b, member_d],
        &[member_a, member_b, member_a],
        &[member_a, member_b, member_d],
        &[member_a, member_b, member_d, member_a],
        &[member_a, kind_mismatch],
        &[member_b, unresolved],
        &[member_a, member_b, kind_mismatch, member_d, unresolved],
    ];
    let read_choices: [Vec<ResourceRef>; 6] = [
        vec![],
        vec![member_a],
        vec![member_a, member_a],
        vec![member_a, member_b, member_d],
        vec![kind_mismatch],
        vec![unresolved],
    ];
    let write_choices: [Vec<ResourceRef>; 4] = [
        vec![],
        vec![member_a],
        vec![member_b, member_b],
        vec![kind_mismatch],
    ];
    let delete_choices: [Vec<ResourceRef>; 4] = [
        vec![],
        vec![member_a],
        vec![member_d, member_d],
        vec![unresolved],
    ];

    // 8 Exact masks over {member_a, member_b, member_d} + 3 Dynamic caps.
    let mut scope_cases: Vec<(ResourceScope, OracleScope)> = Vec::new();
    for mask in 0_u8..8 {
        let mut resources = BTreeSet::new();
        for (index, member) in covered.iter().enumerate() {
            if mask & (1_u8 << index) != 0 {
                resources.insert(*member);
            }
        }
        scope_cases.push((
            ResourceScope::Exact { resources },
            OracleScope::Exact { mask },
        ));
    }
    for max_members in [None, Some(1), Some(2)] {
        scope_cases.push((
            ResourceScope::Dynamic(DynamicScope {
                owners: OwnerConstraint::Any,
                kinds: BTreeSet::from([ResourceKind::Source]),
                range: None,
                max_members,
                include_future: true,
                move_args: None,
            }),
            OracleScope::Dynamic { max_members },
        ));
    }

    let mut rows = 0_usize;
    let mut evals = 0_usize;
    let mut repeat_pairs = 0_usize;
    let mut dedup_pairs = 0_usize;
    let mut permits = 0_usize;
    let mut uncovered_rows = 0_usize;
    let mut over_cap_rows = 0_usize;

    for (scope, model) in &scope_cases {
        let mut rig = rig(spine.now, |oracle| {
            oracle.known(spine.project, member_a, source_attrs());
            oracle.known(spine.project, member_b, source_attrs());
            oracle.known(spine.project, member_d, source_attrs());
            oracle.known(
                spine.project,
                kind_mismatch,
                ResourceAttributes {
                    kind: ResourceKind::Clip,
                    ..source_attrs()
                },
            );
            // `unresolved` stays unresolved.
        });
        install_bulk_note(&mut rig.gw);
        issue_task(&rig.store, &spine);
        let mut grant = wide_grant(
            &spine,
            cap_ref("synvelis.test.bulk-note", 0),
            scope.clone(),
            ApprovalPolicy::DelegatedApply,
            None,
        );
        grant
            .capabilities
            .insert(cap_ref("synvelis.transport.set-position", 0));
        rig.store.issue_grant(grant);

        let bulk_desc = descriptor_of(&rig, "synvelis.test.bulk-note", 0);
        let mut request_cases = Vec::with_capacity(target_seqs.len() + 1);
        for (index, &seq) in target_seqs.iter().enumerate() {
            let duplicated = bind_ok(
                &mut rig,
                &bulk_note_wire(&spine, &format!("req-b{index}"), seq),
                agent_caller(&spine),
            );
            let deduplicated = bind_ok(
                &mut rig,
                &bulk_note_wire(&spine, &format!("req-b{index}-d"), &dedup_resources(seq)),
                agent_caller(&spine),
            );
            request_cases.push(OracleRequest {
                duplicated,
                deduplicated,
                base: seq.to_vec(),
                descriptor: bulk_desc.clone(),
            });
        }
        let transport = transport_wire(&spine, true, true);
        request_cases.push(OracleRequest {
            duplicated: bind_ok(&mut rig, &transport, agent_caller(&spine)),
            deduplicated: bind_ok(&mut rig, &transport, agent_caller(&spine)),
            base: vec![],
            descriptor: descriptor_of(&rig, "synvelis.transport.set-position", 0),
        });

        for case in &request_cases {
            for reads in &read_choices {
                for writes in &write_choices {
                    for deletes in &delete_choices {
                        let duplicated_effects = ScopedEffects {
                            reads: reads.clone(),
                            writes: writes.clone(),
                            deletes: deletes.clone(),
                            ..ScopedEffects::default()
                        };
                        let deduplicated_effects = ScopedEffects {
                            reads: dedup_resources(reads),
                            writes: dedup_resources(writes),
                            deletes: dedup_resources(deletes),
                            ..ScopedEffects::default()
                        };
                        let mut touched: BTreeSet<ResourceRef> =
                            case.base.iter().copied().collect();
                        touched.extend(reads.iter().copied());
                        touched.extend(writes.iter().copied());
                        touched.extend(deletes.iter().copied());
                        let expected = oracle_expect(*model, &touched, &covered);

                        for stage in ALL_STAGES {
                            let spend_before = rig.observed.spend_calls.load(Ordering::Relaxed);
                            let dedup_decision = rig.policy.evaluate_effects(
                                &case.deduplicated,
                                stage,
                                &case.descriptor,
                                &deduplicated_effects,
                            );
                            let dup_first = rig.policy.evaluate_effects(
                                &case.duplicated,
                                stage,
                                &case.descriptor,
                                &duplicated_effects,
                            );
                            let dup_second = rig.policy.evaluate_effects(
                                &case.duplicated,
                                stage,
                                &case.descriptor,
                                &duplicated_effects,
                            );
                            let spend_after = rig.observed.spend_calls.load(Ordering::Relaxed);
                            evals += 3;
                            repeat_pairs += 1;
                            dedup_pairs += 1;
                            for decision in [&dedup_decision, &dup_first, &dup_second] {
                                assert_closed(decision);
                            }
                            assert!(
                                same_decision(&dup_first, &dup_second),
                                "repeat evaluation drifted at {stage:?}: {dup_first:?} vs {dup_second:?}"
                            );
                            assert!(
                                same_decision(&dup_first, &dedup_decision),
                                "deduplication changed the verdict at {stage:?}: dup={dup_first:?} dedup={dedup_decision:?}"
                            );
                            assert!(
                                same_decision(&dup_first, &expected.decision),
                                "explicit-state oracle mismatch at {stage:?}: expected {:?}, got {dup_first:?} (scope={model:?} touched={touched:?})",
                                expected.decision
                            );
                            let expected_spend = usize::from(
                                matches!(stage, AuthorizationStage::Commit)
                                    && matches!(
                                        expected.decision,
                                        AuthorizationDecision::PermitForStage
                                    ),
                            ) * 3;
                            assert_eq!(
                                spend_after - spend_before,
                                expected_spend,
                                "commit spend accounting drifted at {stage:?}"
                            );
                        }
                        rows += 1;
                        uncovered_rows += usize::from(expected.uncovered);
                        over_cap_rows += usize::from(expected.over_cap);
                        if matches!(expected.decision, AuthorizationDecision::PermitForStage) {
                            permits += 1;
                        }
                    }
                }
            }
        }
    }

    assert_eq!(rows, 17_952);
    assert_eq!(evals, 430_848);
    assert_eq!(repeat_pairs, 143_616);
    assert_eq!(dedup_pairs, 143_616);
    assert!(permits > 0, "permit rows must be reachable");
    assert!(
        uncovered_rows > 0,
        "static-coverage denial rows must be reachable"
    );
    assert!(over_cap_rows > 0, "max_members cap rows must be reachable");
}

#[cfg(kani)]
mod proofs {
    use super::*;
    use synvelis_gateway::policy::{
        CreateAxisDenial, DescriptorGate, ScopedEffectsDenial, ScopedEffectsInput, StageGateAction,
        activation_matches, capability_ref_membership, create_axis_denial, descriptor_gate,
        exact_fact_coverage, exact_resource_coverage, exact_resource_membership,
        first_grant_dimension_denial, grant_allows_data_access, grant_allows_permissions,
        grant_binding_matches, resource_kind_membership, scoped_effects_denial, stage_gate_action,
    };
    use synvelis_gateway::store::apply_consumption_transition;

    fn principals() -> [Principal; 3] {
        [
            Principal::new(PrincipalKind::Agent, "a").expect("literal id"),
            Principal::new(PrincipalKind::Agent, "b").expect("literal id"),
            Principal::new(PrincipalKind::Human, "a").expect("literal id"),
        ]
    }

    #[kani::proof]
    #[kani::unwind(12)]
    fn task_permit_activation_bounded() {
        let [same, other, human] = principals();
        let caller = Principal::new(PrincipalKind::Agent, "a").expect("literal id");
        let person = usize::from(kani::any::<u8>() % 3);
        let project = kani::any::<bool>();
        let revoked = kani::any::<bool>();
        let expiry = usize::from(kani::any::<u8>() & 3);
        let deadlines = [None, Some(0), Some(1), Some(2)];
        let actual = activation_matches(
            (&caller, ProjectId::new(2)),
            (
                [&same, &other, &human][person],
                ProjectId::new(if project { 2 } else { 3 }),
            ),
            &Validity {
                revoked,
                expires_at: deadlines[expiry].map(PolicyInstant::new),
            },
            PolicyInstant::new(1),
        );
        let admissible = [true, false, true, true];
        assert_eq!(
            actual,
            person == 0 && project && !revoked && admissible[expiry]
        );
        kani::cover!(actual, "active task or permit");
        kani::cover!(actual && expiry == 2, "deadline inclusive");
        kani::cover!(!actual, "activation refused");
    }

    #[kani::proof]
    #[kani::unwind(12)]
    fn grant_binding_bounded() {
        let [same, other, human] = principals();
        let caller = Principal::new(PrincipalKind::Agent, "a").expect("literal id");
        let task = TaskRef::new("t").expect("literal ref");
        let adapter = AdapterId::new(1);
        let cases = [
            GrantBinding::Task {
                task: TaskRef::new("t").expect("literal ref"),
            },
            GrantBinding::Task {
                task: TaskRef::new("u").expect("literal ref"),
            },
            GrantBinding::Session { adapter },
            GrantBinding::Session {
                adapter: AdapterId::new(2),
            },
            GrantBinding::PersistentProject,
        ];
        let person = usize::from(kani::any::<u8>() % 3);
        let project = kani::any::<bool>();
        let binding = usize::from(kani::any::<u8>() % 5);
        let actual = grant_binding_matches(
            (&caller, ProjectId::new(2)),
            (
                [&same, &other, &human][person],
                ProjectId::new(if project { 2 } else { 3 }),
            ),
            &task,
            adapter,
            &cases[binding],
        );
        assert_eq!(
            actual,
            person == 0 && project && [true, false, true, false, true][binding]
        );
        kani::cover!(actual && binding == 0, "task binding continues");
        kani::cover!(actual && binding == 2, "session binding continues");
        kani::cover!(actual && binding == 4, "persistent binding continues");
        kani::cover!(!actual, "binding refused");
    }

    #[kani::proof]
    #[kani::unwind(5)]
    fn exact_resource_membership_bounded() {
        let member = ResourceRef::Source(SourceId::new(1));
        let absent = ResourceRef::Source(SourceId::new(2));
        let empty: [&ResourceRef; 0] = [];

        assert!(!exact_resource_membership(empty, &member));
        assert!(exact_resource_membership([&member], &member));
        assert!(!exact_resource_membership([&absent], &member));
        assert!(exact_resource_membership([&member, &absent], &member));
        assert!(!exact_resource_membership([&member], &absent));
        assert!(exact_resource_membership([&member, &absent], &absent));
        kani::cover!(
            exact_resource_membership([&member, &absent], &member),
            "member admitted"
        );
        kani::cover!(
            !exact_resource_membership([&member], &absent),
            "non-member refused"
        );
    }

    #[kani::proof]
    #[kani::unwind(8)]
    fn exact_resource_coverage_bounded() {
        let mut saw_success = false;
        let mut saw_unresolved_member = false;
        let mut saw_known_nonmember = false;

        for known in [false, true] {
            for member in [false, true] {
                let actual = exact_fact_coverage(known, member).is_some();
                assert_eq!(actual, known && member);
                saw_success |= actual;
                saw_unresolved_member |= !known && member;
                saw_known_nonmember |= known && !member;
            }
        }
        kani::cover!(saw_success, "known member admitted");
        kani::cover!(saw_unresolved_member, "unresolved member fails closed");
        kani::cover!(saw_known_nonmember, "known non-member fails closed");
    }

    #[kani::proof]
    #[kani::unwind(8)]
    fn create_target_defects_bounded() {
        let parent = ResourceRef::Project(ProjectId::new(1));
        let other_parent = ResourceRef::Project(ProjectId::new(2));
        let parent_only = [parent];
        let other_parent_only = [other_parent];
        let both_parents = [parent, other_parent];
        let parent_subset = usize::from(kani::any::<u8>() & 3);
        let parents: &[ResourceRef] = match parent_subset {
            0 => &[],
            1 => &parent_only,
            2 => &other_parent_only,
            _ => &both_parents,
        };

        let creates = ResourceKind::Source;
        let other_kind = ResourceKind::Clip;
        let source_only = [creates];
        let clip_only = [other_kind];
        let both_kinds = [creates, other_kind];
        let kind_subset = usize::from(kani::any::<u8>() & 3);
        let kinds: &[ResourceKind] = match kind_subset {
            0 => &[],
            1 => &source_only,
            2 => &clip_only,
            _ => &both_kinds,
        };

        let has_create_within = kani::any::<bool>();
        let parent_known = kani::any::<bool>();
        let any_parent = kani::any::<bool>();
        let parent_member = parent_subset & 1 != 0;
        let kind_member = kind_subset & 1 != 0;
        let parent_allowed_expected = any_parent || parent_member;

        let mut resolution_probed = false;
        let mut parent_probed = false;
        let mut kind_probed = false;
        let mut placement_probed = false;
        let actual = create_axis_denial(
            has_create_within,
            || {
                resolution_probed = true;
                parent_known
            },
            || {
                parent_probed = true;
                any_parent || exact_resource_membership(parents.iter(), &parent)
            },
            || {
                kind_probed = true;
                resource_kind_membership(kinds.iter(), &creates)
            },
            false,
            || {
                placement_probed = true;
                true
            },
        );

        let expected = if !has_create_within {
            Some(CreateAxisDenial::MissingCreateWithin)
        } else if !parent_known {
            Some(CreateAxisDenial::ParentUnresolved)
        } else if !parent_allowed_expected {
            Some(CreateAxisDenial::ParentNotPermitted)
        } else if !kind_member {
            Some(CreateAxisDenial::KindNotPermitted)
        } else {
            None
        };
        assert_eq!(actual, expected);
        assert_eq!(resolution_probed, has_create_within);
        assert_eq!(parent_probed, has_create_within && parent_known);
        assert_eq!(
            kind_probed,
            has_create_within && parent_known && parent_allowed_expected
        );
        assert!(!placement_probed);

        kani::cover!(actual.is_none(), "create admitted");
        kani::cover!(
            actual == Some(CreateAxisDenial::MissingCreateWithin),
            "missing create axis refuses"
        );
        kani::cover!(
            actual == Some(CreateAxisDenial::ParentUnresolved),
            "unresolved parent refuses"
        );
        kani::cover!(
            actual == Some(CreateAxisDenial::ParentNotPermitted),
            "unpermitted parent refuses"
        );
        kani::cover!(
            actual == Some(CreateAxisDenial::KindNotPermitted),
            "unpermitted kind refuses"
        );
        kani::cover!(
            actual == Some(CreateAxisDenial::MissingCreateWithin) && !parent_known,
            "missing create axis precedes resolution"
        );
        kani::cover!(
            actual == Some(CreateAxisDenial::ParentUnresolved) && !kind_member,
            "parent resolution precedes kind"
        );
        kani::cover!(
            actual == Some(CreateAxisDenial::ParentNotPermitted) && !kind_member,
            "parent constraint precedes kind"
        );
    }

    struct ResourceRows<'a> {
        reads: &'a [ResourceRef],
        writes: &'a [ResourceRef],
        deletes: &'a [ResourceRef],
        covered: &'a [ResourceRef],
    }

    fn scoped_truth_row(
        unsupported: bool,
        resources: ResourceRows<'_>,
        create_granted: Option<bool>,
        disclosure: Option<bool>,
        external_transfers: u32,
        provider_transfer_allowed: bool,
    ) -> (Option<ScopedEffectsDenial>, usize, usize, usize) {
        let create = synvelis_gateway::grant::CreateEffect {
            parent: resources.reads[0],
            creates: ResourceKind::Source,
            range: None,
        };
        let creates: &[synvelis_gateway::grant::CreateEffect] = if create_granted.is_some() {
            std::slice::from_ref(&create)
        } else {
            &[]
        };
        let disclosure_classes = [DataAccessClass::MetadataRead];
        let disclosures: &[DataAccessClass] = if disclosure.is_some() {
            &disclosure_classes
        } else {
            &[]
        };
        let mut cover_calls = 0_usize;
        let mut create_calls = 0_usize;
        let mut class_calls = 0_usize;
        let denial = scoped_effects_denial(
            &ScopedEffectsInput {
                unsupported,
                reads: resources.reads,
                writes: resources.writes,
                deletes: resources.deletes,
                creates,
                disclosures,
                external_transfers,
            },
            |resource| {
                cover_calls += 1;
                resources.covered.contains(resource)
            },
            |_create| {
                create_calls += 1;
                matches!(create_granted, Some(true))
            },
            |class| {
                class_calls += 1;
                let _ = class;
                matches!(disclosure, Some(true))
            },
            provider_transfer_allowed,
        );
        (denial, cover_calls, create_calls, class_calls)
    }

    #[kani::proof]
    #[kani::unwind(8)]
    fn scoped_effects_denial_bounded() {
        use ScopedEffectsDenial as Denial;
        let member = ResourceRef::Source(SourceId::new(1));
        let other = ResourceRef::Source(SourceId::new(2));
        let both = [member, other];
        let positive = scoped_truth_row(
            false,
            ResourceRows {
                reads: &[member],
                writes: &[other],
                deletes: &[],
                covered: &both,
            },
            Some(true),
            Some(true),
            1,
            true,
        );
        assert_eq!(positive, (None, 2, 1, 1));

        let unsupported = scoped_truth_row(
            true,
            ResourceRows {
                reads: &[other],
                writes: &[],
                deletes: &[],
                covered: &[],
            },
            Some(false),
            Some(false),
            1,
            false,
        );
        assert_eq!(unsupported, (Some(Denial::Unverifiable), 0, 0, 0));

        let bad_read = scoped_truth_row(
            false,
            ResourceRows {
                reads: &[other],
                writes: &[],
                deletes: &[],
                covered: &[member],
            },
            Some(false),
            Some(false),
            0,
            false,
        );
        assert_eq!(bad_read, (Some(Denial::OutsideScope), 1, 0, 0));

        let bad_write = scoped_truth_row(
            false,
            ResourceRows {
                reads: &[member],
                writes: &[other],
                deletes: &[],
                covered: &[member],
            },
            None,
            None,
            0,
            false,
        );
        assert_eq!(bad_write, (Some(Denial::OutsideScope), 2, 0, 0));

        let bad_delete = scoped_truth_row(
            false,
            ResourceRows {
                reads: &[member],
                writes: &[],
                deletes: &[other],
                covered: &[member],
            },
            None,
            None,
            0,
            false,
        );
        assert_eq!(bad_delete, (Some(Denial::OutsideScope), 2, 0, 0));

        let bad_create = scoped_truth_row(
            false,
            ResourceRows {
                reads: &[member],
                writes: &[],
                deletes: &[],
                covered: &[member],
            },
            Some(false),
            Some(false),
            0,
            false,
        );
        assert_eq!(bad_create, (Some(Denial::OutsideCreate), 1, 1, 0));

        let bad_disclosure = scoped_truth_row(
            false,
            ResourceRows {
                reads: &[member],
                writes: &[],
                deletes: &[],
                covered: &[member],
            },
            None,
            Some(false),
            1,
            true,
        );
        assert_eq!(bad_disclosure, (Some(Denial::DataAccess), 1, 0, 1));

        let bad_transfer = scoped_truth_row(
            false,
            ResourceRows {
                reads: &[member],
                writes: &[],
                deletes: &[],
                covered: &[member],
            },
            None,
            Some(true),
            1,
            false,
        );
        assert_eq!(bad_transfer, (Some(Denial::DataAccess), 1, 0, 1));

        let zero_transfer = scoped_truth_row(
            false,
            ResourceRows {
                reads: &[member],
                writes: &[],
                deletes: &[],
                covered: &[member],
            },
            None,
            Some(true),
            0,
            false,
        );
        assert_eq!(zero_transfer, (None, 1, 0, 1));

        kani::cover!(positive.0.is_none(), "covered effects reach success");
        kani::cover!(
            unsupported.0 == Some(Denial::Unverifiable),
            "unsupported dominates"
        );
        kani::cover!(
            bad_write.0 == Some(Denial::OutsideScope),
            "uncovered write refuses"
        );
        kani::cover!(
            bad_transfer.0 == Some(Denial::DataAccess),
            "provider transfer refuses"
        );
    }

    #[kani::proof]
    #[kani::unwind(12)]
    fn descriptor_gate_bounded() {
        use DescriptorGate as Gate;
        let fixture = kani::any::<u8>() & 7;
        let kind = if fixture & 4 == 0 {
            PrincipalKind::Agent
        } else {
            PrincipalKind::Human
        };
        let requested = cap_ref("c", 0);
        let descriptor = cap_ref(
            if fixture & 1 == 0 { "c" } else { "d" },
            u32::from((fixture >> 1) & 1),
        );
        let expected = [
            Gate::CheckAgentBinding,
            Gate::Mismatch,
            Gate::Mismatch,
            Gate::Mismatch,
            Gate::ManualPermit,
            Gate::Mismatch,
            Gate::Mismatch,
            Gate::Mismatch,
        ][usize::from(fixture)];
        let actual = descriptor_gate(kind, &requested, &descriptor.id, descriptor.version);
        assert_eq!(actual, expected);
        kani::cover!(actual == Gate::CheckAgentBinding, "agent binding reached");
        kani::cover!(actual == Gate::ManualPermit, "human permitted");
        kani::cover!(
            kind == PrincipalKind::Human && actual == Gate::Mismatch,
            "human descriptor mismatch"
        );
        kani::cover!(
            kind == PrincipalKind::Agent && actual == Gate::Mismatch,
            "agent descriptor mismatch"
        );
    }

    fn permission_sets() -> [PermissionSet; 4] {
        use PermissionKind as P;
        [
            PermissionSet::new(),
            PermissionSet::of([P::ReadContext]),
            PermissionSet::of([P::ControlTransport]),
            PermissionSet::of([P::ReadContext, P::ControlTransport]),
        ]
    }

    fn data_access_sets() -> [DataAccessSet; 4] {
        use DataAccessClass as D;
        [
            DataAccessSet::new(),
            DataAccessSet::of([D::MetadataRead]),
            DataAccessSet::of([D::DerivedDataRead]),
            DataAccessSet::of([D::MetadataRead, D::DerivedDataRead]),
        ]
    }

    fn check_subset_table<T>(granted: &[T; 4], required: &[T; 4], allows: impl Fn(&T, &T) -> bool) {
        // Enumerate the full product without selecting a BTreeSet allocation symbolically.
        let mut admitted = false;
        let mut refused = false;
        for (have, granted) in granted.iter().enumerate() {
            for (need, required) in required.iter().enumerate() {
                let actual = allows(granted, required);
                assert_eq!(actual, need & !have == 0);
                admitted |= actual && need != 0;
                refused |= !actual;
            }
        }
        kani::cover!(admitted, "nonempty required set admitted");
        kani::cover!(refused, "missing member refused");
    }

    #[kani::proof]
    #[kani::unwind(6)]
    fn grant_capability_set_bounded() {
        let exact = cap_ref("c", 0);
        let other_version = cap_ref("c", 1);
        let required = cap_ref("c", 0);
        let empty: [&CapabilityRef; 0] = [];

        let missing = capability_ref_membership(empty, &required);
        let exact_only = capability_ref_membership([&exact], &required);
        let other_only = capability_ref_membership([&other_version], &required);
        let both = capability_ref_membership([&exact, &other_version], &required);

        assert!(!missing);
        assert!(exact_only);
        assert!(!other_only);
        assert!(both);
        kani::cover!(exact_only && both, "required capability admitted");
        kani::cover!(
            !missing && !other_only,
            "same ID at different version refused"
        );
    }

    #[kani::proof]
    #[kani::unwind(6)]
    fn grant_permission_set_bounded() {
        check_subset_table(
            &permission_sets(),
            &permission_sets(),
            grant_allows_permissions,
        );
    }

    #[kani::proof]
    #[kani::unwind(6)]
    fn grant_data_access_set_bounded() {
        check_subset_table(
            &data_access_sets(),
            &data_access_sets(),
            grant_allows_data_access,
        );
    }

    #[kani::proof]
    #[kani::unwind(40)] // Includes memcmp for the longest denial reason.
    fn grant_dimension_order_bounded() {
        let revoked = kani::any::<bool>();
        let expiry = usize::from(kani::any::<u8>() & 3);
        let epoch = usize::from(kani::any::<u8>() & 3);
        let capability = kani::any::<bool>();
        let permissions = kani::any::<bool>();
        let data_access = kani::any::<bool>();

        let boundaries = [None, Some(0), Some(1), Some(2)];
        let mut read_epoch = false;
        let mut checked_capability = false;
        let mut checked_permissions = false;
        let mut checked_data_access = false;
        let actual = first_grant_dimension_denial(
            &Validity {
                revoked,
                expires_at: boundaries[expiry].map(PolicyInstant::new),
            },
            PolicyInstant::new(1),
            boundaries[epoch].map(PolicyEpoch),
            || {
                read_epoch = true;
                PolicyEpoch(1)
            },
            || {
                checked_capability = true;
                capability
            },
            || {
                checked_permissions = true;
                permissions
            },
            || {
                checked_data_access = true;
                data_access
            },
        )
        .map(|denial| denial.reason());

        let first = [
            revoked,
            expiry == 1,
            epoch == 1,
            !capability,
            !permissions,
            !data_access,
        ]
        .into_iter()
        .position(|present| present);
        assert_eq!(actual, first.map(|index| GRANT_DIMENSION_REASONS[index]));
        assert_eq!(read_epoch, !revoked && expiry != 1 && epoch != 0);
        let reached = first.unwrap_or(GRANT_DIMENSION_REASONS.len());
        assert_eq!(checked_capability, reached >= 3);
        assert_eq!(checked_permissions, reached >= 4);
        assert_eq!(checked_data_access, reached >= 5);
        kani::cover!(actual.is_none(), "all dimensions admit");
        kani::cover!(
            actual.is_none() && expiry == 2 && epoch == 2,
            "both ceilings inclusive"
        );
        kani::cover!(
            actual == Some("grant revoked") && expiry == 1,
            "overlapping defects"
        );
        kani::cover!(actual == Some("grant expired"), "expiry wins");
        kani::cover!(actual == Some("policy version superseded"), "epoch wins");
        kani::cover!(
            actual == Some("capability outside grant"),
            "capability wins"
        );
        kani::cover!(
            actual == Some("required permissions outside grant"),
            "permissions win"
        );
        kani::cover!(
            actual == Some("data access outside grant"),
            "data access wins"
        );
    }

    #[kani::proof]
    #[kani::unwind(80)] // Includes memcmp for the suggest-mode denial reason.
    fn stage_consumption_request_bounded() {
        let grant = GrantRef::new("grant").expect("literal ref");
        let stages = [
            AuthorizationStage::DiscoverCapability,
            AuthorizationStage::ReadContext,
            AuthorizationStage::PrepareProposal,
            AuthorizationStage::RequestApply,
            AuthorizationStage::Commit,
            AuthorizationStage::StartRuntimeOperation,
            AuthorizationStage::StartAsyncOperation,
            AuthorizationStage::ReadOperationResult,
        ];
        let approvals = [
            ApprovalPolicy::Suggest,
            ApprovalPolicy::ApproveToApply,
            ApprovalPolicy::DelegatedApply,
        ];
        let mut saw_consumption = false;
        let mut saw_noncommit_permit = false;
        let mut saw_exhausted_preflight_deny = false;
        let mut saw_approval_required = false;

        for stage in stages {
            for approval in approvals {
                for preflight_exhausted in [false, true] {
                    let action = stage_gate_action(stage, approval, preflight_exhausted, &grant);
                    let expected = match stage {
                        AuthorizationStage::RequestApply => match approval {
                            ApprovalPolicy::Suggest => StageGateAction::Deny(
                                "apply is not permitted under a suggest-mode grant",
                            ),
                            ApprovalPolicy::ApproveToApply => StageGateAction::ApprovalRequired,
                            ApprovalPolicy::DelegatedApply => {
                                if preflight_exhausted {
                                    StageGateAction::Deny("apply budget exhausted")
                                } else {
                                    StageGateAction::PermitForStage
                                }
                            }
                        },
                        AuthorizationStage::Commit => match approval {
                            ApprovalPolicy::Suggest => StageGateAction::Deny(
                                "apply is not permitted under a suggest-mode grant",
                            ),
                            ApprovalPolicy::ApproveToApply => StageGateAction::ApprovalRequired,
                            ApprovalPolicy::DelegatedApply => {
                                StageGateAction::ConsumeApplyUnit { grant: &grant }
                            }
                        },
                        AuthorizationStage::DiscoverCapability
                        | AuthorizationStage::ReadContext
                        | AuthorizationStage::PrepareProposal
                        | AuthorizationStage::StartRuntimeOperation
                        | AuthorizationStage::StartAsyncOperation
                        | AuthorizationStage::ReadOperationResult => {
                            StageGateAction::PermitForStage
                        }
                    };
                    assert_eq!(action, expected);
                    assert_eq!(
                        matches!(
                            action,
                            StageGateAction::ConsumeApplyUnit { grant: actual } if actual == &grant
                        ),
                        stage == AuthorizationStage::Commit
                            && approval == ApprovalPolicy::DelegatedApply
                    );
                    saw_consumption |= matches!(
                        action,
                        StageGateAction::ConsumeApplyUnit { grant: actual } if actual == &grant
                    );
                    saw_noncommit_permit |= stage != AuthorizationStage::Commit
                        && action == StageGateAction::PermitForStage;
                    saw_exhausted_preflight_deny |= stage == AuthorizationStage::RequestApply
                        && approval == ApprovalPolicy::DelegatedApply
                        && preflight_exhausted
                        && action == StageGateAction::Deny("apply budget exhausted");
                    saw_approval_required |= action == StageGateAction::ApprovalRequired;
                }
            }
        }
        kani::cover!(saw_consumption, "commit requests target-grant consumption");
        kani::cover!(saw_noncommit_permit, "non-commit permit does not consume");
        kani::cover!(
            saw_exhausted_preflight_deny,
            "exhausted preflight denies without consumption"
        );
        kani::cover!(saw_approval_required, "approval boundary reached");
    }

    #[kani::proof]
    #[kani::unwind(8)]
    fn apply_budget_state_machine_bounded() {
        let expiries = [None, Some(0), Some(1), Some(2)];
        let ceilings = [
            None,
            Some(PolicyEpoch(0)),
            Some(PolicyEpoch(1)),
            Some(PolicyEpoch(2)),
        ];
        let budgets = [
            None,
            Some(0),
            Some(1),
            Some(2),
            Some(3),
            Some(4),
            Some(5),
            Some(6),
        ];
        let revoked = kani::any::<bool>();
        let expires_at = expiries[usize::from(kani::any::<u8>() & 3)];
        let ceiling = ceilings[usize::from(kani::any::<u8>() & 3)];
        let budget = budgets[usize::from(kani::any::<u8>() & 7)];
        let consumed = u64::from(kani::any::<u8>() & 7);
        let validity = Validity {
            expires_at: expires_at.map(PolicyInstant::new),
            revoked,
        };
        let transition = apply_consumption_transition(
            &validity,
            ceiling,
            budget,
            consumed,
            PolicyInstant::new(1),
            PolicyEpoch(1),
        );
        let live =
            !revoked && expires_at.is_none_or(|at| PolicyInstant::new(1) <= PolicyInstant::new(at));
        let stale = ceiling.is_some_and(|at| PolicyEpoch(1) > at);
        let exhausted = budget.is_some_and(|limit| consumed >= limit);
        assert_eq!(transition.is_some(), live && !stale && !exhausted);
        if let Some(next) = transition {
            assert!(live && !stale && !exhausted);
            assert_eq!(next, consumed + 1);
            assert!(budget.is_none_or(|limit| next <= limit));
        }

        // Iterate the same production transition as a small sequential
        // machine: successful permits move the counter by one, finite
        // budgets saturate exactly, and `None` reaches the bounded end.
        for budget in [None, Some(0), Some(1), Some(2)] {
            let mut consumed = 0_u64;
            let mut permits = 0_u64;
            for _ in 0..4 {
                if let Some(next) = apply_consumption_transition(
                    &Validity::default(),
                    None,
                    budget,
                    consumed,
                    PolicyInstant::new(1),
                    PolicyEpoch(1),
                ) {
                    assert_eq!(next, consumed + 1);
                    consumed = next;
                    permits += 1;
                } else {
                    assert!(budget.is_some_and(|limit| consumed >= limit));
                    assert_eq!(consumed, permits);
                }
            }
            match budget {
                Some(limit) => assert_eq!(permits, limit),
                None => assert_eq!(permits, 4),
            }
        }

        kani::cover!(transition.is_some(), "successful consumption reached");
        kani::cover!(live && !stale && exhausted, "budget exhaustion rejects");
        kani::cover!(!live, "dead validity rejects");
        kani::cover!(live && stale, "superseded epoch rejects");
    }
}
