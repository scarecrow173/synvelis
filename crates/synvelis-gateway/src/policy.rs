//! [`GrantPolicy`] — the GW-02 policy evaluator (GTC-003, AHG-006..010).
//!
//! Wired into [`Gateway::with_evaluator`][crate::Gateway::with_evaluator],
//! this evaluator decides each [`AuthorizationStage`] from the trusted
//! caller, the authorized task, the resolved grant, and the policy
//! store's current state — never from wire self-declarations.
//!
//! # Authority model (AHG-007)
//!
//! - **Manual authority**: [`PrincipalKind::Human`]. A human principal
//!   can only be attested by a trusted adapter (the [`AdapterSeal`]
//!   boundary — wire self-declaration cannot produce one, GT-002).
//!   Manual DAW operation does not depend on agent grants, so human
//!   callers are permitted at every stage.
//! - **Agent authority**: [`PrincipalKind::Agent`] requires *both* an
//!   authorized task (activation) *and* a matching execution grant.
//!   Grant permission and AI-start permission are independent
//!   contracts; a delegated-apply grant is not proactive-activation
//!   authority.
//!
//! # Stage separation (GTC-003)
//!
//! - **Preflight** — every stage evaluates target coverage, capability,
//!   permission, and data-access against the grant. A `PermitForStage`
//!   at an early stage is not a commit token.
//! - **Effect-aware** — [`evaluate_effects`][GrantPolicy::evaluate_effects]
//!   takes the Synvelis-derived [`ScopedEffects`] (GW-04's output view)
//!   and re-checks every actually-affected resource/class.
//! - **Commit-time** — [`evaluate_commit`][GrantPolicy::evaluate_commit]
//!   re-runs the full evaluation against *current* store state for
//!   GW-06's commit fence. A revoke confirmed before that read is seen
//!   and denies; one confirmed after does not undo the commit (ACG-003).
//!   The delegated-apply budget binds here: one unit per commit
//!   authorization, spent atomically with the fence read — preflight
//!   evaluations never spend.
//!
//! # Deny reasons and existence
//!
//! Before a grant is proven bound to the calling principal+project,
//! every failure shares one reason — `no applicable authorization` —
//! so probing cannot learn whether a grant, task, or resource exists.
//! Once the binding is proven, reasons name the policy dimension
//! (expired, revoked, scope, data access) without naming resources.

use std::collections::{BTreeSet, VecDeque};
use std::sync::Arc;

use serde_json::Value;
use synvelis_project::ProjectId;

use crate::authorization::{AuthorizationDecision, AuthorizationStage, PolicyEvaluator};
use crate::capability::{
    CapabilityDescriptor, CapabilityId, CapabilityRef, CapabilityVersion, DataAccessClass,
    DataAccessSet, EffectKind, PermissionSet,
};
use crate::clock::{PolicyClock, PolicyInstant};
use crate::grant::{
    ApprovalPolicy, CreateEffect, CreateWithin, Grant, GrantBinding, MoveArgs, OwnerConstraint,
    PolicyEpoch, ResourceAttributes, ResourceFacts, ResourceOracle, ResourceScope, ScopedEffects,
    Validity,
};
use crate::id::{AdapterId, GrantRef, TaskRef};
use crate::request::{
    OperationRequest, OperationTarget, Principal, PrincipalKind, ResourceKind, ResourceRef,
    TimeDomain, TypedRange,
};
use crate::store::{Activation, GrantRecord, PolicyStore};

/// Uniform pre-binding deny reason — no task/grant/resource existence
/// is disclosed before ownership is proven.
/// Crate-visible: the GW-04 prepare authorizer emits this same reason.
pub(crate) const NO_AUTH: &str = "no applicable authorization";

/// Deny reason when a resource fails scope coverage — deliberately
/// shared between "does not exist", "exists but outside scope", and
/// "unresolvable" so the verdict leaks no existence information.
/// Crate-visible: the GW-03 context engine's explicit-selector verdict
/// emits this same reason (one string, no drift between copies).
pub(crate) const OUTSIDE_SCOPE: &str = "target outside grant scope";

/// Deny reason when a create exceeds `create_within`.
/// Crate-visible: the GW-04 prepare authorizer emits this same reason.
pub(crate) const OUTSIDE_CREATE: &str = "creation outside grant constraints";

#[doc(hidden)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DescriptorGate {
    Mismatch,
    ManualPermit,
    CheckAgentBinding,
}

#[doc(hidden)]
#[must_use]
pub fn descriptor_gate(
    caller: PrincipalKind,
    requested: &CapabilityRef,
    id: &CapabilityId,
    version: CapabilityVersion,
) -> DescriptorGate {
    if *id != requested.id || version != requested.version {
        DescriptorGate::Mismatch
    } else if caller == PrincipalKind::Human {
        // Unsupported effects constrain delegated authority, not the manual verifier.
        DescriptorGate::ManualPermit
    } else {
        DescriptorGate::CheckAgentBinding
    }
}

#[doc(hidden)]
#[must_use]
pub fn authority_matches(
    requested: (&Principal, ProjectId),
    recorded: (&Principal, ProjectId),
) -> bool {
    requested == recorded
}

#[doc(hidden)]
#[must_use]
pub fn activation_matches(
    requested: (&Principal, ProjectId),
    recorded: (&Principal, ProjectId),
    validity: &Validity,
    now: PolicyInstant,
) -> bool {
    authority_matches(requested, recorded) && validity.live(now)
}

