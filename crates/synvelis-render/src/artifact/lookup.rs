//! `CacheLookup` — deterministic artifact eligibility evaluation
//! (synvelis#291, RCP-02).
//!
//! The lookup consumes the RCP-01 [`RecipeResolution`] as the *input
//! completeness* authority: media verification alone never promotes an
//! artifact to `EligibleExact`. The per-candidate vocabulary is the
//! RCP-04 [`ArtifactEligibility`]/[`ReproducibilityClass`]/
//! [`AccessState`] types verbatim — this module is the evaluator those
//! types were declared as input for. The lookup *outcome* uses the
//! Issue #291 vocabulary (`EligibleExact`/`EligiblePreview`/`Stale`/
//! `Unverified`/`Corrupt`/`Missing`/`Denied`/`Unknown`/`Unsupported`)
//! without conversion.
//!
//! Selection among multiple artifacts of one recipe is deterministic:
//! best eligibility rank, then reproducibility quality, then lowest
//! artifact ID — never "latest wins", never storage order.

use std::collections::BTreeSet;
use synvelis_player::rcp::model::{AccessState, ArtifactEligibility, ReproducibilityClass};

use synvelis_project::render_input::{
    RenderBranchTarget, RenderInputError, canonical_fingerprint, resolve_render_project,
};
use synvelis_project::snapshot::ContentDigest;
use synvelis_project::variant::{BranchRevision, scope_objects};
use synvelis_project::{BranchId, Project, ProjectId, ProjectRevision, VariantSetId};

use crate::artifact::manifest::{
    AccessClass, ArtifactManifest, ArtifactReproducibility, CodecClass, ManifestError,
    RenderArtifactId, chunk_digests_consistent, codec_class_consistent, frame_coverage_consistent,
    manifest_ports_consistent, verify_manifest,
};
use crate::artifact::store::{ArtifactStore, ReferenceRecord, StoreError};
use crate::dependency::{RecipeEnvironment, RecipeRequest, resolve_recipe};
use crate::recipe::{
    FrameInterval, OutputContract, OutputPortContract, RecipeBranchPin, RecipeKey,
    RecipeResolution, RenderBoundary, RendererProfile, ResolutionProvenance, TemporalDomain,
    UnknownDependency, UnsupportedReason,
};

/// What the caller intends to do with the artifact.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum IntendedUse {
    /// Exact reuse — all six Exact conditions required.
    Exact,
    /// Preview use — relaxed codec/reproducibility conditions;
    /// non-equivalence stays explicit.
    Preview,
}

/// Trust scope the lookup runs under.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum TrustScope {
    /// Local store artifacts — no share provenance required.
    Local,
    /// Shared/remote path — the artifact must carry verified-share
    /// trust metadata (`ArtifactTrust.share_verified`) and a
    /// read-permitting ACL that has not expired or been revoked.
    Shared,
}

/// The lookup request — every field is caller-supplied evidence;
/// nothing is inferred from storage location or communication time.
#[derive(Clone, Debug)]
pub struct CacheLookup {
    /// Recipe key to look up in the index.
    pub recipe_key: RecipeKey,
    /// Intended use.
    pub intended_use: IntendedUse,
    /// Half-open frame span the artifact must cover.
    pub requested_span: FrameInterval,
    /// Nonempty output port contract — every entry must be present
    /// with matching channel count and PCM format.
    pub required_ports: Vec<OutputPortContract>,
    /// Trust scope.
    pub trust_scope: TrustScope,
    /// Required renderer compatibility profile digest.
    pub compatibility_profile: ContentDigest,
}

/// Why a media-verified artifact fails the request fitness checks —
/// recorded on the candidate report for evidence, never hidden.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum FitRejection {
    /// Artifact interval does not cover `requested_span`.
    InsufficientSpan,
    /// A required port is missing or its format/channels differ.
    PortContract,
    /// Codec class is `Lossy`/`Probe` — Exact-ineligible (Preview may
    /// still apply).
    LossyOrProbeCodec,
    /// Renderer compatibility profile differs.
    IncompatibleProfile,
    /// Reproducibility class is `PreviewOnly`/`Unknown` — Exact gate.
    ReproducibilityClass,
    /// Trust scope/ACL/share provenance insufficient.
    TrustScope,
    /// Access denied (revoked/expired/no-read ACL).
    AccessDenied,
    /// Current recipe resolution is not `Resolved` — currency cannot
    /// be established.
    CurrentUnresolved,
}

