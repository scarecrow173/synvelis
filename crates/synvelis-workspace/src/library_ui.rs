//! ALIB-UX-H — headless Asset Library browser/import view-model +
//! driver-neutral [`ViewSpec`] projection (synvelis#89).
//!
//! This module is the *presentation/read-model* layer for the remote-aware
//! Asset Library. It consumes the typed provider boundary
//! (`synvelis-library`: [`AssetProvider`], [`ProviderRegistry`],
//! [`import_verified`]) and projects browse/coverage/pin/preview/import
//! state into deterministic [`ViewSpec`] trees that Fake, Mock, and (later,
//! synvelis#114) GPUI drivers mount unchanged.
//!
//! Contract boundaries (AL-R-01..17, AL-T-R-01..06):
//!
//! - **Typed states stay typed.** `Unsupported`, `Offline`, `Missing`,
//!   `Stale`, `Partial`, `CursorInvalid`, `PermissionDenied`, and
//!   `Cancelled` are explicit wire states — never folded into an empty
//!   listing, `Pass`, or a generic error string.
//! - **Explicit targets only.** Every mutating action (`entry.pin`,
//!   `preview.*`, `import.submit`, `drag.begin`) names its locator
//!   verbatim; nothing infers a target from ambient selection.
//! - **Preview ≠ import.** A successful preview fetch lands in
//!   [`PreviewUiState::Ready`] and never mints an import job or a
//!   `CommittedLive` claim. `CommittedLive` is the project-commit
//!   receipt only — saved `HEAD`/`SavedRevision` stays a separate axis.
//! - **Pin ≠ import.** `entry.pin` produces [`PinUiState::Pinned`]
//!   evidence; it writes nothing to the project.
//! - **View-local state only.** [`LibraryViewState`] persists selection,
//!   cursors, preview/import/drag surfaces per view. Provider and
//!   project authority live behind the registry/controller ports —
//!   this module never fabricates catalog facts.
//!
//! Real GUI mount, real providers, network, credentials, and real data
//! are out of scope (synvelis#91/#114/#86 gates).

use std::fmt::Write as _;
use std::sync::Arc;

use ruviform_ui::view::{
    A11yRole, A11ySpec, ButtonSpec, CellValue, ComponentKey, ComponentSpec, ComponentVisualState,
    LabelSpec, PanelSpec, SplitSpec, TabSpec, TableSelectionSpec, TableSpec, TabsSelectionSpec,
    TabsSpec, ViewSpec,
};
use serde::{Deserialize, Serialize};
use synvelis_library::{
    AssetObservation, AssetProvider, Availability, BlobPublisher, BrowseEntry, BrowsePage,
    BrowseRequest, BrowseScope, CacheError, CatalogFetchMode, CatalogGeneration, Coverage,
    CredentialResolver, EntryFacts, EntryKind, FilterSpec, ImportError, ImportIntent,
    ImportOutcome, ImportRecoveryError, ImportStage, ImportStore, ImportTarget, LibraryCache,
    ObservedAt, OpaqueLocator, OpaquePageCursor, PinnedAssetRef, PreviewPlan, PrincipalId,
    ProjectBlobStore, ProvenanceRecord, ProviderCapabilities, ProviderContext, ProviderError,
    ProviderErrorKind, ProviderId, ProviderKind, ProviderRegistry, RemoteAssetRef, SearchQuery,
    SortSpec, import_verified, read_import_recovery, rebase_import,
};
use synvelis_player::{PreparedAudioClipImport, prepare_audio_clip_import};
use synvelis_project::{
    ClipId, ImportId, ProjectController, ProjectRevision, controller::ProjectBaselineIdentity,
};

/// Kebab-case wire tag for a [`ProviderErrorKind`] — matches the
/// [`LibraryReason::code`] spelling contract (`cursor-invalid`, not
/// `cursorinvalid`). `ProviderErrorKind` has no serde impl, so the
/// mapping is explicit and exhaustive.
fn kind_tag(kind: ProviderErrorKind) -> String {
    let tag = match kind {
        ProviderErrorKind::NotFound => "not-found",
        ProviderErrorKind::RevisionGone => "revision-gone",
        ProviderErrorKind::PermissionDenied => "permission-denied",
        ProviderErrorKind::AuthExpired => "auth-expired",
        ProviderErrorKind::CredentialMissing => "credential-missing",
        ProviderErrorKind::CredentialStoreUnavailable => "credential-store-unavailable",
        ProviderErrorKind::Offline => "offline",
        ProviderErrorKind::RateLimited => "rate-limited",
        ProviderErrorKind::TransientIo => "transient-io",
        ProviderErrorKind::UnsupportedCapability => "unsupported-capability",
        ProviderErrorKind::PreconditionFailed => "precondition-failed",
        ProviderErrorKind::SourceChanged => "source-changed",
        ProviderErrorKind::IntegrityMismatch => "integrity-mismatch",
        ProviderErrorKind::InvalidMedia => "invalid-media",
        ProviderErrorKind::BudgetExceeded => "budget-exceeded",
        ProviderErrorKind::Cancelled => "cancelled",
        ProviderErrorKind::CursorInvalid => "cursor-invalid",
        ProviderErrorKind::InvalidRequest => "invalid-request",
        ProviderErrorKind::TlsVerification => "tls-verification",
        ProviderErrorKind::Internal => "internal",
        // `ProviderErrorKind` is `#[non_exhaustive]` — future kinds
        // land here until they get an explicit tag.
        _ => "unknown",
    };
    tag.to_string()
}

/// Reverse of [`kind_tag`] — recognizes only provider-error-kind
/// tags, never `LibraryReason` codes (`stale-revision`,
/// `target-gone`, `corrupt`, `io`, `job-state`, `publish-failed` are
/// all deliberately absent, so a terminal reason produced by a
/// non-provider arm can never read as a provider fault).
fn provider_kind_from_tag(tag: &str) -> Option<ProviderErrorKind> {
    Some(match tag {
        "not-found" => ProviderErrorKind::NotFound,
        "revision-gone" => ProviderErrorKind::RevisionGone,
        "permission-denied" => ProviderErrorKind::PermissionDenied,
        "auth-expired" => ProviderErrorKind::AuthExpired,
        "credential-missing" => ProviderErrorKind::CredentialMissing,
        "credential-store-unavailable" => ProviderErrorKind::CredentialStoreUnavailable,
        "offline" => ProviderErrorKind::Offline,
        "rate-limited" => ProviderErrorKind::RateLimited,
        "transient-io" => ProviderErrorKind::TransientIo,
        "unsupported-capability" => ProviderErrorKind::UnsupportedCapability,
        "precondition-failed" => ProviderErrorKind::PreconditionFailed,
        "source-changed" => ProviderErrorKind::SourceChanged,
        "integrity-mismatch" => ProviderErrorKind::IntegrityMismatch,
        "invalid-media" => ProviderErrorKind::InvalidMedia,
        "budget-exceeded" => ProviderErrorKind::BudgetExceeded,
        "cancelled" => ProviderErrorKind::Cancelled,
        "cursor-invalid" => ProviderErrorKind::CursorInvalid,
        "invalid-request" => ProviderErrorKind::InvalidRequest,
        "tls-verification" => ProviderErrorKind::TlsVerification,
        "internal" => ProviderErrorKind::Internal,
        _ => return None,
    })
}

/// Kind tag for a non-provider [`CacheError`] — cache faults stay
/// typed diagnostics on the wire and are never reported as provider
/// error kinds (ALIB-CACHE-UX-1, synvelis#89).
fn cache_error_tag(e: &CacheError) -> String {
    match e {
        CacheError::Io { .. } => "cache-io",
        CacheError::Internal { .. } => "cache-internal",
        CacheError::LeaseExhausted => "cache-lease-exhausted",
        CacheError::FullDownloadRequired { .. } => "cache-full-download-required",
        CacheError::Provider(_) => "cache-provider",
    }
    .to_string()
}

/// Kebab-case provider-family tag for the wire (`other` carries its
/// label so distinct families stay distinct).
fn provider_kind_tag(kind: &synvelis_library::ProviderKind) -> String {
    let value = serde_json::to_value(kind).unwrap_or_default();
    let tag = value
        .get("kind")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("unknown")
        .to_string();
    match value.get("label").and_then(serde_json::Value::as_str) {
        Some(label) => format!("{tag}:{label}"),
        None => tag,
    }
}

// ── reason codes ────────────────────────────────────────────────────

/// Stable machine reason codes for the Asset Library surface. Labels are
/// prose for humans; these codes are the contract drivers/tests match on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub enum LibraryReason {
    /// The named provider is not registered.
    UnknownProvider,
    /// No provider is selected yet.
    NoProvider,
    /// The provider does not support the requested capability
    /// (search, pin, preview, ...). Never an empty result.
    UnsupportedCapability,
    /// The provider/backend is unreachable.
    Offline,
    /// The principal lacks permission.
    PermissionDenied,
    /// Credentials expired or were revoked.
    AuthExpired,
    /// The credential the operation needs is absent — re-authentication
    /// can supply it.
    CredentialMissing,
    /// The credential store itself cannot be used — unreachable,
    /// locked, or unsupported on this platform.
    CredentialStoreUnavailable,
    /// The object is missing on the provider.
    Missing,
    /// A page cursor failed validation (foreign provider, changed
    /// query/scope/principal, expired epoch, undecodable payload).
    CursorInvalid,
    /// The pinned revision moved or the fetch precondition failed.
    SourceChanged,
    /// Bytes diverged from the pin's verification evidence.
    IntegrityMismatch,
    /// A caller/context budget was exceeded.
    BudgetExceeded,
    /// The operation was cancelled.
    Cancelled,
    /// The project revision moved under the import intent.
    StaleRevision,
    /// The import is already fully applied, so the requested recovery
    /// mutation is unnecessary.
    AlreadyApplied,
    /// The import id replayed with a different intent digest.
    IntegrityConflict,
    /// The import target (track/lane/placement) is gone.
    TargetGone,
    /// The publish destination state is unknowable after
    /// reconciliation — inspect before retrying; never assume
    /// "not published".
    PublishIndeterminate,
    /// The request itself is malformed (bad locator, wrong params).
    Malformed,
    /// Anything else — detail carries the provider/import error kind.
    Internal,
}

impl LibraryReason {
    /// The kebab-case wire/stable code.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::UnknownProvider => "unknown-provider",
            Self::NoProvider => "no-provider",
            Self::UnsupportedCapability => "unsupported-capability",
            Self::Offline => "offline",
            Self::PermissionDenied => "permission-denied",
            Self::AuthExpired => "auth-expired",
            Self::CredentialMissing => "credential-missing",
            Self::CredentialStoreUnavailable => "credential-store-unavailable",
            Self::Missing => "missing",
            Self::CursorInvalid => "cursor-invalid",
            Self::SourceChanged => "source-changed",
            Self::IntegrityMismatch => "integrity-mismatch",
            Self::BudgetExceeded => "budget-exceeded",
            Self::Cancelled => "cancelled",
            Self::StaleRevision => "stale-revision",
            Self::AlreadyApplied => "already-applied",
            Self::IntegrityConflict => "integrity-conflict",
            Self::TargetGone => "target-gone",
            Self::PublishIndeterminate => "publish-indeterminate",
            Self::Malformed => "malformed",
            Self::Internal => "internal",
        }
    }
}

/// A typed fault surfaced by a library action — the machine `reason`
/// plus the provider/import error kind and human detail.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LibraryFault {
    /// Stable reason code.
    pub reason: LibraryReason,
    /// Provider/import error kind tag (e.g. `"cursor-invalid"`,
    /// `"stale-revision"`) when the fault originates below the view.
    pub kind: Option<String>,
    /// Human-readable detail — diagnostics only, never matched on.
    pub detail: String,
}

impl LibraryFault {
    /// A typed fault — op-level dispatch records faults with the same
    /// constructor `apply`-path code uses.
    #[must_use]
    pub fn new(reason: LibraryReason, kind: Option<String>, detail: impl Into<String>) -> Self {
        Self {
            reason,
            kind,
            detail: detail.into(),
        }
    }

    /// Maps a [`ProviderErrorKind`] to the typed reason.
    #[must_use]
    pub fn from_provider(kind: ProviderErrorKind, detail: impl Into<String>) -> Self {
        let reason = match kind {
            ProviderErrorKind::NotFound => LibraryReason::Missing,
            ProviderErrorKind::PermissionDenied => LibraryReason::PermissionDenied,
            ProviderErrorKind::AuthExpired => LibraryReason::AuthExpired,
            ProviderErrorKind::CredentialMissing => LibraryReason::CredentialMissing,
            ProviderErrorKind::CredentialStoreUnavailable => {
                LibraryReason::CredentialStoreUnavailable
            }
            ProviderErrorKind::Offline => LibraryReason::Offline,
            ProviderErrorKind::UnsupportedCapability => LibraryReason::UnsupportedCapability,
            ProviderErrorKind::PreconditionFailed
            | ProviderErrorKind::SourceChanged
            | ProviderErrorKind::RevisionGone => LibraryReason::SourceChanged,
            ProviderErrorKind::IntegrityMismatch => LibraryReason::IntegrityMismatch,
            ProviderErrorKind::BudgetExceeded => LibraryReason::BudgetExceeded,
            ProviderErrorKind::Cancelled => LibraryReason::Cancelled,
            ProviderErrorKind::CursorInvalid => LibraryReason::CursorInvalid,
            ProviderErrorKind::InvalidRequest => LibraryReason::Malformed,
            _ => LibraryReason::Internal,
        };
        Self::new(reason, Some(kind_tag(kind)), detail)
    }
}

// ── wire DTOs ───────────────────────────────────────────────────────

/// One provider connection as the selector lists it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProviderWire {
    /// Tagged provider id (`"provider-<32hex>"` shape via `ProviderId`).
    pub id: String,
    /// Provider family tag.
    pub kind: String,
    /// Human-readable connection name.
    pub display_name: String,
    /// The provider's declared capabilities verbatim — every entry
    /// keeps its `supported`/`unsupported{reason}` tag, so an
    /// unsupported search/pin/preview is typed, never implied.
    pub capabilities: ProviderCapabilities,
}

/// One browse entry projected to the wire — the library's
/// `AssetObservation`/`Availability` types serialize verbatim, so
/// `observed`/`inferred`/`unknown{reason}`/`stale{reason}` and
/// `available`/`missing{detail}`/`offline`/`unavailable{reason}` stay
/// typed end-to-end. A stale byte length is never shown as fresh.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BrowseEntryWire {
    /// Provider-internal locator (opaque, returned verbatim).
    pub locator: String,
    /// Display name.
    pub display_name: String,
    /// `asset` or `container`.
    pub kind: EntryKind,
    /// Typed availability — `missing`/`offline`/`unavailable` carry
    /// their reasons.
    pub availability: Availability,
    /// Whether the entry is reached through a symbolic link.
    pub via_symlink: bool,
    /// Observed byte length — `unknown{reason}`/`stale{reason}` stay
    /// distinct from a fresh observed value.
    pub byte_len: AssetObservation<u64>,
    /// Observed modification time — same observation contract.
    pub modified: AssetObservation<ObservedAt>,
}

/// A stat result projected to the wire — the full fact bundle and
/// provenance records, not a flattened summary.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StatWire {
    /// The locator stat addressed.
    pub locator: String,
    /// Typed availability.
    pub availability: Availability,
    /// Observed entry facts (media facts stay `unknown` until probed).
    pub facts: EntryFacts,
    /// Provenance records observed on the asset.
    pub provenance: Vec<ProvenanceRecord>,
}

/// Pin evidence state — `Pinned` carries the typed proof tag.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "kebab-case", deny_unknown_fields)]
pub enum PinUiState {
    /// Nothing pinned for the current selection.
    #[default]
    Idle,
    /// A pin was produced — `proof` is `immutable-object` or
    /// `conditional-strong`, `object` the provider object identity,
    /// `proof_revision` the pinned revision/validator evidence so two
    /// pins of the same object at different revisions stay distinct.
    Pinned {
        /// Proof tag.
        proof: String,
        /// Provider object identity string.
        object: String,
        /// The pin's revision/validator evidence (immutable revision
        /// key or strong token value).
        #[serde(default)]
        proof_revision: String,
        /// Expected byte length at pin time, when reported.
        expected_size: Option<u64>,
    },
    /// Pinning is not supported by this provider/asset.
    Unsupported {
        /// Why (provider capability reason tag or error kind).
        reason: String,
    },
    /// Pinning failed with a typed fault.
    Failed {
        /// Machine reason code.
        reason: String,
        /// Detail.
        detail: String,
    },
}

/// Preview surface state — `Ready` is *not* a verified import.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "kebab-case", deny_unknown_fields)]
pub enum PreviewUiState {
    /// No preview activity.
    #[default]
    Idle,
    /// A plan was computed — `bounded` bytes may fetch without
    /// consent; `consent-required` needs `allow_full_object`;
    /// `over-budget` refuses regardless.
    PlanReady {
        /// Plan tag: `bounded`/`consent-required`/`over-budget`.
        plan: String,
        /// Bytes the fetch would deliver when known.
        bytes: Option<u64>,
    },
    /// A bounded preview fetch completed — unverified observation
    /// bytes, explicitly not an import.
    Ready {
        /// Bytes delivered.
        byte_len: u64,
        /// Whether bytes came from a verified cache lease.
        cached: bool,
    },
    /// A preview fetch job is queued or running — the ledger entry
    /// `job_key` carries progress for `syn.library.jobs`.
    InFlight {
        /// Ledger job key (`preview:<view-instance>`).
        job_key: String,
    },
    /// The fetch was cancelled mid-flight.
    Cancelled,
    /// The fetch/plan failed with a typed fault.
    Failed {
        /// Machine reason code.
        reason: String,
        /// Detail.
        detail: String,
    },
}

/// Import surface state. `CommittedLive` is the project-commit
/// receipt — saved `HEAD`/`SavedRevision` is a separate axis and is
/// never implied here.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "kebab-case", deny_unknown_fields)]
pub enum ImportUiState {
    /// No import activity.
    #[default]
    Idle,
    /// An import committed to the live project — carries the receipt.
    CommittedLive {
        /// Idempotency key.
        import_id: String,
        /// Committed asset id (tagged).
        asset_id: String,
        /// Committed source id (tagged).
        source_id: String,
        /// Committed clip id when a target placement was given.
        clip_id: Option<String>,
        /// Project revision the commit landed at.
        revision: u64,
        /// Content digest hex of the verified bytes.
        content_digest: String,
        /// Byte length.
        byte_len: u64,
        /// `true` when the same import id replayed idempotently.
        reused: bool,
    },
    /// The project revision moved under the intent — recoverable via
    /// explicit `import.rebase` + `import.retry`.
    StaleRevision {
        /// Import id awaiting rebase.
        import_id: String,
        /// The revision the intent was pinned to.
        expected: u64,
        /// The live revision observed at failure.
        actual: u64,
    },
    /// Import failed with a typed fault.
    Failed {
        /// Machine reason code.
        reason: String,
        /// Detail.
        detail: String,
    },
    /// An import job is queued or running — stage rides the ledger
    /// projection (`fetching`/`verifying`/`materializing`/
    /// `commit-pending`); the commit receipt still arrives only as
    /// `CommittedLive`.
    InFlight {
        /// Ledger job key (`import:<tagged-import-id>`).
        job_key: String,
        /// Idempotency key of the in-flight job (tagged).
        import_id: String,
        /// Latest UX stage the worker/manifest reported.
        stage: String,
    },
    /// The job failed but the durable manifest survives at `stage` —
    /// `import.retry` (or a fresh `import.submit`) converges without
    /// redoing completed stages. Distinct from `Failed`: recovery is
    /// a resume, not a restart.
    Recoverable {
        /// Machine reason code.
        reason: String,
        /// Durable stage the manifest reached (`started`/`staged`/
        /// `verified`/`published`).
        stage: String,
        /// Detail.
        detail: String,
    },
    /// The import was cancelled.
    Cancelled,
}

/// Drag surface state — a pending ghost only. No project asset,
/// source, or clip record exists until verified import + commit.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "kebab-case", deny_unknown_fields)]
pub enum DragUiState {
    /// No drag in flight.
    #[default]
    Idle,
    /// A drag ghost is pending — carries the source locator and
    /// display name; drop targets are the caller's concern.
    Ghost {
        /// Source locator being dragged.
        locator: String,
        /// Display name shown on the ghost.
        display_name: String,
    },
}

/// Per-view library state — the view-local half of the model.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LibraryViewState {
    /// Selected provider id (tagged) — `None` until `provider.select`.
    pub provider: Option<String>,
    /// Current browse scope locator (`None` = provider root).
    pub scope_locator: Option<String>,
    /// Accumulated browse entries (page order).
    pub entries: Vec<BrowseEntryWire>,
    /// Continuation cursor for `browse.more` (`null` = exhausted).
    pub next_cursor: Option<String>,
    /// Coverage of the accumulated listing. Appending a pinned page
    /// cannot clear degradation observed before it.
    pub coverage: Option<String>,
    /// Active search text (`None` = plain browse listing).
    pub search_text: Option<String>,
    /// Selected entry locator.
    pub selected_locator: Option<String>,
    /// Last stat for the selection.
    pub stat: Option<StatWire>,
    /// Pin surface state.
    pub pin: PinUiState,
    /// Preview surface state.
    pub preview: PreviewUiState,
    /// Import surface state.
    pub import: ImportUiState,
    /// Drag surface state.
    pub drag: DragUiState,
    /// Last typed fault (cleared by the next successful action).
    pub fault: Option<LibraryFault>,
}

// ── actions ─────────────────────────────────────────────────────────

/// One library action. Every mutating variant carries its target
/// locator explicitly — ambient selection is never an implicit target.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "action", deny_unknown_fields)]
#[non_exhaustive]
pub enum LibraryAction {
    /// Select a registered provider by tagged id.
    #[serde(rename = "provider.select")]
    ProviderSelect {
        /// Tagged provider id.
        provider: String,
    },
    /// Re-list the current scope from the root cursor.
    #[serde(rename = "browse.refresh")]
    BrowseRefresh {},
    /// Descend into a container locator (explicit scope change).
    #[serde(rename = "browse.scope")]
    BrowseScope {
        /// Container locator to scope under.
        locator: String,
    },
    /// Fetch the next page via the stored opaque cursor.
    #[serde(rename = "browse.more")]
    BrowseMore {},
    /// Provider-side search for `text` in the current scope.
    #[serde(rename = "search.set")]
    SearchSet {
        /// Free-text query.
        text: String,
    },
    /// Clear the search and return to plain browse.
    #[serde(rename = "search.clear")]
    SearchClear {},
    /// Select an entry and stat it for the inspector.
    #[serde(rename = "entry.select")]
    EntrySelect {
        /// Entry locator.
        locator: String,
    },
    /// Re-stat the selected (or named) entry.
    #[serde(rename = "entry.stat")]
    EntryStat {
        /// Entry locator.
        locator: String,
    },
    /// Pin an entry's asset to a fetchable revision.
    #[serde(rename = "entry.pin")]
    EntryPin {
        /// Entry locator.
        locator: String,
    },
    /// Compute the preview plan for an entry.
    #[serde(rename = "preview.plan")]
    PreviewPlan {
        /// Entry locator.
        locator: String,
        /// Explicit consent to a whole-object fetch.
        #[serde(default)]
        allow_full_object: bool,
    },
    /// Fetch a bounded preview for an entry (synchronous on the
    /// caller's thread; honors the cooperative cancel token between
    /// read chunks so a later job-thread driver can cancel mid-flight
    /// without contract changes).
    #[serde(rename = "preview.fetch")]
    PreviewFetch {
        /// Entry locator — explicit target, never inferred from the
        /// current selection.
        locator: String,
        /// Explicit consent to a whole-object fetch.
        #[serde(default)]
        allow_full_object: bool,
    },
    /// Cancel an in-flight preview fetch.
    #[serde(rename = "preview.cancel")]
    PreviewCancel {},
    /// Submit a verified import. `locator` names the asset explicitly;
    /// `import_id` is the idempotency key; `expected_project_revision`
    /// pins the project CAS base (`null` = live revision at submit).
    #[serde(rename = "import.submit")]
    ImportSubmit {
        /// Idempotency key — u128 raw or tagged `"import-<32hex>"`.
        import_id: serde_json::Value,
        /// Asset locator to pin + import.
        locator: String,
        /// Expected project revision (defaults to live).
        #[serde(default)]
        expected_project_revision: Option<u64>,
        /// Explicit consent to a whole-object fetch when the pin
        /// reports no bounded path.
        #[serde(default)]
        allow_full_object: bool,
        /// Optional clip target (track/lane/placement/playback).
        /// Boxed: `ImportTargetWire` carries two `serde_json::Value`s
        /// whose size grows under feature unification (e.g. gpui's
        /// `preserve_order`), which would otherwise make this variant
        /// dominate the enum (`clippy::large_enum_variant`).
        #[serde(default)]
        target: Option<Box<ImportTargetWire>>,
    },
    /// Cooperatively cancel an in-flight preview fetch or import job
    /// — the `CancelRequested` → `Cancelled` transition is projected
    /// through the job ledger, never collapsed into `Failed` or an
    /// empty result. One of `import_id`/`job_key` addresses the job;
    /// either may name a job spawned by a *different* view/window —
    /// the ledger, not the spawning model, owns the job.
    #[serde(rename = "import.cancel")]
    ImportCancel {
        /// Import id (same form `import.submit` takes) — resolved to
        /// the `import:<tagged>` ledger key.
        #[serde(default)]
        import_id: Option<serde_json::Value>,
        /// Verbatim ledger job key — how `syn.library.jobs` entries
        /// are addressed (preview jobs included).
        #[serde(default)]
        job_key: Option<String>,
    },
    /// Rebase a stale import to the current live revision, then the
    /// caller retries with `ImportRetry`.
    #[serde(rename = "import.rebase")]
    ImportRebase {
        /// Import id to rebase.
        import_id: serde_json::Value,
        /// New expected project revision.
        expected_project_revision: u64,
    },
    /// Retry a failed/stale/recoverable import intent. `import_id` is
    /// optional for backwards compatibility: absent means the view's
    /// pending intent; present means adopt the validated durable
    /// manifest for exactly that import after restart/provider switching.
    #[serde(rename = "import.retry")]
    ImportRetry {
        /// Optional explicit import id — u64 raw or tagged
        /// `"import-<32hex>"`.
        #[serde(default)]
        import_id: Option<serde_json::Value>,
    },
    /// Dismiss the current import surface state.
    #[serde(rename = "import.dismiss")]
    ImportDismiss {},
    /// Begin a drag — emits a ghost only; no project mutation.
    #[serde(rename = "drag.begin")]
    DragBegin {
        /// Entry locator being dragged.
        locator: String,
    },
    /// Drop the pending drag ghost.
    #[serde(rename = "drag.drop")]
    DragDrop {},
}

/// Wire form of [`ImportTarget`] — track/lane ids as tagged strings,
/// placement/playback carried as their serde forms.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImportTargetWire {
    /// Tagged track id.
    pub track_id: String,
    /// Tagged lane id.
    pub lane_id: String,
    /// Clip placement (serde form of [`synvelis_project::ClipPlacement`]).
    pub placement: serde_json::Value,
    /// Clip playback (serde form of [`synvelis_project::ClipPlayback`]).
    pub playback: serde_json::Value,
}

// ── import ports ────────────────────────────────────────────────────

/// The backend ports a verified import needs, borrowed for one call.
/// The app layer owns the `ImportStore`, blob store, publisher, and
/// `ProjectController`; the view model never invents them.
pub struct LibraryImportPorts<'a> {
    /// Durable import manifest/staging store.
    pub store: &'a ImportStore,
    /// Project blob store port.
    pub blobs: &'a dyn ProjectBlobStore,
    /// Blob publisher port.
    pub publisher: &'a dyn BlobPublisher,
}

// ── view model ──────────────────────────────────────────────────────

/// The catalog generation token for live providers — they expose no
/// caller-visible revision, so the index key is constant and
/// freshness is owned by the cache TTL plus `browse.refresh`'s
/// `ForceRefresh` (ALIB-CACHE-UX-1, synvelis#89).
const LIVE_CATALOG_GENERATION: CatalogGeneration = CatalogGeneration(0);