#[doc(hidden)]
#[must_use]
pub fn grant_binding_matches(
    requested: (&Principal, ProjectId),
    recorded: (&Principal, ProjectId),
    task_ref: &TaskRef,
    adapter_id: AdapterId,
    binding: &GrantBinding,
) -> bool {
    authority_matches(requested, recorded)
        && match binding {
            GrantBinding::Task { task } => task_ref == task,
            GrantBinding::Session { adapter } => *adapter == adapter_id,
            GrantBinding::PersistentProject => true,
        }
}

#[doc(hidden)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GrantDimensionDenial {
    Revoked,
    Expired,
    Superseded,
    Capability,
    Permissions,
    DataAccess,
}

impl GrantDimensionDenial {
    #[doc(hidden)]
    #[must_use]
    pub const fn reason(self) -> &'static str {
        match self {
            Self::Revoked => "grant revoked",
            Self::Expired => "grant expired",
            Self::Superseded => "policy version superseded",
            Self::Capability => "capability outside grant",
            Self::Permissions => "required permissions outside grant",
            Self::DataAccess => "data access outside grant",
        }
    }
}

#[doc(hidden)]
pub fn grant_dimension_denial(
    grant: &Grant,
    now: PolicyInstant,
    current_epoch: impl FnOnce() -> PolicyEpoch,
    capability: &CapabilityRef,
    required_permissions: &PermissionSet,
    data_access: &DataAccessSet,
) -> Option<GrantDimensionDenial> {
    first_grant_dimension_denial(
        &grant.validity,
        now,
        grant.epoch_ceiling,
        current_epoch,
        || grant_allows_capability(&grant.capabilities, capability),
        || grant_allows_permissions(&grant.permissions, required_permissions),
        || grant_allows_data_access(&grant.data_access, data_access),
    )
}

#[doc(hidden)]
#[must_use]
pub fn capability_ref_membership<'a>(
    granted: impl IntoIterator<Item = &'a CapabilityRef>,
    required: &CapabilityRef,
) -> bool {
    granted.into_iter().any(|candidate| candidate == required)
}

#[doc(hidden)]
#[must_use]
pub fn grant_allows_capability(
    granted: &BTreeSet<CapabilityRef>,
    required: &CapabilityRef,
) -> bool {
    capability_ref_membership(granted.iter(), required)
}

#[doc(hidden)]
#[must_use]
pub fn grant_allows_permissions(granted: &PermissionSet, required: &PermissionSet) -> bool {
    required.is_subset_of(granted)
}

#[doc(hidden)]
#[must_use]
pub fn grant_allows_data_access(granted: &DataAccessSet, required: &DataAccessSet) -> bool {
    required.is_subset_of(granted)
}

/// Exact resource membership over a typed iterator projection. The
/// production `BTreeSet` shell feeds its iterator here; the proof of
/// this function covers only the finite projection, never the tree's
/// construction, node search, or iterator completion.
#[doc(hidden)]
#[must_use]
pub fn exact_resource_membership<'a>(
    resources: impl IntoIterator<Item = &'a ResourceRef>,
    resource: &ResourceRef,
) -> bool {
    resources.into_iter().any(|candidate| candidate == resource)
}

/// Exact resource membership in the production scope container.
#[doc(hidden)]
#[must_use]
pub fn exact_scope_membership(resources: &BTreeSet<ResourceRef>, resource: &ResourceRef) -> bool {
    exact_resource_membership(resources.iter(), resource)
}

/// Fail-closed coverage of one resource fact once Exact membership
/// has been decided. This tiny composition is separated so bounded
/// proof can enumerate Known/Unresolved × membership without asking
/// the solver to reason about the production `BTreeSet` container.
#[doc(hidden)]
#[must_use]
pub fn exact_fact_coverage(known: bool, member: bool) -> Option<()> {
    if known && member { Some(()) } else { None }
}

/// Fail-closed Exact-scope coverage for one resource fact. Both an
/// unresolved resource and a known non-member are non-coverage; the
/// caller intentionally cannot distinguish them.
#[doc(hidden)]
#[must_use]
pub fn exact_resource_coverage(
    facts: &ResourceFacts,
    resources: &BTreeSet<ResourceRef>,
    resource: &ResourceRef,
) -> Option<()> {
    exact_fact_coverage(
        matches!(facts, ResourceFacts::Known(_)),
        exact_scope_membership(resources, resource),
    )
}

/// Resource-kind membership over a typed iterator projection. The
/// production `BTreeSet` shell feeds its iterator here; bounded proof
/// covers only the finite projection, never the tree's construction,
/// node search, or iterator completion.
#[doc(hidden)]
#[must_use]
pub fn resource_kind_membership<'a>(
    kinds: impl IntoIterator<Item = &'a ResourceKind>,
    kind: &ResourceKind,
) -> bool {
    kinds.into_iter().any(|candidate| candidate == kind)
}

/// The first defect selected by create-axis evaluation. Every variant
/// maps to the same public reason so resource existence and constraint
/// details are not disclosed; the typed variant exists so the bounded
/// proof can check fail-closed ordering without weakening that public
/// contract.
#[doc(hidden)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CreateAxisDenial {
    /// The grant carries no create axis.
    MissingCreateWithin,
    /// The parent could not be resolved by the resource oracle.
    ParentUnresolved,
    /// The resolved parent is outside `create_within.parents`.
    ParentNotPermitted,
    /// The created kind is outside `create_within.kinds`.
    KindNotPermitted,
    /// The placement is absent, malformed, or outside its bound.
    PlacementNotPermitted,
}

impl CreateAxisDenial {
    /// The public deny reason for every create-axis defect.
    #[doc(hidden)]
    #[must_use]
    pub const fn reason(self) -> &'static str {
        OUTSIDE_CREATE
    }
}