/// Per-candidate evaluation report — full RCP-04 vocabulary plus the
/// fitness rejection evidence.
#[derive(Clone, Debug)]
pub struct CandidateReport {
    /// Artifact identity.
    pub artifact: RenderArtifactId,
    /// RCP-04 eligibility state — the state machine result.
    pub eligibility: ArtifactEligibility,
    /// RCP-04 reproducibility class.
    pub reproducibility: ReproducibilityClass,
    /// RCP-04 access state.
    pub access: AccessState,
    /// Fitness rejection when the artifact is media-verified but does
    /// not satisfy the request.
    pub rejection: Option<FitRejection>,
}

/// The lookup outcome in the Issue #291 vocabulary — returned without
/// conversion; `Denied`/`Unknown`/`Unsupported` are first-class
/// results, never collapsed into success.
#[derive(Clone, Debug)]
pub enum LookupOutcome {
    /// A verified artifact satisfies every Exact condition.
    EligibleExact {
        /// Selected artifact (deterministic choice).
        artifact: RenderArtifactId,
    },
    /// A verified artifact satisfies the relaxed Preview conditions.
    EligiblePreview {
        /// Selected artifact (deterministic choice).
        artifact: RenderArtifactId,
    },
    /// Recipe/context/snapshot changed — revalidation needed.
    Stale,
    /// Artifact exists but verification is incomplete.
    Unverified,
    /// Verification failed (hash/manifest/decode contradiction).
    Corrupt,
    /// No artifact exists or is reachable for this request.
    Missing,
    /// Access/ACL/trust denied.
    Denied {
        /// Machine-readable reason.
        reason: String,
    },
    /// Undecidable — never treated as valid.
    Unknown {
        /// Machine-readable reason.
        reason: String,
    },
    /// Capability/format unsupported.
    Unsupported {
        /// Machine-readable reason.
        reason: String,
    },
}

/// Full lookup result — outcome plus per-candidate evidence.
#[derive(Clone, Debug)]
pub struct CacheLookupResult {
    /// The Issue-vocabulary outcome.
    pub outcome: LookupOutcome,
    /// Per-candidate reports in deterministic artifact-ID order.
    pub candidates: Vec<CandidateReport>,
}

/// Rank for deterministic selection — lower is better. Fitness-failed
/// but media-verified artifacts rank below every failure state so a
/// corrupt/stale sibling is always surfaced over "verified but
/// unfit".
fn rank(report: &CandidateReport) -> u8 {
    match report.eligibility {
        ArtifactEligibility::EligibleExact => 0,
        ArtifactEligibility::EligiblePreview => 1,
        ArtifactEligibility::ValidRecipe => 2,
        ArtifactEligibility::Unverified => 3,
        ArtifactEligibility::Stale => 4,
        ArtifactEligibility::Corrupt => 5,
        ArtifactEligibility::Unsupported => 6,
        ArtifactEligibility::VerifiedMedia => 7,
        ArtifactEligibility::Unknown => 8,
        ArtifactEligibility::Missing => 9,
    }
}

/// Reproducibility quality for tie-breaking among equally eligible
/// candidates — higher is better.
fn repro_rank(class: ReproducibilityClass) -> u8 {
    match class {
        ReproducibilityClass::BitExactCertified => 4,
        ReproducibilityClass::VerifiedWithinTolerance => 3,
        ReproducibilityClass::ReplayOfVerifiedArtifact => 2,
        ReproducibilityClass::PreviewOnly => 1,
        ReproducibilityClass::Unknown => 0,
    }
}

fn repro_of(manifest: &ArtifactManifest) -> ReproducibilityClass {
    manifest.reproducibility.to_player()
}

/// Whether the verification receipt is complete enough to claim
/// `VerifiedMedia` — every flag the publish pipeline sets must be
/// present and self-consistent with the manifest fields.
fn receipt_complete(manifest: &ArtifactManifest) -> bool {
    let r = &manifest.verification;
    let d = &r.decode;
    r.whole_digest_verified
        && r.byte_len == manifest.byte_len
        && d.frames == manifest.frame_count
        && d.sample_rate_hz == manifest.temporal.sample_rate_hz
        && d.channels == manifest.temporal.channels
        && d.port_digests_verified
        && d.codec == manifest.codec.codec
        && d.container == manifest.codec.container
        && !r.chunk_digests.is_empty()
}