/// The headless Asset Library view model for one view instance.
///
/// Owns the provider registry handle, the principal scope, and the
/// per-view [`LibraryViewState`]. Provider calls are blocking and run
/// on the caller's (non-RT) thread — the app layer invokes them
/// synchronously inside service ops for this headless slice; the
/// preview fetch still honors a cooperative cancel token between read
/// chunks so a later job-thread driver can cancel mid-flight without
/// contract changes.
pub struct LibraryViewModel {
    registry: Arc<ProviderRegistry>,
    principal: PrincipalId,
    state: LibraryViewState,
    // Issued by the owning LibraryViews; None permanently disables
    // positional selection if this epoch or revision space is exhausted.
    model_epoch: u64,
    listing_revision: Option<u64>,
    // Only the producer of the visible surface may complete it. An epoch
    // is the app ledger's request sequence (never a row index or UI key).
    preview_asset: Option<RemoteAssetRef>,
    preview_epoch: Option<u64>,
    /// The Inspector pin is evidence for an explicit locator, not for
    /// whichever entry happens to be selected. Provider changes clear it.
    pin_locator: Option<String>,
    /// Complete fetch evidence behind the displayed pin, never reconstructed from UI text.
    displayed_pin: Option<PinnedAssetRef>,
    /// Cooperative cancel for an in-flight preview fetch.
    preview_cancel: synvelis_library::CancellationToken,
    /// The pinned ref + intent of the last import attempt, kept so
    /// `import.retry`/`import.rebase` replay the same digest.
    pending_import: Option<(PinnedAssetRef, ImportIntent)>,
    /// App-owned credential resolver shared into every provider
    /// context this model builds. `None` leaves provider calls
    /// credentialless; remote providers then fail typed instead of
    /// receiving a substitute secret.
    credentials: Option<Arc<dyn CredentialResolver>>,
    /// Optional catalog cache (ALIB-03, synvelis#89) shared by every
    /// view's browse/search. `None` — or a cache-exempt provider kind
    /// — keeps the exact direct provider path.
    cache: Option<Arc<LibraryCache>>,
}

impl LibraryViewModel {
    /// A model over `registry` acting as `principal`.
    #[must_use]
    pub fn new(registry: Arc<ProviderRegistry>, principal: PrincipalId) -> Self {
        Self {
            registry,
            principal,
            state: LibraryViewState::default(),
            model_epoch: 0,
            listing_revision: Some(0),
            preview_asset: None,
            preview_epoch: None,
            pin_locator: None,
            displayed_pin: None,
            preview_cancel: synvelis_library::CancellationToken::new(),
            pending_import: None,
            credentials: None,
            cache: None,
        }
    }

    /// Shares the app-owned credential resolver into contexts built
    /// after this call. The resolver itself remains owned by the app;
    /// models retain only the same `Arc` handle.
    pub fn set_credentials(&mut self, credentials: Option<Arc<dyn CredentialResolver>>) {
        self.credentials = credentials;
    }

    /// Shares the app-owned catalog cache into this model's
    /// browse/search calls. Models materialized after a backend
    /// (re)bind pick up the backend's cache; an already-materialized
    /// model keeps the cache it was built with — the same lifetime
    /// rule the registry follows.
    pub fn set_cache(&mut self, cache: Option<Arc<LibraryCache>>) {
        self.cache = cache;
    }

    /// The view-local state (read-only projection source).
    #[must_use]
    pub fn state(&self) -> &LibraryViewState {
        &self.state
    }

    /// The recorded pending intent's import id — `import.retry`'s
    /// ledger key source (the job key derives from the durable
    /// idempotency key, not the view).
    #[must_use]
    pub fn pending_import_id(&self) -> Option<ImportId> {
        self.pending_import.as_ref().map(|(_, i)| i.import_id)
    }

    /// Records a typed fault from op-level dispatch — job-path
    /// validation errors land identically to `apply`-path faults.
    pub fn set_fault(&mut self, fault: LibraryFault) {
        self.state.fault = Some(fault);
    }

    /// The registered provider descriptors, in registry order.
    #[must_use]
    pub fn providers(&self) -> Vec<ProviderWire> {
        provider_wires(&self.registry)
    }

    /// Applies one action. `ports`/`controller` are required only by
    /// `ImportSubmit`/`ImportRebase`/`ImportRetry` — every other action
    /// is provider-read-only and needs neither.
    ///
    /// # Errors
    /// Never — failures land in [`LibraryViewState::fault`] or the
    /// typed surface states; the return value is the post-action
    /// snapshot for the caller's convenience.
    pub fn apply(
        &mut self,
        action: &LibraryAction,
        ports: Option<&LibraryImportPorts<'_>>,
        controller: Option<&mut ProjectController>,
    ) {
        self.state.fault = None;
        match action {
            LibraryAction::ProviderSelect { provider } => self.provider_select(provider),
            LibraryAction::BrowseRefresh {} => self.browse_refresh(),
            LibraryAction::BrowseScope { locator } => self.browse_scope(locator),
            LibraryAction::BrowseMore {} => self.browse_more(),
            LibraryAction::SearchSet { text } => self.search_set(text),
            LibraryAction::SearchClear {} => self.search_clear(),
            LibraryAction::EntrySelect { locator } => self.entry_select(locator),
            LibraryAction::EntryStat { locator } => self.entry_stat(locator),
            LibraryAction::EntryPin { locator } => self.entry_pin(locator),
            LibraryAction::PreviewPlan {
                locator,
                allow_full_object,
            } => self.preview_plan(locator, *allow_full_object),
            LibraryAction::PreviewFetch {
                locator,
                allow_full_object,
            } => self.preview_fetch(locator, *allow_full_object),
            LibraryAction::PreviewCancel {} => self.preview_cancel(),
            LibraryAction::ImportSubmit {
                import_id,
                locator,
                expected_project_revision,
                allow_full_object,
                target,
            } => self.import_submit(
                import_id,
                locator,
                *expected_project_revision,
                *allow_full_object,
                target.as_deref(),
                ports,
                controller,
            ),
            LibraryAction::ImportRebase {
                import_id,
                expected_project_revision,
            } => self.import_rebase(import_id, *expected_project_revision, ports, controller),
            LibraryAction::ImportRetry { import_id } => {
                self.import_retry(import_id.as_ref(), ports, controller);
            }
            // Job cancel lives in the app-owned ledger (`LibraryViews
            // ::jobs`) — the op layer resolves the target and raises
            // the entry's cooperative token; the ledger terminal then
            // materializes `Cancelled` on the *spawning* view. At bare
            // model scope there is no ledger, so the only honest local
            // projection is `Cancelled` on this view's own surface.
            LibraryAction::ImportCancel { .. } => {
                self.state.import = ImportUiState::Cancelled;
            }
            LibraryAction::ImportDismiss {} => self.state.import = ImportUiState::Idle,
            LibraryAction::DragBegin { locator } => self.drag_begin(locator),
            LibraryAction::DragDrop {} => self.state.drag = DragUiState::Idle,
        }
    }

    /// The current provider, or a typed `NoProvider`/`UnknownProvider`
    /// fault recorded on the state.
    fn provider(&mut self) -> Result<Arc<dyn AssetProvider>, ()> {
        let Some(tagged) = &self.state.provider else {
            self.state.fault = Some(LibraryFault::new(
                LibraryReason::NoProvider,
                None,
                "no provider selected",
            ));
            return Err(());
        };
        let id = ProviderId::from_tagged(tagged).map_err(|e| {
            self.state.fault = Some(LibraryFault::new(
                LibraryReason::Malformed,
                None,
                format!("stored provider id malformed: {e}"),
            ));
        })?;
        self.provider_for(id)
    }

    /// Resolves a provider by the authoritative id carried in a pin or
    /// selected state. Recovery intentionally uses the pin's provider,
    /// never whatever provider happens to be selected after restart.
    fn provider_for(&mut self, id: ProviderId) -> Result<Arc<dyn AssetProvider>, ()> {
        let tagged = id.to_tagged();
        self.registry.get(&id).ok_or_else(|| {
            self.state.fault = Some(LibraryFault::new(
                LibraryReason::UnknownProvider,
                None,
                format!("provider {tagged} not registered"),
            ));
        })
    }

    fn provider_id(&self) -> Option<ProviderId> {
        self.state
            .provider
            .as_deref()
            .and_then(|t| ProviderId::from_tagged(t).ok())
    }

    /// A fresh provider context — every non-preview call gets its own
    /// cancel token so a `preview.cancel` can never leak cancellation
    /// into browse/stat/pin/import calls.
    fn context(&self) -> ProviderContext {
        let mut cx = ProviderContext::new(self.principal.clone());
        cx.credentials.clone_from(&self.credentials);
        cx
    }

    /// The preview-scoped context — the only call family that carries
    /// the model's cooperative preview cancel token.
    fn preview_context(&self) -> ProviderContext {
        let mut cx = self.context();
        cx.cancel = self.preview_cancel.clone();
        cx
    }

    fn fail_provider(&mut self, e: &ProviderError) {
        self.state.fault = Some(LibraryFault::from_provider(e.kind(), e.detail()));
    }

    /// Maps a catalog-path error: provider faults pass through
    /// [`Self::fail_provider`] verbatim; cache-internal faults land as
    /// typed `internal` diagnostics — never fabricated provider
    /// errors (ALIB-CACHE-UX-1, synvelis#89).
    fn fail_catalog(&mut self, e: &CacheError) {
        match e.provider_error() {
            Some(pe) => self.fail_provider(pe),
            None => {
                self.state.fault = Some(LibraryFault::new(
                    LibraryReason::Internal,
                    Some(cache_error_tag(e)),
                    e.to_string(),
                ));
            }
        }
    }

    /// The cache facade for `provider`'s catalog calls — `None` when
    /// no cache is bound *or* the provider kind is cache-exempt.
    /// `ProjectAssetsProvider` stays direct: its catalog revision is
    /// the live project session's and generation ownership for it is
    /// undesigned (synvelis#89) — caching it under the live-provider
    /// generation could serve a stale project catalog across edits.
    /// It keeps the direct path until a revision pin exists.
    fn catalog_cache(&self, provider: &dyn AssetProvider) -> Option<&Arc<LibraryCache>> {
        if provider.kind() == ProviderKind::ProjectAssets {
            return None;
        }
        self.cache.as_ref()
    }

    /// One browse page fetch — through the bound cache when the
    /// provider is cache-eligible, else the direct provider call.
    /// Both arms produce [`CacheError`] so provider faults map
    /// verbatim downstream.
    fn catalog_browse(
        &self,
        provider: &Arc<dyn AssetProvider>,
        req: &BrowseRequest,
        mode: CatalogFetchMode,
        cx: &ProviderContext,
    ) -> Result<BrowsePage, CacheError> {
        match self.catalog_cache(provider.as_ref()) {
            Some(cache) => {
                cache.browse_with_mode(provider.as_ref(), req, LIVE_CATALOG_GENERATION, mode, cx)
            }
            None => provider.browse(req, cx).map_err(CacheError::from),
        }
    }

    /// [`Self::catalog_browse`] for provider-side search.
    fn catalog_search(
        &self,
        provider: &Arc<dyn AssetProvider>,
        query: &SearchQuery,
        mode: CatalogFetchMode,
        cx: &ProviderContext,
    ) -> Result<BrowsePage, CacheError> {
        match self.catalog_cache(provider.as_ref()) {
            Some(cache) => {
                cache.search_with_mode(provider.as_ref(), query, LIVE_CATALOG_GENERATION, mode, cx)
            }
            None => provider.search(query, cx).map_err(CacheError::from),
        }
    }

    fn invalidate_listing(&mut self) {
        self.listing_revision = self.listing_revision.and_then(|n| n.checked_add(1));
    }

    fn selection_target(&self) -> Option<TableSelectionSpec> {
        self.listing_revision.map(|revision| TableSelectionSpec {
            target: format!(
                "synvelis.library.entries.v1:{}:{revision}",
                self.model_epoch
            ),
        })
    }

    fn reset_preview(&mut self) {
        self.preview_asset = None;
        self.preview_epoch = None;
        self.state.preview = PreviewUiState::Idle;
    }

    // A provider switch or removal invalidates all view-local source
    // projections. The committed receipt remains project truth.
    fn clear_provider_projection(&mut self) {
        self.invalidate_listing();
        self.state.entries.clear();
        self.state.next_cursor = None;
        self.state.coverage = None;
        self.state.search_text = None;
        self.state.selected_locator = None;
        self.state.stat = None;
        self.pin_locator = None;
        self.displayed_pin = None;
        self.state.pin = PinUiState::Idle;
        self.reset_preview();
        self.state.drag = DragUiState::Idle;
        self.state.scope_locator = None;
        self.pending_import = None;
        if !matches!(self.state.import, ImportUiState::CommittedLive { .. }) {
            self.state.import = ImportUiState::Idle;
        }
    }

    fn provider_select(&mut self, provider: &str) {
        match ProviderId::from_tagged(provider) {
            Ok(id) => {
                if self.registry.get(&id).is_none() {
                    self.state.fault = Some(LibraryFault::new(
                        LibraryReason::UnknownProvider,
                        None,
                        format!("provider {provider} not registered"),
                    ));
                    return;
                }
                self.state.provider = Some(provider.to_string());
                self.clear_provider_projection();
            }
            Err(e) => {
                self.state.fault = Some(LibraryFault::new(
                    LibraryReason::Malformed,
                    None,
                    format!("provider id malformed: {e}"),
                ));
            }
        }
    }

    fn asset_for(&mut self, locator: &str) -> Result<RemoteAssetRef, ()> {
        // Records the NoProvider/UnknownProvider fault when unset.
        self.provider()?;
        let provider = self.provider_id().ok_or(())?;
        let locator = OpaqueLocator::new(locator.to_string()).map_err(|e| {
            self.state.fault = Some(LibraryFault::new(
                LibraryReason::Malformed,
                None,
                format!("locator malformed: {e}"),
            ));
        })?;
        Ok(RemoteAssetRef { provider, locator })
    }

    fn scope(&self) -> BrowseScope {
        match &self.state.scope_locator {
            Some(loc) => OpaqueLocator::new(loc.clone()).map_or(BrowseScope::Root, |locator| {
                BrowseScope::Locator { locator }
            }),
            None => BrowseScope::Root,
        }
    }

    fn browse_request(&self, cursor: Option<OpaquePageCursor>) -> BrowseRequest {
        BrowseRequest {
            scope: self.scope(),
            page_limit: 64,
            cursor,
            sort: SortSpec::default(),
            filter: FilterSpec::default(),
        }
    }

    /// Runs the active listing mode — search while `search_text` is
    /// set, browse otherwise — so refresh/more/scope never silently
    /// switch result sets underneath the user. `mode` is the catalog
    /// fetch mode: only `browse.refresh` passes
    /// [`CatalogFetchMode::ForceRefresh`]; navigation and cursor
    /// continuation stay `Normal` (cursor pages never refresh inside
    /// the cache either).
    fn run_browse(&mut self, append: bool, mode: CatalogFetchMode) {
        if self.state.search_text.is_some() {
            self.run_search(append, mode);
            return;
        }
        let Ok(provider) = self.provider() else {
            return;
        };
        let cursor = if append {
            self.state
                .next_cursor
                .as_deref()
                .and_then(|c| OpaquePageCursor::new(c.to_string()).ok())
        } else {
            None
        };
        let req = self.browse_request(cursor);
        let cx = self.context();
        match self.catalog_browse(&provider, &req, mode, &cx) {
            Ok(page) => self.apply_page(page, append),
            Err(e) => self.fail_catalog(&e),
        }
    }

    /// Search continuation/refresh — same cursor discipline as browse:
    /// `append` resumes from the stored cursor, otherwise the first
    /// page replaces the listing. The typed unsupported fault is
    /// raised here too so `browse.more` on a search listing cannot
    /// bypass the capability gate `search.set` applied.
    fn run_search(&mut self, append: bool, mode: CatalogFetchMode) {
        let Some(text) = self.state.search_text.clone() else {
            return;
        };
        let Ok(provider) = self.provider() else {
            return;
        };
        if !provider.capabilities(None).search.is_supported() {
            self.unsupported_search();
            return;
        }
        let cursor = if append {
            self.state
                .next_cursor
                .as_deref()
                .and_then(|c| OpaquePageCursor::new(c.to_string()).ok())
        } else {
            None
        };
        let query = SearchQuery {
            text,
            scope: self.scope(),
            page_limit: 64,
            cursor,
        };
        let cx = self.context();
        match self.catalog_search(&provider, &query, mode, &cx) {
            Ok(page) => self.apply_page(page, append),
            Err(e) => self.fail_catalog(&e),
        }
    }

    fn unsupported_search(&mut self) {
        self.state.fault = Some(LibraryFault::new(
            LibraryReason::UnsupportedCapability,
            Some("search".to_string()),
            "provider does not support search",
        ));
    }

    fn apply_page(&mut self, page: BrowsePage, append: bool) {
        self.invalidate_listing();
        if !append {
            self.state.entries.clear();
        }
        self.state
            .entries
            .extend(page.entries.iter().map(entry_wire));
        self.state.next_cursor = page.next_cursor.map(|c| c.to_string());
        // A pinned continuation does not re-observe the provider. A
        // fresh/partial page cannot establish recovery of earlier
        // degraded rows; TTL expiry also cannot clear observed offline.
        // A replacement page starts a new listing as before.
        let preserve_degraded = append
            && matches!(
                (self.state.coverage.as_deref(), page.coverage),
                (
                    Some("offline-cached"),
                    Coverage::Complete | Coverage::Partial | Coverage::Stale
                ) | (Some("stale"), Coverage::Complete | Coverage::Partial)
            );
        if !preserve_degraded {
            self.state.coverage = Some(coverage_tag(page.coverage).to_string());
        }
    }

    /// `browse.refresh` is the explicit revalidation gesture — it
    /// forces a provider re-walk through the cache's
    /// [`CatalogFetchMode::ForceRefresh`] (fresh-hit bypass, aged
    /// snapshot still serves on provider failure). Every other
    /// listing path stays `Normal` so navigation and paging reuse a
    /// TTL-fresh index instead of re-scanning.
    fn browse_refresh(&mut self) {
        self.run_browse(false, CatalogFetchMode::ForceRefresh);
    }

    fn browse_scope(&mut self, locator: &str) {
        if let Err(e) = OpaqueLocator::new(locator.to_string()) {
            self.state.fault = Some(LibraryFault::new(
                LibraryReason::Malformed,
                None,
                format!("scope locator malformed: {e}"),
            ));
            return;
        }
        self.state.scope_locator = Some(locator.to_string());
        self.invalidate_listing();
        // A scope change makes the current listing wrong-label data —
        // drop it up front so a failed re-list shows empty+fault,
        // never old-scope rows under the new scope.
        self.state.entries.clear();
        self.state.next_cursor = None;
        self.state.coverage = None;
        self.run_browse(false, CatalogFetchMode::Normal);
    }

    fn browse_more(&mut self) {
        if self.state.next_cursor.is_none() {
            self.state.fault = Some(LibraryFault::new(
                LibraryReason::Malformed,
                None,
                "browse.more with no continuation cursor",
            ));
            return;
        }
        self.run_browse(true, CatalogFetchMode::Normal);
    }

    fn search_set(&mut self, text: &str) {
        let Ok(provider) = self.provider() else {
            return;
        };
        let caps = provider.capabilities(None);
        if !caps.search.is_supported() {
            // Typed unsupported — never an empty listing, and the
            // search mode is not entered.
            self.unsupported_search();
            return;
        }
        // Enter search mode only on a successful first page — a
        // failed search must not leave browse rows labeled as search
        // results, nor feed a browse cursor into `SearchQuery` on the
        // next `browse.more`.
        let query = SearchQuery {
            text: text.to_string(),
            scope: self.scope(),
            page_limit: 64,
            cursor: None,
        };
        let cx = self.context();
        match self.catalog_search(&provider, &query, CatalogFetchMode::Normal, &cx) {
            Ok(page) => {
                self.state.search_text = Some(text.to_string());
                self.apply_page(page, false);
            }
            Err(e) => self.fail_catalog(&e),
        }
    }

    fn search_clear(&mut self) {
        self.invalidate_listing();
        self.state.search_text = None;
        // Same wrong-label rule as `browse.scope`: search rows must
        // not linger under the browse-mode label if the re-list fails.
        self.state.entries.clear();
        self.state.next_cursor = None;
        self.state.coverage = None;
        self.run_browse(false, CatalogFetchMode::Normal);
    }

    fn entry_select(&mut self, locator: &str) {
        if self.asset_for(locator).is_ok() {
            if self.pin_locator.as_deref() != Some(locator) {
                self.pin_locator = None;
                self.displayed_pin = None;
                self.state.pin = PinUiState::Idle;
            }
            if self.preview_asset.as_ref().map(|a| a.locator.as_str()) != Some(locator) {
                self.reset_preview();
            }
            self.state.selected_locator = Some(locator.to_string());
            self.entry_stat(locator);
        }
    }

    fn entry_stat(&mut self, locator: &str) {
        let Ok(provider) = self.provider() else {
            return;
        };
        let Ok(asset) = self.asset_for(locator) else {
            return;
        };
        let cx = self.context();
        match provider.stat(&asset, &cx) {
            Ok(stat) => {
                self.state.stat = Some(StatWire {
                    locator: locator.to_string(),
                    availability: stat.availability.clone(),
                    facts: stat.facts.clone(),
                    provenance: stat.provenance.clone(),
                });
            }
            Err(e) => {
                // A failed re-stat must not leave the previous
                // entry's facts on display under the new locator.
                self.state.stat = None;
                self.fail_provider(&e);
            }
        }
    }

    fn entry_pin(&mut self, locator: &str) {
        let Ok(provider) = self.provider() else {
            return;
        };
        let Ok(asset) = self.asset_for(locator) else {
            return;
        };
        self.pin_locator = Some(locator.to_string());
        self.displayed_pin = None;
        let caps = provider.capabilities(Some(&asset));
        if !caps.pin.is_supported() {
            self.state.pin = PinUiState::Unsupported {
                reason: "pin-capability-unsupported".to_string(),
            };
            return;
        }
        let cx = self.context();
        match provider.pin(&asset, &cx) {
            Ok(pin) => {
                self.state.pin = PinUiState::Pinned {
                    proof: pin_proof_tag(&pin).to_string(),
                    object: pin.object_identity.as_str().to_string(),
                    proof_revision: pin_proof_revision(&pin),
                    expected_size: pin.expected_size,
                };
                self.displayed_pin = Some(pin);
            }
            Err(e) => {
                if e.kind() == ProviderErrorKind::UnsupportedCapability {
                    self.state.pin = PinUiState::Unsupported {
                        reason: "unsupported-capability".to_string(),
                    };
                } else {
                    self.state.pin = PinUiState::Failed {
                        reason: kind_tag(e.kind()),
                        detail: e.detail().to_string(),
                    };
                }
            }
        }
    }

    // An explicit pin names the version the operator saw. Without one,
    // an explicit submit still pins its own target exactly once.
    fn pin_for_submit(
        &self,
        provider: &dyn AssetProvider,
        asset: &RemoteAssetRef,
        cx: &ProviderContext,
    ) -> Result<PinnedAssetRef, ProviderError> {
        if let Some(pin) = self
            .displayed_pin
            .as_ref()
            .filter(|pin| pin.asset == *asset)
        {
            return Ok(pin.clone());
        }
        provider.pin(asset, cx)
    }

    fn preview_plan(&mut self, locator: &str, allow_full_object: bool) {
        self.reset_preview();
        let _ = allow_full_object; // plan is consent-neutral; fetch re-checks
        let Ok(provider) = self.provider() else {
            return;
        };
        let Ok(asset) = self.asset_for(locator) else {
            return;
        };
        // The view model computes the plan through the same bounded
        // rules the cache layer enforces: a preview is bounded unless
        // the provider reports a whole-object read. The stat probe is
        // a plain provider call — it must not carry the fetch cancel
        // token (a cancelled earlier fetch would poison every later
        // plan's size hint).
        self.preview_asset = Some(asset.clone());
        let caps = provider.capabilities(Some(&asset));
        if !caps.preview.is_supported() {
            self.state.preview = PreviewUiState::Failed {
                reason: LibraryReason::UnsupportedCapability.code().to_string(),
                detail: "provider does not support preview".to_string(),
            };
            return;
        }
        // Stat for the size hint, then classify: bounded when the
        // provider can range-read or the object is small; otherwise
        // the fetch is a full-object download behind the consent gate.
        // A failed stat means "size unknown" → the conservative
        // `FullDownload` class, not a fabricated small object.
        let cx = self.context();
        let size = provider
            .stat(&asset, &cx)
            .ok()
            .and_then(|s| s.facts.byte_len.value().copied());
        let plan = classify_preview(size, caps.range_read.is_supported());
        self.state.preview = PreviewUiState::PlanReady {
            plan: plan_tag(&plan).to_string(),
            bytes: plan_bytes(&plan),
        };
    }

    fn preview_fetch(&mut self, locator: &str, allow_full_object: bool) {
        self.reset_preview();
        self.preview_cancel = synvelis_library::CancellationToken::new();
        let Ok(provider) = self.provider() else {
            self.state.preview = PreviewUiState::Failed {
                reason: self
                    .state
                    .fault
                    .as_ref()
                    .map_or("no-provider", |f| f.reason.code())
                    .to_string(),
                detail: "no provider selected".to_string(),
            };
            return;
        };
        let Ok(asset) = self.asset_for(locator) else {
            self.state.preview = PreviewUiState::Failed {
                reason: LibraryReason::Malformed.code().to_string(),
                detail: "locator malformed".to_string(),
            };
            return;
        };
        self.preview_asset = Some(asset.clone());
        let caps = provider.capabilities(Some(&asset));
        if !caps.preview.is_supported() {
            self.state.preview = PreviewUiState::Failed {
                reason: LibraryReason::UnsupportedCapability.code().to_string(),
                detail: "provider does not support preview".to_string(),
            };
            return;
        }
        let cx = self.preview_context();
        // Plan gate: a whole-object fetch needs explicit consent and
        // stays bounded by the preview byte cap.
        let size = provider
            .stat(&asset, &cx)
            .ok()
            .and_then(|s| s.facts.byte_len.value().copied());
        let plan = classify_preview(size, caps.range_read.is_supported());
        match plan {
            PreviewPlan::OverBudget { bytes } => {
                self.state.preview = PreviewUiState::PlanReady {
                    plan: "over-budget".to_string(),
                    bytes: Some(bytes),
                };
                return;
            }
            PreviewPlan::FullDownload { .. } if !allow_full_object => {
                self.state.preview = PreviewUiState::PlanReady {
                    plan: "consent-required".to_string(),
                    bytes: size,
                };
                return;
            }
            _ => {}
        }
        let range = preview_range(size, caps.range_read.is_supported());
        match provider.open_preview(&asset, range, &cx) {
            Ok(pinned) => self.read_preview(pinned, size, allow_full_object),
            Err(e) => {
                self.state.preview = PreviewUiState::Failed {
                    reason: kind_tag(e.kind()),
                    detail: e.detail().to_string(),
                };
            }
        }
    }