/// Ordered fail-closed create-axis evaluation. The dimension closures
/// are invoked lazily, so a missing create axis does not probe the
/// oracle, and an earlier defect does not evaluate later dimensions.
/// `placement_required` is separate from its verdict so the no-placement
/// boundary can be represented without inventing a successful range.
#[doc(hidden)]
#[must_use]
pub fn create_axis_denial(
    has_create_within: bool,
    parent_known: impl FnOnce() -> bool,
    parent_allowed: impl FnOnce() -> bool,
    kind_allowed: impl FnOnce() -> bool,
    placement_required: bool,
    placement_allowed: impl FnOnce() -> bool,
) -> Option<CreateAxisDenial> {
    if !has_create_within {
        return Some(CreateAxisDenial::MissingCreateWithin);
    }
    if !parent_known() {
        return Some(CreateAxisDenial::ParentUnresolved);
    }
    if !parent_allowed() {
        return Some(CreateAxisDenial::ParentNotPermitted);
    }
    if !kind_allowed() {
        return Some(CreateAxisDenial::KindNotPermitted);
    }
    if placement_required && !placement_allowed() {
        return Some(CreateAxisDenial::PlacementNotPermitted);
    }
    None
}

/// The denial selected by effect-aware scope evaluation.
#[doc(hidden)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScopedEffectsDenial {
    /// An effect could not be classified or verified.
    Unverifiable,
    /// A read, write, or delete is unresolved or outside the grant scope.
    OutsideScope,
    /// A create violates the grant's create axis.
    OutsideCreate,
    /// A disclosure class or provider transfer is outside data access.
    DataAccess,
}

impl ScopedEffectsDenial {
    /// The public deny reason for this denial.
    #[doc(hidden)]
    #[must_use]
    pub const fn reason(self) -> &'static str {
        match self {
            Self::Unverifiable => "unverifiable effects",
            Self::OutsideScope => OUTSIDE_SCOPE,
            Self::OutsideCreate => OUTSIDE_CREATE,
            Self::DataAccess => "data access outside grant",
        }
    }
}

/// The finite input view evaluated by [`scoped_effects_denial`].
/// Slices keep the proof boundary typed and finite while production
/// passes the `ScopedEffects` vectors verbatim.
#[doc(hidden)]
#[derive(Clone, Copy, Debug)]
pub struct ScopedEffectsInput<'a> {
    /// Whether any effect was unclassifiable or unsupported.
    pub unsupported: bool,
    /// Resources structurally read.
    pub reads: &'a [ResourceRef],
    /// Resources written.
    pub writes: &'a [ResourceRef],
    /// Resources deleted.
    pub deletes: &'a [ResourceRef],
    /// Creation effects.
    pub creates: &'a [CreateEffect],
    /// Disclosed data-access classes.
    pub disclosures: &'a [DataAccessClass],
    /// Number of external provider transfers.
    pub external_transfers: u32,
}

/// Ordered fail-closed evaluation of a scoped effect set. Resource
/// effects are judged before creates, disclosure classes, and provider
/// transfers; unsupported effects dominate every other defect. The
/// coverage and create closures are invoked lazily, so evaluation stops
/// at the first defect and does not probe later resources.
#[doc(hidden)]
#[must_use]
pub fn scoped_effects_denial(
    input: &ScopedEffectsInput<'_>,
    mut covers: impl FnMut(&ResourceRef) -> bool,
    mut create_allowed: impl FnMut(&CreateEffect) -> bool,
    mut allows_data_access: impl FnMut(DataAccessClass) -> bool,
    provider_transfer_allowed: bool,
) -> Option<ScopedEffectsDenial> {
    if input.unsupported {
        return Some(ScopedEffectsDenial::Unverifiable);
    }
    for resource in input.reads.iter().chain(input.writes).chain(input.deletes) {
        if !covers(resource) {
            return Some(ScopedEffectsDenial::OutsideScope);
        }
    }
    for create in input.creates {
        if !create_allowed(create) {
            return Some(ScopedEffectsDenial::OutsideCreate);
        }
    }
    for class in input.disclosures {
        if !allows_data_access(*class) {
            return Some(ScopedEffectsDenial::DataAccess);
        }
    }
    if input.external_transfers > 0 && !provider_transfer_allowed {
        return Some(ScopedEffectsDenial::DataAccess);
    }
    None
}

#[doc(hidden)]
pub fn first_grant_dimension_denial(
    validity: &Validity,
    now: PolicyInstant,
    epoch_ceiling: Option<PolicyEpoch>,
    current_epoch: impl FnOnce() -> PolicyEpoch,
    allows_capability: impl FnOnce() -> bool,
    allows_permissions: impl FnOnce() -> bool,
    allows_data_access: impl FnOnce() -> bool,
) -> Option<GrantDimensionDenial> {
    use GrantDimensionDenial as Denial;

    if validity.revoked {
        Some(Denial::Revoked)
    } else if validity.expires_at.is_some_and(|at| now > at) {
        Some(Denial::Expired)
    } else if epoch_ceiling.is_some_and(|ceiling| current_epoch() > ceiling) {
        Some(Denial::Superseded)
    } else if !allows_capability() {
        Some(Denial::Capability)
    } else if !allows_permissions() {
        Some(Denial::Permissions)
    } else if !allows_data_access() {
        Some(Denial::DataAccess)
    } else {
        None
    }
}