/// Access evaluation — `Denied` on revoked, expired, no-read ACL, or
/// `TrustScope::Shared` without verified-share provenance.
fn eval_access(
    manifest: &ArtifactManifest,
    scope: TrustScope,
    now: u64,
) -> (AccessState, Option<FitRejection>) {
    let Some(trust) = &manifest.trust else {
        // Local artifact: fine under Local scope; Shared scope has no
        // verified-share provenance → denied.
        return match scope {
            TrustScope::Local => (AccessState::Granted, None),
            TrustScope::Shared => (
                AccessState::Denied {
                    reason: "no share trust metadata".to_owned(),
                },
                Some(FitRejection::TrustScope),
            ),
        };
    };
    if trust.revoked {
        return (
            AccessState::Denied {
                reason: "artifact revoked".to_owned(),
            },
            Some(FitRejection::AccessDenied),
        );
    }
    if trust.expires_at.is_some_and(|at| at <= now) {
        return (
            AccessState::Denied {
                reason: "artifact trust expired".to_owned(),
            },
            Some(FitRejection::AccessDenied),
        );
    }
    if trust.acl == AccessClass::None {
        return (
            AccessState::Denied {
                reason: "artifact ACL denies read".to_owned(),
            },
            Some(FitRejection::AccessDenied),
        );
    }
    if scope == TrustScope::Shared && !trust.share_verified {
        return (
            AccessState::Denied {
                reason: "share channel not verified".to_owned(),
            },
            Some(FitRejection::TrustScope),
        );
    }
    (AccessState::Granted, None)
}

/// Fitness evaluation for a media-verified, non-stale artifact.
/// Returns the tightest satisfied use plus rejection evidence: base
/// gates (span/ports/compat/access) apply to both uses; the Exact
/// gates (lossless codec + certified reproducibility) apply only to
/// `EligibleExact`. `Unknown` reproducibility is never valid — not
/// even for Preview.
fn eval_fitness(
    manifest: &ArtifactManifest,
    query: &CacheLookup,
    access: &AccessState,
    access_rejection: Option<FitRejection>,
) -> (Option<IntendedUse>, Option<FitRejection>) {
    // The public (and deserializable) interval can bypass FrameInterval::new.
    // Coverage of no forward frames must never qualify an artifact for reuse.
    let span_ok = query.requested_span.start < query.requested_span.end
        && manifest.temporal.interval.start <= query.requested_span.start
        && manifest.temporal.interval.end >= query.requested_span.end;
    if !span_ok {
        return (None, Some(FitRejection::InsufficientSpan));
    }
    // Verified media and a nonempty span do not identify any output signal.
    // An empty request is not a wildcard for the master or all manifest ports.
    if query.required_ports.is_empty() {
        return (None, Some(FitRejection::PortContract));
    }
    for required in &query.required_ports {
        let found = manifest.ports.iter().any(|port| {
            port.port == required.port
                && port.channels == required.channels
                && port.format == required.format
        });
        if !found {
            return (None, Some(FitRejection::PortContract));
        }
    }
    if manifest.renderer.compatibility_profile != query.compatibility_profile {
        return (None, Some(FitRejection::IncompatibleProfile));
    }
    if !matches!(access, AccessState::Granted) {
        return (None, access_rejection.or(Some(FitRejection::AccessDenied)));
    }
    // `Unknown` reproducibility is never valid — not even Preview.
    if manifest.reproducibility == ArtifactReproducibility::Unknown {
        return (None, Some(FitRejection::ReproducibilityClass));
    }
    let codec_ok = manifest.codec.class == CodecClass::Lossless;
    let repro_exact = matches!(
        manifest.reproducibility,
        ArtifactReproducibility::BitExactCertified
            | ArtifactReproducibility::VerifiedWithinTolerance
            | ArtifactReproducibility::ReplayOfVerifiedArtifact
    );
    if query.intended_use == IntendedUse::Exact && codec_ok && repro_exact {
        return (Some(IntendedUse::Exact), None);
    }
    // Preview-relaxed: report which Exact gate failed as evidence.
    let exact_rejection = if !codec_ok {
        Some(FitRejection::LossyOrProbeCodec)
    } else if !repro_exact {
        Some(FitRejection::ReproducibilityClass)
    } else {
        None
    };
    (Some(IntendedUse::Preview), exact_rejection)
}