    /// Reads a bounded preview stream to `Ready`/`Cancelled`/`Failed`.
    /// Preview bytes are an unverified observation — this never mints
    /// an import job or a `CommittedLive` claim. The byte cap follows
    /// the consent class: `PREVIEW_CAP` for bounded fetches,
    /// `FULL_OBJECT_CONSENT_BYTES` once `allow_full_object` was
    /// granted — a consented whole-object preview delivers up to the
    /// consent ceiling instead of dying `BudgetExceeded` mid-stream.
    fn read_preview(
        &mut self,
        mut pinned: synvelis_library::PinnedRead,
        size: Option<u64>,
        allow_full_object: bool,
    ) {
        use std::io::Read as _;
        let mut buf = Vec::new();
        let ceiling = if allow_full_object {
            FULL_OBJECT_CONSENT_BYTES
        } else {
            PREVIEW_CAP
        };
        let cap = size.map_or(ceiling, |n| n.min(ceiling));
        let mut chunk = [0u8; 8192];
        loop {
            if self.preview_cancel.is_cancelled() {
                self.state.preview = PreviewUiState::Cancelled;
                return;
            }
            match pinned.reader.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => {
                    if (buf.len() as u64 + n as u64) > cap {
                        self.state.preview = PreviewUiState::Failed {
                            reason: LibraryReason::BudgetExceeded.code().to_string(),
                            detail: "preview exceeded byte cap".to_string(),
                        };
                        return;
                    }
                    buf.extend_from_slice(&chunk[..n]);
                }
                Err(e) => {
                    self.state.preview = PreviewUiState::Failed {
                        reason: LibraryReason::Internal.code().to_string(),
                        detail: format!("preview read: {e}"),
                    };
                    return;
                }
            }
        }
        if self.preview_cancel.is_cancelled() {
            self.state.preview = PreviewUiState::Cancelled;
            return;
        }
        // Honor the stream's terminal outcome — a provider that
        // recorded a fetch error at EOF must not be reported `Ready`.
        if let Some(Err(e)) = pinned.completion.take() {
            self.state.preview = PreviewUiState::Failed {
                reason: kind_tag(e.kind()),
                detail: e.detail().to_string(),
            };
            return;
        }
        self.state.preview = PreviewUiState::Ready {
            byte_len: buf.len() as u64,
            cached: false,
        };
    }

    fn preview_cancel(&mut self) {
        self.preview_epoch = None;
        self.preview_cancel.cancel();
        // Cancel is an explicit typed outcome — recorded even when no
        // fetch was in flight so the surface never fakes "still running".
        self.state.preview = PreviewUiState::Cancelled;
    }

    /// Parses the `import_id` wire form — shared with `import.cancel`
    /// resolution at the op layer.
    ///
    /// # Errors
    /// [`LibraryFault`] `malformed` when the value is neither a u64
    /// nor a tagged `import-<32hex>` string.
    pub fn parse_import_id(value: &serde_json::Value) -> Result<ImportId, LibraryFault> {
        if let Some(n) = value.as_u64() {
            return Ok(ImportId::new(u128::from(n)));
        }
        if let Some(s) = value.as_str() {
            return ImportId::from_tagged(s).map_err(|e| {
                LibraryFault::new(
                    LibraryReason::Malformed,
                    None,
                    format!("import_id malformed: {e}"),
                )
            });
        }
        Err(LibraryFault::new(
            LibraryReason::Malformed,
            None,
            "import_id must be a u64 or a tagged \"import-<32hex>\" string",
        ))
    }

    #[allow(clippy::too_many_arguments)]
    fn import_submit(
        &mut self,
        import_id: &serde_json::Value,
        locator: &str,
        expected_project_revision: Option<u64>,
        allow_full_object: bool,
        target: Option<&ImportTargetWire>,
        ports: Option<&LibraryImportPorts<'_>>,
        controller: Option<&mut ProjectController>,
    ) {
        let import_id = match Self::parse_import_id(import_id) {
            Ok(id) => id,
            Err(f) => {
                self.state.fault = Some(f);
                return;
            }
        };
        let (Some(ports), Some(controller)) = (ports, controller) else {
            self.state.fault = Some(LibraryFault::new(
                LibraryReason::Malformed,
                None,
                "import.submit requires import ports and a project controller",
            ));
            return;
        };
        // A real attempt supersedes the previous surface state — a
        // stale `CommittedLive`/`StaleRevision` card must never sit
        // beside the new attempt's fault.
        self.state.import = ImportUiState::Idle;
        // Explicit pin first — import consumes the pinned evidence,
        // never a live re-resolution.
        let Ok(asset) = self.asset_for(locator) else {
            return;
        };
        let Ok(provider) = self.provider() else {
            return;
        };
        let cx = self.context();
        let pin = match self.pin_for_submit(provider.as_ref(), &asset, &cx) {
            Ok(p) => p,
            Err(e) => {
                self.state.import = ImportUiState::Failed {
                    reason: kind_tag(e.kind()),
                    detail: e.detail().to_string(),
                };
                self.fail_provider(&e);
                return;
            }
        };
        // Whole-object consent: a pin whose fetch is unbounded — or
        // whose size the provider cannot declare — needs the explicit
        // flag before import_verified streams it. Unknown size is
        // treated like preview's `FullDownload`: consent, not free.
        if !allow_full_object
            && pin
                .expected_size
                .is_none_or(|n| n > FULL_OBJECT_CONSENT_BYTES)
        {
            self.state.fault = Some(LibraryFault::new(
                LibraryReason::UnsupportedCapability,
                Some("full-object-consent".to_string()),
                "import of a whole-object asset requires allow_full_object",
            ));
            return;
        }
        let target = match target {
            Some(t) => match Self::decode_target(t) {
                Ok(t) => Some(t),
                Err(f) => {
                    self.state.fault = Some(f);
                    return;
                }
            },
            None => None,
        };
        let expected =
            expected_project_revision.map_or_else(|| controller.live_revision(), ProjectRevision);
        let intent = ImportIntent {
            import_id,
            expected_project_revision: expected,
            source: pin.clone(),
            target,
        };
        // Record the pending intent before the call so a StaleRevision
        // failure still knows the digest it was rebased from.
        self.pending_import = Some((pin.clone(), intent.clone()));
        self.run_import(ports, controller, &provider, &intent, &cx);
    }

    fn decode_target(wire: &ImportTargetWire) -> Result<ImportTarget, LibraryFault> {
        let bad = |what: &str| {
            LibraryFault::new(
                LibraryReason::Malformed,
                None,
                format!("import target {what} malformed"),
            )
        };
        let track_id =
            synvelis_project::TrackId::from_tagged(&wire.track_id).map_err(|_| bad("track_id"))?;
        let lane_id =
            synvelis_project::LaneId::from_tagged(&wire.lane_id).map_err(|_| bad("lane_id"))?;
        let placement: synvelis_project::ClipPlacement =
            serde_json::from_value(wire.placement.clone()).map_err(|_| bad("placement"))?;
        let playback: synvelis_project::ClipPlayback =
            serde_json::from_value(wire.playback.clone()).map_err(|_| bad("playback"))?;
        Ok(ImportTarget {
            track_id,
            lane_id,
            placement,
            playback,
        })
    }

    fn run_import(
        &mut self,
        ports: &LibraryImportPorts<'_>,
        controller: &mut ProjectController,
        provider: &Arc<dyn AssetProvider>,
        intent: &ImportIntent,
        cx: &ProviderContext,
    ) {
        let result = if intent.target.is_some() {
            let baseline = controller.baseline_identity();
            prepare_audio_clip_import(
                provider.as_ref(),
                intent,
                ports.store,
                ports.blobs,
                ports.publisher,
                controller,
                baseline,
                cx,
            )
            .and_then(|receipt| receipt.commit(ports.store, controller, cx))
        } else {
            import_verified(
                provider.as_ref(),
                intent,
                ports.store,
                ports.blobs,
                ports.publisher,
                controller,
                cx,
            )
        };
        match result {
            Ok(outcome) => {
                self.pending_import = Some((intent.source.clone(), intent.clone()));
                self.state.import = import_outcome_state(&outcome);
                self.state.fault = None;
            }
            Err(e) => {
                let stage = read_manifest_stage(ports.store, intent.import_id);
                self.import_failed(e, stage);
            }
        }
    }

    /// Maps an [`ImportError`] to the typed import surface. `stage` is
    /// the durable manifest stage at failure time — its presence is
    /// what makes `Io`/`JobState`/`PublishFailed` `Recoverable` (a
    /// resume converges) instead of the old `internal` collapse.
    fn import_failed(&mut self, e: ImportError, stage: Option<ImportStage>) {
        match e {
            // The error carries the manifest's true expectation and
            // the live revision at rejection — report those, not the
            // caller's hint, which can diverge after a rebase or a
            // replayed intent.
            ImportError::StaleRevision { expected, actual } => {
                let import_id = self
                    .pending_import
                    .as_ref()
                    .map_or_else(|| "import-?".to_string(), |(_, i)| i.import_id.to_tagged());
                self.state.import = ImportUiState::StaleRevision {
                    import_id,
                    expected,
                    actual,
                };
            }
            ImportError::IntegrityConflict { .. } => {
                self.state.import = ImportUiState::Failed {
                    reason: LibraryReason::IntegrityConflict.code().to_string(),
                    detail: "import id replayed with a different intent".to_string(),
                };
            }
            ImportError::Provider(pe) => {
                if pe.kind() == ProviderErrorKind::Cancelled {
                    self.state.import = ImportUiState::Cancelled;
                } else {
                    // The import attempt failed — the surface must
                    // show the failure, not keep a previous terminal
                    // state.
                    self.state.import = ImportUiState::Failed {
                        reason: kind_tag(pe.kind()),
                        detail: pe.detail().to_string(),
                    };
                }
                self.fail_provider(&pe);
            }
            ImportError::IntegrityMismatch { detail } => {
                self.state.import = ImportUiState::Failed {
                    reason: LibraryReason::IntegrityMismatch.code().to_string(),
                    detail,
                };
            }
            ImportError::CommitRejected { source, .. } => {
                // A gone track/lane/placement is a typed target
                // fault, not an opaque internal error.
                let (reason, detail) = match source {
                    synvelis_project::Error::NotFound(_)
                    | synvelis_project::Error::WrongOwner(_) => {
                        (LibraryReason::TargetGone, source.to_string())
                    }
                    other => (LibraryReason::Internal, other.to_string()),
                };
                self.state.import = ImportUiState::Failed {
                    reason: reason.code().to_string(),
                    detail,
                };
            }
            ImportError::PublishIndeterminate { destination } => {
                // The destination state is unknowable — a distinct
                // recovery surface from an ordinary publish failure.
                self.state.import = ImportUiState::Failed {
                    reason: LibraryReason::PublishIndeterminate.code().to_string(),
                    detail: format!(
                        "publish destination state unknowable: {}",
                        destination.display()
                    ),
                };
            }
            // ALIB-05 typed recovery — the durable manifest decides
            // whether a retry is a resume (`Recoverable`) or a restart
            // (`Failed`); nothing collapses into `internal` anymore.
            other => {
                self.state.import = import_terminal_state(&other, stage);
            }
        }
    }

    /// Stable machine tag for a strict manifest recovery-read failure.
    fn recovery_error_tag(e: &ImportRecoveryError) -> &'static str {
        match e {
            ImportRecoveryError::Missing { .. } => "manifest-missing",
            ImportRecoveryError::Corrupt { .. } => "manifest-corrupt",
            ImportRecoveryError::UnknownField { .. } => "manifest-unknown-field",
            ImportRecoveryError::ForeignImportId { .. } => "manifest-foreign-id",
            ImportRecoveryError::UnknownFormat { .. } => "manifest-unknown-format",
            ImportRecoveryError::Io { .. } => "io",
        }
    }

    /// Surfaces a strict recovery-read failure without fabricating a
    /// receipt, mutating pending state, or falling back to another
    /// provider/import.
    fn import_recovery_failed(&mut self, e: &ImportRecoveryError) {
        let tag = Self::recovery_error_tag(e);
        let detail = e.to_string();
        self.state.import = ImportUiState::Failed {
            reason: tag.to_string(),
            detail: detail.clone(),
        };
        let reason = match e {
            ImportRecoveryError::Missing { .. } => LibraryReason::Missing,
            ImportRecoveryError::Corrupt { .. }
            | ImportRecoveryError::UnknownField { .. }
            | ImportRecoveryError::ForeignImportId { .. }
            | ImportRecoveryError::UnknownFormat { .. }
            | ImportRecoveryError::Io { .. } => LibraryReason::Internal,
        };
        self.state.fault = Some(LibraryFault::new(reason, Some(tag.to_string()), detail));
    }

    /// Reads the durable manifest for exactly `import_id` and adopts the
    /// intent it proves. The manifest pin is authoritative: adoption
    /// never calls `pin`, never derives the provider from ambient
    /// selection, and never starts a worker by itself.
    fn adopt_recovery_intent(
        &mut self,
        import_id: ImportId,
        ports: &LibraryImportPorts<'_>,
    ) -> Result<ImportIntent, ()> {
        match read_import_recovery(ports.store, import_id) {
            Ok(recovery) => {
                let intent = recovery.intent();
                self.pending_import = Some((intent.source.clone(), intent.clone()));
                Ok(intent)
            }
            Err(e) => {
                self.import_recovery_failed(&e);
                Err(())
            }
        }
    }

    fn import_rebase(
        &mut self,
        import_id: &serde_json::Value,
        expected_project_revision: u64,
        ports: Option<&LibraryImportPorts<'_>>,
        controller: Option<&mut ProjectController>,
    ) {
        let (Some(ports), Some(controller)) = (ports, controller) else {
            self.state.fault = Some(LibraryFault::new(
                LibraryReason::Malformed,
                None,
                "import.rebase requires import ports and a project controller",
            ));
            return;
        };
        let import_id = match Self::parse_import_id(import_id) {
            Ok(id) => id,
            Err(f) => {
                self.state.fault = Some(f);
                return;
            }
        };
        // A pending intent for a different id may not be silently
        // replaced. With no pending intent (the normal restart case),
        // adopt the exact validated manifest intent before rebasing it.
        // An already-applied import cannot be rebased, so a failed
        // rebase must not adopt it as a pending retry either.
        let already_applied = controller.live().applied_imports.contains_key(&import_id);
        let adopt_intent = match self.pending_import.as_ref().map(|(_, i)| i.import_id) {
            Some(pending_id) if pending_id == import_id => false,
            Some(_) => {
                self.state.fault = Some(LibraryFault::new(
                    LibraryReason::Malformed,
                    None,
                    "import.rebase target does not match the pending import",
                ));
                return;
            }
            None => true,
        };
        if already_applied {
            self.state.import = ImportUiState::Failed {
                reason: LibraryReason::AlreadyApplied.code().to_string(),
                detail: format!("import {import_id} is already applied; rebase is unnecessary"),
            };
            return;
        }
        if adopt_intent && self.adopt_recovery_intent(import_id, ports).is_err() {
            return;
        }
        match rebase_import(
            ports.store,
            import_id,
            ProjectRevision(expected_project_revision),
            controller.live(),
        ) {
            Ok(()) => {
                // Manifest rebased — retry replays the pinned intent.
                if let Some((_, intent)) = &mut self.pending_import {
                    intent.expected_project_revision = ProjectRevision(expected_project_revision);
                }
            }
            Err(e) => {
                let stage = read_manifest_stage(ports.store, import_id);
                self.import_failed(e, stage);
            }
        }
    }

    fn import_retry(
        &mut self,
        import_id: Option<&serde_json::Value>,
        ports: Option<&LibraryImportPorts<'_>>,
        controller: Option<&mut ProjectController>,
    ) {
        let (Some(ports), Some(controller)) = (ports, controller) else {
            self.state.fault = Some(LibraryFault::new(
                LibraryReason::Malformed,
                None,
                "import.retry requires import ports and a project controller",
            ));
            return;
        };
        let intent = match import_id {
            Some(raw) => {
                let import_id = match Self::parse_import_id(raw) {
                    Ok(id) => id,
                    Err(f) => {
                        self.state.fault = Some(f);
                        return;
                    }
                };
                match self.adopt_recovery_intent(import_id, ports) {
                    Ok(intent) => intent,
                    Err(()) => return,
                }
            }
            None => {
                if let Some((_, intent)) = self.pending_import.clone() {
                    intent
                } else {
                    self.state.fault = Some(LibraryFault::new(
                        LibraryReason::Malformed,
                        None,
                        "import.retry requires a pending import intent or explicit import_id",
                    ));
                    return;
                }
            }
        };
        let Ok(provider) = self.provider_for(intent.source.asset.provider) else {
            return;
        };
        let cx = self.context();
        self.run_import(ports, controller, &provider, &intent, &cx);
    }

    // ── job preparation (ALIB-05 async lane) ────────────────────────
    //
    // The job-submitting ops resolve the same typed faults the sync
    // paths produce, then hand the op layer everything the worker
    // needs — provider, intent, asset — while this model records the
    // `InFlight` projection. The heavy streaming itself runs on the
    // job thread through `run_preview_job`/`run_import_job`.

    /// Resolves a `preview.fetch` into its job inputs — the view
    /// surfaces `InFlight` before returning; typed faults land on
    /// `state.fault`/`state.preview` exactly as the sync path wrote
    /// them.
    ///
    /// # Errors
    /// `Err(())` with the typed fault recorded on the state.
    #[allow(clippy::result_unit_err)] // Err means the typed fault already landed on `state`
    pub fn prepare_preview_job(
        &mut self,
        locator: &str,
        job_key: &str,
    ) -> Result<(Arc<dyn AssetProvider>, RemoteAssetRef), ()> {
        self.reset_preview();
        let provider = self.provider()?;
        let asset = self.asset_for(locator).map_err(|()| {
            self.state.preview = PreviewUiState::Failed {
                reason: LibraryReason::Malformed.code().to_string(),
                detail: "locator malformed".to_string(),
            };
        })?;
        self.preview_asset = Some(asset.clone());
        self.state.preview = PreviewUiState::InFlight {
            job_key: job_key.to_string(),
        };
        Ok((provider, asset))
    }

    /// Prepare a preview and bind it to this exact ledger generation.
    ///
    /// # Errors
    /// Returns the same typed model fault as [`Self::prepare_preview_job`].
    #[allow(clippy::result_unit_err)]
    pub fn prepare_preview_at(
        &mut self,
        locator: &str,
        job_key: &str,
        epoch: u64,
    ) -> Result<(Arc<dyn AssetProvider>, RemoteAssetRef), ()> {
        if self
            .state
            .selected_locator
            .as_deref()
            .is_some_and(|selected| selected != locator)
        {
            self.set_fault(LibraryFault::new(
                LibraryReason::Malformed,
                None,
                "preview locator is no longer selected",
            ));
            return Err(());
        }
        let result = self.prepare_preview_job(locator, job_key)?;
        self.preview_epoch = Some(epoch);
        Ok(result)
    }

    fn owns_preview(&self, key: &str, epoch: u64) -> bool {
        self.preview_epoch == Some(epoch)
            && self.preview_asset.as_ref().is_some_and(|asset| {
                Some(asset.provider) == self.provider_id()
                    && self
                        .state
                        .selected_locator
                        .as_deref()
                        .is_none_or(|selected| selected == asset.locator.as_str())
            })
            && matches!(&self.state.preview, PreviewUiState::InFlight { job_key } if job_key == key)
    }

    /// Resolves an `import.submit` into its job inputs — parses the
    /// id, resolves the asset, takes the explicit pin (provider-side
    /// metadata, kept on the service thread so pin faults stay
    /// identical to the sync path), enforces whole-object consent,
    /// decodes the target, and records the pending intent the
    /// rebase/retry paths replay.
    ///
    /// `expected` falls back to the live revision like the sync path.
    ///
    /// # Errors
    /// `Err(())` with the typed fault recorded on the state.
    #[allow(clippy::too_many_arguments, clippy::result_unit_err)] // Err means the typed fault already landed on `state`
    pub fn prepare_import_job(
        &mut self,
        import_id: &serde_json::Value,
        locator: &str,
        expected_project_revision: Option<u64>,
        allow_full_object: bool,
        target: Option<&ImportTargetWire>,
        live_revision: u64,
        job_key: &str,
    ) -> Result<(Arc<dyn AssetProvider>, ImportIntent), ()> {
        let import_id = Self::parse_import_id(import_id).map_err(|f| {
            self.state.fault = Some(f);
        })?;
        self.state.import = ImportUiState::Idle;
        let asset = self.asset_for(locator)?;
        let provider = self.provider()?;
        let cx = self.context();
        let pin = self
            .pin_for_submit(provider.as_ref(), &asset, &cx)
            .map_err(|e| {
                self.state.import = ImportUiState::Failed {
                    reason: kind_tag(e.kind()),
                    detail: e.detail().to_string(),
                };
                self.fail_provider(&e);
            })?;
        if !allow_full_object
            && pin
                .expected_size
                .is_none_or(|n| n > FULL_OBJECT_CONSENT_BYTES)
        {
            self.state.fault = Some(LibraryFault::new(
                LibraryReason::UnsupportedCapability,
                Some("full-object-consent".to_string()),
                "import of a whole-object asset requires allow_full_object",
            ));
            return Err(());
        }
        let target = target.map(Self::decode_target).transpose().map_err(|f| {
            self.state.fault = Some(f);
        })?;
        let expected = expected_project_revision.unwrap_or(live_revision);
        let intent = ImportIntent {
            import_id,
            expected_project_revision: ProjectRevision(expected),
            source: pin.clone(),
            target,
        };
        self.pending_import = Some((pin, intent.clone()));
        self.state.import = ImportUiState::InFlight {
            job_key: job_key.to_string(),
            import_id: import_id.to_tagged(),
            stage: "queued".to_string(),
        };
        Ok((provider, intent))
    }

    /// Resolves an `import.retry` into its job inputs. An explicit
    /// `import_id` adopts the validated durable manifest intent — the
    /// restart/provider-switch recovery path; absent `import_id` keeps
    /// the legacy pending-intent replay. Either way nothing is
    /// re-pinned and the provider comes from `intent.source.asset.provider`.
    ///
    /// # Errors
    /// `Err(())` with the typed fault recorded on the state.
    #[allow(clippy::result_unit_err)] // Err means the typed fault already landed on `state`
    pub fn prepare_import_retry(
        &mut self,
        job_key: &str,
        import_id: Option<&serde_json::Value>,
        ports: Option<&LibraryImportPorts<'_>>,
    ) -> Result<(Arc<dyn AssetProvider>, ImportIntent), ()> {
        let intent = match import_id {
            Some(raw) => {
                let import_id = Self::parse_import_id(raw).map_err(|f| {
                    self.state.fault = Some(f);
                })?;
                let Some(ports) = ports else {
                    self.state.fault = Some(LibraryFault::new(
                        LibraryReason::Malformed,
                        None,
                        "targeted import.retry requires import ports",
                    ));
                    return Err(());
                };
                self.adopt_recovery_intent(import_id, ports)?
            }
            None => {
                if let Some((_, intent)) = self.pending_import.clone() {
                    intent
                } else {
                    self.state.fault = Some(LibraryFault::new(
                        LibraryReason::Malformed,
                        None,
                        "import.retry requires a pending import intent or explicit import_id",
                    ));
                    return Err(());
                }
            }
        };
        let provider = self.provider_for(intent.source.asset.provider)?;
        self.state.import = ImportUiState::InFlight {
            job_key: job_key.to_string(),
            import_id: intent.import_id.to_tagged(),
            stage: "queued".to_string(),
        };
        Ok((provider, intent))
    }

    /// Materializes a job terminal onto this view's surfaces — the
    /// reconcile side of the app-owned ledger (spawning views only;
    /// other views observe the same truth through `syn.library.jobs`).
    #[allow(clippy::too_many_lines)] // flat terminal→surface projection table
    pub fn apply_job_terminal(
        &mut self,
        kind: LibraryJobKind,
        import_id: Option<&str>,
        terminal: &LibraryJobTerminal,
    ) {
        // Imports have project-wide ledger receipts but this view has one
        // active intent. A late completion for an older accepted import must
        // not replace the newer intent's progress, fault or terminal card.
        // With no pending intent, preserve existing restore/switch behavior.
        if kind != LibraryJobKind::PreviewFetch
            && let Some(owner) = self.pending_import_id()
            && import_id != Some(owner.to_tagged().as_str())
        {
            return;
        }
        if kind == LibraryJobKind::PreviewFetch
            && (self.preview_epoch.is_some()
                || !matches!(&self.state.preview, PreviewUiState::InFlight { .. }))
        {
            return;
        }
        match (kind, terminal) {
            (
                LibraryJobKind::ImportSubmit | LibraryJobKind::ImportRetry,
                LibraryJobTerminal::CommittedLive {
                    import_id,
                    asset_id,
                    source_id,
                    clip_id,
                    revision,
                    content_digest,
                    byte_len,
                    reused,
                },
            ) => {
                self.state.import = ImportUiState::CommittedLive {
                    import_id: import_id.clone(),
                    asset_id: asset_id.clone(),
                    source_id: source_id.clone(),
                    clip_id: clip_id.clone(),
                    revision: *revision,
                    content_digest: content_digest.clone(),
                    byte_len: *byte_len,
                    reused: *reused,
                };
                self.state.fault = None;
            }
            (
                LibraryJobKind::ImportSubmit | LibraryJobKind::ImportRetry,
                LibraryJobTerminal::StaleRevision { expected, actual },
            ) => {
                self.state.import = ImportUiState::StaleRevision {
                    import_id: import_id.unwrap_or("import-?").to_string(),
                    expected: *expected,
                    actual: *actual,
                };
            }
            (
                LibraryJobKind::ImportSubmit | LibraryJobKind::ImportRetry,
                LibraryJobTerminal::Cancelled { .. },
            ) => {
                self.state.import = ImportUiState::Cancelled;
            }
            (
                LibraryJobKind::ImportSubmit | LibraryJobKind::ImportRetry,
                LibraryJobTerminal::Failed { reason, detail },
            ) => {
                self.state.import = ImportUiState::Failed {
                    reason: reason.clone(),
                    detail: detail.clone(),
                };
                // Provider-originated failures record the same typed
                // fault the sync path writes via `fail_provider` —
                // the reason only parses as a provider kind tag when
                // it came from `ImportError::Provider`.
                if let Some(kind) = provider_kind_from_tag(reason) {
                    self.state.fault = Some(LibraryFault::from_provider(kind, detail.clone()));
                }
            }
            (
                LibraryJobKind::ImportSubmit | LibraryJobKind::ImportRetry,
                LibraryJobTerminal::Recoverable {
                    reason,
                    stage,
                    detail,
                },
            ) => {
                self.state.import = ImportUiState::Recoverable {
                    reason: reason.clone(),
                    stage: stage.clone(),
                    detail: detail.clone(),
                };
            }
            (LibraryJobKind::PreviewFetch, LibraryJobTerminal::PreviewReady { byte_len }) => {
                self.state.preview = PreviewUiState::Ready {
                    byte_len: *byte_len,
                    cached: false,
                };
            }
            (LibraryJobKind::PreviewFetch, LibraryJobTerminal::PreviewPlan { plan, bytes }) => {
                self.state.preview = PreviewUiState::PlanReady {
                    plan: plan.clone(),
                    bytes: *bytes,
                };
            }
            (LibraryJobKind::PreviewFetch, LibraryJobTerminal::Cancelled { .. }) => {
                self.state.preview = PreviewUiState::Cancelled;
            }
            (LibraryJobKind::PreviewFetch, LibraryJobTerminal::Failed { reason, detail }) => {
                self.state.preview = PreviewUiState::Failed {
                    reason: reason.clone(),
                    detail: detail.clone(),
                };
            }
            // Mismatched kind/terminal pairs and import terminals a
            // preview view never materializes — the ledger entry
            // remains the honest record; nothing faked locally.
            _ => {}
        }
    }

    fn drag_begin(&mut self, locator: &str) {
        // Ghost only — resolve the display name when the entry is in
        // the current listing; the locator itself is always carried.
        let display_name = self
            .state
            .entries
            .iter()
            .find(|e| e.locator == locator)
            .map_or_else(|| locator.to_string(), |e| e.display_name.clone());
        if OpaqueLocator::new(locator.to_string()).is_err() {
            self.state.fault = Some(LibraryFault::new(
                LibraryReason::Malformed,
                None,
                "drag locator malformed",
            ));
            return;
        }
        self.state.drag = DragUiState::Ghost {
            locator: locator.to_string(),
            display_name,
        };
    }
}

// ── projections ─────────────────────────────────────────────────────

const PREVIEW_CAP: u64 = 1024 * 1024;
const FULL_OBJECT_CONSENT_BYTES: u64 = 64 * 1024 * 1024;

/// Classifies a preview fetch the way the bounded-cache contract does:
/// small/range-readable objects are `Bounded`; anything else is a
/// `FullDownload` behind the consent gate; beyond the hard budget is
/// `OverBudget`.
fn classify_preview(size: Option<u64>, range_read: bool) -> PreviewPlan {
    let budget = if range_read {
        PREVIEW_HARD_BUDGET
    } else {
        FULL_OBJECT_CONSENT_BYTES
    };
    match size {
        Some(n) if n > budget => PreviewPlan::OverBudget { bytes: n },
        Some(n) if range_read || n <= PREVIEW_CAP => PreviewPlan::Bounded { bytes: n },
        Some(_) => PreviewPlan::FullDownload { bytes: size },
        None => PreviewPlan::FullDownload { bytes: None },
    }
}

const PREVIEW_HARD_BUDGET: u64 = 256 * 1024 * 1024;

fn plan_tag(plan: &PreviewPlan) -> &'static str {
    match plan {
        PreviewPlan::Bounded { .. } => "bounded",
        PreviewPlan::FullDownload { .. } => "consent-required",
        PreviewPlan::OverBudget { .. } => "over-budget",
    }
}

fn plan_bytes(plan: &PreviewPlan) -> Option<u64> {
    match plan {
        PreviewPlan::Bounded { bytes } | PreviewPlan::OverBudget { bytes } => Some(*bytes),
        PreviewPlan::FullDownload { bytes } => *bytes,
    }
}

fn preview_range(size: Option<u64>, range_read: bool) -> Option<synvelis_library::ByteRange> {
    if !range_read {
        return None;
    }
    size.map(|n| synvelis_library::ByteRange {
        offset: 0,
        len: n.min(PREVIEW_CAP),
    })
}

fn coverage_tag(coverage: Coverage) -> &'static str {
    match coverage {
        Coverage::Complete => "complete",
        Coverage::Partial => "partial",
        Coverage::Stale => "stale",
        Coverage::OfflineCached => "offline-cached",
        Coverage::NeverIndexed => "never-indexed",
    }
}

fn availability_tag(availability: &Availability) -> &'static str {
    match availability {
        Availability::Available => "available",
        Availability::Missing { .. } => "missing",
        Availability::Offline => "offline",
        Availability::Unavailable { .. } => "unavailable",
    }
}