/// The action a stage gate may take after all earlier authorization
/// dimensions passed. `ConsumeApplyUnit` is the only action that may
/// request an atomic delegated-apply budget spend.
#[doc(hidden)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StageGateAction<'a> {
    /// The stage/policy combination denies without consumption.
    Deny(&'static str),
    /// The stage requires a separate approval receipt.
    ApprovalRequired,
    /// The stage permits without consumption.
    PermitForStage,
    /// The commit authorization must atomically consume one unit from
    /// this grant before it may permit.
    ConsumeApplyUnit {
        /// The grant whose current store record must be revalidated.
        grant: &'a GrantRef,
    },
}

/// The pure stage/approval boundary for delegated-apply consumption.
/// Only `DelegatedApply` at `Commit` produces a consumption request;
/// every non-Commit stage, approval-mode gate, and preflight denial is
/// consumption-free. `preflight_budget_exhausted` is the already-read
/// record's snapshot fact and is relevant only to `RequestApply`.
#[doc(hidden)]
#[must_use]
pub fn stage_gate_action(
    stage: AuthorizationStage,
    approval_policy: ApprovalPolicy,
    preflight_budget_exhausted: bool,
    grant: &GrantRef,
) -> StageGateAction<'_> {
    use StageGateAction as Action;

    match stage {
        AuthorizationStage::RequestApply => match approval_policy {
            ApprovalPolicy::Suggest => {
                Action::Deny("apply is not permitted under a suggest-mode grant")
            }
            ApprovalPolicy::ApproveToApply => Action::ApprovalRequired,
            ApprovalPolicy::DelegatedApply => {
                if preflight_budget_exhausted {
                    Action::Deny("apply budget exhausted")
                } else {
                    Action::PermitForStage
                }
            }
        },
        AuthorizationStage::Commit => match approval_policy {
            ApprovalPolicy::Suggest => {
                Action::Deny("apply is not permitted under a suggest-mode grant")
            }
            ApprovalPolicy::ApproveToApply => Action::ApprovalRequired,
            ApprovalPolicy::DelegatedApply => Action::ConsumeApplyUnit { grant },
        },
        AuthorizationStage::DiscoverCapability
        | AuthorizationStage::ReadContext
        | AuthorizationStage::PrepareProposal
        | AuthorizationStage::StartRuntimeOperation
        | AuthorizationStage::StartAsyncOperation
        | AuthorizationStage::ReadOperationResult => Action::PermitForStage,
    }
}

/// The failure reason selected after an atomic consumption request
/// rejects. The order names fresher authorization-loss dimensions
/// before the budget fallback.
#[doc(hidden)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpendFailureReason {
    /// The grant was revoked.
    Revoked,
    /// The grant expired.
    Expired,
    /// The grant's policy epoch ceiling was superseded.
    Superseded,
    /// No fresher dimension was observed, so the spend is treated as budget exhaustion.
    BudgetExhausted,
}

impl SpendFailureReason {
    #[doc(hidden)]
    #[must_use]
    pub const fn reason(self) -> &'static str {
        match self {
            Self::Revoked => "grant revoked",
            Self::Expired => "grant expired",
            Self::Superseded => "policy version superseded",
            Self::BudgetExhausted => "apply budget exhausted",
        }
    }
}

/// Selects the commit-spend failure reason from a fresh record read.
/// `current_epoch` is lazy so the shell reads it only for a record that
/// actually has an epoch ceiling.
#[doc(hidden)]
pub fn spend_failure_denial(
    fresh: Option<&GrantRecord>,
    now: PolicyInstant,
    current_epoch: impl FnOnce() -> PolicyEpoch,
) -> SpendFailureReason {
    use SpendFailureReason as Reason;

    match fresh {
        Some(record) if record.grant.validity.revoked => Reason::Revoked,
        Some(record) if record.grant.validity.expires_at.is_some_and(|at| now > at) => {
            Reason::Expired
        }
        Some(record)
            if record
                .grant
                .epoch_ceiling
                .is_some_and(|ceiling| current_epoch() > ceiling) =>
        {
            Reason::Superseded
        }
        _ => Reason::BudgetExhausted,
    }
}

/// Per-request count of distinct dynamically-covered members —
/// compared against [`DynamicScope::max_members`][crate::grant::DynamicScope].
/// Shared across the target and effects passes of one evaluation, and
/// deduplicated by resource: the cap spans the whole request, and a
/// member appearing on both axes is counted once.
/// Crate-visible: GW-04's after-state coverage pass shares the type.
#[derive(Default)]
pub(crate) struct ScopeCounters {
    dynamic_members: u32,
    counted: BTreeSet<ResourceRef>,
}

/// The GW-02 policy evaluator.
///
/// Composes the authority store, the resource oracle, and the policy
/// clock. All three are injected — the store is the mock
/// [`InMemoryPolicyStore`][crate::InMemoryPolicyStore] or a future
/// durable one (GW-06), the oracle is the host's resource view
/// (GW-03/04 project snapshots; a static oracle in tests), the clock
/// pins validity evaluation.
pub struct GrantPolicy {
    store: Arc<dyn PolicyStore>,
    clock: Arc<dyn PolicyClock>,
    oracle: Arc<dyn ResourceOracle>,
}

impl GrantPolicy {
    /// An evaluator over `store`, `clock`, and `oracle`.
    #[must_use]
    pub fn new(
        store: Arc<dyn PolicyStore>,
        clock: Arc<dyn PolicyClock>,
        oracle: Arc<dyn ResourceOracle>,
    ) -> Self {
        Self {
            store,
            clock,
            oracle,
        }
    }