/// Evaluates one candidate artifact end-to-end. First failure wins —
/// integrity before verification before currency before fitness.
fn eval_candidate(
    store: &dyn ArtifactStore,
    id: RenderArtifactId,
    query: &CacheLookup,
    current_key: &RecipeKey,
    current_sample_rate_hz: u32,
    now: u64,
) -> Result<CandidateReport, StoreError> {
    let base = |eligibility, rejection| CandidateReport {
        artifact: id,
        eligibility,
        reproducibility: ReproducibilityClass::Unknown,
        access: AccessState::Granted,
        rejection,
    };
    let Some(bytes) = store.read_manifest(&id)? else {
        return Ok(base(ArtifactEligibility::Missing, None));
    };
    if store.is_quarantined(&id) {
        return Ok(base(ArtifactEligibility::Corrupt, None));
    }
    let manifest = match verify_manifest(&id, &bytes) {
        Ok(m) => m,
        Err(ManifestError::UnsupportedVersion { .. }) => {
            return Ok(base(ArtifactEligibility::Unsupported, None));
        }
        Err(_) => return Ok(base(ArtifactEligibility::Corrupt, None)),
    };
    // Index/manifest recipe agreement — a manifest filed under the
    // wrong recipe key is an integrity contradiction, not staleness.
    if manifest.recipe_key != query.recipe_key {
        return Ok(base(ArtifactEligibility::Corrupt, None));
    }
    // Semantic consistency — codec class must agree with codec
    // identity and ports must uniquely identify the canonical channel
    // tiling. A manifest from a legacy/bypassed publication cannot
    // promote two distinct channels with the same semantic identity.
    if !codec_class_consistent(manifest.codec.class, &manifest.codec.codec)
        || !manifest_ports_consistent(&manifest.ports, manifest.temporal.channels)
    {
        return Ok(base(ArtifactEligibility::Corrupt, None));
    }
    // Media verification: blob presence + digest + receipt.
    let Some(blob) = store.read_blob(&manifest.content_digest)? else {
        return Ok(base(ArtifactEligibility::Missing, None));
    };
    if blob.len() as u64 != manifest.byte_len
        || ContentDigest::sha256(&blob) != manifest.content_digest
    {
        return Ok(base(ArtifactEligibility::Corrupt, None));
    }
    if !receipt_complete(&manifest) {
        return Ok(base(ArtifactEligibility::Unverified, None));
    }
    // Even an intact whole-file CAS digest does not authenticate a
    // corrupted or bypassed ordered chunk verification receipt. The
    // same independently recomputed sequence is required on remote
    // registration. An absent sequence was classified Unverified above.
    if !chunk_digests_consistent(&blob, &manifest.verification.chunk_digests) {
        return Ok(base(ArtifactEligibility::Corrupt, None));
    }
    // A complete decode receipt is not proof of the declared temporal
    // coverage: legacy or bypassed publications could claim more (or
    // fewer) output frames than the independently measured payload.
    if !frame_coverage_consistent(
        &manifest.temporal,
        manifest.cut_frames,
        manifest.frame_count,
    ) {
        return Ok(base(ArtifactEligibility::Corrupt, None));
    }
    // Currency: the artifact's recipe must be the currently resolved
    // recipe — media verification alone never promotes to Exact.
    if manifest.recipe_key != *current_key {
        return Ok(base(ArtifactEligibility::Stale, None));
    }
    // A valid media receipt only proves the stored payload's rate.
    // The current recipe controls the physical unit of every requested
    // frame; a manifest asserting the same key at another rate is an
    // integrity contradiction, not Exact or Preview coverage.
    if manifest.temporal.sample_rate_hz != current_sample_rate_hz {
        return Ok(base(ArtifactEligibility::Corrupt, None));
    }
    let (access, access_rejection) = eval_access(&manifest, query.trust_scope, now);
    let repro = repro_of(&manifest);
    let (fit, rejection) = eval_fitness(&manifest, query, &access, access_rejection);
    let eligibility = match fit {
        Some(IntendedUse::Exact) => ArtifactEligibility::EligibleExact,
        Some(IntendedUse::Preview) => ArtifactEligibility::EligiblePreview,
        None => ArtifactEligibility::VerifiedMedia,
    };
    Ok(CandidateReport {
        artifact: id,
        eligibility,
        reproducibility: repro,
        access,
        rejection,
    })
}