fn entry_kind_tag(kind: EntryKind) -> &'static str {
    match kind {
        EntryKind::Asset => "asset",
        EntryKind::Container => "container",
    }
}

fn entry_wire(entry: &BrowseEntry) -> BrowseEntryWire {
    BrowseEntryWire {
        locator: entry.locator.as_str().to_string(),
        display_name: entry.display_name.clone(),
        kind: entry.kind,
        availability: entry.availability.clone(),
        via_symlink: entry.via_symlink,
        byte_len: entry.facts.byte_len.clone(),
        modified: entry.facts.modified.clone(),
    }
}

fn pin_proof_tag(pin: &PinnedAssetRef) -> &'static str {
    match &pin.proof {
        synvelis_library::PinProof::ImmutableObject { .. } => "immutable-object",
        synvelis_library::PinProof::ConditionalStrong { .. } => "conditional-strong",
    }
}

/// The pin's revision/validator evidence as a displayable string —
/// `ImmutableObject` carries the revision key, `ConditionalStrong`
/// the strong token's digest or validator.
fn pin_proof_revision(pin: &PinnedAssetRef) -> String {
    use synvelis_library::{PinProof, StrongRevisionToken};
    match &pin.proof {
        PinProof::ImmutableObject { revision } => revision.as_str().to_string(),
        PinProof::ConditionalStrong { token } => match token {
            StrongRevisionToken::ContentHash { digest } => digest.to_string(),
            StrongRevisionToken::StrongValidator { validator, .. } => validator.clone(),
        },
    }
}

fn import_outcome_state(outcome: &ImportOutcome) -> ImportUiState {
    ImportUiState::CommittedLive {
        import_id: outcome.import_id.to_tagged(),
        asset_id: outcome.commit.asset_id.to_tagged(),
        source_id: outcome.commit.source_id.to_tagged(),
        clip_id: outcome.commit.clip_id.map(ClipId::to_tagged),
        revision: outcome.commit.revision.0,
        content_digest: outcome.content_digest.hex().to_string(),
        byte_len: outcome.byte_len,
        reused: outcome.reused,
    }
}

/// Typed recovery mapping — the `Io`/`Corrupt`/`PublishFailed`/
/// `JobState` variants that used to collapse into `Failed{internal}`
/// (synvelis#89 ALIB-05). A surviving durable manifest means a retry
/// resumes the recorded stages, so the surface shows `Recoverable`
/// with the stage the resume converges from.
fn import_terminal_state(e: &ImportError, stage: Option<ImportStage>) -> ImportUiState {
    let recoverable = |reason: &str, detail: String| match stage {
        Some(stage) => ImportUiState::Recoverable {
            reason: reason.to_string(),
            stage: ux_stage(stage).to_string(),
            detail,
        },
        None => ImportUiState::Failed {
            reason: reason.to_string(),
            detail,
        },
    };
    match e {
        ImportError::Io { op, detail } => recoverable("io", format!("{op}: {detail}")),
        ImportError::Corrupt { detail } => ImportUiState::Failed {
            reason: "corrupt".to_string(),
            detail: detail.clone(),
        },
        ImportError::PublishFailed { .. } => {
            // A publish-side failure always has a staged+verified
            // manifest — retry converges at materializing. The full
            // Display carries kind/phase/effect — `detail` alone
            // would erase the failure class.
            let stage = stage.unwrap_or(ImportStage::Verified);
            ImportUiState::Recoverable {
                reason: "publish-failed".to_string(),
                stage: ux_stage(stage).to_string(),
                detail: e.to_string(),
            }
        }
        ImportError::JobState { detail } => recoverable("job-state", detail.clone()),
        // Every variant the match callers already handle explicitly —
        // the ledger terminal mapping keeps them typed the same way.
        ImportError::StaleRevision { expected, actual } => ImportUiState::StaleRevision {
            import_id: "import-?".to_string(),
            expected: *expected,
            actual: *actual,
        },
        ImportError::IntegrityConflict { .. } => ImportUiState::Failed {
            reason: LibraryReason::IntegrityConflict.code().to_string(),
            detail: "import id replayed with a different intent".to_string(),
        },
        ImportError::Provider(pe) => ImportUiState::Failed {
            reason: kind_tag(pe.kind()),
            detail: pe.detail().to_string(),
        },
        ImportError::IntegrityMismatch { detail } => ImportUiState::Failed {
            reason: LibraryReason::IntegrityMismatch.code().to_string(),
            detail: detail.clone(),
        },
        ImportError::CommitRejected { source, .. } => {
            let (reason, detail) = match source {
                synvelis_project::Error::NotFound(_) | synvelis_project::Error::WrongOwner(_) => {
                    (LibraryReason::TargetGone, source.to_string())
                }
                other => (LibraryReason::Internal, other.to_string()),
            };
            ImportUiState::Failed {
                reason: reason.code().to_string(),
                detail,
            }
        }
        ImportError::PublishIndeterminate { destination } => ImportUiState::Failed {
            reason: LibraryReason::PublishIndeterminate.code().to_string(),
            detail: format!(
                "publish destination state unknowable: {}",
                destination.display()
            ),
        },
    }
}

// ── ViewSpec projection ─────────────────────────────────────────────

fn key(name: &str) -> ComponentKey {
    ComponentKey(name.to_string())
}

fn a11y(role: A11yRole, label: &str) -> A11ySpec {
    A11ySpec {
        role: Some(role),
        label: Some(label.to_string()),
        ..A11ySpec::default()
    }
}

fn label(key_name: &str, text: &str) -> ComponentSpec {
    ComponentSpec::Label(LabelSpec {
        key: key(key_name),
        text: text.to_string(),
        visual: ComponentVisualState::default(),
        a11y: a11y(A11yRole::Text, text),
    })
}

fn panel(key_name: &str, title: &str, children: Vec<ComponentSpec>) -> ComponentSpec {
    ComponentSpec::Panel(PanelSpec {
        key: key(key_name),
        title: Some(title.to_string()),
        children,
        visual: ComponentVisualState::default(),
        a11y: a11y(A11yRole::Group, title),
    })
}

fn button(key_name: &str, text: &str, action: &str, params: serde_json::Value) -> ComponentSpec {
    ComponentSpec::Button(ButtonSpec {
        key: key(key_name),
        label: text.to_string(),
        target: "synvelis.library".to_string(),
        action: action.to_string(),
        params: Some(params),
        visual: ComponentVisualState::default(),
        a11y: a11y(A11yRole::Button, text),
    })
}

fn entries_table(model: &LibraryViewModel) -> ComponentSpec {
    let state = model.state();
    let rows: Vec<Vec<Option<CellValue>>> = state
        .entries
        .iter()
        .map(|e| {
            vec![
                Some(CellValue::Text(e.display_name.clone())),
                Some(CellValue::Text(e.locator.clone())),
                Some(CellValue::Text(entry_kind_tag(e.kind).to_string())),
                Some(CellValue::Text(
                    availability_tag(&e.availability).to_string(),
                )),
                e.byte_len.value().map(|n| CellValue::Text(n.to_string())),
            ]
        })
        .collect();
    ComponentSpec::Table(TableSpec {
        key: key("library.entries"),
        columns: vec![
            "name".to_string(),
            "locator".to_string(),
            "kind".to_string(),
            "availability".to_string(),
            "bytes".to_string(),
        ],
        rows,
        selection: model.selection_target(),
        visual: ComponentVisualState::default(),
        a11y: a11y(A11yRole::Table, "asset entries"),
    })
}

/// Builds the driver-neutral [`ViewSpec`] for a library view. Pure and
/// deterministic — identical `(model, state, jobs)` inputs produce
/// identical specs, and component keys are stable across projections.
/// `jobs` is the app-owned ledger snapshot
/// ([`LibraryViews::jobs_snapshot`]): the shared cross-view job
/// projection every attached window renders identically, while
/// browse/selection/pin stay view-local (ALIB-05-MW2).
#[must_use]
pub fn library_spec(model: &LibraryViewModel, jobs: &[LibraryJobWire]) -> ViewSpec {
    let state = model.state();
    let mut children = vec![
        button(
            "library.window.open",
            "Open another Library window",
            "window.open",
            serde_json::json!({}),
        ),
        label("library.jobs.summary", &job_summary(jobs)),
    ];
    if let Some(fault) = &state.fault {
        children.push(panel(
            "library.fault",
            "Fault",
            vec![label(
                "library.fault.text",
                &format!("{}: {}", fault.reason.code(), fault.detail),
            )],
        ));
    }
    children.push(ComponentSpec::Tabs(TabsSpec {
        key: key("library.tabs"),
        active: 0,
        // The existing shell view-state tab action acknowledges the
        // host-local selection. No provider/Project action or saved state.
        selection: Some(TabsSelectionSpec {
            target: "view".to_string(),
        }),
        tabs: vec![
            TabSpec {
                key: key("library.tab.browse"),
                title: "Browse".to_string(),
                // Two full-height stacked Panels otherwise share the
                // entire body equally, pushing Browse inputs below the
                // actual secondary-window desktop. Reserve a bounded
                // connection pane, without a new resize action.
                child: Box::new(ComponentSpec::Split(SplitSpec {
                    key: key("library.page.browse"),
                    axis: ruviform_ui::dock::Axis::Vertical,
                    ratio: 0.3,
                    children: vec![providers_panel(model), browse_panel(model)],
                    visual: ComponentVisualState::default(),
                    a11y: a11y(A11yRole::Group, "Browse"),
                })),
            },
            TabSpec {
                key: key("library.tab.details"),
                title: "Details / Import".to_string(),
                child: Box::new(panel(
                    "library.page.details",
                    "Details / Import",
                    vec![
                        detail_panel(state),
                        import_panel(state),
                        preview_panel(state),
                        drag_panel(state),
                    ],
                )),
            },
            TabSpec {
                key: key("library.tab.jobs"),
                title: "Jobs".to_string(),
                child: Box::new(jobs_panel(jobs)),
            },
        ],
        visual: ComponentVisualState::default(),
        a11y: a11y(A11yRole::TabList, "Asset Library pages"),
    }));
    ViewSpec {
        root: panel("library", "Asset Library", children),
    }
}

/// Compact, shared ledger truth on every page. Prefer a live import
/// over a preview; otherwise report the newest epoch of the relevant
/// kind. The full job identity, rows and actions remain on Jobs.
/// A commit receipt deliberately says nothing about a subsequent Save.
fn job_summary(jobs: &[LibraryJobWire]) -> String {
    let active = jobs
        .iter()
        .filter(|job| job.state != LibraryJobState::Done)
        .count();
    let mut text = format!("Jobs: {active} active / {} total", jobs.len());
    let Some(job) = jobs.iter().max_by_key(|job| {
        (
            job.state != LibraryJobState::Done,
            job.kind != LibraryJobKind::PreviewFetch,
            job.epoch,
        )
    }) else {
        return text;
    };
    let _ = write!(
        text,
        " · {} {} #{}: {}",
        job_tag(&job.kind),
        job.view,
        job.epoch,
        job_tag(&job.state)
    );
    if let Some(stage) = &job.stage {
        let _ = write!(text, " · {stage}");
    }
    if let Some(progress) = &job.progress {
        let _ = write!(text, " {}/{}", progress.done, progress.total);
    }
    if let Some(terminal) = &job.terminal {
        let _ = write!(text, " · {}", job_terminal_label(Some(terminal)));
        if matches!(terminal, LibraryJobTerminal::CommittedLive { .. }) {
            text.push_str(" (live receipt; Save is separate)");
        }
    }
    text
}

fn providers_panel(model: &LibraryViewModel) -> ComponentSpec {
    let providers = model.providers();
    let rows: Vec<Vec<Option<CellValue>>> = providers
        .iter()
        .map(|p| {
            vec![
                Some(CellValue::Text(p.display_name.clone())),
                Some(CellValue::Text(p.id.clone())),
                Some(CellValue::Text(p.kind.clone())),
                Some(CellValue::Text(if p.capabilities.browse.is_supported() {
                    "browse".to_string()
                } else {
                    "—".to_string()
                })),
                Some(CellValue::Text(if p.capabilities.search.is_supported() {
                    "search".to_string()
                } else {
                    "—".to_string()
                })),
                Some(CellValue::Text(if p.capabilities.pin.is_supported() {
                    "pin".to_string()
                } else {
                    "—".to_string()
                })),
            ]
        })
        .collect();
    let mut children = vec![ComponentSpec::Table(TableSpec {
        key: key("library.providers"),
        columns: vec![
            "name".to_string(),
            "id".to_string(),
            "kind".to_string(),
            "browse".to_string(),
            "search".to_string(),
            "pin".to_string(),
        ],
        rows,
        selection: None,
        visual: ComponentVisualState::default(),
        a11y: a11y(A11yRole::Table, "providers"),
    })];
    let selected = providers
        .iter()
        .find(|p| Some(&p.id) == model.state().provider.as_ref());
    let status = selected.map_or_else(
        || "Selected connection: none".to_string(),
        |p| format!("Selected connection: {} ({})", p.display_name, p.kind),
    );
    children.insert(0, label("library.providers.current", &status));
    for p in &providers {
        children.push(button(
            &format!("library.provider.{}", p.id),
            &format!("select {}", p.display_name),
            "provider.select",
            serde_json::json!({ "provider": p.id }),
        ));
    }
    panel("library.providers.panel", "Providers", children)
}

fn browse_panel(model: &LibraryViewModel) -> ComponentSpec {
    let state = model.state();
    let coverage = state
        .coverage
        .clone()
        .unwrap_or_else(|| "unknown".to_string());
    let search = state
        .search_text
        .clone()
        .map_or_else(|| "browse".to_string(), |t| format!("search: {t}"));
    let children = vec![
        label(
            "library.browse.coverage",
            &format!("coverage: {coverage} · mode: {search}"),
        ),
        entries_table(model),
        button(
            "library.browse.refresh",
            "refresh",
            "browse.refresh",
            serde_json::json!({}),
        ),
        button(
            "library.browse.more",
            "more",
            "browse.more",
            serde_json::json!({}),
        ),
    ];
    panel("library.browse", "Browse", children)
}

fn detail_panel(state: &LibraryViewState) -> ComponentSpec {
    let selected = state
        .selected_locator
        .clone()
        .unwrap_or_else(|| "—".to_string());
    let mut children = vec![
        label("library.detail.selected", &format!("selected: {selected}")),
        label(
            "library.detail.stat",
            &state.stat.as_ref().map_or_else(
                || "stat: —".to_string(),
                |s| {
                    format!(
                        "stat: {} (provenance {})",
                        availability_tag(&s.availability),
                        s.provenance.len()
                    )
                },
            ),
        ),
        label(
            "library.detail.pin",
            &match &state.pin {
                PinUiState::Idle => "pin: idle".to_string(),
                PinUiState::Pinned {
                    proof,
                    object,
                    proof_revision,
                    ..
                } if proof == "immutable-object"
                    && proof_revision.strip_prefix("commit:").is_some_and(|oid| {
                        matches!(oid.len(), 40 | 64) && oid.bytes().all(|b| b.is_ascii_hexdigit())
                    }) =>
                {
                    format!("pin: {proof} {object} · {proof_revision}")
                }
                PinUiState::Pinned { proof, object, .. } => format!("pin: {proof} {object}"),
                PinUiState::Unsupported { reason } => format!("pin: unsupported ({reason})"),
                PinUiState::Failed { reason, detail } => {
                    format!("pin: failed {reason} {detail}")
                }
            },
        ),
    ];
    if state.selected_locator.is_some() {
        children.push(button(
            "library.detail.pin.button",
            "pin",
            "entry.pin",
            serde_json::json!({ "locator": state.selected_locator, "render_provider": state.provider }),
        ));
        children.push(button(
            "library.detail.stat.button",
            "stat",
            "entry.stat",
            serde_json::json!({ "locator": state.selected_locator, "render_provider": state.provider }),
        ));
    }
    panel("library.detail", "Inspector", children)
}

fn preview_panel(state: &LibraryViewState) -> ComponentSpec {
    let text = match &state.preview {
        PreviewUiState::Idle => "preview: idle".to_string(),
        PreviewUiState::PlanReady { plan, bytes } => {
            format!(
                "preview plan: {plan} ({} bytes)",
                bytes.map_or("?".into(), |b| b.to_string())
            )
        }
        PreviewUiState::Ready { byte_len, cached } => {
            format!("preview: ready {byte_len}B cached={cached}")
        }
        PreviewUiState::InFlight { job_key } => format!("preview: in-flight {job_key}"),
        PreviewUiState::Cancelled => "preview: cancelled".to_string(),
        PreviewUiState::Failed { reason, detail } => {
            format!("preview: failed {reason} {detail}")
        }
    };
    let mut children = vec![
        label("library.preview.state", &text),
        button(
            "library.preview.cancel",
            "cancel",
            "preview.cancel",
            serde_json::json!({}),
        ),
    ];
    // Locator-targeted affordances render only with a selection — a
    // null locator would be a malformed action, not a no-op.
    if let Some(locator) = &state.selected_locator {
        children.insert(
            1,
            button(
                "library.preview.plan",
                "plan",
                "preview.plan",
                serde_json::json!({ "locator": locator, "render_provider": state.provider }),
            ),
        );
        children.insert(
            2,
            button(
                "library.preview.fetch",
                "fetch",
                "preview.fetch",
                serde_json::json!({ "locator": locator, "render_provider": state.provider }),
            ),
        );
    }
    panel("library.preview", "Preview", children)
}

fn import_panel(state: &LibraryViewState) -> ComponentSpec {
    let text = match &state.import {
        ImportUiState::Idle => "import: idle".to_string(),
        ImportUiState::CommittedLive {
            import_id,
            asset_id,
            revision,
            reused,
            ..
        } => format!(
            "import: committed-live {import_id} asset={asset_id} rev={revision} reused={reused}"
        ),
        ImportUiState::StaleRevision {
            import_id,
            expected,
            actual,
        } => format!("import: stale-revision {import_id} expected={expected} actual={actual}"),
        ImportUiState::Failed { reason, detail } => {
            format!("import: failed {reason} {detail}")
        }
        ImportUiState::InFlight {
            stage, import_id, ..
        } => {
            format!("import: in-flight {stage} {import_id}")
        }
        ImportUiState::Recoverable {
            reason,
            stage,
            detail,
        } => format!("import: recoverable {reason} stage={stage} {detail}"),
        ImportUiState::Cancelled => "import: cancelled".to_string(),
    };
    let mut children = vec![
        label("library.import.state", &text),
        button(
            "library.import.retry",
            "retry",
            "import.retry",
            serde_json::json!({}),
        ),
        button(
            "library.import.dismiss",
            "dismiss",
            "import.dismiss",
            serde_json::json!({}),
        ),
    ];
    // The cancel affordance addresses the job by its durable
    // idempotency key — `import.cancel` resolves it to the ledger
    // entry, so the job can be cancelled from any view/window that
    // knows the id, not only the spawning view.
    if let ImportUiState::InFlight { import_id, .. } = &state.import {
        children.push(button(
            "library.import.cancel",
            "cancel",
            "import.cancel",
            serde_json::json!({ "import_id": import_id }),
        ));
    }
    // The submit affordance needs a selection and a stable
    // idempotency key: the template derives `import_id` from the
    // (provider, locator) pair so resubmitting the same asset replays
    // idempotently (`reused`), the same locator on another provider
    // cannot collide into an IntegrityConflict, and a different asset
    // gets a different key. Drivers may still override the id.
    if let Some(locator) = &state.selected_locator {
        children.insert(
            1,
            button(
                "library.import.submit",
                "import",
                "import.submit",
                serde_json::json!({
                    "import_id": import_template_id(state.provider.as_deref(), locator),
                    "render_provider": state.provider,
                    "locator": locator,
                }),
            ),
        );
    }
    panel("library.import", "Import", children)
}