    /// The policy store (for administrative issue/revoke calls).
    #[must_use]
    pub fn store(&self) -> &Arc<dyn PolicyStore> {
        &self.store
    }

    /// Commit-time revalidation for GW-06's authorized-commit fence
    /// (ACG-003 interface contract).
    ///
    /// This is the same evaluation as [`AuthorizationStage::Commit`],
    /// exposed as a named entry point so the fence calls the seam
    /// explicitly rather than re-deriving a stage. It performs a
    /// *fresh* store read — a preflight `PermitForStage` is never
    /// reused as commit authority. The caller must serialize this read
    /// with the project commit so a concurrent `revoke_grant` lands on
    /// exactly one side of the linearization point:
    ///
    /// - revoke confirmed **before** the fence read → `Deny`
    /// - commit authorized **before** the revoke is confirmed → the
    ///   commit stands (revocation is not auto-undo)
    ///
    /// Final cross-store atomicity (policy store ↔ project store) is
    /// owned and judged by GW-06 — this is the seam it calls inside
    /// the fence, not the fence itself.
    #[must_use]
    pub fn evaluate_commit(
        &self,
        req: &OperationRequest,
        capability: &CapabilityDescriptor,
    ) -> AuthorizationDecision {
        self.evaluate(req, AuthorizationStage::Commit, capability)
    }

    /// Effect-aware authorization (GTC-003 middle stage).
    ///
    /// Runs the full base chain, then checks the Synvelis-derived
    /// `effects` — every actually read/written/deleted resource against
    /// the grant's scope, every create against `create_within`, every
    /// disclosure class and provider transfer against `data_access`.
    /// Any effect the derivation could not classify
    /// (`effects.unsupported`) denies outright — unknown side effects
    /// are never auto-permitted, under any apply mode (SEC-14).
    ///
    /// `stage` selects the apply gate evaluated afterwards — callers
    /// should pass the stage the effects were derived for
    /// (`RequestApply`/`Commit`).
    #[must_use]
    pub fn evaluate_effects(
        &self,
        req: &OperationRequest,
        stage: AuthorizationStage,
        capability: &CapabilityDescriptor,
        effects: &ScopedEffects,
    ) -> AuthorizationDecision {
        self.evaluate_with(req, stage, capability, Some(effects))
    }

    /// The full evaluation, shared by every entry point.
    fn evaluate(
        &self,
        req: &OperationRequest,
        stage: AuthorizationStage,
        capability: &CapabilityDescriptor,
    ) -> AuthorizationDecision {
        self.evaluate_with(req, stage, capability, None)
    }

    fn evaluate_with(
        &self,
        req: &OperationRequest,
        stage: AuthorizationStage,
        capability: &CapabilityDescriptor,
        effects: Option<&ScopedEffects>,
    ) -> AuthorizationDecision {
        match descriptor_gate(
            req.caller().principal().kind(),
            req.capability(),
            &capability.id,
            capability.version,
        ) {
            DescriptorGate::Mismatch => {
                return AuthorizationDecision::Deny {
                    reason: "capability descriptor mismatch".to_owned(),
                };
            }
            DescriptorGate::ManualPermit => return AuthorizationDecision::PermitForStage,
            DescriptorGate::CheckAgentBinding => {}
        }
        let Some(record) = self.authorize_agent(req) else {
            return AuthorizationDecision::Deny {
                reason: NO_AUTH.to_owned(),
            };
        };
        if let Some(reason) = self.check_grant_dimensions(req, &record.grant, capability) {
            return AuthorizationDecision::Deny { reason };
        }
        // One counter set spans the whole request — target coverage
        // and derived effects draw from the same `max_members` budget.
        let mut counters = ScopeCounters::default();
        if let Some(reason) = self.check_target_scope(req, &record.grant, capability, &mut counters)
        {
            return AuthorizationDecision::Deny { reason };
        }
        if let Some(effects) = effects
            && let Some(reason) = self.check_effects(req, &record.grant, effects, &mut counters)
        {
            return AuthorizationDecision::Deny { reason };
        }
        self.stage_gate(stage, &record)
    }

    /// Resolves the authorized task and the bound grant for an agent
    /// caller. Every failure returns `None` — nothing about existence
    /// is disclosed before the grant is proven bound to this
    /// principal+project.
    ///
    /// Crate-internal: the GW-03 context authorizer reuses this same
    /// binding proof rather than re-deriving task/grant resolution
    /// (one authoritative chain).
    pub(crate) fn authorize_agent(&self, req: &OperationRequest) -> Option<GrantRecord> {
        let caller = req.caller();
        let now = self.clock.now();
        let requested = (caller.principal(), req.project());
        let task_ref = req.task()?;
        let task = self.store.task(task_ref)?;
        if !activation_matches(
            requested,
            (&task.principal, task.project),
            &task.validity,
            now,
        ) {
            return None;
        }
        if let Activation::Proactive { permit } = &task.activation {
            let permit = self.store.proactive_permit(permit)?;
            if !activation_matches(
                requested,
                (&permit.principal, permit.project),
                &permit.validity,
                now,
            ) {
                return None;
            }
        }
        let record = self.store.grant(req.grant()?)?;
        let grant = &record.grant;
        grant_binding_matches(
            requested,
            (&grant.principal, grant.project),
            task_ref,
            caller.adapter(),
            &grant.binding,
        )
        .then_some(record)
    }