/// Runs the lookup: resolves index candidates for `query.recipe_key`,
/// evaluates each, selects deterministically, maps to the
/// Issue-vocabulary outcome.
///
/// `current` is the caller's fresh RCP-01 resolution — the input
/// completeness and physical sample-rate authority for frame spans.
/// A non-`Resolved` current resolution yields
/// `Unknown` with no candidates: without recipe validity nothing can
/// be Exact, and pretending otherwise would violate fail-closed.
///
/// # Errors
/// [`StoreError`] — index/read failure; lookup never fabricates a
/// result over a broken store.
pub fn lookup(
    store: &dyn ArtifactStore,
    query: &CacheLookup,
    current: &RecipeResolution,
) -> Result<CacheLookupResult, StoreError> {
    let RecipeResolution::Resolved { key, recipe, .. } = current else {
        return Ok(CacheLookupResult {
            outcome: LookupOutcome::Unknown {
                reason: "current recipe resolution is not Resolved".to_owned(),
            },
            candidates: Vec::new(),
        });
    };
    let now = store.now();
    let ids = store.index_entries(&query.recipe_key)?;
    let mut candidates = Vec::with_capacity(ids.len());
    for id in ids {
        candidates.push(eval_candidate(
            store,
            id,
            query,
            key,
            recipe.temporal.sample_rate_hz,
            now,
        )?);
    }
    // Deterministic order: eligibility rank → reproducibility → id.
    candidates.sort_by(|a, b| {
        rank(a)
            .cmp(&rank(b))
            .then_with(|| repro_rank(b.reproducibility).cmp(&repro_rank(a.reproducibility)))
            .then_with(|| a.artifact.cmp(&b.artifact))
    });
    let outcome = match candidates.first() {
        None => LookupOutcome::Missing,
        Some(best) => outcome_of(best),
    };
    Ok(CacheLookupResult {
        outcome,
        candidates,
    })
}

/// Maps the best candidate to the Issue-vocabulary outcome — states
/// are never converted: `VerifiedMedia`/`ValidRecipe` (verified but
/// request-unfit) collapse to `Unknown` with evidence, `Denied`
/// access surfaces as `Denied`.
fn outcome_of(best: &CandidateReport) -> LookupOutcome {
    match best.eligibility {
        ArtifactEligibility::EligibleExact => LookupOutcome::EligibleExact {
            artifact: best.artifact,
        },
        ArtifactEligibility::EligiblePreview => LookupOutcome::EligiblePreview {
            artifact: best.artifact,
        },
        ArtifactEligibility::Stale => LookupOutcome::Stale,
        ArtifactEligibility::Unverified => LookupOutcome::Unverified,
        ArtifactEligibility::Corrupt => LookupOutcome::Corrupt,
        ArtifactEligibility::Missing => LookupOutcome::Missing,
        ArtifactEligibility::Unsupported => LookupOutcome::Unsupported {
            reason: "candidate schema/format unsupported".to_owned(),
        },
        ArtifactEligibility::Unknown => LookupOutcome::Unknown {
            reason: "candidate unevaluated".to_owned(),
        },
        ArtifactEligibility::ValidRecipe | ArtifactEligibility::VerifiedMedia => {
            match best.rejection {
                Some(FitRejection::AccessDenied) => LookupOutcome::Denied {
                    reason: "artifact access denied".to_owned(),
                },
                Some(FitRejection::TrustScope | FitRejection::CurrentUnresolved) => {
                    LookupOutcome::Denied {
                        reason: "artifact trust scope insufficient".to_owned(),
                    }
                }
                _ => LookupOutcome::Unknown {
                    reason: "no candidate satisfies the requested use".to_owned(),
                },
            }
        }
    }
}

// ---------------------------------------------------------------------------
// branch render view — read-only projection (synvelis#294, RCP-05)
// ---------------------------------------------------------------------------