/// Deterministic idempotency-key template for the spec's import
/// button — FNV-1a over `(provider, locator)`. `DefaultHasher` is
/// deliberately not used: its algorithm is unspecified and may change
/// across toolchain versions, which would silently turn a resubmit
/// into a fresh import id instead of an idempotent replay.
fn import_template_id(provider: Option<&str>, locator: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in provider
        .unwrap_or("")
        .bytes()
        .chain(std::iter::once(0))
        .chain(locator.bytes())
    {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// The cross-view job projection — every app-owned ledger entry,
/// keyed by `job_key`, plus a cancel affordance per live job. This is
/// the *shared* half of the spec: browse/selection/pin stay
/// view-local, but job progress is the single ledger truth every
/// attached window renders identically, so a view that never spawned
/// a job still observes it and can address `import.cancel` by key
/// (ALIB-05-MW2).
fn jobs_panel(jobs: &[LibraryJobWire]) -> ComponentSpec {
    let rows: Vec<Vec<Option<CellValue>>> = jobs
        .iter()
        .map(|j| {
            vec![
                Some(CellValue::Text(j.job_key.clone())),
                Some(CellValue::Text(job_tag(&j.kind))),
                Some(CellValue::Text(j.view.clone())),
                Some(CellValue::Text(job_tag(&j.state))),
                Some(CellValue::Text(
                    j.stage.clone().unwrap_or_else(|| "—".to_string()),
                )),
                Some(CellValue::Text(job_progress_label(j.progress.as_ref()))),
                Some(CellValue::Text(job_terminal_label(j.terminal.as_ref()))),
            ]
        })
        .collect();
    let mut children = vec![ComponentSpec::Table(TableSpec {
        key: key("library.jobs.table"),
        columns: vec![
            "key".to_string(),
            "kind".to_string(),
            "view".to_string(),
            "state".to_string(),
            "stage".to_string(),
            "progress".to_string(),
            "terminal".to_string(),
        ],
        rows,
        selection: None,
        visual: ComponentVisualState::default(),
        a11y: a11y(A11yRole::Table, "jobs"),
    })];
    // Cancel addresses the ledger entry by `job_key` — the same
    // addressing `syn.library.jobs` publishes — so any view/window
    // can cancel a job it did not spawn.
    for j in jobs.iter().filter(|j| j.state != LibraryJobState::Done) {
        children.push(button(
            &format!("library.job.cancel.{}", j.job_key),
            &format!("cancel {}", j.job_key),
            "import.cancel",
            serde_json::json!({ "job_key": j.job_key }),
        ));
    }
    panel("library.jobs", "Jobs", children)
}

/// Kebab-case tag for a job enum field — serde is the single source
/// of the wire vocabulary, so the spec cell can never drift from the
/// `syn.library.jobs` projection.
fn job_tag(value: &impl Serialize) -> String {
    serde_json::to_value(value)
        .ok()
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_else(|| "?".to_string())
}

/// Latest-wins progress as one cell — `done/total detail`, `—` before
/// the first report.
fn job_progress_label(progress: Option<&LibraryJobProgress>) -> String {
    progress.map_or_else(
        || "—".to_string(),
        |p| format!("{}/{} {}", p.done, p.total, p.detail),
    )
}

/// Compact terminal receipt — the full typed terminal stays on
/// `syn.library.jobs`; the cell carries enough to tell receipts apart.
fn job_terminal_label(terminal: Option<&LibraryJobTerminal>) -> String {
    let Some(t) = terminal else {
        return "—".to_string();
    };
    match t {
        LibraryJobTerminal::CommittedLive {
            revision, reused, ..
        } => format!("committed-live rev={revision} reused={reused}"),
        LibraryJobTerminal::Cancelled { resumable, .. } => {
            format!("cancelled resumable={resumable}")
        }
        LibraryJobTerminal::Failed { reason, .. } => format!("failed {reason}"),
        LibraryJobTerminal::Recoverable { reason, stage, .. } => {
            format!("recoverable {reason} stage={stage}")
        }
        LibraryJobTerminal::StaleRevision { expected, actual } => {
            format!("stale-revision expected={expected} actual={actual}")
        }
        LibraryJobTerminal::PreviewReady { byte_len } => {
            format!("preview-ready {byte_len}B")
        }
        LibraryJobTerminal::PreviewPlan { plan, .. } => format!("preview-plan {plan}"),
    }
}

fn drag_panel(state: &LibraryViewState) -> ComponentSpec {
    let text = match &state.drag {
        DragUiState::Idle => "drag: idle".to_string(),
        DragUiState::Ghost {
            locator,
            display_name,
        } => format!("drag ghost: {display_name} ({locator})"),
    };
    let mut children = vec![
        label("library.drag.state", &text),
        button(
            "library.drag.drop",
            "drop",
            "drag.drop",
            serde_json::json!({}),
        ),
    ];
    if let Some(locator) = &state.selected_locator {
        children.insert(
            0,
            button(
                "library.drag.begin",
                "drag",
                "drag.begin",
                serde_json::json!({ "locator": locator, "render_provider": state.provider }),
            ),
        );
    }
    panel("library.drag", "Drag", children)
}

// ── per-view registry ───────────────────────────────────────────────

/// Backend binding shared by every library view model — the provider
/// registry plus the principal scope provider contexts run under.
///
/// The composition root binds this once (real providers in synvelis#91,
/// fakes in tests); until then [`LibraryViews::model_mut`] yields
/// `None` and the op surface reports the typed unavailable fault.
#[derive(Clone)]
pub struct LibraryBackend {
    /// Registered asset providers.
    pub registry: Arc<ProviderRegistry>,
    /// Principal scope key for provider calls.
    pub principal: PrincipalId,
    /// Optional catalog cache (ALIB-03, synvelis#89) shared by every
    /// view's browse/search — the `Arc` survives workspace rebuilds
    /// because the app retains the whole backend. `None` keeps the
    /// exact direct provider path (pre-cache behavior).
    pub cache: Option<Arc<LibraryCache>>,
}

/// Per-view [`LibraryViewModel`] registry — owned by
/// [`crate::WorkspaceManager`]; lifecycle mirrors
/// [`crate::vcs_ui::VcsHistoryViews`]: models are created lazily on
/// first access once a [`LibraryBackend`] is bound, and dropped on
/// `remove_view`.
///
/// Models are *not* ensured on `adopt_view` for every view kind — a
/// library model only materializes when a `syn.library.*` op (or test)
/// actually asks for one, so non-library views never carry one.
pub struct LibraryViews {
    initial_provider: Option<ProviderId>,
    startup_warning: Option<&'static str>,
    last_model_epoch: u64,
    models: std::collections::BTreeMap<ruviform_ui::dock::ViewInstanceId, LibraryViewModel>,
    backend: Option<LibraryBackend>,
    /// The single app-owned job ledger (`syn.library.jobs`) — import
    /// and preview jobs live here, *not* inside per-view models, so
    /// every view and window observes the same lifecycle projection
    /// and a job + its project receipt survive the spawning view's
    /// close. Worker threads hold the `Arc`; `Mutex` guards never
    /// cover provider or filesystem I/O.
    jobs: std::sync::Arc<std::sync::Mutex<LibraryJobLedger>>,
    /// Optional app-owned credential resolver attached directly to
    /// every provider context built for browse/preview/import/reconcile.
    credentials: Option<Arc<dyn CredentialResolver>>,
}

impl std::fmt::Debug for LibraryViews {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LibraryViews")
            .field("initial_provider", &self.initial_provider)
            .field("startup_warning", &self.startup_warning.is_some())
            .field("models", &self.models.keys().collect::<Vec<_>>())
            .field("last_model_epoch", &self.last_model_epoch)
            .field("backend", &self.backend.is_some())
            .field("credentials", &self.credentials.is_some())
            .field(
                "jobs",
                &self.jobs.lock().map_or_default(|l| l.entries.len()),
            )
            .finish()
    }
}

impl Default for LibraryViews {
    fn default() -> Self {
        Self::new()
    }
}

impl LibraryViews {
    /// An empty registry with no backend bound.
    #[must_use]
    pub fn new() -> Self {
        Self {
            initial_provider: None,
            startup_warning: None,
            last_model_epoch: 0,
            models: std::collections::BTreeMap::new(),
            backend: None,
            jobs: std::sync::Arc::new(std::sync::Mutex::new(LibraryJobLedger::default())),
            credentials: None,
        }
    }

    /// Attaches (or replaces) the app-owned credential resolver. The
    /// same `Arc` is propagated to already-materialized models and to
    /// models created later, so job/sync/reconcile paths never diverge.
    pub fn set_credentials(&mut self, credentials: Option<Arc<dyn CredentialResolver>>) {
        for model in self.models.values_mut() {
            model.set_credentials(credentials.clone());
        }
        self.credentials = credentials;
    }

    /// The attached credential resolver, when one is bound.
    #[must_use]
    pub fn credentials(&self) -> Option<Arc<dyn CredentialResolver>> {
        self.credentials.clone()
    }

    /// Binds (or rebinds) the provider registry + principal every
    /// lazily-created model shares. Existing models keep the registry
    /// they were built with — rebind then re-open views, or remove
    /// stale models explicitly.
    pub fn set_backend(&mut self, backend: LibraryBackend) {
        self.backend = Some(backend);
    }

    /// Whether a non-terminal import still owns one of these provider
    /// connections. A settings edit cannot invalidate the registry lookup
    /// for a worker whose commit is still owed. A poisoned ledger fails
    /// closed rather than guessing that it contains no active jobs.
    #[must_use]
    pub fn has_active_import_for(&self, ids: &std::collections::BTreeSet<ProviderId>) -> bool {
        if ids.is_empty() {
            return false;
        }
        self.jobs.lock().map_or(true, |ledger| {
            ledger.entries.values().any(|job| {
                job.state != LibraryJobState::Done
                    && job
                        .intent
                        .as_ref()
                        .is_some_and(|intent| ids.contains(&intent.source.asset.provider))
            })
        })
    }

    /// Publish a validated replacement registry to all materialized models.
    /// Preserve unaffected selections, pins, listing revisions and jobs;
    /// a removed or materially changed connection instead becomes unselected.
    /// The caller has already excluded edits to connections with live imports.
    pub fn replace_connection_backend(
        &mut self,
        backend: LibraryBackend,
        changed: &std::collections::BTreeSet<ProviderId>,
    ) {
        for model in self.models.values_mut() {
            let affected = model.provider_id().is_some_and(|id| {
                changed.contains(&id) || backend.registry.descriptor(&id).is_none()
            });
            model.registry = Arc::clone(&backend.registry);
            model.principal = backend.principal.clone();
            model.set_cache(backend.cache.clone());
            if affected {
                model.state.provider = None;
                model.clear_provider_projection();
                model.set_fault(LibraryFault::new(
                    LibraryReason::UnknownProvider,
                    None,
                    "The selected connection changed or was removed. Select a connection again.",
                ));
            }
        }
        self.backend = Some(backend);
    }

    /// Set the optional default for future views only; other views keep their
    /// selected connection, pending pins, and jobs.
    pub fn set_startup_preferences(
        &mut self,
        provider: Option<ProviderId>,
        warning: Option<&'static str>,
    ) {
        self.startup_warning = warning;
        self.initial_provider = provider;
    }

    /// The bound backend, when present.
    #[must_use]
    pub fn backend(&self) -> Option<&LibraryBackend> {
        self.backend.as_ref()
    }

    /// The view's model, if one has been materialized.
    #[must_use]
    pub fn model(&self, view: ruviform_ui::dock::ViewInstanceId) -> Option<&LibraryViewModel> {
        self.models.get(&view)
    }

    /// The view's model, materializing it on first access when a
    /// backend is bound. `None` when no [`LibraryBackend`] is bound —
    /// callers surface that as the typed unavailable fault, never a
    /// fabricated empty provider list inside a model.
    pub fn model_mut(
        &mut self,
        view: ruviform_ui::dock::ViewInstanceId,
    ) -> Option<&mut LibraryViewModel> {
        if !self.models.contains_key(&view) {
            let backend = self.backend.as_ref()?;
            let mut model =
                LibraryViewModel::new(Arc::clone(&backend.registry), backend.principal.clone());
            if let Some(next) = self.last_model_epoch.checked_add(1) {
                self.last_model_epoch = next;
                model.model_epoch = next;
            } else {
                model.listing_revision = None;
            }
            if let Some(id) = self
                .initial_provider
                .filter(|id| backend.registry.descriptor(id).is_some())
            {
                model.provider_select(&id.to_tagged());
            }
            if let Some(reason) = self.startup_warning {
                let detail = format!(
                    "Saved library connections were not activated: {reason}. Check your connection settings and reopen."
                );
                model.set_fault(LibraryFault::new(LibraryReason::Malformed, None, detail));
            }
            model.set_credentials(self.credentials.clone());
            model.set_cache(backend.cache.clone());
            self.models.insert(view, model);
        }
        self.models.get_mut(&view)
    }

    /// Drops `view`'s model entirely.
    pub fn remove(&mut self, view: ruviform_ui::dock::ViewInstanceId) {
        self.models.remove(&view);
    }

    /// Whether `view` has a materialized model.
    #[must_use]
    pub fn contains(&self, view: ruviform_ui::dock::ViewInstanceId) -> bool {
        self.models.contains_key(&view)
    }

    /// The registered provider descriptors projected to wire form —
    /// the selector's source before/independent of any view. Empty
    /// when no backend is bound (honest: zero providers registered).
    #[must_use]
    pub fn providers(&self) -> Vec<ProviderWire> {
        self.backend
            .as_ref()
            .map_or_else(Vec::new, |b| provider_wires(&b.registry))
    }

    /// Shared handle to the app-owned job ledger — op dispatch
    /// registers jobs on it, worker threads update it through the
    /// `Arc`, `syn.library.jobs` projects it.
    #[must_use]
    pub fn jobs(&self) -> std::sync::Arc<std::sync::Mutex<LibraryJobLedger>> {
        std::sync::Arc::clone(&self.jobs)
    }

    /// The ledger projected to wire entries for `syn.library.jobs` —
    /// sorted by job key so identical states serialize identically.
    #[must_use]
    pub fn jobs_snapshot(&self) -> Vec<LibraryJobWire> {
        self.jobs
            .lock()
            .map_or_else(|_| Vec::new(), |l| l.snapshot())
    }

    /// Service-thread reconcile — the job/commit split's finalize
    /// half. Import workers stage/verify/publish against a throwaway
    /// dry-run controller for the byte-only path. Explicit audio jobs
    /// instead park with an opaque decoded receipt. This runs the
    /// appropriate terminal commit stage against the real
    /// `controller` with the live revision and owner checks intact,
    /// then materializes every unprojected terminal into the
    /// spawning view's model.
    ///
    /// Called at the top of `syn.library.view`/`syn.library.action`/
    /// `syn.library.jobs` so the commit lands deterministically on
    /// read. Returns `true` when the live revision moved (the caller
    /// replays `notify_committed_change`).
    #[allow(clippy::too_many_lines)] // distinct byte-only and opaque decoded commit paths
    pub fn reconcile_jobs(
        &mut self,
        controller: &mut ProjectController,
        ports: Option<&LibraryImportPorts<'_>>,
    ) -> bool {
        let pending: Vec<(String, ImportIntent, u64)> = self.jobs.lock().map_or_default(|l| {
            l.entries
                .values()
                .filter(|e| e.pending_commit && e.terminal.is_none())
                .filter_map(|e| e.intent.clone().map(|i| (e.key.clone(), i, e.epoch)))
                .collect()
        });
        let mut moved = false;
        for (key, intent, epoch) in pending {
            let audio = intent.target.is_some();
            let (prepared, cancelled) = if audio {
                let Ok(mut l) = self.jobs.lock() else {
                    continue;
                };
                let Some(entry) = l.entries.get(&key).filter(|e| e.epoch == epoch) else {
                    continue;
                };
                let cancelled = entry.cancel_requested || entry.cancel.is_cancelled();
                (l.audio_prepared.remove(&key), cancelled)
            } else {
                (None, false)
            };
            let terminal = if cancelled {
                cancelled_audio(ports.and_then(|p| read_manifest_stage(p.store, intent.import_id)))
            } else if audio && prepared.is_none() {
                // A durable Published/Committed stage is evidence of bytes,
                // not of an audio decoder. Restored jobs require retry on a
                // worker to reacquire the process-local receipt.
                LibraryJobTerminal::Recoverable {
                    reason: "decode-required".to_string(),
                    stage: "published".to_string(),
                    detail: "audio placement must be decoded again before commit".to_string(),
                }
            } else {
                match ports.zip(self.backend.as_ref().and_then(|b| {
                    b.registry
                        .get(&intent.source.asset.provider)
                        .map(|p| (p, b.principal.clone()))
                })) {
                    Some((ports, (provider, principal))) => {
                        let mut cx = ProviderContext::new(principal);
                        cx.credentials.clone_from(&self.credentials);
                        let rev_before = controller.live_revision();
                        let result = if let Some(receipt) = prepared {
                            receipt.commit(ports.store, controller, &cx)
                        } else {
                            import_verified(
                                provider.as_ref(),
                                &intent,
                                ports.store,
                                ports.blobs,
                                ports.publisher,
                                controller,
                                &cx,
                            )
                        };
                        match result {
                            Ok(outcome) => {
                                moved |= controller.live_revision() != rev_before;
                                committed_terminal(&outcome)
                            }
                            Err(e) => {
                                let stage = read_manifest_stage(ports.store, intent.import_id);
                                if audio
                                    && matches!(&e, ImportError::Provider(pe) if pe.kind() == ProviderErrorKind::Cancelled)
                                {
                                    cancelled_audio(stage)
                                } else {
                                    job_terminal(&e, stage)
                                }
                            }
                        }
                    }
                    None => LibraryJobTerminal::Failed {
                        reason: "unavailable".to_string(),
                        detail: "import backend or provider unavailable at commit".to_string(),
                    },
                }
            };
            if let Ok(mut l) = self.jobs.lock()
                && l.entries.get(&key).is_some_and(|e| e.epoch == epoch)
            {
                l.finish(&key, terminal);
            }
        }
        // Materialize unprojected terminals onto their spawning
        // views — a closed view's terminal stays in the ledger as the
        // honest record (jobs/receipts outlive their view).
        let unprojected = self.jobs.lock().map_or_default(|l| {
            l.entries
                .values()
                .filter(|e| !e.projected)
                .filter_map(|e| {
                    Some((
                        e.view,
                        e.key.clone(),
                        e.epoch,
                        e.kind,
                        e.import_id.clone(),
                        e.terminal.clone()?,
                    ))
                })
                .collect::<Vec<_>>()
        });
        for (view, key, epoch, kind, import_id, terminal) in unprojected {
            if let Some(model) = self.models.get_mut(&view) {
                if kind != LibraryJobKind::PreviewFetch {
                    model.apply_job_terminal(kind, import_id.as_deref(), &terminal);
                } else if model.owns_preview(&key, epoch) {
                    model.preview_epoch = None;
                    model.apply_job_terminal(kind, None, &terminal);
                }
            }
            if let Ok(mut l) = self.jobs.lock()
                && let Some(e) = l.entries.get_mut(&key)
                && e.epoch == epoch
            {
                e.projected = true;
            }
        }
        moved
    }
}

/// Projects a [`ProviderRegistry`] into wire descriptors — shared by
/// [`LibraryViewModel::providers`] and [`LibraryViews::providers`] so
/// capability derivation lives in exactly one place.
fn provider_wires(registry: &ProviderRegistry) -> Vec<ProviderWire> {
    registry
        .list()
        .iter()
        .filter_map(|d| {
            let capabilities = registry.get(&d.id)?.capabilities(None);
            Some(ProviderWire {
                id: d.id.to_tagged(),
                kind: provider_kind_tag(&d.kind),
                display_name: d.display_name.clone(),
                capabilities,
            })
        })
        .collect()
}

// ── job ledger & workers (ALIB-05 async lane, synvelis#89) ──────────
//
// `preview.fetch`/`import.submit`/`import.retry` run as jobs off the
// service thread. The durable `ImportManifest` stays the recovery
// source of truth; this ledger is the *app-owned* projection every
// view/window observes through `syn.library.jobs`.
//
// The job/commit split: `import_verified` needs `&mut
// ProjectController`, which the service thread owns exclusively, so
// the import worker runs the whole pipeline against a throwaway
// dry-run controller — a `Project` clone plus a `CounterIdGenerator`
// seeded in a disjoint raw-ID band — parks at `commit-pending`, and
// [`LibraryViews::reconcile_jobs`] replays the terminal commit on the
// real controller at the next `syn.library.*` read. Staged, verified,
// and published blobs are durable, so the replay only pays the commit
// stage; `applied_replay`, `expected_revision`, reserved-id
// validation, and `id_watermark` reseeding all still run.

/// How the durable [`ImportStage`] reads on the UX surface — the
/// `progress_detail` stage tag and the `Recoverable.stage` wording
/// share this vocabulary.
fn ux_stage(stage: ImportStage) -> &'static str {
    match stage {
        ImportStage::Started => "fetching",
        ImportStage::Staged => "verifying",
        ImportStage::Verified => "materializing",
        ImportStage::Published | ImportStage::Committed => "commit-pending",
    }
}

/// Progress denominator — queued + the four durable stages.
const UX_STAGE_TOTAL: u64 = 5;

fn ux_stage_done(stage: ImportStage) -> u64 {
    match stage {
        ImportStage::Started => 1,
        ImportStage::Staged => 2,
        ImportStage::Verified => 3,
        ImportStage::Published | ImportStage::Committed => 4,
    }
}

/// Reads the durable manifest stage for exactly `import_id` through
/// the library's strict recovery boundary — `None` when the canonical
/// `import-manifest.json` is absent or cannot prove this import's
/// recovery state. Other JSON files in the staging directory are not
/// recovery evidence.
fn read_manifest_stage(store: &ImportStore, import_id: ImportId) -> Option<ImportStage> {
    read_import_recovery(store, import_id)
        .ok()
        .map(|recovery| recovery.manifest.stage)
}

/// What a ledger key names.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub enum LibraryJobKind {
    /// `preview.fetch` — bounded, unverified bytes.
    PreviewFetch,
    /// `import.submit` — the pin+stage+verify+publish+commit pipeline.
    ImportSubmit,
    /// `import.retry` — replays the recorded pending intent.
    ImportRetry,
}

/// Lifecycle of a ledger entry — `Done` is qualified by `terminal`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub enum LibraryJobState {
    /// Registered, worker not yet reporting.
    Queued,
    /// Worker running (or parked `commit-pending`).
    Running,
    /// `import.cancel` raised the cooperative token.
    CancelRequested,
    /// Terminal recorded — inspect `terminal`.
    Done,
}

/// Latest-wins progress reported through the job driver.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LibraryJobProgress {
    /// Completed units (bytes or stage index).
    pub done: u64,
    /// Total units (byte cap or [`UX_STAGE_TOTAL`]).
    pub total: u64,
    /// Stage detail (`fetching`/`verifying`/...).
    pub detail: String,
}

/// The terminal a `Done` entry recorded — the single receipt every
/// view/window observes. `CommittedLive` is the project-commit receipt
/// only; preview outcomes never claim it. Deserialization accepts the
/// removed v1 `already-applied` receipt as a reader-side migration to
/// `failed`/`already-applied`; serialization never writes that variant
/// and no in-memory terminal represents it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
#[non_exhaustive]
pub enum LibraryJobTerminal {
    /// The real project commit landed (or replayed `reused`).
    CommittedLive {
        /// Tagged import id.
        import_id: String,
        /// Tagged asset id.
        asset_id: String,
        /// Tagged source id.
        source_id: String,
        /// Tagged clip id when placed.
        clip_id: Option<String>,
        /// The live revision the commit landed at.
        revision: u64,
        /// Verified content digest (hex).
        content_digest: String,
        /// Materialized bytes.
        byte_len: u64,
        /// `applied_replay` fired — idempotent replay, not a new commit.
        reused: bool,
    },
    /// Cooperative cancel landed mid-flight. `resumable` records
    /// whether a durable manifest survives for a retry to converge.
    Cancelled {
        /// A durable manifest exists — `import.retry` resumes it.
        resumable: bool,
        /// Durable stage at cancel, when a manifest exists.
        stage: Option<String>,
    },
    /// Typed failure — `reason` is a `LibraryReason::code()` or a
    /// provider/import kind tag.
    Failed {
        /// Machine reason code.
        reason: String,
        /// Diagnostic detail.
        detail: String,
    },
    /// Failed but the durable manifest survives at `stage` —
    /// `import.retry`/resubmit converges without redoing completed
    /// stages.
    Recoverable {
        /// Machine reason code.
        reason: String,
        /// UX stage the manifest reached.
        stage: String,
        /// Diagnostic detail.
        detail: String,
    },
    /// Live revision moved under the intent — rebase then retry.
    StaleRevision {
        /// Manifest's expected revision.
        expected: u64,
        /// Live revision at rejection.
        actual: u64,
    },
    /// Preview bytes delivered (unverified observation).
    PreviewReady {
        /// Bytes read.
        byte_len: u64,
    },
    /// The plan gate answered without fetching.
    PreviewPlan {
        /// `bounded`/`consent-required`/`over-budget`.
        plan: String,
        /// Declared bytes when known.
        bytes: Option<u64>,
    },
}

impl<'de> serde::Deserialize<'de> for LibraryJobTerminal {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        #[derive(Deserialize)]
        #[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
        enum Repr {
            CommittedLive {
                import_id: String,
                asset_id: String,
                source_id: String,
                clip_id: Option<String>,
                revision: u64,
                content_digest: String,
                byte_len: u64,
                reused: bool,
            },
            AlreadyApplied {
                import_id: String,
            },
            Cancelled {
                resumable: bool,
                stage: Option<String>,
            },
            Failed {
                reason: String,
                detail: String,
            },
            Recoverable {
                reason: String,
                stage: String,
                detail: String,
            },
            StaleRevision {
                expected: u64,
                actual: u64,
            },
            PreviewReady {
                byte_len: u64,
            },
            PreviewPlan {
                plan: String,
                bytes: Option<u64>,
            },
        }

        Ok(match Repr::deserialize(deserializer)? {
            Repr::CommittedLive {
                import_id,
                asset_id,
                source_id,
                clip_id,
                revision,
                content_digest,
                byte_len,
                reused,
            } => Self::CommittedLive {
                import_id,
                asset_id,
                source_id,
                clip_id,
                revision,
                content_digest,
                byte_len,
                reused,
            },
            Repr::AlreadyApplied { import_id } => Self::Failed {
                reason: LibraryReason::AlreadyApplied.code().to_string(),
                detail: format!(
                    "legacy already-applied terminal for {import_id}; the applied-import registry is authoritative"
                ),
            },
            Repr::Cancelled { resumable, stage } => Self::Cancelled { resumable, stage },
            Repr::Failed { reason, detail } => Self::Failed { reason, detail },
            Repr::Recoverable {
                reason,
                stage,
                detail,
            } => Self::Recoverable {
                reason,
                stage,
                detail,
            },
            Repr::StaleRevision { expected, actual } => Self::StaleRevision { expected, actual },
            Repr::PreviewReady { byte_len } => Self::PreviewReady { byte_len },
            Repr::PreviewPlan { plan, bytes } => Self::PreviewPlan { plan, bytes },
        })
    }
}

/// One ledger entry — the single source `syn.library.jobs` projects.
#[derive(Clone, Debug)]
pub struct LibraryJob {
    /// Stable key — `import:<tagged-import-id>` or
    /// `preview:<view-instance>`. Addressing the job from another
    /// view goes through this key (or the import id it wraps).
    pub key: String,
    /// Which action spawned it.
    pub kind: LibraryJobKind,
    /// The spawning view — terminal materialization target only; the
    /// job and its receipt do not die with the view.
    pub view: ruviform_ui::dock::ViewInstanceId,
    /// Tagged import id for import-lane jobs.
    pub import_id: Option<String>,
    /// Lifecycle state.
    pub state: LibraryJobState,
    /// Latest UX stage the worker reported.
    pub stage: Option<String>,
    /// Latest-wins progress.
    pub progress: Option<LibraryJobProgress>,
    /// Terminal once `state == Done`.
    pub terminal: Option<LibraryJobTerminal>,
    /// Cooperative cancel token wired into the job's
    /// `ProviderContext` — `import.cancel` and the runtime-cancel
    /// bridge land here. Clones share the flag.
    pub cancel: synvelis_library::CancellationToken,
    /// An `import.cancel` specifically requested cancel —
    /// distinguishes a user cancel from the commit-park the watcher
    /// also raises on this token.
    pub cancel_requested: bool,
    /// Manifest reached `Published`+ — the real commit is owed to the
    /// service-thread reconcile.
    pub pending_commit: bool,
    /// The intent the commit reconciles (import lane only).
    pub intent: Option<ImportIntent>,
    /// Runtime job id once the worker reports it — the correlation
    /// between ruviform job events and this entry.
    pub runtime_job: Option<u64>,
    /// Terminal already materialized onto the spawning view.
    pub projected: bool,
    /// Generation — reusing a key after `Done` bumps this so a stale
    /// observation never confuses a resubmit with the old run.
    pub epoch: u64,
}

impl LibraryJob {
    /// The wire projection — everything the ledger knows, verbatim.
    fn wire(&self) -> LibraryJobWire {
        LibraryJobWire {
            job_key: self.key.clone(),
            kind: self.kind,
            view: format!("{}", self.view),
            import_id: self.import_id.clone(),
            state: self.state,
            stage: self.stage.clone(),
            progress: self.progress.clone(),
            cancel_requested: self.cancel_requested,
            pending_commit: self.pending_commit,
            runtime_job: self.runtime_job,
            epoch: self.epoch,
            terminal: self.terminal.clone(),
        }
    }
}

/// `syn.library.jobs` wire entry — the cross-view projection.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LibraryJobWire {
    /// Ledger key.
    pub job_key: String,
    /// Which action spawned it.
    pub kind: LibraryJobKind,
    /// Spawning view instance.
    pub view: String,
    /// Tagged import id (import lane).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub import_id: Option<String>,
    /// Lifecycle state.
    pub state: LibraryJobState,
    /// Latest UX stage.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stage: Option<String>,
    /// Latest-wins progress.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub progress: Option<LibraryJobProgress>,
    /// A user cancel was requested on this job.
    pub cancel_requested: bool,
    /// The job is parked — service-thread commit owed.
    pub pending_commit: bool,
    /// Runtime-side job id when spawned through `CallOutcome::Job`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub runtime_job: Option<u64>,
    /// Key-reuse generation.
    pub epoch: u64,
    /// Terminal when `state` is `done`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub terminal: Option<LibraryJobTerminal>,
}

/// What [`LibraryJobLedger::begin`] answered.
pub enum LibraryJobBegin {
    /// Fresh entry — the token wires the job's `ProviderContext`.
    Spawn {
        /// The entry's cooperative cancel token.
        token: synvelis_library::CancellationToken,
        /// This entry's generation.
        epoch: u64,
    },
    /// A live job already owns the key — resubmitting does not
    /// double-register (the same `ImportId` stays a single job).
    InFlight,
}

/// What [`LibraryJobLedger::request_cancel`] answered.
pub enum LibraryJobCancel {
    /// Token raised — the worker observes it at the next boundary.
    Requested,
    /// The key names a terminal job — `terminal` carries the receipt.
    Terminal(LibraryJobTerminal),
    /// No such job.
    Unknown,
}

/// What [`LibraryJobLedger::restore_pending_commit`] answered.
pub enum LibraryJobRestore {
    /// The commit-owed entry was reinserted — the next
    /// [`LibraryViews::reconcile_jobs`] picks it up and replays
    /// `intent` on the real controller.
    Reinserted {
        /// The entry's cooperative cancel token — fresh-minted so
        /// `import.cancel` reaches the restored job through the same
        /// `request_cancel` path a live job observes.
        token: synvelis_library::CancellationToken,
        /// This entry's generation.
        epoch: u64,
    },
    /// A live job already owns the key — a reinsert never overwrites
    /// an in-flight entry (the same `ImportId` stays a single job).
    InFlight,
}

/// The app-owned job ledger. Lock discipline: mutations are
/// O(entries) bookkeeping only — no I/O, no provider calls, no
/// project mutation while held.
#[derive(Debug, Default)]
pub struct LibraryJobLedger {
    entries: std::collections::BTreeMap<String, LibraryJob>,
    audio_baselines: std::collections::BTreeMap<String, ProjectBaselineIdentity>,
    audio_prepared: std::collections::BTreeMap<String, PreparedAudioClipImport>,
    /// Raw-ID band cursor for dry-run reservation — see
    /// [`LibraryJobLedger::alloc_band`].
    band_cursor: u128,
    /// Monotonic key-reuse generation.
    epoch: u64,
}

/// Raw-ID band allocated to one import job's dry-run reservation.
/// `draw_reserved` issues ≤4 raws per import; the band is orders of
/// magnitude wider so concurrent jobs can never collide and the live
/// generator's skip costs nothing.
pub const JOB_ID_BAND: u128 = 1 << 20;

impl LibraryJobLedger {
    /// The scratch-controller seed for a new import job — disjoint
    /// from every live band and from `live_peek` (the live generator's
    /// next raw). The caller then advances the *real* generator past
    /// `seed + JOB_ID_BAND` so real draws never enter the band.
    pub fn alloc_band(&mut self, live_peek: u128) -> u128 {
        let seed = self.band_cursor.max(live_peek);
        self.band_cursor = seed.saturating_add(JOB_ID_BAND);
        seed
    }

    /// Registers a job under `key`, or reports the live owner —
    /// deduplicates concurrent submits of the same target so one
    /// `ImportId` is never two jobs.
    pub fn begin(
        &mut self,
        key: String,
        kind: LibraryJobKind,
        view: ruviform_ui::dock::ViewInstanceId,
        import_id: Option<String>,
        intent: Option<ImportIntent>,
    ) -> LibraryJobBegin {
        if let Some(existing) = self.entries.get(&key)
            && existing.state != LibraryJobState::Done
        {
            return LibraryJobBegin::InFlight;
        }
        self.audio_baselines.remove(&key);
        self.audio_prepared.remove(&key);
        self.epoch = self.epoch.saturating_add(1);
        let token = synvelis_library::CancellationToken::new();
        let epoch = self.epoch;
        self.entries.insert(
            key.clone(),
            LibraryJob {
                key,
                kind,
                view,
                import_id,
                state: LibraryJobState::Queued,
                stage: Some("queued".to_string()),
                progress: None,
                terminal: None,
                cancel: token.clone(),
                cancel_requested: false,
                pending_commit: false,
                intent,
                runtime_job: None,
                projected: false,
                epoch,
            },
        );
        LibraryJobBegin::Spawn { token, epoch }
    }

    /// Raises the entry's cooperative cancel token — the
    /// `CancelRequested` → `Cancelled` typed transition.
    pub fn request_cancel(&mut self, key: &str) -> LibraryJobCancel {
        let Some(entry) = self.entries.get_mut(key) else {
            return LibraryJobCancel::Unknown;
        };
        if let Some(terminal) = &entry.terminal {
            return LibraryJobCancel::Terminal(terminal.clone());
        }
        entry.cancel_requested = true;
        entry.state = LibraryJobState::CancelRequested;
        entry.cancel.cancel();
        LibraryJobCancel::Requested
    }

    /// The job-key an `import.cancel` `import_id` resolves to.
    #[must_use]
    pub fn import_key(id: ImportId) -> String {
        format!("import:{}", id.to_tagged())
    }

    /// Whether `key` is owned by a non-terminal job. Action gates use
    /// this read-only form when they must reject overlap without
    /// registering or mutating a job.
    #[must_use]
    pub fn is_in_flight(&self, key: &str) -> bool {
        self.entries
            .get(key)
            .is_some_and(|e| e.state != LibraryJobState::Done)
    }

    /// The job-key a view's preview fetch registers under.
    #[must_use]
    pub fn preview_key(view: ruviform_ui::dock::ViewInstanceId) -> String {
        format!("preview:{view}")
    }

    /// Latest-wins progress for `key` — also flips `Queued` →
    /// `Running` on first report.
    pub fn report(&mut self, key: &str, done: u64, total: u64, detail: &str) {
        if let Some(e) = self.entries.get_mut(key) {
            if e.state == LibraryJobState::Queued {
                e.state = LibraryJobState::Running;
            }
            e.stage = Some(detail.to_string());
            e.progress = Some(LibraryJobProgress {
                done,
                total,
                detail: detail.to_string(),
            });
        }
    }

    /// Runtime-job-id correlation once the worker knows it.
    pub fn set_runtime_job(&mut self, key: &str, job: u64) {
        if let Some(e) = self.entries.get_mut(key) {
            e.runtime_job = Some(job);
        }
    }

    /// The intent a freshly-spawned import job reconciles — set right
    /// after `begin` once the submit-side pin produced it.
    pub fn set_intent(&mut self, key: &str, intent: ImportIntent) {
        if let Some(e) = self.entries.get_mut(key) {
            e.intent = Some(intent);
        }
    }

    /// Capture the actual loaded-project identity at async admission.
    /// The worker may reserve IDs on a clone, but that clone is not the
    /// authority against which its delayed decoded receipt may commit.
    pub fn set_audio_baseline(&mut self, key: &str, baseline: ProjectBaselineIdentity) {
        if self.entries.get(key).is_some_and(|e| {
            e.intent
                .as_ref()
                .is_some_and(|intent| intent.target.is_some())
                && e.terminal.is_none()
        }) {
            self.audio_baselines.insert(key.to_string(), baseline);
        }
    }