    /// Grant dimensions evaluated after binding is proven — reasons
    /// may name the policy dimension but never a resource.
    fn check_grant_dimensions(
        &self,
        req: &OperationRequest,
        grant: &Grant,
        capability: &CapabilityDescriptor,
    ) -> Option<String> {
        grant_dimension_denial(
            grant,
            self.clock.now(),
            || self.store.policy_epoch(),
            req.capability(),
            &capability.required_permissions,
            &capability.data_access,
        )
        .map(|denial| denial.reason().to_owned())
    }

    /// The apply-mode gate — derived from the grant's approval policy,
    /// never from anything the agent declared (AHG-009). The pure
    /// boundary decides whether this stage may request consumption;
    /// only the store's observed atomic spend may produce a commit permit.
    fn stage_gate(&self, stage: AuthorizationStage, record: &GrantRecord) -> AuthorizationDecision {
        let preflight_budget_exhausted = record
            .grant
            .limits
            .apply_budget
            .is_some_and(|budget| record.consumed_applies >= budget);
        match stage_gate_action(
            stage,
            record.grant.approval_policy,
            preflight_budget_exhausted,
            &record.grant.id,
        ) {
            StageGateAction::Deny(reason) => AuthorizationDecision::Deny {
                reason: reason.to_owned(),
            },
            StageGateAction::ApprovalRequired => AuthorizationDecision::ApprovalRequired,
            StageGateAction::PermitForStage => AuthorizationDecision::PermitForStage,
            StageGateAction::ConsumeApplyUnit { grant } => {
                // The budget unit binds here: the commit authorization is
                // where an apply actually becomes authorized. Calling the
                // pure seam only made the request; the store's atomic
                // revalidation and counter transition decide the outcome.
                if self.store.try_consume_apply(grant, self.clock.now()) {
                    AuthorizationDecision::PermitForStage
                } else {
                    AuthorizationDecision::Deny {
                        reason: self.spend_failure_reason(grant),
                    }
                }
            }
        }
    }

    /// Why a commit-time apply spend failed — re-reads the record to
    /// name the actual dimension (a revoke or expiry landing between
    /// the decision read and the spend is reported precisely).
    fn spend_failure_reason(&self, id: &GrantRef) -> String {
        let now = self.clock.now();
        let fresh = self.store.grant(id);
        spend_failure_denial(fresh.as_ref(), now, || self.store.policy_epoch())
            .reason()
            .to_owned()
    }

    /// Target-level scope evaluation (preflight). Returns a deny
    /// reason on failure.
    fn check_target_scope(
        &self,
        req: &OperationRequest,
        grant: &Grant,
        capability: &CapabilityDescriptor,
        counters: &mut ScopeCounters,
    ) -> Option<String> {
        match req.target() {
            OperationTarget::None => None,
            OperationTarget::Create { parent, creates } => {
                let placed = grant
                    .create_within
                    .as_ref()
                    .and_then(|within| within.placement.as_ref())
                    .and_then(|p| {
                        req.args()
                            .get(&p.arg)
                            .and_then(|v| parse_typed_range(v).ok())
                    });
                self.check_create(
                    req.project(),
                    grant.create_within.as_ref(),
                    *parent,
                    *creates,
                    placed,
                )
            }
            OperationTarget::Resource { resource } => {
                self.check_resources(req, grant, capability, vec![*resource], counters)
            }
            OperationTarget::ResourceSet { resources } => {
                self.check_resources(req, grant, capability, resources.clone(), counters)
            }
        }
    }

    /// Whether every `targets` member is covered by the grant's scope.
    /// Related resources (linked/shared sources) are followed
    /// transitively and must be covered independently — clip
    /// permission never implies source permission (SEC-05, AHG-008).
    /// Related coverage is required only when the capability's
    /// declared effect bound includes a mutating effect; the precise
    /// per-resource write check is the effect-aware stage's.
    fn check_resources(
        &self,
        req: &OperationRequest,
        grant: &Grant,
        capability: &CapabilityDescriptor,
        targets: Vec<ResourceRef>,
        counters: &mut ScopeCounters,
    ) -> Option<String> {
        let mutating = capability.effect_bound.iter().any(|e| {
            matches!(
                e,
                EffectKind::Write | EffectKind::Create | EffectKind::Delete
            )
        });
        let mut visited = BTreeSet::new();
        let mut queue: VecDeque<(ResourceRef, bool)> =
            targets.into_iter().map(|r| (r, true)).collect();
        while let Some((resource, direct)) = queue.pop_front() {
            if !visited.insert(resource) {
                continue;
            }
            let facts = self.oracle.facts(req.project(), &resource);
            let ResourceFacts::Known(attrs) = &facts else {
                return Some(OUTSIDE_SCOPE.to_owned());
            };
            if Self::coverage_with_facts(grant, &resource, &facts, counters).is_none() {
                return Some(OUTSIDE_SCOPE.to_owned());
            }
            // A move/reparent re-derives the member's after-state from
            // the declared args fields — the destination must satisfy
            // the same constraints (SEC-06, AHG-008). The member was
            // already counted once; the deduplicated counter does not
            // re-count it for the after-state check.
            if direct
                && let ResourceScope::Dynamic(dynamic) = &grant.scope
                && let Some(move_args) = &dynamic.move_args
            {
                match after_attributes(attrs, req.args(), move_args) {
                    Some(after) if Self::coverage(grant, &resource, &after, counters).is_some() => {
                    }
                    _ => return Some(OUTSIDE_SCOPE.to_owned()),
                }
            }
            if mutating {
                queue.extend(attrs.related.iter().map(|r| (*r, false)));
            }
        }
        None
    }