/// Authority provenance for one branch render projection. These
/// identities locate the branch revision the view was resolved from;
/// they are deliberately outside the hashed recipe identity.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BranchRenderAuthority {
    /// Owning project identity.
    pub project_id: ProjectId,
    /// Live project revision observed by the caller (authority pin).
    pub live_revision: ProjectRevision,
    /// Variant set containing the branch.
    pub variant_set: VariantSetId,
    /// Branch whose effective project was resolved.
    pub branch: BranchId,
    /// Branch content revision observed during resolution.
    pub branch_revision: BranchRevision,
    /// Captured payload digest; `None` for a live-mirroring branch.
    pub payload_digest: Option<ContentDigest>,
}

/// Boundary-dependent acoustic context identity of a branch render
/// input. Unlike authority pins and the conservative project-side
/// digests, these digests are the closure-owned/shared partitions
/// derived at the projection boundary. They exist only
/// for a `Resolved` recipe; an `Unknown` or `Unsupported` resolution
/// has no precision identity that could be reused safely.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct BranchRenderContextIdentity {
    /// Digest of closure nodes owned by the branch scope.
    pub scope_digest: ContentDigest,
    /// Digest of closure nodes in the shared (non-scope) context.
    pub shared_context_digest: ContentDigest,
}

/// Inputs for one branch render projection. The boundary, temporal
/// domain, renderer profile, output contract, coverage span/ports and
/// evidence ports are all caller supplied; the projection never infers
/// or fabricates a boundary or compatibility profile.
pub struct BranchRenderProjectionRequest<'a> {
    /// Render boundary the recipe is resolved for.
    pub boundary: RenderBoundary,
    /// Temporal domain of the render recipe.
    pub temporal: TemporalDomain,
    /// Renderer profile; its compatibility profile is also the
    /// artifact-fitness requirement.
    pub renderer: RendererProfile,
    /// Output contract of the render recipe.
    pub output: OutputContract,
    /// External plugin-state/media evidence ports.
    pub environment: &'a RecipeEnvironment<'a>,
    /// Live project revision observed by the caller. This is recorded
    /// as provenance only and never affects recipe identity.
    pub live_revision: ProjectRevision,
    /// Intended artifact use for coverage evaluation.
    pub intended_use: IntendedUse,
    /// Half-open frame span the artifact must cover.
    pub requested_span: FrameInterval,
    /// Output ports the artifact must cover.
    pub required_ports: Vec<OutputPortContract>,
    /// Trust scope for artifact access evaluation.
    pub trust_scope: TrustScope,
    /// Project schema version of the resolved view.
    pub project_schema_version: u32,
    /// Render-input adapter schema version.
    pub render_input_schema_version: u32,
}

/// Reference state visible on one recipe-index candidate. References
/// are GC roots only: their presence is retained as evidence and never
/// treated as artifact validity.
#[derive(Clone, Debug)]
pub struct BranchArtifactReferenceState {
    /// Artifact the references are attached to.
    pub artifact: RenderArtifactId,
    /// Every stored reference and its `Active`/`Pending`/`Released`
    /// state, in the store's deterministic order.
    pub references: Vec<ReferenceRecord>,
}

/// Coverage outcome derived from the authoritative lookup result.
/// Validity stays in [`CacheLookupResult`]; this enum isolates whether
/// the requested span/ports/profile/use are actually covered.
#[derive(Clone, Debug)]
pub enum BranchRenderCoverage {
    /// The selected artifact satisfies Exact coverage.
    Exact {
        /// Selected artifact.
        artifact: RenderArtifactId,
    },
    /// The selected artifact satisfies Preview coverage.
    Preview {
        /// Selected artifact.
        artifact: RenderArtifactId,
        /// Exact gate that failed, when the candidate was evaluated for
        /// Exact fitness. `None` can also mean the caller requested
        /// Preview use, so this is evidence rather than a preview-only
        /// proof by itself.
        exact_rejection: Option<FitRejection>,
    },
    /// No candidate currently covers the request. `rejection` carries
    /// the typed fitness evidence (`InsufficientSpan`, `PortContract`,
    /// `IncompatibleProfile`, …) when evaluation reached fitness;
    /// `None` means coverage could not be assessed because currency,
    /// integrity, verification, access or reachability failed first.
    NotCovered {
        /// Best deterministic candidate, when any index candidate
        /// exists.
        artifact: Option<RenderArtifactId>,
        /// Typed fitness rejection evidence, when available.
        rejection: Option<FitRejection>,
    },
}