    /// Explicit audio cancellation is processed before automatic commit
    /// reconciliation. Byte-only legacy jobs retain their historical
    /// commit-pending semantics.
    pub fn cancel_audio_before_reconcile(&mut self, key: &str) {
        if self.entries.get(key).is_some_and(|e| {
            e.intent
                .as_ref()
                .is_some_and(|intent| intent.target.is_some())
                && e.terminal.is_none()
        }) {
            let _ = self.request_cancel(key);
        }
    }

    fn park_audio_commit(
        &mut self,
        key: &str,
        epoch: u64,
        receipt: PreparedAudioClipImport,
    ) -> bool {
        if self.entries.get(key).is_none_or(|e| {
            e.epoch != epoch
                || e.terminal.is_some()
                || e.cancel_requested
                || e.cancel.is_cancelled()
        }) {
            return false;
        }
        self.audio_prepared.insert(key.to_string(), receipt);
        self.park_commit(key);
        true
    }

    /// Drops a fresh entry whose prepare step faulted before any
    /// worker spawned — nothing durable exists, nothing to resume.
    pub fn abort(&mut self, key: &str) {
        if self.entries.get(key).is_some_and(|e| e.terminal.is_none()) {
            self.entries.remove(key);
            self.audio_baselines.remove(key);
            self.audio_prepared.remove(key);
        }
    }

    /// Arms `commit-pending` — the job parked with a `Published`+
    /// manifest and the service thread owes the real commit.
    pub fn park_commit(&mut self, key: &str) {
        if let Some(e) = self.entries.get_mut(key) {
            e.pending_commit = true;
            e.stage = Some("commit-pending".to_string());
        }
    }

    /// Reinserts a persisted commit-owed import job — the restart
    /// counterpart of `begin` + `park_commit` for an entry whose
    /// worker died with the process but whose durable manifest proves
    /// the commit is still owed.
    ///
    /// The entry lands in exactly the state `park_commit` leaves
    /// behind — `Running` + `commit-pending` + `pending_commit` —
    /// with the replay `intent` restored and `runtime_job`/`terminal`
    /// empty, so the next [`LibraryViews::reconcile_jobs`] picks it up
    /// (`pending_commit && terminal.is_none()`) and replays `intent`
    /// through `import_verified`. `progress` carries the snapshot's
    /// last report verbatim when one was recorded. `runtime_job`
    /// stays `None` honestly — no worker exists to correlate.
    ///
    /// Dedup matches `begin`: a non-`Done` entry under `key` answers
    /// [`LibraryJobRestore::InFlight`] and is never overwritten. The
    /// cancel token and epoch are process-local — minted fresh, so
    /// `import.cancel` reaches the restored job like a live one (a
    /// recorded cancel marks `cancel_requested` but, per current
    /// `reconcile_jobs` semantics, does not veto the owed commit).
    pub fn restore_pending_commit(
        &mut self,
        key: String,
        kind: LibraryJobKind,
        view: ruviform_ui::dock::ViewInstanceId,
        import_id: Option<String>,
        intent: ImportIntent,
        progress: Option<LibraryJobProgress>,
    ) -> LibraryJobRestore {
        if let Some(existing) = self.entries.get(&key)
            && existing.state != LibraryJobState::Done
        {
            return LibraryJobRestore::InFlight;
        }
        self.audio_baselines.remove(&key);
        self.audio_prepared.remove(&key);
        self.epoch = self.epoch.saturating_add(1);
        let token = synvelis_library::CancellationToken::new();
        let epoch = self.epoch;
        self.entries.insert(
            key.clone(),
            LibraryJob {
                key,
                kind,
                view,
                import_id,
                state: LibraryJobState::Running,
                stage: Some("commit-pending".to_string()),
                progress,
                terminal: None,
                cancel: token.clone(),
                cancel_requested: false,
                pending_commit: true,
                intent: Some(intent),
                runtime_job: None,
                projected: false,
                epoch,
            },
        );
        LibraryJobRestore::Reinserted { token, epoch }
    }

    /// Records the terminal — `Done` from now on.
    pub fn finish(&mut self, key: &str, terminal: LibraryJobTerminal) {
        self.audio_baselines.remove(key);
        self.audio_prepared.remove(key);
        if let Some(e) = self.entries.get_mut(key) {
            e.terminal = Some(terminal);
            e.state = LibraryJobState::Done;
            e.pending_commit = false;
        }
    }

    /// Wire projection — sorted by key, deterministic.
    #[must_use]
    pub fn snapshot(&self) -> Vec<LibraryJobWire> {
        self.entries.values().map(LibraryJob::wire).collect()
    }
}

fn committed_terminal(outcome: &ImportOutcome) -> LibraryJobTerminal {
    LibraryJobTerminal::CommittedLive {
        import_id: outcome.import_id.to_tagged(),
        asset_id: outcome.commit.asset_id.to_tagged(),
        source_id: outcome.commit.source_id.to_tagged(),
        clip_id: outcome.commit.clip_id.map(ClipId::to_tagged),
        revision: outcome.commit.revision.0,
        content_digest: outcome.content_digest.hex().to_string(),
        byte_len: outcome.byte_len,
        reused: outcome.reused,
    }
}

fn cancelled_audio(stage: Option<ImportStage>) -> LibraryJobTerminal {
    LibraryJobTerminal::Cancelled {
        resumable: stage.is_some(),
        stage: stage.map(ux_stage).map(str::to_string),
    }
}

/// Maps an [`ImportError`] to the ledger terminal — the job-side
/// counterpart of [`import_terminal_state`]; `stage` is the durable
/// manifest stage at failure (its presence is what makes
/// `Io`/`JobState`/`PublishFailed` `Recoverable`).
fn job_terminal(e: &ImportError, stage: Option<ImportStage>) -> LibraryJobTerminal {
    let recoverable = |reason: &str, detail: String| match stage {
        Some(stage) => LibraryJobTerminal::Recoverable {
            reason: reason.to_string(),
            stage: ux_stage(stage).to_string(),
            detail,
        },
        None => LibraryJobTerminal::Failed {
            reason: reason.to_string(),
            detail,
        },
    };
    match e {
        ImportError::StaleRevision { expected, actual } => LibraryJobTerminal::StaleRevision {
            expected: *expected,
            actual: *actual,
        },
        ImportError::IntegrityConflict { import_id } => LibraryJobTerminal::Failed {
            reason: LibraryReason::IntegrityConflict.code().to_string(),
            detail: format!("import {import_id} integrity conflict"),
        },
        ImportError::Provider(pe) => LibraryJobTerminal::Failed {
            reason: kind_tag(pe.kind()),
            detail: pe.detail().to_string(),
        },
        ImportError::IntegrityMismatch { detail } => LibraryJobTerminal::Failed {
            reason: LibraryReason::IntegrityMismatch.code().to_string(),
            detail: detail.clone(),
        },
        ImportError::CommitRejected { source, .. } => {
            let (reason, detail) = match source {
                synvelis_project::Error::NotFound(_) | synvelis_project::Error::WrongOwner(_) => {
                    (LibraryReason::TargetGone, source.to_string())
                }
                other => (LibraryReason::Internal, other.to_string()),
            };
            LibraryJobTerminal::Failed {
                reason: reason.code().to_string(),
                detail,
            }
        }
        ImportError::PublishIndeterminate { destination } => LibraryJobTerminal::Failed {
            reason: LibraryReason::PublishIndeterminate.code().to_string(),
            detail: format!(
                "publish destination state unknowable: {}",
                destination.display()
            ),
        },
        ImportError::Io { op, detail } => recoverable("io", format!("{op}: {detail}")),
        ImportError::Corrupt { detail } => LibraryJobTerminal::Failed {
            reason: "corrupt".to_string(),
            detail: detail.clone(),
        },
        ImportError::PublishFailed { .. } => {
            let stage = stage.unwrap_or(ImportStage::Verified);
            LibraryJobTerminal::Recoverable {
                reason: "publish-failed".to_string(),
                stage: ux_stage(stage).to_string(),
                detail: e.to_string(),
            }
        }
        ImportError::JobState { detail } => recoverable("job-state", detail.clone()),
    }
}

/// Everything a library job body needs — assembled on the service
/// thread (inside `with_library`), then moved into the worker. No
/// `&mut` into session or view state crosses the boundary: the only
/// project authority the import lane sees is the throwaway dry-run
/// controller it rebuilds from `project`/`id_seed`.
pub struct LibraryJobPlan {
    /// Ledger key this job owns.
    pub key: String,
    /// Which action spawned it.
    pub kind: LibraryJobKind,
    /// Spawning view (projection target).
    pub view: ruviform_ui::dock::ViewInstanceId,
    /// Resolved provider — `Send + Sync`, safe on the worker.
    pub provider: Arc<dyn AssetProvider>,
    /// Provider context carrying the ledger-owned cancel token.
    pub cx: ProviderContext,
    /// Shared ledger the worker reports into.
    pub ledger: Arc<std::sync::Mutex<LibraryJobLedger>>,
    // ── import lane ──
    /// The intent being staged (import lane).
    pub intent: Option<ImportIntent>,
    /// Durable ports the import streams into.
    pub store: Option<ImportStore>,
    /// Project blob store.
    pub blobs: Option<Arc<dyn ProjectBlobStore>>,
    /// Blob publisher.
    pub publisher: Option<Arc<dyn BlobPublisher>>,
    /// `Project` clone the dry-run controller wraps — never the live
    /// controller's project.
    pub project: Option<synvelis_project::Project>,
    /// The live controller's revision at dispatch — the scratch
    /// controller is seeded at this CAS position so the manifest's
    /// `expected_project_revision` is checked against the revision
    /// the intent actually targeted, not revision 0.
    pub live_revision: u64,
    /// Disjoint raw-ID band seed for the dry-run generator.
    pub id_seed: u128,
    // ── preview lane ──
    /// Resolved asset (preview lane).
    pub asset: Option<RemoteAssetRef>,
    /// Whole-object consent for the preview plan gate.
    pub allow_full_object: bool,
}

/// The worker-side surface both spawn paths drive through — the
/// runtime `JobContext` adapter (in synvelis-app) and the app-spawned
/// `DirectJobDrive` both implement it, so job bodies never know which
/// thread they're on.
pub trait LibraryJobDrive: Send + Sync {
    /// All cancel sources observed — the ledger token (`import.cancel`)
    /// plus, on the runtime path, `job.cancel`/`cancel_window_jobs`.
    fn is_cancelled(&self) -> bool;
    /// Latest-wins progress — the runtime path reports
    /// `progress_detail` events; both paths record the ledger.
    fn report(&self, done: u64, total: u64, detail: &str);
    /// The runtime job id for ledger correlation, when spawned through
    /// `CallOutcome::Job`.
    fn runtime_job(&self) -> Option<u64> {
        None
    }
}

/// The app-spawned driver — `op_library_action`'s direct (no-runtime)
/// surface uses it for tests and headless callers. Cancel observation
/// is the ledger token alone; progress goes to the ledger only.
pub struct DirectJobDrive {
    /// Ledger-owned cancel token for this job.
    pub token: synvelis_library::CancellationToken,
    /// Shared ledger.
    pub ledger: Arc<std::sync::Mutex<LibraryJobLedger>>,
    /// The job's ledger key.
    pub key: String,
}

impl LibraryJobDrive for DirectJobDrive {
    fn is_cancelled(&self) -> bool {
        self.token.is_cancelled()
    }

    fn report(&self, done: u64, total: u64, detail: &str) {
        if let Ok(mut l) = self.ledger.lock() {
            l.report(&self.key, done, total, detail);
        }
    }
}

/// How often the import body polls the worker channel + manifest —
/// progress granularity, not correctness (the durable manifest is
/// always re-read at the end).
const JOB_POLL: std::time::Duration = std::time::Duration::from_millis(10);

/// Dispatches a [`LibraryJobPlan`] to its lane runner — shared by the
/// `CallOutcome::Job` spec body and the app-spawned thread.
///
/// # Errors
/// `Err(ErrorBody)` when the job fails — the runtime maps it to
/// `job_failed`/`job_cancelled`; the ledger already holds the typed
/// terminal either way.
pub fn run_plan_job(
    plan: &LibraryJobPlan,
    drive: &dyn LibraryJobDrive,
) -> Result<serde_json::Value, ruviform_ui::ipc::ErrorBody> {
    if let Some(job) = drive.runtime_job()
        && let Ok(mut l) = plan.ledger.lock()
    {
        l.set_runtime_job(&plan.key, job);
    }
    match plan.kind {
        LibraryJobKind::PreviewFetch => run_preview_job(plan, drive),
        LibraryJobKind::ImportSubmit | LibraryJobKind::ImportRetry => run_import_job(plan, drive),
    }
}

fn ledger_finish(
    ledger: &Arc<std::sync::Mutex<LibraryJobLedger>>,
    key: &str,
    t: LibraryJobTerminal,
) {
    if let Ok(mut l) = ledger.lock() {
        l.finish(key, t);
    }
}

fn ledger_park(ledger: &Arc<std::sync::Mutex<LibraryJobLedger>>, key: &str) {
    if let Ok(mut l) = ledger.lock() {
        l.park_commit(key);
    }
}

/// Preview lane — capabilities gate → stat → plan gate → bounded
/// `open_preview` read loop observing cancel at every chunk and
/// reporting byte progress. Same stages as the sync `preview_fetch`;
/// the terminal lands on the ledger instead of writing `state`
/// directly.
#[allow(clippy::too_many_lines)] // sequential fetch pipeline — plan gate → bounded read → terminal
fn run_preview_job(
    plan: &LibraryJobPlan,
    drive: &dyn LibraryJobDrive,
) -> Result<serde_json::Value, ruviform_ui::ipc::ErrorBody> {
    use std::io::Read as _;
    let ledger = &plan.ledger;
    let key = &plan.key;
    let fail = |t: LibraryJobTerminal, reason: &str, detail: String| {
        ledger_finish(ledger, key, t);
        Err(ruviform_ui::ipc::ErrorBody::new(reason, detail))
    };
    let Some(asset) = plan.asset.clone() else {
        return fail(
            LibraryJobTerminal::Failed {
                reason: "job-state".to_string(),
                detail: "preview job missing asset".to_string(),
            },
            ruviform_ui::ipc::codes::SERVICE_ERROR,
            "preview job missing asset".to_string(),
        );
    };
    let provider = &plan.provider;
    let caps = provider.capabilities(Some(&asset));
    if !caps.preview.is_supported() {
        return fail(
            LibraryJobTerminal::Failed {
                reason: LibraryReason::UnsupportedCapability.code().to_string(),
                detail: "provider does not support preview".to_string(),
            },
            ruviform_ui::ipc::codes::SERVICE_ERROR,
            "provider does not support preview".to_string(),
        );
    }
    let cx = &plan.cx;
    let size = provider
        .stat(&asset, cx)
        .ok()
        .and_then(|s| s.facts.byte_len.value().copied());
    match classify_preview(size, caps.range_read.is_supported()) {
        PreviewPlan::OverBudget { bytes } => {
            ledger_finish(
                ledger,
                key,
                LibraryJobTerminal::PreviewPlan {
                    plan: "over-budget".to_string(),
                    bytes: Some(bytes),
                },
            );
            return Ok(serde_json::json!({
                "job_key": key, "outcome": "plan", "plan": "over-budget",
            }));
        }
        PreviewPlan::FullDownload { .. } if !plan.allow_full_object => {
            ledger_finish(
                ledger,
                key,
                LibraryJobTerminal::PreviewPlan {
                    plan: "consent-required".to_string(),
                    bytes: size,
                },
            );
            return Ok(serde_json::json!({
                "job_key": key, "outcome": "plan", "plan": "consent-required",
            }));
        }
        _ => {}
    }
    let range = preview_range(size, caps.range_read.is_supported());
    let mut pinned = match provider.open_preview(&asset, range, cx) {
        Ok(p) => p,
        Err(e) => {
            return fail(
                LibraryJobTerminal::Failed {
                    reason: kind_tag(e.kind()),
                    detail: e.detail().to_string(),
                },
                ruviform_ui::ipc::codes::SERVICE_ERROR,
                e.to_string(),
            );
        }
    };
    let ceiling = if plan.allow_full_object {
        FULL_OBJECT_CONSENT_BYTES
    } else {
        PREVIEW_CAP
    };
    let cap = size.map_or(ceiling, |n| n.min(ceiling));
    let total = size.unwrap_or(cap);
    let mut buf = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        if drive.is_cancelled() {
            ledger_finish(
                ledger,
                key,
                LibraryJobTerminal::Cancelled {
                    resumable: false,
                    stage: None,
                },
            );
            return Err(ruviform_ui::ipc::ErrorBody::new(
                ruviform_ui::ipc::codes::CANCELLED,
                "preview fetch cancelled",
            ));
        }
        match pinned.reader.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                if (buf.len() as u64 + n as u64) > cap {
                    return fail(
                        LibraryJobTerminal::Failed {
                            reason: LibraryReason::BudgetExceeded.code().to_string(),
                            detail: "preview exceeded byte cap".to_string(),
                        },
                        ruviform_ui::ipc::codes::SERVICE_ERROR,
                        "preview exceeded byte cap".to_string(),
                    );
                }
                buf.extend_from_slice(&chunk[..n]);
                drive.report(buf.len() as u64, total, "fetching");
            }
            Err(e) => {
                return fail(
                    LibraryJobTerminal::Failed {
                        reason: LibraryReason::Internal.code().to_string(),
                        detail: format!("preview read: {e}"),
                    },
                    ruviform_ui::ipc::codes::SERVICE_ERROR,
                    format!("preview read: {e}"),
                );
            }
        }
    }
    if drive.is_cancelled() {
        ledger_finish(
            ledger,
            key,
            LibraryJobTerminal::Cancelled {
                resumable: false,
                stage: None,
            },
        );
        return Err(ruviform_ui::ipc::ErrorBody::new(
            ruviform_ui::ipc::codes::CANCELLED,
            "preview fetch cancelled",
        ));
    }
    if let Some(Err(e)) = pinned.completion.take() {
        return fail(
            LibraryJobTerminal::Failed {
                reason: kind_tag(e.kind()),
                detail: e.detail().to_string(),
            },
            ruviform_ui::ipc::codes::SERVICE_ERROR,
            e.to_string(),
        );
    }
    ledger_finish(
        ledger,
        key,
        LibraryJobTerminal::PreviewReady {
            byte_len: buf.len() as u64,
        },
    );
    Ok(serde_json::json!({
        "job_key": key,
        "outcome": "ready",
        "byte_len": buf.len() as u64,
    }))
}

enum ImportWorkerResult {
    Bytes,
    Audio(Box<PreparedAudioClipImport>),
}

/// Import lane — the job/commit split's worker half. `import_verified`
/// runs on a nested thread (it owns the blocking stream); this body
/// polls the durable manifest to report stage progress, bridges every
/// cancel source onto the job's `ProviderContext` token, and parks
/// `commit-pending` once the manifest reaches `Published` so the real
/// commit lands on the service-thread reconcile — never on a
/// controller the job borrowed.
#[allow(clippy::too_many_lines)] // worker spawn + poll + typed terminal mapping stay together
fn run_import_job(
    plan: &LibraryJobPlan,
    drive: &dyn LibraryJobDrive,
) -> Result<serde_json::Value, ruviform_ui::ipc::ErrorBody> {
    use std::sync::mpsc::RecvTimeoutError;
    let ledger = plan.ledger.clone();
    let key = plan.key.clone();
    let Some((intent, store, blobs, publisher, project)) = plan
        .intent
        .clone()
        .zip(plan.store.clone())
        .zip(plan.blobs.clone())
        .zip(plan.publisher.clone())
        .zip(plan.project.clone())
        .map(|((((i, s), b), p), pr)| (i, s, b, p, pr))
    else {
        ledger_finish(
            &ledger,
            &key,
            LibraryJobTerminal::Failed {
                reason: "job-state".to_string(),
                detail: "import job missing durable ports or project".to_string(),
            },
        );
        return Err(ruviform_ui::ipc::ErrorBody::new(
            ruviform_ui::ipc::codes::SERVICE_ERROR,
            "import job missing durable ports or project",
        ));
    };
    let cancel = plan.cx.cancel.clone();
    let provider = plan.provider.clone();
    let cx = plan.cx.clone();
    let watch_store = store.clone();
    let watch_import_id = intent.import_id;
    let seed = plan.id_seed;
    let live_revision = plan.live_revision;
    let audio = intent.target.is_some();
    let audio_owner = if audio {
        ledger.lock().ok().and_then(|l| {
            let entry = l.entries.get(&key)?;
            let baseline = l.audio_baselines.get(&key)?.clone();
            Some((entry.epoch, baseline))
        })
    } else {
        None
    };
    let audio_epoch = audio_owner.as_ref().map(|(epoch, _)| *epoch);
    let finish = |terminal| {
        if let Ok(mut l) = ledger.lock()
            && audio_epoch.is_none_or(|epoch| {
                l.entries
                    .get(&key)
                    .is_some_and(|entry| entry.epoch == epoch)
            })
        {
            l.finish(&key, terminal);
        }
    };
    let (tx, rx) = std::sync::mpsc::channel::<Result<ImportWorkerResult, ImportError>>();
    let worker = std::thread::Builder::new()
        .name(format!("sv-lib-import-{}", intent.import_id.raw()))
        .spawn(move || {
            // The dry-run controller: real `Project` state, throwaway
            // `CounterIdGenerator` seeded in a disjoint band — reserved
            // raws, replay checks, and `apply` semantics all exercise
            // the real code without touching live project authority.
            let mut scratch = synvelis_project::ProjectController::new_at_revision(
                project,
                synvelis_project::ProjectRevision(live_revision),
                Box::new(synvelis_project::CounterIdGenerator::new(seed)),
            );
            let r = if audio {
                audio_owner
                    .ok_or_else(|| ImportError::JobState {
                        detail: "audio placement has no live owner baseline".into(),
                    })
                    .and_then(|(_, baseline)| {
                        prepare_audio_clip_import(
                            provider.as_ref(),
                            &intent,
                            &store,
                            blobs.as_ref(),
                            publisher.as_ref(),
                            &mut scratch,
                            baseline,
                            &cx,
                        )
                    })
                    .map(|receipt| ImportWorkerResult::Audio(Box::new(receipt)))
            } else {
                import_verified(
                    provider.as_ref(),
                    &intent,
                    &store,
                    blobs.as_ref(),
                    publisher.as_ref(),
                    &mut scratch,
                    &cx,
                )
                .map(|_| ImportWorkerResult::Bytes)
            };
            let _ = tx.send(r);
        });
    let Ok(worker) = worker else {
        finish(LibraryJobTerminal::Failed {
            reason: "job-state".to_string(),
            detail: "import worker thread failed to spawn".to_string(),
        });
        return Err(ruviform_ui::ipc::ErrorBody::new(
            ruviform_ui::ipc::codes::SERVICE_ERROR,
            "import worker thread failed to spawn",
        ));
    };
    // Poll the manifest — stage progress flows while the worker
    // streams; at `Published`+ only the byte-only job self-cancels to
    // park its generic commit gate. Audio must finish its real decoder
    // before it can park the live commit; it never applies to the scratch.
    let result = loop {
        match rx.recv_timeout(JOB_POLL) {
            Ok(r) => break Some(r),
            Err(RecvTimeoutError::Timeout) => {
                if drive.is_cancelled() {
                    cancel.cancel();
                }
                match read_manifest_stage(&watch_store, watch_import_id) {
                    Some(stage) => {
                        drive.report(ux_stage_done(stage), UX_STAGE_TOTAL, ux_stage(stage));
                        if !audio && stage >= ImportStage::Published {
                            cancel.cancel();
                        }
                    }
                    None => drive.report(0, UX_STAGE_TOTAL, "fetching"),
                }
            }
            Err(RecvTimeoutError::Disconnected) => break None,
        }
    };
    let _ = worker.join();
    let final_stage = read_manifest_stage(&watch_store, watch_import_id);
    let cancel_requested = ledger
        .lock()
        .ok()
        .and_then(|l| l.entries.get(&key).map(|e| e.cancel_requested))
        .unwrap_or(false);
    match result {
        // Scratch committed — the durable commit is real; the live
        // controller still owes the same `CommitVerifiedImport` (the
        // manifest skips finished stages and lands `controller.apply`
        // with its real revision check on reconcile).
        Some(Ok(ImportWorkerResult::Audio(receipt))) => {
            if drive.is_cancelled() {
                cancel.cancel();
            }
            let parked = if let Ok(mut l) = ledger.lock()
                && let Some(epoch) = audio_epoch
            {
                l.park_audio_commit(&key, epoch, *receipt)
            } else {
                false
            };
            if parked {
                Ok(serde_json::json!({
                    "job_key": key, "outcome": "commit-pending",
                }))
            } else {
                finish(cancelled_audio(final_stage));
                Err(ruviform_ui::ipc::ErrorBody::new(
                    ruviform_ui::ipc::codes::CANCELLED,
                    "audio placement cancelled or retired before commit",
                ))
            }
        }
        Some(Ok(ImportWorkerResult::Bytes)) => {
            ledger_park(&ledger, &key);
            Ok(serde_json::json!({
                "job_key": key, "outcome": "commit-pending",
            }))
        }
        Some(Err(ImportError::Provider(pe))) if pe.kind() == ProviderErrorKind::Cancelled => {
            if audio || cancel_requested || final_stage < Some(ImportStage::Published) {
                // A user cancel — or the park never armed — is an
                // honest `Cancelled` terminal; a durable manifest makes
                // it resumable.
                finish(LibraryJobTerminal::Cancelled {
                    resumable: final_stage.is_some(),
                    stage: final_stage.map(ux_stage).map(str::to_string),
                });
                Err(ruviform_ui::ipc::ErrorBody::new(
                    ruviform_ui::ipc::codes::CANCELLED,
                    "import cancelled",
                ))
            } else {
                // The watcher's own park raised the token — the commit
                // stays owed to the reconcile.
                ledger_park(&ledger, &key);
                Ok(serde_json::json!({
                    "job_key": key, "outcome": "commit-pending",
                }))
            }
        }
        Some(Err(e)) => {
            let t = job_terminal(&e, final_stage);
            finish(t);
            Err(ruviform_ui::ipc::ErrorBody::new(
                ruviform_ui::ipc::codes::SERVICE_ERROR,
                e.to_string(),
            ))
        }
        None => {
            finish(LibraryJobTerminal::Failed {
                reason: "job-state".to_string(),
                detail: "import worker died without a result".to_string(),
            });
            Err(ruviform_ui::ipc::ErrorBody::new(
                ruviform_ui::ipc::codes::WORKER_FAILED,
                "import worker died without a result",
            ))
        }
    }
}