    /// Coverage of one oracle fact, using the Exact-scope production
    /// seam when the grant has Exact scope. Dynamic and Snapshot keep
    /// their existing evaluation paths.
    fn coverage_with_facts(
        grant: &Grant,
        resource: &ResourceRef,
        facts: &ResourceFacts,
        counters: &mut ScopeCounters,
    ) -> Option<()> {
        if let ResourceScope::Exact { resources } = &grant.scope {
            return exact_resource_coverage(facts, resources, resource);
        }
        let ResourceFacts::Known(attrs) = facts else {
            return None;
        };
        Self::coverage(grant, resource, attrs, counters)
    }

    /// Classifies `resource`'s membership under `grant.scope` —
    /// `None` means not covered. Dynamic coverage is counted in
    /// `counters` and capped by `max_members`.
    /// Crate-visible: GW-04's after-state coverage reuses it verbatim.
    pub(crate) fn coverage(
        grant: &Grant,
        resource: &ResourceRef,
        attrs: &ResourceAttributes,
        counters: &mut ScopeCounters,
    ) -> Option<()> {
        match &grant.scope {
            ResourceScope::Exact { resources } => {
                exact_scope_membership(resources, resource).then_some(())
            }
            ResourceScope::Snapshot { resources, .. } => resources.contains(resource).then_some(()),
            ResourceScope::Dynamic(dynamic) => {
                if !dynamic.kinds.contains(&attrs.kind) {
                    return None;
                }
                match &dynamic.owners {
                    OwnerConstraint::Any => {}
                    OwnerConstraint::OneOf { refs } => {
                        if !attrs.owner.is_some_and(|o| refs.contains(&o)) {
                            return None;
                        }
                    }
                }
                if let Some(bound) = &dynamic.range {
                    let member = attrs.range?;
                    if !range_within(bound, &member) {
                        return None;
                    }
                }
                // Preexisting members joined at issuance; later-created
                // ones need explicit future inclusion — a new object
                // never slips in silently (AHG-008).
                let preexisting = match (attrs.created_revision, grant.issued_at_revision) {
                    (Some(created), Some(issued)) => created <= issued,
                    _ => false,
                };
                if !preexisting && !dynamic.include_future {
                    return None;
                }
                // Each distinct member spends one dynamic-membership
                // unit per request — re-encounters (related traversal,
                // after-state re-check, effects overlap) are covered
                // without re-spending.
                if counters.counted.insert(*resource) {
                    counters.dynamic_members = counters.dynamic_members.saturating_add(1);
                    if dynamic
                        .max_members
                        .is_some_and(|max| counters.dynamic_members > max)
                    {
                        return None;
                    }
                }
                Some(())
            }
        }
    }

    /// The create axis — parent resolvability, permitted parents,
    /// creatable kinds, and the placement bound. Used by the `Create`
    /// target (arg-derived placement) and by [`CreateEffect`]s (typed
    /// placement).
    fn check_create(
        &self,
        project: ProjectId,
        within: Option<&CreateWithin>,
        parent: ResourceRef,
        creates: ResourceKind,
        placed: Option<TypedRange>,
    ) -> Option<String> {
        create_axis_denial(
            within.is_some(),
            || matches!(self.oracle.facts(project, &parent), ResourceFacts::Known(_)),
            || {
                within.is_some_and(|within| match &within.parents {
                    OwnerConstraint::Any => true,
                    OwnerConstraint::OneOf { refs } => {
                        exact_resource_membership(refs.iter(), &parent)
                    }
                })
            },
            || within.is_some_and(|within| resource_kind_membership(within.kinds.iter(), &creates)),
            within
                .and_then(|within| within.placement.as_ref())
                .is_some(),
            || {
                within
                    .and_then(|within| within.placement.as_ref())
                    .is_some_and(|placement| {
                        placed.is_some_and(|range| range_within(&placement.bound, &range))
                    })
            },
        )
        .map(|denial| denial.reason().to_owned())
    }

    /// Effect-aware evaluation over the Synvelis-derived effect set.
    /// Shares the request's `counters` — dynamic membership is capped
    /// across target and effects together.
    fn check_effects(
        &self,
        req: &OperationRequest,
        grant: &Grant,
        effects: &ScopedEffects,
        counters: &mut ScopeCounters,
    ) -> Option<String> {
        let mut covers = |resource: &ResourceRef| {
            let facts = self.oracle.facts(req.project(), resource);
            Self::coverage_with_facts(grant, resource, &facts, counters).is_some()
        };
        let mut create_allowed = |create: &CreateEffect| {
            self.check_create(
                req.project(),
                grant.create_within.as_ref(),
                create.parent,
                create.creates,
                create.range,
            )
            .is_none()
        };
        scoped_effects_denial(
            &ScopedEffectsInput {
                unsupported: !effects.unsupported.is_empty(),
                reads: &effects.reads,
                writes: &effects.writes,
                deletes: &effects.deletes,
                creates: &effects.creates,
                disclosures: &effects.disclosures,
                external_transfers: effects.external_transfers,
            },
            &mut covers,
            &mut create_allowed,
            |class| grant.data_access.contains(class),
            grant
                .data_access
                .contains(DataAccessClass::ProviderTransfer),
        )
        .map(|denial| denial.reason().to_owned())
    }
}

impl PolicyEvaluator for GrantPolicy {
    fn decide(
        &self,
        req: &OperationRequest,
        stage: AuthorizationStage,
        capability: &CapabilityDescriptor,
    ) -> AuthorizationDecision {
        self.evaluate(req, stage, capability)
    }
}