/// Artifact side of a branch render projection.
#[derive(Clone, Debug)]
pub enum BranchArtifactProjection {
    /// The recipe is `Unknown`; no recipe key exists that could be
    /// looked up without fabricating identity.
    RecipeUnknown {
        /// Typed unknown dependencies from recipe resolution.
        dependencies: Vec<UnknownDependency>,
    },
    /// The recipe is `Unsupported`; no recipe key exists that could be
    /// looked up without fabricating identity.
    RecipeUnsupported {
        /// Typed unsupported reason from recipe resolution.
        reason: UnsupportedReason,
    },
    /// A fresh recipe key was resolved and artifact lookup/reference
    /// state was evaluated against it.
    Evaluated {
        /// Authoritative cache lookup outcome plus candidate evidence.
        lookup: CacheLookupResult,
        /// Reference state for every evaluated index candidate.
        references: Vec<BranchArtifactReferenceState>,
        /// Coverage of the requested span/ports/compatibility profile.
        coverage: BranchRenderCoverage,
    },
}

/// Read-only branch render projection. Project/branch authority and
/// acoustic context identity are separate fields; recipe, validity,
/// references and coverage are all derived fresh from the inputs.
#[derive(Clone, Debug)]
pub struct BranchRenderView {
    /// Branch/project authority provenance (never recipe identity).
    pub authority: BranchRenderAuthority,
    /// Boundary-dependent acoustic context identity. `None` when the
    /// recipe is `Unknown`/`Unsupported`; absence is fail-closed evidence,
    /// never a reusable valid identity.
    pub context: Option<BranchRenderContextIdentity>,
    /// Boundary this projection resolved.
    pub boundary: RenderBoundary,
    /// Fresh recipe resolution, including `Unknown`/`Unsupported` as
    /// first-class states.
    pub recipe: RecipeResolution,
    /// Artifact lookup, reference and coverage projection.
    pub artifact: BranchArtifactProjection,
}

/// Failure of the read-only projection itself. Recipe-level
/// `Unknown`/`Unsupported` are data in [`BranchRenderView`]; these
/// errors mean the input or store could not even be read fail-closed.
#[derive(Clone, Debug)]
pub enum BranchRenderProjectionError {
    /// Branch input resolution failed (missing branch, corrupt pin,
    /// unsupported composition or invalid composed project).
    Input(RenderInputError),
    /// Artifact store read failed.
    Store(StoreError),
}

impl std::fmt::Display for BranchRenderProjectionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Input(e) => write!(f, "branch render input: {e}"),
            Self::Store(e) => write!(f, "branch render artifact store: {e}"),
        }
    }
}

impl std::error::Error for BranchRenderProjectionError {}

impl From<RenderInputError> for BranchRenderProjectionError {
    fn from(e: RenderInputError) -> Self {
        Self::Input(e)
    }
}

impl From<StoreError> for BranchRenderProjectionError {
    fn from(e: StoreError) -> Self {
        Self::Store(e)
    }
}

fn closure_context_identity(
    project: &Project,
    recipe: &crate::recipe::RenderRecipeV1,
    variant_set: VariantSetId,
) -> Result<BranchRenderContextIdentity, RenderInputError> {
    let set = project
        .variant_sets
        .get(&variant_set)
        .ok_or_else(|| RenderInputError::Corrupt {
            detail: format!("variant set {variant_set} missing after branch resolution"),
        })?;
    let scope_objects = scope_objects(project, &set.scope)?;
    let mut scoped = BTreeSet::new();
    let mut shared = BTreeSet::new();
    for node in &recipe.closure.nodes {
        if scope_objects.contains(&node.object) {
            scoped.insert(node.object.clone());
        } else {
            shared.insert(node.object.clone());
        }
    }
    Ok(BranchRenderContextIdentity {
        scope_digest: canonical_fingerprint(project, &scoped)?,
        shared_context_digest: canonical_fingerprint(project, &shared)?,
    })
}

fn coverage_of_lookup(result: &CacheLookupResult) -> BranchRenderCoverage {
    match result.outcome {
        LookupOutcome::EligibleExact { artifact } => BranchRenderCoverage::Exact { artifact },
        LookupOutcome::EligiblePreview { artifact } => {
            let exact_rejection = result
                .candidates
                .iter()
                .find(|candidate| candidate.artifact == artifact)
                .and_then(|candidate| candidate.rejection);
            BranchRenderCoverage::Preview {
                artifact,
                exact_rejection,
            }
        }
        _ => {
            let best = result.candidates.first();
            BranchRenderCoverage::NotCovered {
                artifact: best.map(|candidate| candidate.artifact),
                rejection: best.and_then(|candidate| candidate.rejection),
            }
        }
    }
}