// ── tests ───────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;
    use std::sync::Mutex;

    use synvelis_library::{
        AccessMode, AssetKind, AssetObservation, AssetStat, Capability, EntryFacts, ImportManifest,
        MediaFacts, PinCapability, PinProof, PinnedRead, ProviderCapabilities, ProviderDescriptor,
        ProviderKind, RevisionKey, UnavailableReason,
    };
    use synvelis_project::{CounterIdGenerator, Project, ProjectId};

    /// Empty in-memory blob store for import tests.
    struct MemBlobs;

    impl ProjectBlobStore for MemBlobs {
        fn open(
            &self,
            _object: &synvelis_library::ObjectIdentity,
        ) -> Result<synvelis_library::BlobObject, ProviderError> {
            Err(ProviderError::new(ProviderErrorKind::NotFound, "no blob"))
        }
        fn stat(&self, _object: &synvelis_library::ObjectIdentity) -> Result<u64, ProviderError> {
            Err(ProviderError::new(ProviderErrorKind::NotFound, "no blob"))
        }
    }

    /// One-shot channel reader for fake preview bytes.
    struct ChanReader(std::sync::mpsc::Receiver<Vec<u8>>);

    impl Read for ChanReader {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            match self.0.try_recv() {
                Ok(b) => {
                    let n = b.len().min(buf.len());
                    buf[..n].copy_from_slice(&b[..n]);
                    Ok(n)
                }
                Err(_) => Ok(0),
            }
        }
    }

    /// The bytes `open_pinned` streams — the pin's `expected_size`
    /// claim must match them honestly (the verified-import pipeline
    /// checks the staged byte length against the pin).
    const PINNED_BYTES: &[u8] = b"fake-asset-bytes-for-import";

    /// In-memory fake provider — browse/stat/pin/preview scripted,
    /// search optional, cursor validation delegated to the library's
    /// own `decode_cursor`-style rules via opaque tokens.
    struct FakeProvider {
        id: ProviderId,
        kind: ProviderKind,
        caps: ProviderCapabilities,
        pages: Mutex<Vec<BrowsePage>>,
        stats: Mutex<Vec<(String, AssetStat)>>,
        preview_bytes: Vec<u8>,
        preview_supported: bool,
        search_results: Mutex<Option<BrowsePage>>,
        pin_unsupported: bool,
        pinned_supported: bool,
        /// Provider `browse` invocations — the cache-hit oracle for
        /// the ALIB-CACHE-UX-1 dispatch tests (synvelis#89).
        browse_calls: std::sync::atomic::AtomicU64,
        browse_fault: Mutex<Option<ProviderErrorKind>>,
    }

    impl FakeProvider {
        fn new(id: u128, searchable: bool, pinnable: bool, preview: bool) -> Self {
            Self {
                id: ProviderId::new(id),
                kind: ProviderKind::LocalFolder,
                caps: ProviderCapabilities {
                    browse: Capability::Supported,
                    stat: Capability::Supported,
                    search: if searchable {
                        Capability::Supported
                    } else {
                        Capability::Unsupported {
                            reason: synvelis_library::UnsupportedReason::RequiresIndex,
                        }
                    },
                    pin: if pinnable {
                        PinCapability::ImmutableObject
                    } else {
                        PinCapability::Unsupported {
                            reason: synvelis_library::UnsupportedReason::NotSupportedByBackend,
                        }
                    },
                    range_read: Capability::Supported,
                    preview: if preview {
                        Capability::Supported
                    } else {
                        Capability::Unsupported {
                            reason: synvelis_library::UnsupportedReason::NotImplemented,
                        }
                    },
                    fetch: Capability::Supported,
                    checksum_hint: Capability::Unsupported {
                        reason: synvelis_library::UnsupportedReason::NotImplemented,
                    },
                    access: AccessMode::ReadOnly,
                },
                pages: Mutex::new(Vec::new()),
                stats: Mutex::new(Vec::new()),
                preview_bytes: b"fake-preview".to_vec(),
                preview_supported: preview,
                search_results: Mutex::new(None),
                pin_unsupported: !pinnable,
                pinned_supported: false,
                browse_calls: std::sync::atomic::AtomicU64::new(0),
                browse_fault: Mutex::new(None),
            }
        }

        /// Overrides the provider family — the cache-exemption lane
        /// needs a non-`LocalFolder` kind (`ProjectAssets`).
        fn with_kind(mut self, kind: ProviderKind) -> Self {
            self.kind = kind;
            self
        }

        /// Provider `browse` invocations so far.
        fn browse_calls(&self) -> u64 {
            self.browse_calls.load(std::sync::atomic::Ordering::SeqCst)
        }

        /// Whether `open_pinned` serves bytes — the verified-import
        /// pipeline stages them end-to-end (pin evidence vs fetchable
        /// bytes are distinct capabilities in the contract).
        fn with_pinned_bytes(mut self, supported: bool) -> Self {
            self.pinned_supported = supported;
            self
        }

        fn with_page(mut self, page: BrowsePage) -> Self {
            self.pages.get_mut().unwrap().push(page);
            self
        }
    }

    impl AssetProvider for FakeProvider {
        fn id(&self) -> ProviderId {
            self.id
        }
        fn kind(&self) -> ProviderKind {
            self.kind.clone()
        }
        fn capabilities(&self, _asset: Option<&RemoteAssetRef>) -> ProviderCapabilities {
            self.caps.clone()
        }
        fn browse(
            &self,
            req: &BrowseRequest,
            _cx: &ProviderContext,
        ) -> Result<BrowsePage, ProviderError> {
            self.browse_calls
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            if let Some(kind) = *self.browse_fault.lock().unwrap() {
                return Err(ProviderError::new(
                    kind,
                    "controlled catalog observation failure",
                ));
            }
            let pages = self.pages.lock().unwrap();
            if pages.is_empty() {
                return Ok(BrowsePage {
                    entries: Vec::new(),
                    next_cursor: None,
                    coverage: Coverage::Complete,
                    observed_at: synvelis_library::ObservedAt::now(),
                });
            }
            let idx = req
                .cursor
                .as_ref()
                .and_then(|c| c.as_str().parse::<usize>().ok())
                .unwrap_or(0);
            if idx >= pages.len() {
                return Err(ProviderError::new(
                    ProviderErrorKind::CursorInvalid,
                    "cursor out of range",
                ));
            }
            Ok(pages[idx].clone())
        }
        fn stat(
            &self,
            asset: &RemoteAssetRef,
            cx: &ProviderContext,
        ) -> Result<AssetStat, ProviderError> {
            // Cooperative providers observe the context cancel token —
            // the fake does too so preview-cancel regressions are real.
            if cx.cancel.is_cancelled() {
                return Err(ProviderError::new(
                    ProviderErrorKind::Cancelled,
                    "cancelled",
                ));
            }
            let stats = self.stats.lock().unwrap();
            for (loc, stat) in stats.iter() {
                if loc == asset.locator.as_str() {
                    return Ok(stat.clone());
                }
            }
            Err(ProviderError::new(
                ProviderErrorKind::NotFound,
                "no stat scripted",
            ))
        }
        fn pin(
            &self,
            asset: &RemoteAssetRef,
            _cx: &ProviderContext,
        ) -> Result<PinnedAssetRef, ProviderError> {
            if self.pin_unsupported {
                return Err(ProviderError::unsupported("pin", "fake"));
            }
            Ok(PinnedAssetRef {
                asset: asset.clone(),
                proof: PinProof::ImmutableObject {
                    revision: RevisionKey::new("commit:abc123").unwrap(),
                },
                object_identity: synvelis_library::ObjectIdentity::new("blob:test").unwrap(),
                expected_size: Some(PINNED_BYTES.len() as u64),
                digest_hint: None,
            })
        }
        fn open_pinned(
            &self,
            pin: &PinnedAssetRef,
            _cx: &ProviderContext,
        ) -> Result<PinnedRead, ProviderError> {
            if !self.pinned_supported {
                return Err(ProviderError::unsupported("open_pinned", "fake"));
            }
            let (tx, rx) = std::sync::mpsc::channel();
            tx.send(PINNED_BYTES.to_vec()).unwrap();
            drop(tx);
            let slot = Arc::new(synvelis_library::FetchSlot::new());
            Ok(PinnedRead {
                reader: Box::new(ChanReader(rx)),
                claims: synvelis_library::FetchClaims {
                    object_identity: pin.object_identity.clone(),
                    expected_size: pin.expected_size,
                    verification: synvelis_library::VerificationPolicy::IdentityBound {
                        scheme: "fake-blob".to_string(),
                    },
                },
                completion: synvelis_library::FetchCompletion::new(slot),
            })
        }
        fn search(
            &self,
            _query: &SearchQuery,
            _cx: &ProviderContext,
        ) -> Result<BrowsePage, ProviderError> {
            self.search_results
                .lock()
                .unwrap()
                .clone()
                .ok_or_else(|| ProviderError::unsupported("search", "fake"))
        }
        fn open_preview(
            &self,
            _asset: &RemoteAssetRef,
            _range: Option<synvelis_library::ByteRange>,
            _cx: &ProviderContext,
        ) -> Result<PinnedRead, ProviderError> {
            if !self.preview_supported {
                return Err(ProviderError::unsupported("open_preview", "fake"));
            }
            let bytes = self.preview_bytes.clone();
            let (tx, rx) = std::sync::mpsc::channel();
            tx.send(bytes).unwrap();
            drop(tx);
            let slot = Arc::new(synvelis_library::FetchSlot::new());
            Ok(PinnedRead {
                reader: Box::new(ChanReader(rx)),
                claims: synvelis_library::FetchClaims {
                    object_identity: synvelis_library::ObjectIdentity::new("prev:test").unwrap(),
                    expected_size: None,
                    verification: synvelis_library::VerificationPolicy::Unverified,
                },
                completion: synvelis_library::FetchCompletion::new(slot),
            })
        }
    }

    fn entry(name: &str, locator: &str, kind: EntryKind) -> BrowseEntry {
        BrowseEntry {
            locator: OpaqueLocator::new(locator).unwrap(),
            display_name: name.to_string(),
            kind,
            availability: Availability::Available,
            facts: EntryFacts {
                byte_len: AssetObservation::observed(
                    10u64,
                    synvelis_library::ObservationOrigin::Provider,
                ),
                modified: AssetObservation::unknown(UnavailableReason::NotProvided),
                kind: AssetObservation::observed(
                    AssetKind::File,
                    synvelis_library::ObservationOrigin::Provider,
                ),
                checksum_hint: AssetObservation::unknown(UnavailableReason::NotProvided),
                media: MediaFacts::all_unknown(),
            },
            via_symlink: false,
        }
    }

    fn page(entries: Vec<BrowseEntry>, coverage: Coverage, cursor: Option<&str>) -> BrowsePage {
        BrowsePage {
            entries,
            next_cursor: cursor.map(|c| OpaquePageCursor::new(c).unwrap()),
            coverage,
            observed_at: synvelis_library::ObservedAt::now(),
        }
    }

    fn model_with(provider: FakeProvider) -> LibraryViewModel {
        model_with_arc(Arc::new(provider))
    }

    /// [`model_with`] over a shared provider handle — cache-dispatch
    /// tests keep the `Arc` to read `browse_calls` after actions.
    fn model_with_arc(provider: Arc<FakeProvider>) -> LibraryViewModel {
        let mut registry = ProviderRegistry::new();
        registry
            .register(
                ProviderDescriptor {
                    id: provider.id,
                    kind: provider.kind.clone(),
                    display_name: "fake".to_string(),
                },
                provider,
            )
            .unwrap();
        LibraryViewModel::new(Arc::new(registry), PrincipalId::new("test").unwrap())
    }

    fn preview_views() -> LibraryViews {
        let model = model_with(FakeProvider::new(1, true, true, true));
        let mut views = LibraryViews::new();
        views.set_backend(LibraryBackend {
            registry: model.registry,
            principal: model.principal,
            cache: None,
        });
        views
    }

    #[test]
    fn listing_identity_tracks_mutations_not_repaints_and_never_wraps() {
        let mut views = preview_views();
        let view = ruviform_ui::dock::ViewInstanceId::new(1).unwrap();
        let model = views.model_mut(view).unwrap();
        let target = |m: &LibraryViewModel| m.selection_target().unwrap().target;
        let initial = target(model);
        select(model);
        let mut seen = std::collections::HashSet::from([initial.clone(), target(model)]);
        for append in [false, true, false] {
            model.apply_page(
                page(
                    vec![entry("a", "loc-a", EntryKind::Asset)],
                    Coverage::Complete,
                    None,
                ),
                append,
            );
            assert!(seen.insert(target(model)));
            let before = target(model);
            model.entry_select("loc-a");
            model.entry_stat("loc-a");
            let _ = library_spec(model, &[]);
            assert_eq!(target(model), before);
        }
        model.browse_scope("folder");
        assert!(seen.insert(target(model)));
        model.search_clear();
        assert!(seen.insert(target(model)));
        select(model);
        assert!(seen.insert(target(model)));
        model.listing_revision = Some(u64::MAX);
        model.invalidate_listing();
        model.invalidate_listing();
        assert!(model.selection_target().is_none());
        views.remove(view);
        assert_ne!(initial, target(views.model_mut(view).unwrap()));
        views.remove(view);
        views.last_model_epoch = u64::MAX;
        assert!(views.model_mut(view).unwrap().selection_target().is_none());
    }

    #[test]
    fn preview_terminals_require_live_epoch_owner_and_in_flight_surface() {
        let mut views = preview_views();
        let view = ruviform_ui::dock::ViewInstanceId::new(1).unwrap();
        let key = LibraryJobLedger::preview_key(view);
        let jobs = views.jobs();
        let mut controller = ProjectController::new(
            Project::new(ProjectId::new(1), "preview"),
            Box::new(CounterIdGenerator::new(1)),
        );
        let revision = controller.live_revision();
        let mut previous = 0;
        for case in ["round-trip", "provider", "cancel", "plan", "close", "same"] {
            let model = views.model_mut(view).unwrap();
            select(model);
            model.entry_select("loc-a");
            let LibraryJobBegin::Spawn { epoch, .. } = jobs.lock().unwrap().begin(
                key.clone(),
                LibraryJobKind::PreviewFetch,
                view,
                None,
                None,
            ) else {
                panic!("terminal key must admit a fresh request");
            };
            assert!(epoch > previous);
            model.prepare_preview_at("loc-a", &key, epoch).unwrap();
            assert!(model.owns_preview(&key, epoch));
            assert!(!model.owns_preview(&key, previous));
            previous = epoch;
            match case {
                "round-trip" => {
                    model.entry_select("loc-b");
                    model.entry_select("loc-a");
                }
                "provider" => select(model),
                "cancel" => model.preview_cancel(),
                "plan" => model.preview_plan("loc-b", true),
                "close" => views.remove(view),
                "same" => model.entry_select("loc-a"),
                _ => unreachable!(),
            }
            let model = views.model_mut(view).unwrap();
            let expected = serde_json::to_value(&model.state.preview).unwrap();
            let terminal = if case == "round-trip" {
                LibraryJobTerminal::Failed {
                    reason: "offline".to_owned(),
                    detail: "old".to_owned(),
                }
            } else {
                LibraryJobTerminal::PreviewReady { byte_len: 12 }
            };
            let fault = serde_json::to_value(&model.state.fault).unwrap();
            jobs.lock().unwrap().finish(&key, terminal);
            assert!(!views.reconcile_jobs(&mut controller, None));
            let model = views.model_mut(view).unwrap();
            if case == "same" {
                assert!(matches!(
                    model.state.preview,
                    PreviewUiState::Ready { byte_len: 12, .. }
                ));
                model.reset_preview();
            } else {
                assert_eq!(
                    serde_json::to_value(&model.state.preview).unwrap(),
                    expected,
                    "{case}"
                );
                assert_eq!(serde_json::to_value(&model.state.fault).unwrap(), fault);
            }
            assert!(jobs.lock().unwrap().entries[&key].projected);
            assert!(!views.reconcile_jobs(&mut controller, None));
            if case == "same" {
                assert!(matches!(
                    views.model(view).unwrap().state.preview,
                    PreviewUiState::Idle
                ));
            }
            assert_eq!(controller.live_revision(), revision);
        }
    }

    fn select(model: &mut LibraryViewModel) {
        model.apply(
            &LibraryAction::ProviderSelect {
                provider: "provider-00000000000000000000000000000001".to_string(),
            },
            None,
            None,
        );
    }

    #[test]
    fn providers_and_select_roundtrip() {
        let mut m = model_with(FakeProvider::new(1, true, true, true));
        let providers = m.providers();
        assert_eq!(providers.len(), 1);
        assert!(
            providers[0].capabilities.browse.is_supported()
                && providers[0].capabilities.search.is_supported()
                && providers[0].capabilities.pin.is_supported()
        );
        select(&mut m);
        assert!(m.state().fault.is_none());
        assert!(m.state().provider.is_some());
        // spec is deterministic
        let s1 = library_spec(&m, &[]);
        let s2 = library_spec(&m, &[]);
        assert_eq!(
            serde_json::to_string(&s1).unwrap(),
            serde_json::to_string(&s2).unwrap()
        );
    }

    #[test]
    fn library_pages_preserve_shared_jobs_and_local_import_actions() {
        let mut m = model_with(FakeProvider::new(1, true, true, true));
        select(&mut m);
        m.entry_select("loc-a");
        let view = ruviform_ui::dock::ViewInstanceId::new(7).unwrap();
        let other = ruviform_ui::dock::ViewInstanceId::new(8).unwrap();
        let mut ledger = LibraryJobLedger::default();
        let _ = ledger.begin(
            "import:test".into(),
            LibraryJobKind::ImportSubmit,
            view,
            Some("test".into()),
            None,
        );
        ledger.report("import:test", 3, 9, "verifying");
        let _ = ledger.begin(
            "preview:other".into(),
            LibraryJobKind::PreviewFetch,
            other,
            None,
            None,
        );
        let jobs = ledger.snapshot();
        let spec = library_spec(&m, &jobs);
        let ComponentSpec::Panel(root) = spec.root else {
            panic!("Library root panel");
        };
        let ComponentSpec::Label(summary) = &root.children[1] else {
            panic!("always-visible shared summary");
        };
        assert_eq!(summary.key.0, "library.jobs.summary");
        assert_eq!(
            summary.text,
            format!("Jobs: 2 active / 2 total · import-submit {view} #1: running · verifying 3/9")
        );
        let Some(ComponentSpec::Tabs(tabs)) = root.children.last() else {
            panic!("Library pages");
        };
        assert_eq!(tabs.key.0, "library.tabs");
        assert_eq!(tabs.active, 0);
        assert_eq!(tabs.selection.as_ref().unwrap().target, "view");
        assert_eq!(
            tabs.tabs
                .iter()
                .map(|tab| tab.title.as_str())
                .collect::<Vec<_>>(),
            ["Browse", "Details / Import", "Jobs"]
        );
        let ComponentSpec::Split(browse) = tabs.tabs[0].child.as_ref() else {
            panic!("bounded Browse panes");
        };
        assert_eq!(browse.axis, ruviform_ui::dock::Axis::Vertical);
        assert_eq!(browse.ratio.to_bits(), 0.3_f64.to_bits());
        assert_eq!(browse.children[0].key().0, "library.providers.panel");
        assert_eq!(browse.children[1].key().0, "library.browse");
        let ComponentSpec::Panel(details) = tabs.tabs[1].child.as_ref() else {
            panic!("Details page");
        };
        assert_eq!(
            details
                .children
                .iter()
                .map(|child| child.key().0.as_str())
                .collect::<Vec<_>>(),
            [
                "library.detail",
                "library.import",
                "library.preview",
                "library.drag"
            ]
        );
        assert_eq!(tabs.tabs[2].child.as_ref(), &jobs_panel(&jobs));

        ledger.finish(
            "import:test",
            LibraryJobTerminal::CommittedLive {
                import_id: "test".into(),
                asset_id: "asset".into(),
                source_id: "source".into(),
                clip_id: None,
                revision: 41,
                content_digest: "digest".into(),
                byte_len: 9,
                reused: false,
            },
        );
        ledger.finish(
            "preview:other",
            LibraryJobTerminal::PreviewReady { byte_len: 3 },
        );
        let summary = job_summary(&ledger.snapshot());
        assert!(summary.contains("Jobs: 0 active / 2 total"));
        assert!(
            summary.contains("committed-live rev=41 reused=false (live receipt; Save is separate)")
        );
        assert_eq!(job_summary(&[]), "Jobs: 0 active / 0 total");
    }

    #[test]
    fn browse_complete_empty_is_not_failure() {
        let mut m = model_with(FakeProvider::new(1, false, false, false));
        select(&mut m);
        m.apply(&LibraryAction::BrowseRefresh {}, None, None);
        assert!(m.state().fault.is_none());
        assert_eq!(m.state().coverage.as_deref(), Some("complete"));
        assert_eq!(m.state().entries, Vec::new());
    }

    #[test]
    fn browse_pages_and_cursor_invalid() {
        let p1 = page(
            vec![entry("a.wav", "loc-a", EntryKind::Asset)],
            Coverage::Partial,
            Some("1"),
        );
        let p2 = page(
            vec![entry("b.wav", "loc-b", EntryKind::Asset)],
            Coverage::Complete,
            None,
        );
        let fake = FakeProvider::new(1, false, false, false).with_page(p1);
        fake.pages.lock().unwrap().push(p2);
        let mut m = model_with(fake);
        select(&mut m);
        m.apply(&LibraryAction::BrowseRefresh {}, None, None);
        assert_eq!(m.state().entries.len(), 1);
        assert_eq!(m.state().coverage.as_deref(), Some("partial"));
        assert!(m.state().next_cursor.is_some());
        m.apply(&LibraryAction::BrowseMore {}, None, None);
        assert_eq!(m.state().entries.len(), 2);
        assert_eq!(m.state().coverage.as_deref(), Some("complete"));
        assert!(m.state().next_cursor.is_none());
        // cursor exhausted → malformed, not a fake page
        m.apply(&LibraryAction::BrowseMore {}, None, None);
        assert_eq!(
            m.state().fault.as_ref().map(|f| f.reason),
            Some(LibraryReason::Malformed)
        );
    }

    // ── catalog cache dispatch (ALIB-CACHE-UX-1, synvelis#89) ──────

    /// A `LibraryCache` over a fresh temp root; returns the handle
    /// and the dir for cleanup.
    fn open_test_cache(tag: &str) -> (Arc<LibraryCache>, std::path::PathBuf) {
        let dir = synvelis_test_support::test_tmp_dir().join(format!(
            "sv89-ws-cache-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let cache = Arc::new(
            LibraryCache::open(dir.join("cache"), synvelis_library::CachePolicy::default())
                .expect("open test cache"),
        );
        (cache, dir)
    }

    fn accumulated_catalog_coverage_after_failure(
        kind: ProviderErrorKind,
        expected: &str,
        expire_before_append: bool,
    ) {
        let entries = (0..65)
            .map(|i| {
                let name = format!("asset-{i:02}.wav");
                entry(&name, &name, EntryKind::Asset)
            })
            .collect();
        let provider = Arc::new(FakeProvider::new(1, true, true, true).with_page(page(
            entries,
            Coverage::Complete,
            None,
        )));
        let (cache, dir) = open_test_cache(expected);
        let cache_root = cache.root().to_owned();
        let mut m = model_with_arc(provider.clone());
        m.set_cache(Some(cache));
        select(&mut m);
        m.apply(&LibraryAction::BrowseRefresh {}, None, None);
        assert_eq!(m.state().entries.len(), 64);
        assert_eq!(m.state().coverage.as_deref(), Some("partial"));
        let first = m.state().entries.clone();
        let token = m.state().next_cursor.clone().expect("real cache cursor");
        let first_hits = provider.browse_calls();
        m.apply(&LibraryAction::BrowseMore {}, None, None);
        assert_eq!(m.state().entries.len(), 65);
        assert_eq!(m.state().coverage.as_deref(), Some("complete"));
        let full = m.state().entries.clone();
        assert_eq!(provider.browse_calls(), first_hits);

        *provider.browse_fault.lock().unwrap() = Some(kind);
        m.apply(&LibraryAction::BrowseRefresh {}, None, None);
        assert_eq!(provider.browse_calls(), first_hits + 1);
        assert_eq!(m.state().entries, first);
        assert_eq!(m.state().next_cursor.as_deref(), Some(token.as_str()));
        assert_eq!(m.state().coverage.as_deref(), Some(expected));
        assert!(m.state().fault.is_none());

        // Reopen under an explicitly expired TTL, without sleeping,
        // to exercise the ordinary pinned Stale continuation too.
        if expire_before_append {
            let aged = LibraryCache::open(
                &cache_root,
                synvelis_library::CachePolicy {
                    catalog_ttl: std::time::Duration::ZERO,
                    ..synvelis_library::CachePolicy::default()
                },
            )
            .unwrap();
            assert_eq!(aged.stats().expired_entries, 1);
            m.set_cache(Some(Arc::new(aged)));
        }
        // This is a real pinned cache continuation, not another
        // provider observation. It cannot establish recovery.
        m.apply(&LibraryAction::BrowseMore {}, None, None);
        assert_eq!(m.state().entries, full);
        assert!(m.state().next_cursor.is_none());
        assert_eq!(provider.browse_calls(), first_hits + 1);
        let accumulated = m.state().coverage.clone();

        if expire_before_append {
            let fresh =
                LibraryCache::open(&cache_root, synvelis_library::CachePolicy::default()).unwrap();
            m.set_cache(Some(Arc::new(fresh)));
        }
        *provider.browse_fault.lock().unwrap() = None;
        *provider.pages.lock().unwrap() = vec![page(
            vec![entry("reobserved.wav", "reobserved", EntryKind::Asset)],
            Coverage::Complete,
            None,
        )];
        m.apply(&LibraryAction::BrowseRefresh {}, None, None);
        assert_eq!(provider.browse_calls(), first_hits + 2);
        assert_eq!(m.state().entries.len(), 1);
        assert_eq!(m.state().entries[0].display_name, "reobserved.wav");
        assert_eq!(m.state().coverage.as_deref(), Some("complete"));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(accumulated.as_deref(), Some(expected));
    }

    #[test]
    fn cached_listing_append_preserves_offline_until_reobserved() {
        accumulated_catalog_coverage_after_failure(
            ProviderErrorKind::Offline,
            "offline-cached",
            false,
        );
    }

    #[test]
    fn cached_listing_append_preserves_stale_until_reobserved() {
        accumulated_catalog_coverage_after_failure(ProviderErrorKind::TransientIo, "stale", false);
    }

    #[test]
    fn cached_listing_append_preserves_offline_when_pinned_index_expires() {
        accumulated_catalog_coverage_after_failure(
            ProviderErrorKind::Offline,
            "offline-cached",
            true,
        );
    }

    #[test]
    fn catalog_cache_hit_skips_walk_and_refresh_rewalks() {
        // With a cache bound, Normal-mode lists serve the TTL-fresh
        // index without a provider call; `browse.refresh` keeps its
        // revalidation meaning and re-walks inside the TTL.
        let provider = Arc::new(FakeProvider::new(1, true, true, true).with_page(page(
            vec![entry("a.wav", "loc-a", EntryKind::Asset)],
            Coverage::Complete,
            None,
        )));
        let (cache, dir) = open_test_cache("hit");
        let mut m = model_with_arc(provider.clone());
        m.set_cache(Some(cache));
        select(&mut m);
        m.apply(&LibraryAction::BrowseRefresh {}, None, None);
        assert_eq!(provider.browse_calls(), 1, "initial refresh walks once");

        // `search.clear` re-lists browse in Normal mode — the fresh
        // index serves without reaching the provider.
        m.apply(&LibraryAction::SearchClear {}, None, None);
        assert_eq!(provider.browse_calls(), 1, "fresh index — no provider walk");
        assert_eq!(m.state().entries.len(), 1);
        assert!(m.state().fault.is_none());

        m.apply(&LibraryAction::BrowseRefresh {}, None, None);
        assert_eq!(provider.browse_calls(), 2, "refresh must re-walk");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn catalog_cache_exempts_project_assets_provider() {
        // `ProjectAssetsProvider` stays on the direct path even with a
        // cache bound: its catalog revision is the live project
        // session's and generation ownership for it is undesigned
        // (synvelis#89) — caching it under the live-provider
        // generation could serve a stale project catalog.
        let provider = Arc::new(
            FakeProvider::new(1, true, true, true)
                .with_kind(ProviderKind::ProjectAssets)
                .with_page(page(
                    vec![entry("a.wav", "loc-a", EntryKind::Asset)],
                    Coverage::Complete,
                    None,
                )),
        );
        let (cache, dir) = open_test_cache("exempt");
        let mut m = model_with_arc(provider.clone());
        m.set_cache(Some(cache));
        select(&mut m);
        m.apply(&LibraryAction::BrowseRefresh {}, None, None);
        m.apply(&LibraryAction::SearchClear {}, None, None);
        assert_eq!(
            provider.browse_calls(),
            2,
            "exempt kind keeps the direct provider path"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn unsupported_search_is_typed_not_empty() {
        let mut m = model_with(FakeProvider::new(1, false, false, false));
        select(&mut m);
        m.apply(
            &LibraryAction::SearchSet {
                text: "kick".to_string(),
            },
            None,
            None,
        );
        assert_eq!(
            m.state().fault.as_ref().map(|f| f.reason),
            Some(LibraryReason::UnsupportedCapability)
        );
        assert_eq!(m.state().entries, Vec::new());
        // The search mode was never entered — a refresh stays on the
        // (empty) browse listing rather than fabricating search rows.
        assert!(m.state().search_text.is_none());
    }

    #[test]
    fn search_mode_survives_refresh_and_more() {
        // Regression: refresh/more while a search listing is active
        // must continue the SEARCH (same cursor discipline), never
        // silently swap in browse rows underneath the user.
        let browse_page = page(
            vec![entry("b.wav", "loc-browse", EntryKind::Asset)],
            Coverage::Complete,
            None,
        );
        let search_page = page(
            vec![entry("s.wav", "loc-search", EntryKind::Asset)],
            Coverage::Complete,
            Some("sc1"),
        );
        let fake = FakeProvider::new(1, true, false, false).with_page(browse_page);
        *fake.search_results.lock().unwrap() = Some(search_page);
        let mut m = model_with(fake);
        select(&mut m);
        m.apply(
            &LibraryAction::SearchSet {
                text: "kick".to_string(),
            },
            None,
            None,
        );
        assert_eq!(m.state().entries.len(), 1);
        assert_eq!(m.state().entries[0].locator, "loc-search");
        assert!(m.state().fault.is_none());

        m.apply(&LibraryAction::BrowseRefresh {}, None, None);
        assert_eq!(m.state().entries.len(), 1);
        assert_eq!(m.state().entries[0].locator, "loc-search");
        assert!(m.state().fault.is_none());

        // `more` resumes the stored search cursor — the fake replays
        // its page, so entries stay search-sourced (appended), never
        // browse-sourced.
        m.apply(&LibraryAction::BrowseMore {}, None, None);
        assert_eq!(m.state().entries.len(), 2);
        assert!(m.state().entries.iter().all(|e| e.locator == "loc-search"));
        assert!(m.state().fault.is_none());
    }

    #[test]
    fn pin_unsupported_and_supported() {
        let mut m = model_with(FakeProvider::new(1, false, false, false));
        select(&mut m);
        m.apply(
            &LibraryAction::EntryPin {
                locator: "loc-a".to_string(),
            },
            None,
            None,
        );
        assert!(matches!(m.state().pin, PinUiState::Unsupported { .. }));

        let mut m2 = model_with(FakeProvider::new(2, false, true, false));
        // provider id 2
        m2.apply(
            &LibraryAction::ProviderSelect {
                provider: "provider-00000000000000000000000000000002".to_string(),
            },
            None,
            None,
        );
        m2.apply(
            &LibraryAction::EntryPin {
                locator: "loc-a".to_string(),
            },
            None,
            None,
        );
        assert!(matches!(m2.state().pin, PinUiState::Pinned { .. }));
    }

    #[test]
    fn inspector_pin_tracks_its_locator_across_selection_changes() {
        let mut provider = FakeProvider::new(1, false, true, false);
        for locator in ["loc-a", "loc-b"] {
            provider.stats.get_mut().unwrap().push((
                locator.to_string(),
                AssetStat {
                    asset: RemoteAssetRef {
                        provider: provider.id,
                        locator: OpaqueLocator::new(locator).unwrap(),
                    },
                    availability: Availability::Available,
                    facts: EntryFacts::all_unknown(),
                    provenance: Vec::new(),
                },
            ));
        }
        let mut m = model_with(provider);
        select(&mut m);
        m.entry_select("loc-a");
        m.entry_pin("loc-a");
        let evidence = m.state().pin.clone();
        assert!(matches!(evidence, PinUiState::Pinned { .. }));
        m.entry_select("loc-a");
        assert_eq!(m.state().pin, evidence, "same entry keeps its evidence");
        m.entry_select("loc-b");
        assert_eq!(m.state().selected_locator.as_deref(), Some("loc-b"));
        assert_eq!(m.state().stat.as_ref().unwrap().locator, "loc-b");
        assert_eq!(m.state().pin, PinUiState::Idle);
        let ComponentSpec::Panel(panel) = detail_panel(m.state()) else {
            panic!("inspector panel");
        };
        assert!(panel.children.iter().any(|child| matches!(
            child, ComponentSpec::Label(label)
                if label.key.0 == "library.detail.pin" && label.text == "pin: idle"
        )));
    }

    #[test]
    fn inspector_pin_before_selection_survives_only_for_its_own_entry() {
        let mut m = model_with(FakeProvider::new(1, false, true, false));
        select(&mut m);
        // Explicit pins do not require an ambient selection. Even a
        // subsequent stat failure must not attach A's evidence to B.
        m.entry_pin("loc-a");
        m.entry_select("loc-a");
        assert!(matches!(m.state().pin, PinUiState::Pinned { .. }));
        select(&mut m);
        m.entry_pin("loc-a");
        m.entry_select("loc-b");
        assert!(m.state().stat.is_none());
        assert_eq!(m.state().pin, PinUiState::Idle);
    }

    #[test]
    fn stat_preserves_availability_distinctions() {
        let mut fake = FakeProvider::new(1, false, false, false);
        fake.stats.get_mut().unwrap().push((
            "loc-off".to_string(),
            AssetStat {
                asset: RemoteAssetRef {
                    provider: fake.id,
                    locator: OpaqueLocator::new("loc-off").unwrap(),
                },
                availability: Availability::Offline,
                facts: EntryFacts::all_unknown(),
                provenance: Vec::new(),
            },
        ));
        fake.stats.get_mut().unwrap().push((
            "loc-miss".to_string(),
            AssetStat {
                asset: RemoteAssetRef {
                    provider: fake.id,
                    locator: OpaqueLocator::new("loc-miss").unwrap(),
                },
                availability: Availability::Missing {
                    detail: "gone".to_string(),
                },
                facts: EntryFacts::all_unknown(),
                provenance: Vec::new(),
            },
        ));
        let mut m = model_with(fake);
        select(&mut m);
        m.apply(
            &LibraryAction::EntryStat {
                locator: "loc-off".to_string(),
            },
            None,
            None,
        );
        assert!(matches!(
            m.state().stat.as_ref().map(|s| &s.availability),
            Some(Availability::Offline)
        ));
        m.apply(
            &LibraryAction::EntryStat {
                locator: "loc-miss".to_string(),
            },
            None,
            None,
        );
        assert!(matches!(
            m.state().stat.as_ref().map(|s| &s.availability),
            Some(Availability::Missing { .. })
        ));
        // unknown locator → typed NotFound fault
        m.apply(
            &LibraryAction::EntryStat {
                locator: "loc-none".to_string(),
            },
            None,
            None,
        );
        assert_eq!(
            m.state().fault.as_ref().map(|f| f.reason),
            Some(LibraryReason::Missing)
        );
    }

    #[test]
    fn entry_wire_preserves_observation_and_availability_tags() {
        // Stale/unknown facts and typed availability must survive the
        // wire projection verbatim — a stale size is never shown as a
        // fresh observed value, and an unavailable reason is never
        // flattened into a bare tag.
        let mut stale_entry = entry("s.wav", "loc-stale", EntryKind::Asset);
        stale_entry.availability = Availability::Unavailable {
            reason: UnavailableReason::PermissionDenied,
        };
        stale_entry.facts.byte_len = AssetObservation::Stale {
            value: 4096,
            at: synvelis_library::ObservedAt::now(),
            reason: synvelis_library::StaleReason::ProviderUnreachable,
        };
        stale_entry.facts.modified = AssetObservation::unknown(UnavailableReason::RequiresFetch);
        let wire = entry_wire(&stale_entry);
        assert!(matches!(
            wire.availability,
            Availability::Unavailable {
                reason: UnavailableReason::PermissionDenied
            }
        ));
        assert!(matches!(
            wire.byte_len,
            AssetObservation::Stale { value: 4096, .. }
        ));
        assert!(matches!(
            wire.modified,
            AssetObservation::Unknown {
                reason: UnavailableReason::RequiresFetch
            }
        ));
        // The serialized form keeps the same tags for drivers.
        let json = serde_json::to_value(&wire).unwrap();
        assert_eq!(json["byte_len"]["observation"], "stale");
        assert_eq!(json["modified"]["observation"], "unknown");
        assert_eq!(json["availability"]["state"], "unavailable");
    }

    #[test]
    fn preview_plan_consent_and_fetch_ready() {
        let mut m = model_with(FakeProvider::new(1, false, false, true));
        select(&mut m);
        // size unknown → full-download consent gate
        m.apply(
            &LibraryAction::PreviewPlan {
                locator: "loc-a".to_string(),
                allow_full_object: false,
            },
            None,
            None,
        );
        assert!(matches!(
            m.state().preview,
            PreviewUiState::PlanReady { ref plan, .. } if plan == "consent-required"
        ));
        // fetch without consent → still gated
        m.apply(
            &LibraryAction::PreviewFetch {
                locator: "loc-a".to_string(),
                allow_full_object: false,
            },
            None,
            None,
        );
        assert!(matches!(
            m.state().preview,
            PreviewUiState::PlanReady { ref plan, .. } if plan == "consent-required"
        ));
        // with consent → ready, and NOT an import
        m.apply(
            &LibraryAction::PreviewFetch {
                locator: "loc-a".to_string(),
                allow_full_object: true,
            },
            None,
            None,
        );
        assert!(matches!(m.state().preview, PreviewUiState::Ready { .. }));
        assert!(matches!(m.state().import, ImportUiState::Idle));
    }

    #[test]
    fn preview_cancel_is_typed() {
        let mut m = model_with(FakeProvider::new(1, false, false, true));
        select(&mut m);
        m.preview_cancel();
        m.apply(&LibraryAction::PreviewCancel {}, None, None);
        assert!(matches!(m.state().preview, PreviewUiState::Cancelled));
    }

    #[test]
    fn preview_cancel_does_not_poison_later_plan() {
        // Regression: `preview.plan`'s stat probe must not run under
        // the fetch cancel token — after `preview.cancel`, a plan
        // would otherwise see a cancelled context, lose the size hint,
        // and misclassify every asset as `consent-required`.
        let mut fake = FakeProvider::new(1, false, false, true);
        fake.stats.get_mut().unwrap().push((
            "loc-a".to_string(),
            AssetStat {
                asset: RemoteAssetRef {
                    provider: fake.id,
                    locator: OpaqueLocator::new("loc-a").unwrap(),
                },
                availability: Availability::Available,
                facts: EntryFacts {
                    byte_len: AssetObservation::observed(
                        10u64,
                        synvelis_library::ObservationOrigin::Provider,
                    ),
                    ..EntryFacts::all_unknown()
                },
                provenance: Vec::new(),
            },
        ));
        let mut m = model_with(fake);
        select(&mut m);
        m.apply(
            &LibraryAction::PreviewFetch {
                locator: "loc-a".to_string(),
                allow_full_object: true,
            },
            None,
            None,
        );
        m.apply(&LibraryAction::PreviewCancel {}, None, None);
        assert!(matches!(m.state().preview, PreviewUiState::Cancelled));

        m.apply(
            &LibraryAction::PreviewPlan {
                locator: "loc-a".to_string(),
                allow_full_object: false,
            },
            None,
            None,
        );
        // 10 bytes + range-read support → bounded, NOT the
        // unknown-size `consent-required` fallback a poisoned stat
        // would produce.
        assert!(matches!(
            m.state().preview,
            PreviewUiState::PlanReady { ref plan, .. } if plan == "bounded"
        ));
    }

    #[test]
    fn drag_ghost_never_mutates() {
        let mut m = model_with(FakeProvider::new(1, false, false, false));
        select(&mut m);
        m.apply(
            &LibraryAction::DragBegin {
                locator: "loc-a".to_string(),
            },
            None,
            None,
        );
        assert!(matches!(m.state().drag, DragUiState::Ghost { .. }));
        assert!(matches!(m.state().import, ImportUiState::Idle));
        m.apply(&LibraryAction::DragDrop {}, None, None);
        assert!(matches!(m.state().drag, DragUiState::Idle));
    }

    #[test]
    fn malformed_and_implicit_actions_are_typed() {
        let mut m = model_with(FakeProvider::new(1, false, false, false));
        // actions before provider.select → NoProvider
        m.apply(&LibraryAction::BrowseRefresh {}, None, None);
        assert_eq!(
            m.state().fault.as_ref().map(|f| f.reason),
            Some(LibraryReason::NoProvider)
        );
        // unknown provider
        m.apply(
            &LibraryAction::ProviderSelect {
                provider: "provider-00000000000000000000000000000009".to_string(),
            },
            None,
            None,
        );
        assert_eq!(
            m.state().fault.as_ref().map(|f| f.reason),
            Some(LibraryReason::UnknownProvider)
        );
        // import without ports/controller → malformed, never implicit
        select(&mut m);
        m.apply(
            &LibraryAction::ImportSubmit {
                import_id: serde_json::json!(7),
                locator: "loc-a".to_string(),
                expected_project_revision: None,
                allow_full_object: false,
                target: None,
            },
            None,
            None,
        );
        assert_eq!(
            m.state().fault.as_ref().map(|f| f.reason),
            Some(LibraryReason::Malformed)
        );
    }

    /// A strictly valid `Published` manifest for the fake provider's
    /// pinned bytes — recovery-stage evidence must have the same field
    /// relationships the library boundary validates.
    fn published_manifest(import_id: ImportId) -> ImportManifest {
        let provider = FakeProvider::new(1, false, true, false);
        let asset = RemoteAssetRef {
            provider: provider.id,
            locator: OpaqueLocator::new("loc-a").unwrap(),
        };
        let pin = provider
            .pin(
                &asset,
                &ProviderContext::new(PrincipalId::new("test").unwrap()),
            )
            .unwrap();
        ImportManifest {
            format_version: 1,
            import_id,
            asset_id: synvelis_project::AssetId::new(0x101),
            source_id: synvelis_project::SourceId::new(0x102),
            clip_id: None,
            expected_project_revision: ProjectRevision(0),
            source: pin,
            target: None,
            content_digest: Some(
                synvelis_library::ContentDigest::parse(
                    "sha256:937cd8b0fb0bd6ea218feb0c8818a4b4f7728f00842c316bd5d97c0940a122b6",
                )
                .unwrap(),
            ),
            byte_len: PINNED_BYTES.len() as u64,
            stage: ImportStage::Published,
            publish_indeterminate: false,
            materialized: Some(synvelis_library::BlobMaterialization::Created),
            durability: Some("file-sync".to_string()),
            directory_sync: Some(synvelis_library::DirectorySync::Supported),
        }
    }

    #[test]
    fn stray_well_formed_json_is_not_manifest_stage_evidence() {
        // The watcher may use only the canonical manifest for exactly
        // the import it watches. A parseable `Published` manifest under
        // another name must not arm an early commit park, and a canonical
        // file naming a foreign import must not count either.
        let dir = synvelis_test_support::test_tmp_dir().join(format!(
            "sv1261-stray-manifest-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let store = ImportStore::new(dir.join("staging"), dir.join("media"));
        let import_id = ImportId::new(61);
        let stage_dir = store.staging_dir(import_id);
        std::fs::create_dir_all(&stage_dir).expect("create staging dir");
        let manifest = published_manifest(import_id);
        std::fs::write(
            stage_dir.join("stray.json"),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .expect("write stray json");
        assert_eq!(read_manifest_stage(&store, import_id), None);

        std::fs::write(
            stage_dir.join("import-manifest.json"),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .expect("write canonical manifest");
        assert_eq!(
            read_manifest_stage(&store, import_id),
            Some(ImportStage::Published)
        );

        let foreign = published_manifest(ImportId::new(62));
        std::fs::write(
            stage_dir.join("import-manifest.json"),
            serde_json::to_vec(&foreign).unwrap(),
        )
        .expect("write foreign-id manifest");
        assert_eq!(read_manifest_stage(&store, import_id), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rebase_of_applied_import_is_already_applied_not_recoverable() {
        // A completed import is not a commit-pending recovery. Rebase
        // rejects the unnecessary mutation as `already-applied` and
        // leaves the manifest's original revision expectation intact.
        let dir = synvelis_test_support::test_tmp_dir().join(format!(
            "sv1261-rebase-applied-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let store = ImportStore::new(dir.join("staging"), dir.join("media"));
        let blobs = synvelis_library::LocalBlobDir::new(store.blob_dir());
        let publisher = synvelis_library::StagedBlobPublisher;
        let mut controller = ProjectController::new(
            Project::new(ProjectId::new(1), "rebase-applied"),
            Box::new(CounterIdGenerator::new(1)),
        );
        let mut m = model_with(FakeProvider::new(1, false, true, false).with_pinned_bytes(true));
        select(&mut m);
        let ports = LibraryImportPorts {
            store: &store,
            blobs: &blobs,
            publisher: &publisher,
        };
        m.apply(
            &LibraryAction::ImportSubmit {
                import_id: serde_json::json!(77),
                locator: "loc-a".to_string(),
                expected_project_revision: Some(0),
                allow_full_object: true,
                target: None,
            },
            Some(&ports),
            Some(&mut controller),
        );
        assert!(matches!(
            m.state().import,
            ImportUiState::CommittedLive { reused: false, .. }
        ));

        m.apply(
            &LibraryAction::ImportRebase {
                import_id: serde_json::json!(77),
                expected_project_revision: controller.live_revision().0,
            },
            Some(&ports),
            Some(&mut controller),
        );
        match &m.state().import {
            ImportUiState::Failed { reason, detail } => {
                assert_eq!(reason, LibraryReason::AlreadyApplied.code());
                assert!(detail.contains("already applied"), "{detail}");
            }
            other => panic!("rebase of an applied import must not be recoverable: {other:?}"),
        }
        let recovery = read_import_recovery(&store, ImportId::new(77)).expect("valid manifest");
        assert_eq!(
            recovery.manifest.expected_project_revision,
            ProjectRevision(0)
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn import_committed_live_with_receipt() {
        // Real ImportStore in a temp dir, real ProjectController,
        // in-memory blob store + StagedBlobPublisher.
        let dir = synvelis_test_support::test_tmp_dir().join(format!(
            "sv89-libui-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let store = ImportStore::new(dir.join("staging"), dir.join("media"));
        let blobs = MemBlobs;
        let publisher = synvelis_library::StagedBlobPublisher;
        let mut controller = ProjectController::new(
            Project::new(ProjectId::new(1), "lib-test"),
            Box::new(CounterIdGenerator::new(1)),
        );
        let mut m = model_with(FakeProvider::new(1, false, true, false));
        select(&mut m);
        let ports = LibraryImportPorts {
            store: &store,
            blobs: &blobs,
            publisher: &publisher,
        };
        // open_pinned is unsupported by the fake → import fails typed
        m.apply(
            &LibraryAction::ImportSubmit {
                import_id: serde_json::json!(42),
                locator: "loc-a".to_string(),
                expected_project_revision: Some(0),
                allow_full_object: true,
                target: None,
            },
            Some(&ports),
            Some(&mut controller),
        );
        // The fake cannot open_pinned → typed failure, never a fake
        // CommittedLive.
        assert!(!matches!(
            m.state().import,
            ImportUiState::CommittedLive { .. }
        ));
        let _ = std::fs::remove_dir_all(&dir);
    }

    // ── job ledger restore/reinsert (ALIB-05 residual, synvelis#646) ──

    /// An `ImportIntent` for the fake provider's pin — the shape a
    /// durable manifest reconstructs on restore.
    fn restore_intent(import_raw: u128, expected: u64) -> (ImportId, ImportIntent) {
        let asset = RemoteAssetRef {
            provider: ProviderId::new(1),
            locator: OpaqueLocator::new("loc-a").unwrap(),
        };
        let provider = FakeProvider::new(1, false, true, false);
        let pin = provider
            .pin(
                &asset,
                &ProviderContext::new(PrincipalId::new("test").unwrap()),
            )
            .unwrap();
        let id = ImportId::new(import_raw);
        (
            id,
            ImportIntent {
                import_id: id,
                expected_project_revision: ProjectRevision(expected),
                source: pin,
                target: None,
            },
        )
    }

    #[test]
    fn connection_changes_are_blocked_only_for_the_active_import_provider() {
        let views = LibraryViews::new();
        let view = ruviform_ui::dock::ViewInstanceId::new(3).unwrap();
        let (id, intent) = restore_intent(9, 4);
        let key = LibraryJobLedger::import_key(id);
        assert!(matches!(
            views.jobs().lock().unwrap().begin(
                key.clone(),
                LibraryJobKind::ImportSubmit,
                view,
                Some(id.to_tagged()),
                Some(intent),
            ),
            LibraryJobBegin::Spawn { .. }
        ));
        let a = std::collections::BTreeSet::from([ProviderId::new(1)]);
        let b = std::collections::BTreeSet::from([ProviderId::new(2)]);
        assert!(views.has_active_import_for(&a));
        assert!(!views.has_active_import_for(&b));
        views.jobs().lock().unwrap().finish(
            &key,
            LibraryJobTerminal::Cancelled {
                resumable: false,
                stage: None,
            },
        );
        assert!(!views.has_active_import_for(&a));
    }

    #[test]
    fn restore_pending_commit_projects_commit_owed_state() {
        // The reinserted entry is exactly the live `park_commit`
        // state — `running` + `commit-pending` + `pending_commit` —
        // with no worker (`runtime_job`/`terminal` absent): the
        // projection reads "commit owed", never a fake queued/running
        // worker.
        let mut ledger = LibraryJobLedger::default();
        let view = ruviform_ui::dock::ViewInstanceId::new(3).unwrap();
        let (id, intent) = restore_intent(9, 4);
        let progress = LibraryJobProgress {
            done: 4,
            total: UX_STAGE_TOTAL,
            detail: "commit-pending".to_string(),
        };
        let LibraryJobRestore::Reinserted { token, epoch } = ledger.restore_pending_commit(
            LibraryJobLedger::import_key(id),
            LibraryJobKind::ImportSubmit,
            view,
            Some(id.to_tagged()),
            intent,
            Some(progress.clone()),
        ) else {
            panic!("fresh key must reinsert");
        };
        assert!(!token.is_cancelled());
        assert!(epoch >= 1);

        let wire = ledger
            .snapshot()
            .into_iter()
            .find(|w| w.job_key == LibraryJobLedger::import_key(id))
            .unwrap();
        assert_eq!(wire.state, LibraryJobState::Running);
        assert_eq!(wire.stage.as_deref(), Some("commit-pending"));
        assert!(wire.pending_commit);
        assert_eq!(wire.progress, Some(progress));
        assert!(!wire.cancel_requested);
        assert!(wire.terminal.is_none());
        assert!(wire.runtime_job.is_none());
        assert_eq!(wire.epoch, epoch);

        // Dedup matches `begin`: a non-Done entry under the same key
        // is never overwritten — the same `ImportId` stays one job.
        let (_, intent2) = restore_intent(9, 4);
        assert!(matches!(
            ledger.restore_pending_commit(
                LibraryJobLedger::import_key(ImportId::new(9)),
                LibraryJobKind::ImportSubmit,
                view,
                Some(ImportId::new(9).to_tagged()),
                intent2,
                None,
            ),
            LibraryJobRestore::InFlight
        ));
    }

    #[test]
    fn restore_pending_commit_cancel_reaches_the_entry() {
        // `import.cancel` lands on the reinserted job through the same
        // `request_cancel` path a live job observes — the flag marks
        // the cancel, the owed commit still reconciles (a live parked
        // commit behaves identically).
        let mut ledger = LibraryJobLedger::default();
        let view = ruviform_ui::dock::ViewInstanceId::new(3).unwrap();
        let (id, intent) = restore_intent(10, 0);
        let _ = ledger.restore_pending_commit(
            LibraryJobLedger::import_key(id),
            LibraryJobKind::ImportSubmit,
            view,
            Some(id.to_tagged()),
            intent,
            None,
        );
        assert!(matches!(
            ledger.request_cancel(&LibraryJobLedger::import_key(id)),
            LibraryJobCancel::Requested
        ));
        let wire = ledger
            .snapshot()
            .into_iter()
            .find(|w| w.job_key == LibraryJobLedger::import_key(id))
            .unwrap();
        assert!(wire.cancel_requested);
        assert_eq!(wire.state, LibraryJobState::CancelRequested);
        assert!(wire.pending_commit);
    }

    /// Builds the durable half of a parked commit: `import_verified`
    /// driven on a scratch controller to `Committed` — the exact
    /// state `park_commit` owes — while the returned `project` stays
    /// untouched for the live controller.
    #[allow(clippy::type_complexity)]
    fn committed_scratch(
        import_raw: u128,
    ) -> (
        std::path::PathBuf,
        ImportStore,
        synvelis_library::LocalBlobDir,
        Arc<ProviderRegistry>,
        ProviderContext,
        ImportId,
        ImportIntent,
        Project,
    ) {
        let dir = synvelis_test_support::test_tmp_dir().join(format!(
            "sv646-libui-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let store = ImportStore::new(dir.join("staging"), dir.join("media"));
        let blobs = synvelis_library::LocalBlobDir::new(store.blob_dir());
        let publisher = synvelis_library::StagedBlobPublisher;
        let provider = FakeProvider::new(1, false, true, false).with_pinned_bytes(true);
        let mut registry = ProviderRegistry::new();
        registry
            .register(
                ProviderDescriptor {
                    id: provider.id,
                    kind: provider.kind.clone(),
                    display_name: "fake".to_string(),
                },
                Arc::new(provider),
            )
            .unwrap();
        let registry = Arc::new(registry);
        let cx = ProviderContext::new(PrincipalId::new("test").unwrap());

        let project = Project::new(ProjectId::new(1), "restore-test");
        let mut scratch = ProjectController::new_at_revision(
            project.clone(),
            ProjectRevision(0),
            Box::new(CounterIdGenerator::new(1 << 40)),
        );
        let asset = RemoteAssetRef {
            provider: ProviderId::new(1),
            locator: OpaqueLocator::new("loc-a").unwrap(),
        };
        let pin = registry
            .get(&ProviderId::new(1))
            .unwrap()
            .pin(&asset, &cx)
            .unwrap();
        let import_id = ImportId::new(import_raw);
        let intent = ImportIntent {
            import_id,
            expected_project_revision: ProjectRevision(0),
            source: pin,
            target: None,
        };
        import_verified(
            registry.get(&ProviderId::new(1)).unwrap().as_ref(),
            &intent,
            &store,
            &blobs,
            &publisher,
            &mut scratch,
            &cx,
        )
        .expect("dry-run import_verified commits the scratch");
        (dir, store, blobs, registry, cx, import_id, intent, project)
    }

    #[test]
    fn reconcile_replays_a_reinserted_pending_commit() {
        // AC1+AC2 at the lowest layer: a manifest the dry-run pipeline
        // already drove to `Committed` + a reinserted `pending_commit`
        // entry → `reconcile_jobs` replays `import_verified` on the
        // LIVE controller — the commit lands, the entry terminates
        // `committed-live`, and `applied_imports` records it.
        let (dir, store, blobs, registry, _cx, import_id, intent, project) = committed_scratch(11);
        let publisher = synvelis_library::StagedBlobPublisher;
        let mut views = LibraryViews::new();
        views.set_backend(LibraryBackend {
            registry,
            principal: PrincipalId::new("test").unwrap(),
            cache: None,
        });
        let view = ruviform_ui::dock::ViewInstanceId::new(3).unwrap();
        let _ = views.model_mut(view); // materialize the spawning view's model
        {
            let jobs = views.jobs();
            let mut ledger = jobs.lock().unwrap();
            let LibraryJobRestore::Reinserted { .. } = ledger.restore_pending_commit(
                LibraryJobLedger::import_key(import_id),
                LibraryJobKind::ImportSubmit,
                view,
                Some(import_id.to_tagged()),
                intent,
                None,
            ) else {
                panic!("fresh ledger must reinsert");
            };
        }
        // Before reconcile, the honest projection: running +
        // commit-pending, no runtime job, no terminal.
        let parked = views
            .jobs_snapshot()
            .into_iter()
            .find(|w| w.job_key == LibraryJobLedger::import_key(import_id))
            .unwrap();
        assert!(parked.pending_commit && parked.terminal.is_none());
        assert!(parked.runtime_job.is_none());

        let mut controller = ProjectController::new(project, Box::new(CounterIdGenerator::new(1)));
        let rev_before = controller.live_revision();
        let ports = LibraryImportPorts {
            store: &store,
            blobs: &blobs,
            publisher: &publisher,
        };
        let moved = views.reconcile_jobs(&mut controller, Some(&ports));
        assert!(moved, "the replayed commit advances the live revision");
        assert_ne!(controller.live_revision(), rev_before);
        assert!(
            controller.live().applied_imports.contains_key(&import_id),
            "the replayed commit registers in applied_imports"
        );
        let done = views
            .jobs_snapshot()
            .into_iter()
            .find(|w| w.job_key == LibraryJobLedger::import_key(import_id))
            .unwrap();
        assert_eq!(done.state, LibraryJobState::Done);
        assert!(!done.pending_commit);
        match &done.terminal {
            Some(LibraryJobTerminal::CommittedLive { reused, .. }) => assert!(!reused),
            other => panic!("expected committed-live terminal, got {other:?}"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reconcile_reinserted_without_ports_lands_unavailable() {
        // The filter picks a reinserted entry up even when the import
        // backend is unbound — the owed commit lands the typed
        // `unavailable` terminal rather than disappearing.
        let mut views = LibraryViews::new();
        let view = ruviform_ui::dock::ViewInstanceId::new(3).unwrap();
        let (import_id, intent) = restore_intent(12, 0);
        {
            let jobs = views.jobs();
            let mut ledger = jobs.lock().unwrap();
            let _ = ledger.restore_pending_commit(
                LibraryJobLedger::import_key(import_id),
                LibraryJobKind::ImportSubmit,
                view,
                Some(import_id.to_tagged()),
                intent,
                None,
            );
        }
        let mut controller = ProjectController::new(
            Project::new(ProjectId::new(1), "restore-test"),
            Box::new(CounterIdGenerator::new(1)),
        );
        let moved = views.reconcile_jobs(&mut controller, None);
        assert!(!moved, "no commit can land without ports");
        let done = views
            .jobs_snapshot()
            .into_iter()
            .find(|w| w.job_key == LibraryJobLedger::import_key(import_id))
            .unwrap();
        assert_eq!(done.state, LibraryJobState::Done);
        assert!(matches!(
            done.terminal,
            Some(LibraryJobTerminal::Failed { ref reason, .. }) if reason == "unavailable"
        ));
    }
}