impl crate::context::ContextAuthorizer for GrantPolicy {
    /// Scope admission for a context query's candidate set (GTC-004).
    ///
    /// Runs the same base chain as a read evaluation — binding proof,
    /// grant dimensions — then classifies each candidate by scope
    /// coverage. Coverage is a *filter* here: uncovered or
    /// unresolvable members are dropped, never named (the caller
    /// decides whether the filtered shape denies — an explicit id
    /// list denies on any drop, an enumeration emits the subset).
    /// The dynamic-membership budget is shared across the candidate
    /// set, so a capped scope admits at most `max_members`.
    ///
    /// `facts` is the pinned-snapshot fact source — scope coverage is
    /// judged on the attributes the projection will actually disclose,
    /// never a newer live view (DATA-03).
    fn admitted_scope(
        &self,
        req: &OperationRequest,
        capability: &CapabilityDescriptor,
        candidates: &[ResourceRef],
        facts: &dyn ResourceOracle,
    ) -> Result<crate::context::ScopeAdmission, String> {
        if capability.id != req.capability().id || capability.version != req.capability().version {
            return Err("capability descriptor mismatch".to_owned());
        }
        if req.caller().principal().kind() == PrincipalKind::Human {
            return Ok(crate::context::ScopeAdmission::All);
        }
        let Some(record) = self.authorize_agent(req) else {
            return Err(NO_AUTH.to_owned());
        };
        if let Some(reason) = self.check_grant_dimensions(req, &record.grant, capability) {
            return Err(reason);
        }
        let mut counters = ScopeCounters::default();
        let mut covered = Vec::with_capacity(candidates.len());
        for resource in candidates {
            let ResourceFacts::Known(attrs) = facts.facts(req.project(), resource) else {
                continue;
            };
            if Self::coverage(&record.grant, resource, &attrs, &mut counters).is_some() {
                covered.push(*resource);
            }
        }
        Ok(crate::context::ScopeAdmission::Subset(covered))
    }

    /// The disclosure boundary (GTC-004 / GT-004).
    ///
    /// A fresh policy-chain read (task/grant binding, dimensions) plus
    /// the emitted `classes` against the grant's `data_access`. An
    /// `external` caller additionally needs
    /// [`DataAccessClass::ExternalDisclosure`] — an id, cursor, or
    /// operation handle never discloses by itself. This is distinct
    /// from the preflight `decide(ReadContext)`, which only checks
    /// the capability's declared `data_access` *bound*; the classes
    /// checked here are the ones the response actually carries.
    fn authorize_disclosure(
        &self,
        req: &OperationRequest,
        capability: &CapabilityDescriptor,
        classes: &BTreeSet<DataAccessClass>,
        external: bool,
    ) -> AuthorizationDecision {
        if capability.id != req.capability().id || capability.version != req.capability().version {
            return AuthorizationDecision::Deny {
                reason: "capability descriptor mismatch".to_owned(),
            };
        }
        if req.caller().principal().kind() == PrincipalKind::Human {
            return AuthorizationDecision::PermitForStage;
        }
        let Some(record) = self.authorize_agent(req) else {
            return AuthorizationDecision::Deny {
                reason: NO_AUTH.to_owned(),
            };
        };
        if let Some(reason) = self.check_grant_dimensions(req, &record.grant, capability) {
            return AuthorizationDecision::Deny { reason };
        }
        let mut emitted = classes.clone();
        if external {
            emitted.insert(DataAccessClass::ExternalDisclosure);
        }
        if !emitted
            .iter()
            .all(|class| record.grant.data_access.contains(*class))
        {
            return AuthorizationDecision::Deny {
                reason: "data access outside grant".to_owned(),
            };
        }
        self.stage_gate(AuthorizationStage::ReadContext, &record)
    }
}

/// Whether `member`'s extent is fully contained in `bound`, in the
/// same time domain — checked arithmetic, no implicit conversion
/// (AHG-008).
fn range_within(bound: &TypedRange, member: &TypedRange) -> bool {
    let (Some(bound_end), Some(member_end)) = (
        bound.start.checked_add(bound.len),
        member.start.checked_add(member.len),
    ) else {
        return false;
    };
    member.domain == bound.domain && member.start >= bound.start && member_end <= bound_end
}

/// Re-derives a member's after-state for move/reparent evaluation —
/// the declared args fields override the owner and/or range. Returns
/// `None` when a declared field is present but malformed (the
/// after-state cannot be verified → deny).
fn after_attributes(
    attrs: &ResourceAttributes,
    args: &Value,
    move_args: &MoveArgs,
) -> Option<ResourceAttributes> {
    let mut after = attrs.clone();
    if let Some(field) = &move_args.parent_arg
        && let Some(value) = args.get(field)
    {
        after.owner = Some(ResourceRef::parse_tagged(value.as_str()?).ok()?);
    }
    if let Some(field) = &move_args.range_arg
        && let Some(value) = args.get(field)
    {
        after.range = Some(parse_typed_range(value).ok()?);
    }
    Some(after)
}

/// Parses a `{domain,start,len}` object into a [`TypedRange`].
fn parse_typed_range(value: &Value) -> Result<TypedRange, ()> {
    let obj = value.as_object().ok_or(())?;
    let domain = match obj.get("domain").and_then(Value::as_str).ok_or(())? {
        "project-musical" => TimeDomain::ProjectMusical,
        "media" => TimeDomain::Media,
        "source-native" => TimeDomain::SourceNative,
        _ => return Err(()),
    };
    let start = obj.get("start").and_then(Value::as_i64).ok_or(())?;
    let len = obj.get("len").and_then(Value::as_i64).ok_or(())?;
    if len <= 0 {
        return Err(());
    }
    Ok(TypedRange { domain, start, len })
}