/// Resolves a branch render view without mutating any input.
///
/// The function composes the authoritative read path end to end:
/// branch payload verification/composition, canonical recipe
/// resolution, artifact lookup, candidate reference inspection and
/// coverage derivation. It never attaches, releases or pends artifact
/// references, never writes project or branch-content state, and never
/// treats a GC root as evidence of validity.
///
/// # Errors
/// [`BranchRenderProjectionError::Input`] when the branch input cannot
/// be resolved fail-closed, or [`BranchRenderProjectionError::Store`]
/// when artifact lookup/reference reads fail.
pub fn resolve_branch_render_view(
    live: &Project,
    target: RenderBranchTarget<'_>,
    artifact_store: &dyn ArtifactStore,
    request: &BranchRenderProjectionRequest<'_>,
) -> Result<BranchRenderView, BranchRenderProjectionError> {
    let resolved = resolve_render_project(live, Some(target))?;
    let Some(pin) = resolved.branch.as_ref() else {
        return Err(RenderInputError::Corrupt {
            detail: "branch resolution returned no branch pin".to_owned(),
        }
        .into());
    };

    let authority = BranchRenderAuthority {
        project_id: live.project_id,
        live_revision: request.live_revision,
        variant_set: pin.variant_set,
        branch: pin.branch,
        branch_revision: pin.branch_revision,
        payload_digest: pin.payload_digest,
    };
    let recipe_branch = RecipeBranchPin {
        scope_digest: pin.scope_digest,
        shared_context_digest: pin.shared_context_digest,
    };
    let provenance = ResolutionProvenance {
        live_revision: Some(request.live_revision.0),
        variant_set: Some(pin.variant_set),
        branch: Some(pin.branch),
        branch_revision: Some(pin.branch_revision.raw()),
        payload_digest: pin.payload_digest,
        ..ResolutionProvenance::default()
    };
    let recipe = resolve_recipe(&RecipeRequest {
        project: &resolved.project,
        boundary: request.boundary.clone(),
        temporal: request.temporal.clone(),
        renderer: request.renderer.clone(),
        output: request.output.clone(),
        environment: request.environment,
        branch: Some(recipe_branch),
        provenance,
        project_schema_version: request.project_schema_version,
        render_input_schema_version: request.render_input_schema_version,
    });

    let artifact = match &recipe {
        RecipeResolution::Resolved { key, .. } => {
            let query = CacheLookup {
                recipe_key: *key,
                intended_use: request.intended_use,
                requested_span: request.requested_span,
                required_ports: request.required_ports.clone(),
                trust_scope: request.trust_scope,
                compatibility_profile: request.renderer.compatibility_profile,
            };
            let lookup_result = lookup(artifact_store, &query, &recipe)?;
            let mut references = Vec::with_capacity(lookup_result.candidates.len());
            for candidate in &lookup_result.candidates {
                references.push(BranchArtifactReferenceState {
                    artifact: candidate.artifact,
                    references: artifact_store.references(&candidate.artifact)?,
                });
            }
            let coverage = coverage_of_lookup(&lookup_result);
            BranchArtifactProjection::Evaluated {
                lookup: lookup_result,
                references,
                coverage,
            }
        }
        RecipeResolution::Unknown { dependencies } => BranchArtifactProjection::RecipeUnknown {
            dependencies: dependencies.clone(),
        },
        RecipeResolution::Unsupported { reason } => BranchArtifactProjection::RecipeUnsupported {
            reason: reason.clone(),
        },
    };

    let context = match &recipe {
        RecipeResolution::Resolved { recipe, .. } => recipe
            .target
            .branch
            .as_ref()
            .map(|_| closure_context_identity(&resolved.project, recipe, pin.variant_set))
            .transpose()?,
        RecipeResolution::Unknown { .. } | RecipeResolution::Unsupported { .. } => None,
    };

    Ok(BranchRenderView {
        authority,
        context,
        boundary: request.boundary.clone(),
        recipe,
        artifact,
    })
}
