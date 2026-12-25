//! TIM-04 (issue #128) — plugin state snapshot consistency: capture
//! quality classification, content-addressed blob/manifest store,
//! save/restore receipts and HEAD readback reconciliation.
//!
//! Ownership boundary: the generic plugin host/lifecycle/state
//! contract stays in Ruviform (`HostCommand::SaveState`/
//! `RestoreState`, issue ruviform#196). This module owns the
//! Synvelis-side quality model, persistence and receipts — it never
//! duplicates host lifecycle machinery and never runs on the RT
//! path. `PluginStatePort` is the non-RT seam a host adapter (e.g.
//! `synvelis-player`) or a test mock implements.
//!
//! Three receipts stay structurally separate by construction:
//! project save completion ([`crate::SavedState`]), plugin-state
//! quality ([`PluginStateReceipt`]/[`PluginStateRestoreReceipt`])
//! and RT activation ([`crate::RoutingActivationReceipt`]). A
//! completed file save is never reported as plugin-state-exact.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::io::{Read, Write};
use std::num::NonZeroU64;
use std::path::{Path, PathBuf};

use ruviform_io_file::{
    Durability, PublishEffect, PublishFailure, PublishFailureKind, PublishMode, PublishOptions,
    StagedFile,
};
use serde::{Deserialize, Serialize};

use crate::id::{ProcessorId, ProjectId};
use crate::project::Project;
use crate::snapshot::ContentDigest;

/// Manifest schema version for [`PluginStateManifest`].
pub const PLUGIN_STATE_SCHEMA_VERSION: u32 = 1;

// ── External dependency evidence ─────────────────────────────────

/// The plugin-owned external asset families the TIM-04 restoration
/// contract can carry without reducing them to strings or booleans.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PluginExternalAssetKind {
    /// A plugin preset or program file/reference.
    Preset,
    /// An impulse-response asset used by convolution or similar processing.
    ImpulseResponse,
    /// A sample asset referenced by plugin state.
    Sample,
}

/// Stable typed identity of one external asset referenced by plugin
/// state. `locator` is opaque plugin-side identity evidence, not a pin
/// status and not proof of content identity.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PluginExternalAssetRef {
    /// Processor whose plugin state references the asset.
    pub processor: ProcessorId,
    /// External asset family.
    pub kind: PluginExternalAssetKind,
    /// Stable opaque locator supplied by the host/plugin boundary.
    pub locator: String,
}

/// Pin status for one plugin external asset. `Pinned` means the
/// evidence supplier verified the asset bytes against the digest; an
/// absent or unsupported discovery API is never represented as pinned.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "pin", rename_all = "snake_case", deny_unknown_fields)]
pub enum PluginExternalAssetPin {
    /// Bytes were verified against this content digest.
    Pinned {
        /// Verified content digest.
        digest: ContentDigest,
    },
    /// The asset is known but is not pinned to verified bytes.
    Unpinned,
    /// The asset is a live input or stream and cannot be pinned.
    Live,
    /// The reference was resolution attempted but could not be resolved.
    Unresolvable,
    /// No trustworthy pin evidence is available.
    Unknown,
}

/// One external asset and its pin evidence.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PluginExternalAssetPinEvidence {
    /// Typed asset identity.
    pub reference: PluginExternalAssetRef,
    /// Pin evidence for that identity.
    pub pin: PluginExternalAssetPin,
}

/// Compatibility name for evidence supplied through the recipe seam.
pub type PluginExternalAssetPinInput = PluginExternalAssetPinEvidence;

/// External dependency evidence for one plugin-state capture.
///
/// `SelfContained` is a positive host/plugin claim that the state bytes
/// need no external mutable asset. `Referenced` is a positive complete
/// inventory claim; an empty inventory is not accepted as exact because
/// `SelfContained` is the canonical representation of that fact.
/// `Unknown` is the only honest representation of missing evidence.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "evidence", rename_all = "snake_case", deny_unknown_fields)]
pub enum PluginStateExternalDependencyEvidence {
    /// The host/plugin supplied no trustworthy dependency evidence.
    #[default]
    Unknown,
    /// The state bytes are positively self-contained.
    SelfContained,
    /// A complete external dependency inventory with per-asset pins.
    Referenced {
        /// Complete inventory of external dependencies.
        assets: Vec<PluginExternalAssetPinEvidence>,
    },
}

/// Why external dependency evidence is not exact-restorable.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PluginStateExternalDependencyNonExact {
    /// No trustworthy evidence exists.
    EvidenceUnknown,
    /// A referenced inventory was empty instead of using `SelfContained`.
    EmptyInventory,
    /// An asset has no trustworthy pin evidence.
    AssetPinUnknown,
    /// An asset is known but not pinned to verified bytes.
    AssetUnpinned,
    /// An asset is live and cannot be pinned.
    AssetLive,
    /// An asset reference could not be resolved.
    AssetUnresolvable,
}

impl PluginStateExternalDependencyEvidence {
    /// `true` when the evidence is positive self-contained evidence or
    /// a non-empty complete inventory whose every asset is pinned.
    #[must_use]
    pub fn exact_eligible(&self) -> bool {
        match self {
            Self::SelfContained => true,
            Self::Referenced { assets } => {
                !assets.is_empty()
                    && assets
                        .iter()
                        .all(|asset| matches!(asset.pin, PluginExternalAssetPin::Pinned { .. }))
            }
            Self::Unknown => false,
        }
    }

    /// `true` when no evidence was supplied.
    #[must_use]
    pub const fn is_unknown(&self) -> bool {
        matches!(self, Self::Unknown)
    }

    /// The typed reason this evidence is not exact-restorable, or
    /// `None` when [`Self::exact_eligible`] is true.
    #[must_use]
    pub fn non_exact_reason(&self) -> Option<PluginStateExternalDependencyNonExact> {
        match self {
            Self::Unknown => Some(PluginStateExternalDependencyNonExact::EvidenceUnknown),
            Self::SelfContained => None,
            Self::Referenced { assets } if assets.is_empty() => {
                Some(PluginStateExternalDependencyNonExact::EmptyInventory)
            }
            Self::Referenced { assets } => assets.iter().find_map(|asset| match asset.pin {
                PluginExternalAssetPin::Pinned { .. } => None,
                PluginExternalAssetPin::Unknown => {
                    Some(PluginStateExternalDependencyNonExact::AssetPinUnknown)
                }
                PluginExternalAssetPin::Unpinned => {
                    Some(PluginStateExternalDependencyNonExact::AssetUnpinned)
                }
                PluginExternalAssetPin::Live => {
                    Some(PluginStateExternalDependencyNonExact::AssetLive)
                }
                PluginExternalAssetPin::Unresolvable => {
                    Some(PluginStateExternalDependencyNonExact::AssetUnresolvable)
                }
            }),
        }
    }
}

// ── Quality model ────────────────────────────────────────────────

/// Observed quality of one plugin-state capture — the Issue #128
/// vocabulary. Ordered worst→best so `>= Quiescent` selects the
/// exact-eligible classes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StateCaptureQuality {
    /// The plugin does not implement state save/restore.
    Unsupported,
    /// Captured without a point-in-time consistency guarantee.
    BestEffort,
    /// Captured while the instance was stopped or at a safe idle
    /// boundary.
    Quiescent,
    /// Captured at a confirmed plugin/host agreement point.
    Coordinated,
}

impl StateCaptureQuality {
    /// `true` for `Quiescent`/`Coordinated` — the classes an exact
    /// (Strict) consumer may rely on.
    #[must_use]
    pub const fn exact_eligible(self) -> bool {
        matches!(self, Self::Quiescent | Self::Coordinated)
    }
}

/// The guarantee level a caller asks the port to achieve. The port
/// reports the *observed* [`StateCaptureQuality`] separately — a
/// `BestEffort` request that lands on a stable boundary still
/// records the stronger observed class (never under-reports).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CaptureMode {
    /// Demand a coordinated agreement point.
    Coordinated,
    /// A quiescent (stopped/safely idle) capture suffices.
    Quiescent,
    /// Any captured state is acceptable; quality is still recorded.
    BestEffort,
}

/// Quality policy for plugin-state save/restore admission.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StateQualityPolicy {
    /// Record every outcome honestly and publish — degraded or
    /// unsupported captures stay visible in the receipt. A
    /// conditional save, never a perfect-reproduction claim.
    #[default]
    Standard,
    /// Fail closed: any `BestEffort`/`Unsupported`/`Failed` record
    /// rejects the whole save before anything is published, so an
    /// old state or recovery blob is never overwritten by a
    /// degraded capture.
    Strict,
}

/// Typed failure kind for plugin-state capture/restore — the Issue
/// #128 failure vocabulary.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PluginStateFailureKind {
    /// The plugin hook declined or returned an error.
    CaptureFailed,
    /// The operation timed out.
    Timeout,
    /// Permission denied (OS/sandbox level).
    PermissionDenied,
    /// The plugin instance crashed or entered the failed lifecycle.
    Crashed,
    /// Stored bytes failed integrity verification.
    Corrupt,
    /// No live instance: unresolved binding, stale handle or a
    /// processor absent from the port's live set.
    Unavailable,
    /// A referenced blob/manifest is absent.
    Missing,
}

/// Live plugin binding identity recorded at bind time — enough to
/// detect a plugin/version/capability change across reloads. The
/// routing layer owns rebind actions; restore admission uses this
/// record to make a mismatch visible instead of silently substituting.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PluginStateBinding {
    /// Plugin descriptor identity (`PluginRef::descriptor`).
    pub descriptor: String,
    /// Authored plugin version.
    pub version: String,
    /// Capability revision observed at bind.
    pub capability_revision: u64,
    /// Opaque host runtime instance identity.
    pub host_runtime_instance: String,
    /// Routing graph generation the instance belongs to.
    pub graph_generation: u64,
}

/// Facts the host observed around the capture call.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CaptureObservation {
    /// The instance was in the processing lifecycle at capture time.
    pub processing: bool,
    /// The host observed a stable non-processing boundary.
    pub stable_boundary: bool,
}

/// A successful capture: opaque bytes plus the achieved quality and
/// the observations behind it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginStateCapture {
    /// Plugin-defined state bytes (opaque to Synvelis).
    pub blob: Vec<u8>,
    /// The quality the port actually achieved — recorded verbatim,
    /// never upgraded by the session.
    pub achieved: StateCaptureQuality,
    /// Observation facts behind `achieved`.
    pub observation: CaptureObservation,
    /// External asset/preset/sample dependency evidence observed with
    /// these bytes. Ports without trustworthy host/plugin evidence must
    /// return [`PluginStateExternalDependencyEvidence::Unknown`].
    pub external_dependencies: PluginStateExternalDependencyEvidence,
    /// Optional diagnostic detail.
    pub detail: Option<String>,
}

/// Port-level capture/restore failure.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PluginStateCaptureError {
    /// The instance does not implement state save/restore.
    Unsupported,
    /// Typed failure.
    Failed(PluginStateFailureKind),
}

/// Per-processor outcome persisted in a [`PluginStateManifest`] and
/// reported in receipts. Failed/Unsupported records carry **no**
/// blob — an empty or absent blob is never mistaken for state.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case", deny_unknown_fields)]
pub enum PluginStateOutcome {
    /// State captured at `quality`; `blob_digest`/`blob_len` locate
    /// the content-addressed blob.
    Captured {
        /// Achieved capture quality.
        quality: StateCaptureQuality,
        /// SHA-256 content digest of the blob bytes.
        blob_digest: ContentDigest,
        /// Blob length in bytes.
        blob_len: u64,
    },
    /// The plugin does not support state capture.
    Unsupported,
    /// Capture failed — typed, blob-less.
    Failed {
        /// Failure class.
        kind: PluginStateFailureKind,
    },
}

/// One processor's state record inside a manifest.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PluginStateRecord {
    /// Semantic processor this state belongs to.
    pub processor_id: ProcessorId,
    /// Binding identity at capture time (`None` when the binding
    /// was unresolved or the port had no live instance).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub binding: Option<PluginStateBinding>,
    /// Project revision the capture corresponds to.
    pub project_revision: u64,
    /// Caller-supplied timestamp token shared by one save.
    pub stored_at: String,
    /// Capture outcome.
    pub outcome: PluginStateOutcome,
    /// External dependency evidence captured with the outcome. Schema
    /// v1 bytes without this field deserialize as `Unknown`; `Unknown`
    /// is omitted from new JSON so evidence-free v1 bytes keep the same
    /// representation.
    #[serde(
        default,
        skip_serializing_if = "PluginStateExternalDependencyEvidence::is_unknown"
    )]
    pub external_dependencies: PluginStateExternalDependencyEvidence,
    /// Optional diagnostic detail.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// Structured per-processor plugin-state evidence attached to
/// Snapshot/Render Recipe surfaces — the Issue #128 evidence shape.
///
/// [`PluginStateRecord`] is the persisted manifest entry (schema v1)
/// and may carry store/port diagnostics; [`PluginStateEvidence`] is
/// the recipe-facing projection: capture identity, binding
/// provenance, quality class, blob digest and external dependency
/// evidence — never diagnostics. `Unsupported`/`Failed` outcomes
/// carry no blob digest by construction, so evidence can never
/// fabricate state bytes that were not captured.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PluginStateEvidence {
    /// Semantic processor this evidence belongs to.
    pub processor_id: ProcessorId,
    /// Plugin binding identity at capture time (`None` when the
    /// binding was unresolved or the port had no live instance).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub binding: Option<PluginStateBinding>,
    /// Project revision the capture corresponds to.
    pub project_revision: u64,
    /// Timestamp token of the save that produced the evidence.
    pub stored_at: String,
    /// Capture outcome — quality class plus blob locator for
    /// `Captured`, or the typed blob-less `Unsupported`/`Failed`
    /// outcome.
    pub outcome: PluginStateOutcome,
    /// External dependency evidence captured with the outcome.
    #[serde(
        default,
        skip_serializing_if = "PluginStateExternalDependencyEvidence::is_unknown"
    )]
    pub external_dependencies: PluginStateExternalDependencyEvidence,
}

impl PluginStateEvidence {
    /// Projects a persisted [`PluginStateRecord`] into recipe-facing
    /// evidence, dropping store/port diagnostics.
    #[must_use]
    pub fn of_record(record: &PluginStateRecord) -> Self {
        Self {
            processor_id: record.processor_id,
            binding: record.binding.clone(),
            project_revision: record.project_revision,
            stored_at: record.stored_at.clone(),
            outcome: record.outcome.clone(),
            external_dependencies: record.external_dependencies.clone(),
        }
    }

    /// `true` when this evidence can support an exact offline claim:
    /// a `Captured` outcome at `Quiescent`/`Coordinated` quality whose
    /// external dependency evidence is exact-restorable. `BestEffort`,
    /// `Unsupported`, `Failed` and unknown or non-exact dependency
    /// evidence are never exact — the same rule the RCP-01 eligibility
    /// seam applies to the capture half of a save/reload pair.
    #[must_use]
    pub fn exact_eligible(&self) -> bool {
        matches!(
            &self.outcome,
            PluginStateOutcome::Captured { quality, .. } if quality.exact_eligible()
        ) && self.external_dependencies.exact_eligible()
    }

    /// Observed capture quality — `None` for the blob-less
    /// `Unsupported`/`Failed` outcomes, which carry no quality class.
    #[must_use]
    pub fn quality(&self) -> Option<StateCaptureQuality> {
        match &self.outcome {
            PluginStateOutcome::Captured { quality, .. } => Some(*quality),
            PluginStateOutcome::Unsupported | PluginStateOutcome::Failed { .. } => None,
        }
    }

    /// Content digest of the captured blob — `None` for the blob-less
    /// `Unsupported`/`Failed` outcomes.
    #[must_use]
    pub fn blob_digest(&self) -> Option<ContentDigest> {
        match &self.outcome {
            PluginStateOutcome::Captured { blob_digest, .. } => Some(*blob_digest),
            PluginStateOutcome::Unsupported | PluginStateOutcome::Failed { .. } => None,
        }
    }
}

impl From<&PluginStateRecord> for PluginStateEvidence {
    fn from(record: &PluginStateRecord) -> Self {
        Self::of_record(record)
    }
}

/// Ordering key assigned to one ordered plugin-state manifest.
///
/// The sequence is scoped to one `(project_id, project_revision)`
/// correlation class. It orders ordered saves within that class only;
/// it is not evidence of capture quality, exactness, external
/// dependency closure, save completion, or RT activation. Zero and
/// non-integer JSON values are malformed and cannot deserialize into
/// this type.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PluginStateOrderingKey(NonZeroU64);

impl PluginStateOrderingKey {
    /// A key wrapping a non-zero sequence number.
    #[must_use]
    pub const fn new(sequence: NonZeroU64) -> Self {
        Self(sequence)
    }

    /// The non-zero sequence number.
    #[must_use]
    pub const fn sequence(self) -> NonZeroU64 {
        self.0
    }
}

/// Parses persisted manifest bytes while preserving the schema v1
/// optional-field boundary.
///
/// A missing `ordering_key` means legacy unordered bytes. A present
/// `null` is not treated as missing: canonical ordered bytes omit the
/// field when unordered and encode the key as a positive integer when
/// ordered, so explicit null is malformed. Wrong types, zero,
/// negative values, overflow, duplicate fields, and unknown top-level
/// fields remain ordinary serde failures.
///
/// # Errors
/// A human-readable parse/validation detail. Schema-version support
/// remains the caller's responsibility so each consumer can keep its
/// existing fail-closed error surface.
pub fn parse_plugin_state_manifest(bytes: &[u8]) -> Result<PluginStateManifest, String> {
    let manifest: PluginStateManifest =
        serde_json::from_slice(bytes).map_err(|error| error.to_string())?;
    if let Ok(serde_json::Value::Object(fields)) = serde_json::from_slice(bytes)
        && fields.get("ordering_key") == Some(&serde_json::Value::Null)
    {
        return Err("ordering_key must be a positive integer or absent".into());
    }
    Ok(manifest)
}

/// Versioned manifest: project identity + per-processor records.
/// Blobs are content-addressed and referenced by digest only.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PluginStateManifest {
    /// [`PLUGIN_STATE_SCHEMA_VERSION`] at write time.
    pub schema_version: u32,
    /// Owning project.
    pub project_id: ProjectId,
    /// Live project revision at capture.
    pub project_revision: u64,
    /// Project HEAD snapshot name at capture (`None` = unsaved
    /// project — the manifest is then only restorable by explicit
    /// name).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_head: Option<String>,
    /// Ordering metadata for ordered schema v1 bytes. Absence means a
    /// legacy unordered manifest; it never means the earliest or latest
    /// save. Ordered writers always publish `Some` key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ordering_key: Option<PluginStateOrderingKey>,
    /// Per-processor records, sorted by [`ProcessorId`].
    pub entries: Vec<PluginStateRecord>,
}

impl PluginStateManifest {
    /// Projects every entry into recipe-facing
    /// [`PluginStateEvidence`], preserving manifest order.
    #[must_use]
    pub fn evidences(&self) -> Vec<PluginStateEvidence> {
        self.entries
            .iter()
            .map(PluginStateEvidence::of_record)
            .collect()
    }
}

/// One immutable manifest selected for a project correlation class.
///
/// The bytes are the exact immutable object bytes whose content-derived
/// name was validated; `manifest` is their parsed representation. This
/// selection is correlation evidence only — it is not restore success,
/// capture quality, RT activation, or exactness evidence.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SelectedCorrelatedPluginStateManifest {
    /// Content-derived immutable manifest object name.
    pub name: String,
    /// Exact immutable manifest bytes read from the store.
    pub bytes: Vec<u8>,
    /// Parsed manifest representation of `bytes`.
    pub manifest: PluginStateManifest,
}

/// Typed class of correlated manifest selection failure.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PluginStateManifestSelectionFailureKind {
    /// The store exposed no immutable candidates at all.
    NoCandidates,
    /// Candidates existed, but none correlated with the requested project class.
    NoCorrelatedManifest,
    /// At least one visible candidate was malformed, misnamed, or unsupported.
    InvalidCandidate,
    /// Multiple matches existed and at least one lacked ordering metadata.
    AmbiguousUnordered,
    /// Multiple ordered matches reused one ordering key.
    DuplicateOrderingKey,
    /// Multiple matches had no usable total ordering.
    MissingTotalOrdering,
}

/// Correlated manifest selection failure with machine-readable class
/// and stable human-readable detail.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginStateManifestSelectionError {
    /// Typed failure class.
    pub kind: PluginStateManifestSelectionFailureKind,
    /// Diagnostic detail suitable for typed receipts and copy-restore errors.
    pub detail: String,
}

impl PluginStateManifestSelectionError {
    fn new(kind: PluginStateManifestSelectionFailureKind, detail: String) -> Self {
        Self { kind, detail }
    }
}

impl fmt::Display for PluginStateManifestSelectionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.detail)
    }
}

impl std::error::Error for PluginStateManifestSelectionError {}

fn validate_plugin_state_manifest_candidate(
    name: &str,
    bytes: &[u8],
) -> Result<PluginStateManifest, PluginStateManifestSelectionError> {
    if !is_manifest_name(name) {
        return Err(PluginStateManifestSelectionError::new(
            PluginStateManifestSelectionFailureKind::InvalidCandidate,
            format!("invalid plugin manifest candidate name {name:?}"),
        ));
    }
    let expected = plugin_state_manifest_name(bytes);
    if expected != name {
        return Err(PluginStateManifestSelectionError::new(
            PluginStateManifestSelectionFailureKind::InvalidCandidate,
            format!(
                "plugin manifest candidate {name:?} does not match its content-derived name {expected:?}"
            ),
        ));
    }
    let manifest: PluginStateManifest = parse_plugin_state_manifest(bytes).map_err(|e| {
        PluginStateManifestSelectionError::new(
            PluginStateManifestSelectionFailureKind::InvalidCandidate,
            format!("plugin manifest candidate {name:?} parse: {e}"),
        )
    })?;
    if manifest.schema_version != PLUGIN_STATE_SCHEMA_VERSION {
        return Err(PluginStateManifestSelectionError::new(
            PluginStateManifestSelectionFailureKind::InvalidCandidate,
            format!(
                "plugin manifest candidate {name:?} has unsupported schema_version {}",
                manifest.schema_version
            ),
        ));
    }
    Ok(manifest)
}

/// Selects the canonical immutable manifest for one project correlation
/// class from already enumerated candidates.
///
/// This is the single authoritative manifest-selection rule shared by
/// copy materialization and attach-time runtime restore. Validation is
/// fail-closed before correlation: even a foreign candidate cannot be
/// malformed or misnamed without poisoning the visible candidate set.
/// `project_head == None` means head-insensitive correlation for
/// snapshot classes that carry no saved-head name; callers with saved
/// head evidence must pass `Some` and never use `None` as a wildcard
/// convenience. One correlated manifest is selected regardless of
/// ordering metadata for legacy compatibility. Multiple correlated
/// manifests require a complete duplicate-free ordering-key total order
/// and select the highest key; legacy unordered or mixed sets remain
/// ambiguous rather than silently restoring stale bytes.
///
/// # Errors
/// [`PluginStateManifestSelectionError`] when the candidate set is empty,
/// invalid, uncorrelated, ambiguous, or not totally ordered.
pub fn select_correlated_plugin_state_manifest(
    candidates: &[(String, Vec<u8>)],
    project_id: ProjectId,
    project_revision: u64,
    project_head: Option<&str>,
) -> Result<SelectedCorrelatedPluginStateManifest, PluginStateManifestSelectionError> {
    if candidates.is_empty() {
        return Err(PluginStateManifestSelectionError::new(
            PluginStateManifestSelectionFailureKind::NoCandidates,
            "plugin-state store has no immutable manifest candidates".into(),
        ));
    }

    let mut matches = Vec::new();
    let mut foreign = 0_u64;
    for (name, bytes) in candidates {
        let manifest = validate_plugin_state_manifest_candidate(name, bytes)?;
        if manifest.project_id != project_id {
            foreign += 1;
            continue;
        }
        if manifest.project_revision != project_revision {
            continue;
        }
        if let Some(expected_head) = project_head
            && manifest.project_head.as_deref() != Some(expected_head)
        {
            continue;
        }
        matches.push((name.clone(), bytes.clone(), manifest));
    }

    match matches.len() {
        0 => Err(PluginStateManifestSelectionError::new(
            PluginStateManifestSelectionFailureKind::NoCorrelatedManifest,
            format!(
                "no immutable plugin manifest correlates with project revision {project_revision} (foreign candidates: {foreign})"
            ),
        )),
        1 => {
            let Some((name, bytes, manifest)) = matches.pop() else {
                return Err(PluginStateManifestSelectionError::new(
                    PluginStateManifestSelectionFailureKind::NoCorrelatedManifest,
                    "correlated manifest selection was empty after arity validation".to_string(),
                ));
            };
            Ok(SelectedCorrelatedPluginStateManifest {
                name,
                bytes,
                manifest,
            })
        }
        count => resolve_correlated_manifest_matches(matches, project_revision, count),
    }
}

fn resolve_correlated_manifest_matches(
    mut matches: Vec<(String, Vec<u8>, PluginStateManifest)>,
    project_revision: u64,
    count: usize,
) -> Result<SelectedCorrelatedPluginStateManifest, PluginStateManifestSelectionError> {
    let names = matches
        .iter()
        .map(|(name, _, _)| name.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    let mut unordered = 0_usize;
    let mut seen_keys = BTreeSet::new();
    let mut duplicate_key = None;
    let mut highest = None;
    for (index, (_, _, manifest)) in matches.iter().enumerate() {
        match manifest.ordering_key {
            Some(key) => {
                if !seen_keys.insert(key) && duplicate_key.is_none() {
                    duplicate_key = Some(key);
                }
                if highest.is_none_or(|(best, _)| key > best) {
                    highest = Some((key, index));
                }
            }
            None => unordered += 1,
        }
    }

    if unordered > 0 {
        let class = if unordered == matches.len() {
            "legacy unordered candidate sets are ambiguous"
        } else {
            "legacy/ordered mixed candidate sets are ambiguous"
        };
        return Err(PluginStateManifestSelectionError::new(
            PluginStateManifestSelectionFailureKind::AmbiguousUnordered,
            format!(
                "{count} immutable plugin manifests correlate with project revision {project_revision} but {unordered} candidate(s) lack ordering metadata; {class}: {names}"
            ),
        ));
    }
    if let Some(key) = duplicate_key {
        return Err(PluginStateManifestSelectionError::new(
            PluginStateManifestSelectionFailureKind::DuplicateOrderingKey,
            format!(
                "{count} immutable plugin manifests correlate with project revision {project_revision} but duplicate ordering key {}: {names}",
                key.sequence(),
            ),
        ));
    }
    let Some((_key, index)) = highest else {
        return Err(PluginStateManifestSelectionError::new(
            PluginStateManifestSelectionFailureKind::MissingTotalOrdering,
            format!(
                "{count} immutable plugin manifests correlate with project revision {project_revision} but no total ordering key exists: {names}"
            ),
        ));
    };
    let (name, bytes, manifest) = matches.swap_remove(index);
    Ok(SelectedCorrelatedPluginStateManifest {
        name,
        bytes,
        manifest,
    })
}

/// Aggregate quality evidence — also the offline recipe's evidence
/// payload. Counts only; per-record detail stays in the manifest.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PluginStateQualitySummary {
    /// Total processor records.
    pub processors: u64,
    /// Records captured at `Quiescent`/`Coordinated`.
    pub exact: u64,
    /// Records captured at `BestEffort`.
    pub degraded: u64,
    /// Records whose plugin does not support state.
    pub unsupported: u64,
    /// Records that failed.
    pub failed: u64,
}

impl PluginStateQualitySummary {
    /// `true` when the aggregate counts account for every processor
    /// record exactly once. Checked subtraction keeps externally
    /// supplied inconsistent counts fail-closed rather than overflowing.
    #[must_use]
    pub const fn internally_consistent(&self) -> bool {
        self.exact <= self.processors
            && self.degraded <= self.processors - self.exact
            && self.unsupported <= self.processors - self.exact - self.degraded
            && self.failed == self.processors - self.exact - self.degraded - self.unsupported
    }

    /// `true` when every record is exact-eligible — vacuously true
    /// for a project with no processors (nothing to restore). This is
    /// the authoritative quality rule; callers that know how many
    /// processors the evidence must cover use
    /// [`Self::exact_eligible_for_processors`].
    #[must_use]
    pub const fn exact_eligible(&self) -> bool {
        self.internally_consistent()
            && self.exact == self.processors
            && self.degraded == 0
            && self.unsupported == 0
            && self.failed == 0
    }

    /// `true` only when the evidence is exact-eligible and covers
    /// exactly `expected_processors`. A zero-count summary is valid
    /// only for a processor-free project and can never stand in for
    /// missing coverage of live processors.
    #[must_use]
    pub const fn exact_eligible_for_processors(&self, expected_processors: u64) -> bool {
        self.exact_eligible() && self.processors == expected_processors
    }

    /// Aggregates per-record outcomes into the authoritative quality
    /// counts used by save/restore admission and recipe eligibility.
    #[must_use]
    pub fn of(records: &[PluginStateRecord]) -> Self {
        let mut summary = Self {
            processors: records.len() as u64,
            ..Self::default()
        };
        for record in records {
            tally_outcome(&record.outcome, &mut summary);
        }
        summary
    }

    /// Aggregates per-evidence outcomes into the same quality counts
    /// [`Self::of`] produces for manifest records — the summary a
    /// recipe-facing [`PluginStateEvidence`] set implies.
    #[must_use]
    pub fn of_evidence(evidence: &[PluginStateEvidence]) -> Self {
        let mut summary = Self {
            processors: evidence.len() as u64,
            ..Self::default()
        };
        for item in evidence {
            tally_outcome(&item.outcome, &mut summary);
        }
        summary
    }
}

fn tally_outcome(outcome: &PluginStateOutcome, summary: &mut PluginStateQualitySummary) {
    match outcome {
        PluginStateOutcome::Captured { quality, .. } => {
            if quality.exact_eligible() {
                summary.exact += 1;
            } else {
                summary.degraded += 1;
            }
        }
        PluginStateOutcome::Unsupported => summary.unsupported += 1,
        PluginStateOutcome::Failed { .. } => summary.failed += 1,
    }
}

/// Receipt for one plugin-state save — a separate artifact from
/// [`crate::SavedState`] (project HEAD) by construction.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PluginStateReceipt {
    /// Manifest name HEAD points at after the save (`None` when
    /// nothing was published — e.g. a `QualityRejected` never
    /// reaches this type).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manifest_name: Option<String>,
    /// Content digest of the published manifest bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manifest_digest: Option<ContentDigest>,
    /// Project revision captured.
    pub project_revision: u64,
    /// Project HEAD name at capture time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_head: Option<String>,
    /// Policy the save ran under.
    pub policy: StateQualityPolicy,
    /// Per-record outcomes (same order as the manifest).
    pub records: Vec<PluginStateRecord>,
    /// Aggregate quality evidence.
    pub summary: PluginStateQualitySummary,
    /// `true` when an indeterminate manifest publish was proven by
    /// HEAD/blob readback — never asserted without readback.
    pub reconciled: bool,
}

impl PluginStateReceipt {
    /// Projects every record into recipe-facing
    /// [`PluginStateEvidence`], preserving record order.
    #[must_use]
    pub fn evidences(&self) -> Vec<PluginStateEvidence> {
        self.records
            .iter()
            .map(PluginStateEvidence::of_record)
            .collect()
    }
}

/// Why a captured record cannot be applied to the currently bound
/// plugin instance. Only the stable authored identity participates:
/// `host_runtime_instance` and `graph_generation` are volatile runtime
/// facts and never produce these reasons by themselves.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PluginStateRebindReason {
    /// The captured record carries no binding evidence.
    MissingCapturedBinding,
    /// The semantic processor no longer exists in the project.
    ProcessorRemoved,
    /// The project processor is currently unresolved.
    ProjectBindingUnresolved,
    /// The port has no live binding for the processor.
    LiveBindingAbsent,
    /// Captured and current plugin descriptor identities differ.
    DescriptorMismatch,
    /// Captured and current authored plugin versions differ.
    VersionMismatch,
    /// Captured and current capability revisions differ.
    CapabilityRevisionMismatch,
}

/// Per-record restore outcome.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case", deny_unknown_fields)]
pub enum PluginStateRestoreOutcome {
    /// Blob verified against its digest and handed to the plugin.
    Restored,
    /// The manifest record carried no blob (save-time
    /// `Unsupported`/`Failed`) — nothing to restore, reported
    /// explicitly.
    NotCaptured,
    /// The plugin refused the restore as unsupported.
    Unsupported,
    /// Stable plugin identity admission rejected the record before
    /// any blob bytes reached the plugin. This makes a blocked
    /// substitution visible instead of folding it into a generic
    /// unavailable/failed restore.
    NeedsRebind {
        /// Identity admission failure.
        reason: PluginStateRebindReason,
    },
    /// Typed failure — `Corrupt` on digest mismatch, `Missing` on
    /// absent blob, port-reported kinds otherwise.
    Failed {
        /// Failure class.
        kind: PluginStateFailureKind,
    },
    /// Host/store-side failure while reading the persisted inputs
    /// for this record. This is intentionally separate from
    /// [`Self::Failed`], whose permission/crash/timeout kinds are
    /// plugin-port outcomes after digest verification.
    StoreFailed {
        /// Store operation that failed.
        operation: PluginStateStoreOperation,
        /// Failure class.
        kind: PluginStateFailureKind,
    },
}

/// One processor's restore result.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PluginStateRestoreRecord {
    /// Semantic processor.
    pub processor_id: ProcessorId,
    /// Restore outcome.
    pub outcome: PluginStateRestoreOutcome,
    /// External dependency evidence carried by the manifest record.
    /// `Restored` means only that verified bytes reached the plugin;
    /// non-exact evidence here is the typed conditional/downgrade fact.
    #[serde(
        default,
        skip_serializing_if = "PluginStateExternalDependencyEvidence::is_unknown"
    )]
    pub external_dependencies: PluginStateExternalDependencyEvidence,
}

/// One typed reason a `Strict` restore admission rejected the
/// manifest before any plugin restore hook ran.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PluginStateRestoreAdmissionFailure {
    /// A captured record is only `BestEffort`.
    Degraded {
        /// Processor whose record is degraded.
        processor_id: ProcessorId,
    },
    /// A record is save-time `Unsupported`.
    Unsupported {
        /// Processor whose record is unsupported.
        processor_id: ProcessorId,
    },
    /// A record is save-time `Failed` and carries no blob.
    Failed {
        /// Processor whose record failed.
        processor_id: ProcessorId,
    },
    /// A captured record references bytes whose digest does not match
    /// the recorded content digest.
    BlobCorrupt {
        /// Processor whose blob failed integrity verification.
        processor_id: ProcessorId,
    },
    /// A captured record references a blob absent from the store.
    BlobMissing {
        /// Processor whose blob is absent.
        processor_id: ProcessorId,
    },
    /// A live project processor has no manifest record.
    MissingLiveCoverage {
        /// Live processor missing from the manifest.
        processor_id: ProcessorId,
    },
    /// The same processor appears more than once.
    DuplicateProcessorRecord {
        /// Processor with duplicate manifest records.
        processor_id: ProcessorId,
    },
    /// Record count or distinct processor coverage does not match
    /// the live project processor count. Count equality alone is not
    /// coverage evidence because duplicate records can hide a gap.
    CoverageCountMismatch {
        /// Total manifest records.
        records: u64,
        /// Distinct processors named by the manifest.
        distinct_processors: u64,
        /// Processors in the live project.
        live_processors: u64,
    },
    /// Stable identity admission rejected a captured record.
    NeedsRebind {
        /// Processor whose binding identity does not admit restore.
        processor_id: ProcessorId,
        /// Identity admission failure.
        reason: PluginStateRebindReason,
    },
    /// External dependency evidence is not exact-restorable.
    ExternalDependency {
        /// Processor whose dependency evidence does not admit restore.
        processor_id: ProcessorId,
        /// Typed non-exact dependency reason.
        reason: PluginStateExternalDependencyNonExact,
    },
}

/// Receipt for one plugin-state restore.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PluginStateRestoreReceipt {
    /// Manifest name the restore read.
    pub manifest_name: String,
    /// Content digest of the manifest bytes read.
    pub manifest_digest: ContentDigest,
    /// Per-record outcomes, in manifest order.
    pub records: Vec<PluginStateRestoreRecord>,
    /// Live project processors absent from the manifest — reported,
    /// never silently skipped.
    pub missing_states: Vec<ProcessorId>,
}

/// Planned action for one manifest record before any production
/// lifecycle orchestration runs. `Apply` bytes have already passed the
/// manifest's stable-identity and blob-integrity admission checks;
/// `Skip` carries the typed reason no bytes may reach the plugin.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PluginStateRestorePlanAction {
    /// Verified blob bytes that the caller may apply through its
    /// lifecycle-aware restore execution boundary.
    Apply {
        /// Verified state bytes.
        bytes: Vec<u8>,
    },
    /// No bytes may be applied; the existing restore outcome vocabulary
    /// describes why.
    Skip {
        /// Typed pre-execution outcome.
        outcome: PluginStateRestoreOutcome,
    },
}

/// One manifest record in a restore execution plan.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginStateRestorePlanRecord {
    /// Semantic processor the record belongs to.
    pub processor_id: ProcessorId,
    /// Planned action for this record.
    pub action: PluginStateRestorePlanAction,
    /// External dependency evidence captured with the record.
    pub external_dependencies: PluginStateExternalDependencyEvidence,
    /// Achieved capture quality for a captured record. `None` means the
    /// manifest outcome carried no captured bytes; it never means exact.
    pub capture_quality: Option<StateCaptureQuality>,
}

/// Lifecycle-neutral restore plan: selection/parsing, policy admission,
/// stable identity checks, blob reads and digest verification complete,
/// but no plugin restore hook has run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginStateRestorePlan {
    /// Manifest name the plan read.
    pub manifest_name: String,
    /// Content digest of the manifest bytes read.
    pub manifest_digest: ContentDigest,
    /// Per-record planned actions, in manifest order.
    pub records: Vec<PluginStateRestorePlanRecord>,
    /// Live project processors absent from the manifest.
    pub missing_states: Vec<ProcessorId>,
}

/// Session-level error: quality gate, store or manifest failures.
/// Per-processor problems are *records*, not errors — the session
/// only errors when the save/restore as a whole cannot proceed or
/// an integrity/publish guarantee could not be proven.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PluginStateError {
    /// `Strict` policy rejected the save — nothing was published.
    QualityRejected {
        /// The summary that failed the gate.
        summary: PluginStateQualitySummary,
    },
    /// `Strict` policy rejected restore admission — no plugin restore
    /// hook was called, so admission rejection itself causes no partial
    /// plugin mutation. Blob integrity failures are part of admission;
    /// a port failure after admission remains a per-record outcome.
    RestoreAdmissionRejected {
        /// The manifest summary evaluated by the gate.
        summary: PluginStateQualitySummary,
        /// Typed admission failures detected across the whole manifest.
        failures: Vec<PluginStateRestoreAdmissionFailure>,
    },
    /// The store failed or could not prove a publish effect.
    Store(PluginStateStoreError),
    /// A publish effect was indeterminate and the readback needed
    /// to reconcile it failed. This is deliberately neither a save
    /// success nor a proven non-publish: the original publish error
    /// and the independent readback error stay separate.
    ReadbackFailed {
        /// Original publish error (for example an indeterminate or
        /// permission-denied publish whose effect is indeterminate).
        publish_error: PluginStateStoreError,
        /// Failure of the HEAD/blob/manifest readback that was
        /// required to reconcile the publish.
        readback_error: PluginStateStoreError,
    },
    /// The manifest bytes could not be read, parsed or verified.
    Manifest(String),
    /// No manifest exists to restore (no explicit name and no HEAD).
    NotFound,
}

impl fmt::Display for PluginStateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::QualityRejected { .. } => write!(f, "plugin state quality rejected"),
            Self::RestoreAdmissionRejected { failures, .. } => write!(
                f,
                "plugin state restore admission rejected ({} failures)",
                failures.len()
            ),
            Self::Store(e) => write!(f, "plugin state store: {e}"),
            Self::ReadbackFailed {
                publish_error,
                readback_error,
            } => write!(
                f,
                "plugin state publish unreconciled ({publish_error}); readback failed: {readback_error}"
            ),
            Self::Manifest(d) => write!(f, "plugin state manifest: {d}"),
            Self::NotFound => write!(f, "no plugin state manifest"),
        }
    }
}

impl std::error::Error for PluginStateError {}

// ── Port ─────────────────────────────────────────────────────────

/// Non-RT plugin-state seam. Implementations vend live plugin
/// instances (e.g. `synvelis-player`'s `PluginHost` adapter) or
/// scripted mocks. **Never called from an RT callback** — capture
/// and restore may allocate and call plugin hooks.
pub trait PluginStatePort {
    /// The live binding identity for `processor`, or `None` when no
    /// live instance is bound (unresolved binding, stale generation,
    /// unknown processor).
    fn describe(&self, processor: ProcessorId) -> Option<PluginStateBinding>;

    /// Captures the instance's opaque state. `mode` is the caller's
    /// requested guarantee; the returned [`PluginStateCapture`]
    /// reports the *achieved* quality and observations. Implementations
    /// must not report a stronger quality merely because a stronger mode
    /// was requested: the same lifecycle/host/plugin observation has the
    /// same achieved quality for every mode.
    ///
    /// # Errors
    /// [`PluginStateCaptureError::Unsupported`] when the plugin has
    /// no state support; [`PluginStateCaptureError::Failed`] with a
    /// typed kind otherwise. An error carries no blob.
    fn capture(
        &mut self,
        processor: ProcessorId,
        mode: CaptureMode,
    ) -> Result<PluginStateCapture, PluginStateCaptureError>;

    /// Applies bytes produced by an earlier `capture`.
    ///
    /// # Errors
    /// Same contract as [`PluginStatePort::capture`].
    fn restore(
        &mut self,
        processor: ProcessorId,
        bytes: &[u8],
    ) -> Result<(), PluginStateCaptureError>;
}

// ── Store ────────────────────────────────────────────────────────

/// The store operation a failure or indeterminate effect belongs
/// to. Manifest publish and HEAD update are separate operations even
/// though [`PluginStateStore::save_manifest`] composes them: a
/// denial before HEAD update must not be reported as a blob or
/// manifest-content failure, and a readback denial must stay
/// distinct from a restore-hook refusal.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PluginStateStoreOperation {
    /// Publishing one content-addressed state blob.
    BlobPublish,
    /// Publishing one immutable manifest object.
    ManifestPublish,
    /// Repointing the mutable HEAD pointer.
    HeadUpdate,
    /// Reading the mutable HEAD pointer.
    HeadRead,
    /// Reading one immutable manifest object.
    ManifestRead,
    /// Reading one content-addressed blob.
    BlobRead,
}

impl fmt::Display for PluginStateStoreOperation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = match self {
            Self::BlobPublish => "blob publish",
            Self::ManifestPublish => "manifest publish",
            Self::HeadUpdate => "HEAD update",
            Self::HeadRead => "HEAD read",
            Self::ManifestRead => "manifest read",
            Self::BlobRead => "blob read",
        };
        f.write_str(name)
    }
}

/// What a failed publish did to its destination, as far as the
/// store could prove. Read operations use [`Self::NotApplicable`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PluginStateStorePublishEffect {
    /// The operation is not a publish.
    NotApplicable,
    /// The destination provably was not changed.
    NotPublished,
    /// The destination was changed before the operation failed.
    Published,
    /// The destination effect could not be proven either way.
    Indeterminate,
}

/// Store-level failure. `Indeterminate` means the publish effect
/// could not be proven either way — the session must reconcile via
/// HEAD/blob readback before claiming success or failure.
/// `PermissionDenied` is structural host/store-side OS/sandbox
/// denial evidence; callers must not recover it by matching display
/// text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PluginStateStoreError {
    /// The publish provably did not take effect; previous HEAD is
    /// intact.
    NotPublished {
        /// Operation whose publish did not take effect.
        operation: PluginStateStoreOperation,
    },
    /// The publish effect is undetermined — readback required.
    Indeterminate {
        /// Operation whose publish effect is undetermined.
        operation: PluginStateStoreOperation,
    },
    /// Permission or sandbox policy denied the operation.
    PermissionDenied {
        /// Operation that was denied.
        operation: PluginStateStoreOperation,
        /// Destination effect known for a publish operation.
        effect: PluginStateStorePublishEffect,
        /// OS/store diagnostic detail. This is diagnostic text only;
        /// the variant and `operation` are the matchable contract.
        detail: String,
    },
    /// The object does not exist.
    NotFound,
    /// Any other failure, with detail.
    Failed(String),
}

impl PluginStateStoreError {
    /// `true` when this error leaves a publish effect undetermined
    /// and therefore requires readback reconciliation.
    #[must_use]
    pub const fn requires_readback(&self) -> bool {
        matches!(
            self,
            Self::Indeterminate { .. }
                | Self::PermissionDenied {
                    effect: PluginStateStorePublishEffect::Indeterminate,
                    ..
                }
        )
    }
}

impl fmt::Display for PluginStateStoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotPublished { operation } => write!(f, "{operation}: not published"),
            Self::Indeterminate { operation } => {
                write!(f, "{operation}: publish effect indeterminate")
            }
            Self::PermissionDenied {
                operation,
                effect,
                detail,
            } => write!(
                f,
                "{operation}: permission denied (effect {effect:?}): {detail}"
            ),
            Self::NotFound => write!(f, "not found"),
            Self::Failed(d) => write!(f, "{d}"),
        }
    }
}

impl std::error::Error for PluginStateStoreError {}

/// Content-addressed plugin-state persistence: immutable blobs +
/// immutable manifests + a mutable HEAD pointer. Manifest names are
/// derived from content (`ps-<digest16>.json`), so publishing the same
/// immutable bytes is idempotent and distinct bytes never collide on a
/// name.
pub trait PluginStateStore {
    /// Publishes `bytes` as an immutable manifest, returning its
    /// content-derived name. This operation never repoints HEAD.
    ///
    /// # Errors
    /// [`PluginStateStoreError`] — see variants. Errors carry
    /// [`PluginStateStoreOperation::ManifestPublish`] when they are
    /// operation-specific.
    fn publish_manifest(&mut self, bytes: &[u8]) -> Result<String, PluginStateStoreError>;

    /// Repoints HEAD at an already published manifest name.
    ///
    /// # Errors
    /// [`PluginStateStoreError`] — see variants. Errors carry
    /// [`PluginStateStoreOperation::HeadUpdate`] when they are
    /// operation-specific.
    fn update_head(&mut self, name: &str) -> Result<(), PluginStateStoreError>;

    /// Publishes `bytes` as an immutable manifest and repoints HEAD,
    /// returning the manifest name. The default implementation is
    /// deliberately the two observable operations
    /// [`Self::publish_manifest`] then [`Self::update_head`], so a
    /// fault-injecting or production store can classify the failing
    /// stage without string inspection. Stores with a stronger
    /// atomic composition may override it, but must preserve the
    /// same typed error contract.
    ///
    /// `Indeterminate` means the manifest publish or HEAD update may
    /// or may not have taken effect — reconcile via [`Self::head`]
    /// and manifest readback.
    ///
    /// # Errors
    /// [`PluginStateStoreError`] — see variants.
    fn save_manifest(&mut self, bytes: &[u8]) -> Result<String, PluginStateStoreError> {
        let name = self.publish_manifest(bytes)?;
        self.update_head(&name)?;
        Ok(name)
    }

    /// The manifest name HEAD currently points at.
    ///
    /// # Errors
    /// [`PluginStateStoreError::Failed`] on read errors.
    fn head(&self) -> Result<Option<String>, PluginStateStoreError>;

    /// Names the immutable manifest objects visible in this store,
    /// sorted by name. The mutable HEAD pointer is only one observer
    /// of those objects; advancing HEAD must not make older immutable
    /// manifests unreadable.
    ///
    /// The default implementation preserves compatibility for stores
    /// written before historical restore existed by exposing only the
    /// current HEAD. Stores that retain immutable objects should
    /// override it with the full visible set.
    ///
    /// # Errors
    /// [`PluginStateStoreError::Failed`] on enumeration errors.
    fn manifest_names(&self) -> Result<Vec<String>, PluginStateStoreError> {
        Ok(self.head()?.into_iter().collect())
    }

    /// Reads manifest `name` (validated — no path traversal).
    ///
    /// # Errors
    /// [`PluginStateStoreError::NotFound`]/[`PluginStateStoreError::Failed`].
    fn read_manifest(&self, name: &str) -> Result<Vec<u8>, PluginStateStoreError>;

    /// Stores `bytes` under `digest`'s content address. Idempotent:
    /// an existing identical blob is accepted. `Indeterminate`
    /// requires readback reconciliation via [`Self::read_blob`].
    ///
    /// # Errors
    /// [`PluginStateStoreError`] — see variants.
    fn put_blob(
        &mut self,
        digest: &ContentDigest,
        bytes: &[u8],
    ) -> Result<(), PluginStateStoreError>;

    /// Reads the blob stored under `digest`.
    ///
    /// # Errors
    /// [`PluginStateStoreError::NotFound`]/[`PluginStateStoreError::Failed`].
    fn read_blob(&self, digest: &ContentDigest) -> Result<Vec<u8>, PluginStateStoreError>;

    /// Read at most the requested opaque state bound. Filesystem stores
    /// enforce the bound while reading; existing custom stores may use
    /// this compatible default and check the returned length.
    ///
    /// # Errors
    /// Missing/unreadable content or a blob exceeding the supplied bound.
    fn read_blob_bounded(
        &self,
        digest: &ContentDigest,
        max_len: usize,
    ) -> Result<Vec<u8>, PluginStateStoreError> {
        let bytes = self.read_blob(digest)?;
        if bytes.len() > max_len {
            return Err(PluginStateStoreError::Failed(
                "plugin state blob exceeds requested bound".into(),
            ));
        }
        Ok(bytes)
    }
}

/// The manifest file name for `bytes` — content-derived, immutable.
#[must_use]
pub fn plugin_state_manifest_name(bytes: &[u8]) -> String {
    let hex = digest_hex(&ContentDigest::sha256(bytes));
    format!("ps-{}.json", &hex[..16])
}

/// Filesystem-safe hex form of a [`ContentDigest`] (`sha256:`
/// prefix stripped — `:` is not portable in file names).
#[must_use]
pub fn digest_hex(digest: &ContentDigest) -> String {
    digest
        .to_string()
        .strip_prefix("sha256:")
        .unwrap_or_default()
        .to_owned()
}

/// `true` for well-formed manifest names (`ps-<16 hex>.json`) —
/// the only names [`PluginStateStore::read_manifest`] accepts.
#[must_use]
pub fn is_manifest_name(name: &str) -> bool {
    let Some(rest) = name.strip_prefix("ps-") else {
        return false;
    };
    let Some(hex) = rest.strip_suffix(".json") else {
        return false;
    };
    hex.len() == 16 && hex.bytes().all(|b| b.is_ascii_hexdigit())
}

/// In-memory store — deterministic, atomic, always reports a
/// definite publish effect. Tests wrap it (or implement the trait)
/// to inject `Indeterminate`/`NotPublished`/failures.
#[derive(Clone, Debug, Default)]
pub struct InMemoryPluginStateStore {
    manifests: BTreeMap<String, Vec<u8>>,
    blobs: BTreeMap<String, Vec<u8>>,
    head_name: Option<String>,
}

impl InMemoryPluginStateStore {
    /// An empty store.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }
}

impl PluginStateStore for InMemoryPluginStateStore {
    fn publish_manifest(&mut self, bytes: &[u8]) -> Result<String, PluginStateStoreError> {
        let name = plugin_state_manifest_name(bytes);
        self.manifests.insert(name.clone(), bytes.to_vec());
        Ok(name)
    }

    fn update_head(&mut self, name: &str) -> Result<(), PluginStateStoreError> {
        if !is_manifest_name(name) {
            return Err(PluginStateStoreError::Failed(format!(
                "invalid manifest name {name:?}"
            )));
        }
        self.head_name = Some(name.to_owned());
        Ok(())
    }

    fn head(&self) -> Result<Option<String>, PluginStateStoreError> {
        Ok(self.head_name.clone())
    }

    fn manifest_names(&self) -> Result<Vec<String>, PluginStateStoreError> {
        Ok(self.manifests.keys().cloned().collect())
    }

    fn read_manifest(&self, name: &str) -> Result<Vec<u8>, PluginStateStoreError> {
        if !is_manifest_name(name) {
            return Err(PluginStateStoreError::Failed(format!(
                "invalid manifest name {name:?}"
            )));
        }
        self.manifests
            .get(name)
            .cloned()
            .ok_or(PluginStateStoreError::NotFound)
    }

    fn put_blob(
        &mut self,
        digest: &ContentDigest,
        bytes: &[u8],
    ) -> Result<(), PluginStateStoreError> {
        self.blobs.insert(digest_hex(digest), bytes.to_vec());
        Ok(())
    }

    fn read_blob(&self, digest: &ContentDigest) -> Result<Vec<u8>, PluginStateStoreError> {
        self.blobs
            .get(&digest_hex(digest))
            .cloned()
            .ok_or(PluginStateStoreError::NotFound)
    }
}

/// Filesystem failure inside [`DirectoryPluginStateStore`]'s staged
/// publish — mirrors `store.rs`'s `PublishStepError`, flattened to
/// [`PluginStateStoreError`] by the caller.
enum PublishStepError {
    /// `StagedFile::create` failed before any bytes were written.
    Stage(ruviform_io_file::FileError),
    /// Writing the staged temp failed.
    Write {
        /// The underlying write failure.
        source: std::io::Error,
        /// Staged temp path at failure time.
        temp: Option<PathBuf>,
    },
    /// `SealedFile::publish` failed — effect preserved for mapping.
    Publish(PublishFailure),
}

fn error_chain_has_permission_denied(error: &(dyn std::error::Error + 'static)) -> bool {
    let mut current = Some(error);
    while let Some(error) = current {
        if let Some(io) = error.downcast_ref::<std::io::Error>()
            && io.kind() == std::io::ErrorKind::PermissionDenied
        {
            return true;
        }
        current = error.source();
    }
    false
}

fn error_chain_detail(error: &(dyn std::error::Error + 'static)) -> String {
    let mut detail = error.to_string();
    let mut current = error.source();
    while let Some(source) = current {
        detail.push_str("; cause ");
        detail.push_str(&source.to_string());
        current = source.source();
    }
    detail
}

fn store_publish_effect(effect: PublishEffect) -> PluginStateStorePublishEffect {
    match effect {
        PublishEffect::NotPublished => PluginStateStorePublishEffect::NotPublished,
        PublishEffect::Published => PluginStateStorePublishEffect::Published,
        // `PublishEffect` is non-exhaustive. The known `Indeterminate`
        // and any unknown future effect both land here and must not be
        // flattened into a proven outcome.
        _ => PluginStateStorePublishEffect::Indeterminate,
    }
}

fn read_io_error(
    operation: PluginStateStoreOperation,
    error: &std::io::Error,
    detail: impl FnOnce(&std::io::Error) -> String,
) -> PluginStateStoreError {
    match error.kind() {
        std::io::ErrorKind::NotFound => PluginStateStoreError::NotFound,
        std::io::ErrorKind::PermissionDenied => PluginStateStoreError::PermissionDenied {
            operation,
            effect: PluginStateStorePublishEffect::NotApplicable,
            detail: detail(error),
        },
        _ => PluginStateStoreError::Failed(detail(error)),
    }
}

/// Directory store: `<root>/manifests/ps-*.json`,
/// `<root>/blobs/<hex>`, `<root>/HEAD`. Publishes go through
/// `ruviform-io-file` staged publish (`FileAndDirectorySync`,
/// atomic visibility) — the same contract `DirectoryBundleStore`
/// uses for project snapshots.
pub struct DirectoryPluginStateStore {
    root: PathBuf,
}

impl DirectoryPluginStateStore {
    /// Bind a store's owned location without creating or checking it.
    /// Bundle owners use this for lazy existing-object reads; producers
    /// still call `create` before publishing.
    pub(crate) fn bind_root(root: impl AsRef<Path>) -> Self {
        Self {
            root: root.as_ref().to_path_buf(),
        }
    }

    /// Creates `<root>/manifests` and `<root>/blobs`.
    ///
    /// # Errors
    /// [`PluginStateStoreError::Failed`] on filesystem errors.
    pub fn create(root: impl AsRef<Path>) -> Result<Self, PluginStateStoreError> {
        let store = Self::bind_root(root);
        for dir in ["manifests", "blobs"] {
            fs::create_dir_all(store.root.join(dir))
                .map_err(|e| PluginStateStoreError::Failed(format!("create {dir}: {e}")))?;
        }
        Ok(store)
    }

    fn manifests_dir(&self) -> PathBuf {
        self.root.join("manifests")
    }

    fn blobs_dir(&self) -> PathBuf {
        self.root.join("blobs")
    }

    fn head_path(&self) -> PathBuf {
        self.root.join("HEAD")
    }

    /// Stages `bytes` and publishes at `path` — file sync + atomic
    /// publish + directory sync.
    fn publish_staged(
        path: &Path,
        bytes: &[u8],
        mode: PublishMode,
    ) -> Result<(), PublishStepError> {
        let mut staged = StagedFile::create(path).map_err(PublishStepError::Stage)?;
        if let Err(source) = staged.write_all(bytes) {
            let temp = staged.temp_path().map(Path::to_path_buf);
            return Err(PublishStepError::Write { source, temp });
        }
        let mut receipt = staged
            .seal()
            .publish(PublishOptions::new(mode, Durability::FileAndDirectorySync))
            .map_err(PublishStepError::Publish)?;
        if let Some(handle) = receipt.take_recovery_handle() {
            let _ = handle.cleanup();
        }
        Ok(())
    }

    /// Flattens a staged-publish failure without discarding typed
    /// permission denial or the publish effect. Non-indeterminate
    /// leftovers are cleaned up best-effort; indeterminate leftovers
    /// remain owned by the recovery contract.
    fn publish_error(
        operation: PluginStateStoreOperation,
        error: PublishStepError,
    ) -> PluginStateStoreError {
        match error {
            PublishStepError::Stage(e) => {
                if error_chain_has_permission_denied(&e) {
                    PluginStateStoreError::PermissionDenied {
                        operation,
                        effect: PluginStateStorePublishEffect::NotPublished,
                        detail: error_chain_detail(&e),
                    }
                } else {
                    PluginStateStoreError::Failed(format!("stage create: {e}"))
                }
            }
            PublishStepError::Write { source, temp } => {
                let detail = format!(
                    "stage write: {source}; temp {}",
                    temp.map_or_else(|| "unknown".to_owned(), |p| p.display().to_string())
                );
                if source.kind() == std::io::ErrorKind::PermissionDenied {
                    PluginStateStoreError::PermissionDenied {
                        operation,
                        effect: PluginStateStorePublishEffect::NotPublished,
                        detail,
                    }
                } else {
                    PluginStateStoreError::Failed(detail)
                }
            }
            PublishStepError::Publish(mut failure) => {
                let effect = store_publish_effect(failure.effect());
                if failure.effect() != PublishEffect::Indeterminate
                    && let Some(handle) = failure.take_recovery_handle()
                {
                    let _ = handle.cleanup();
                }
                if error_chain_has_permission_denied(&failure) {
                    return PluginStateStoreError::PermissionDenied {
                        operation,
                        effect,
                        detail: error_chain_detail(&failure),
                    };
                }
                match failure.effect() {
                    PublishEffect::Indeterminate => {
                        PluginStateStoreError::Indeterminate { operation }
                    }
                    _ => PluginStateStoreError::Failed(format!("publish: {failure}")),
                }
            }
        }
    }

    /// Publishes immutable content at `path`: `CreateNew`, and an
    /// existing destination is accepted only when byte-identical
    /// (content-addressed idempotence); differing bytes are a
    /// `Failed` collision — never silently overwritten.
    fn publish_immutable(
        path: &Path,
        bytes: &[u8],
        operation: PluginStateStoreOperation,
    ) -> Result<(), PluginStateStoreError> {
        match Self::publish_staged(path, bytes, PublishMode::CreateNew) {
            Ok(()) => Ok(()),
            Err(PublishStepError::Publish(mut failure))
                if failure.kind() == PublishFailureKind::DestinationExists =>
            {
                match fs::read(path) {
                    Ok(existing) if existing == bytes => {
                        // The actual immutable destination already holds the exact
                        // bytes. Only this definite non-publish's owned recovery
                        // stage is redundant; dropping its handle alone retains it.
                        if failure.effect() == PublishEffect::NotPublished
                            && let Some(handle) = failure.take_recovery_handle()
                        {
                            let _ = handle.cleanup();
                        }
                        Ok(())
                    }
                    Ok(_) => Err(PluginStateStoreError::Failed(format!(
                        "content collision at {}",
                        path.display()
                    ))),
                    Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                        Err(PluginStateStoreError::PermissionDenied {
                            operation,
                            effect: PluginStateStorePublishEffect::NotPublished,
                            detail: format!("collision at {} unreadable: {e}", path.display()),
                        })
                    }
                    Err(e) => Err(PluginStateStoreError::Failed(format!(
                        "collision at {} unreadable: {e}",
                        path.display()
                    ))),
                }
            }
            Err(e) => Err(Self::publish_error(operation, e)),
        }
    }
}

impl PluginStateStore for DirectoryPluginStateStore {
    fn publish_manifest(&mut self, bytes: &[u8]) -> Result<String, PluginStateStoreError> {
        let name = plugin_state_manifest_name(bytes);
        let manifest_path = self.manifests_dir().join(&name);
        Self::publish_immutable(
            &manifest_path,
            bytes,
            PluginStateStoreOperation::ManifestPublish,
        )?;
        Ok(name)
    }

    fn update_head(&mut self, name: &str) -> Result<(), PluginStateStoreError> {
        if !is_manifest_name(name) {
            return Err(PluginStateStoreError::Failed(format!(
                "invalid manifest name {name:?}"
            )));
        }
        Self::publish_staged(&self.head_path(), name.as_bytes(), PublishMode::Replace)
            .map_err(|e| Self::publish_error(PluginStateStoreOperation::HeadUpdate, e))
    }

    fn head(&self) -> Result<Option<String>, PluginStateStoreError> {
        match fs::read_to_string(self.head_path()) {
            Ok(name) => {
                let name = name.trim().to_owned();
                if is_manifest_name(&name) {
                    Ok(Some(name))
                } else {
                    Err(PluginStateStoreError::Failed(format!(
                        "HEAD holds invalid manifest name {name:?}"
                    )))
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                Err(PluginStateStoreError::PermissionDenied {
                    operation: PluginStateStoreOperation::HeadRead,
                    effect: PluginStateStorePublishEffect::NotApplicable,
                    detail: format!("read HEAD: {e}"),
                })
            }
            Err(e) => Err(PluginStateStoreError::Failed(format!("read HEAD: {e}"))),
        }
    }

    fn manifest_names(&self) -> Result<Vec<String>, PluginStateStoreError> {
        let entries = fs::read_dir(self.manifests_dir()).map_err(|e| {
            read_io_error(PluginStateStoreOperation::ManifestRead, &e, |error| {
                format!("list manifests: {error}")
            })
        })?;
        let mut names = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|e| {
                read_io_error(PluginStateStoreOperation::ManifestRead, &e, |error| {
                    format!("list manifests entry: {error}")
                })
            })?;
            let file_type = entry.file_type().map_err(|e| {
                read_io_error(PluginStateStoreOperation::ManifestRead, &e, |error| {
                    format!("stat manifest entry: {error}")
                })
            })?;
            if !file_type.is_file() {
                continue;
            }
            let name = entry.file_name();
            let Some(name) = name.to_str() else {
                continue;
            };
            if is_manifest_name(name) {
                names.push(name.to_owned());
            }
        }
        names.sort_unstable();
        Ok(names)
    }

    fn read_manifest(&self, name: &str) -> Result<Vec<u8>, PluginStateStoreError> {
        if !is_manifest_name(name) {
            return Err(PluginStateStoreError::Failed(format!(
                "invalid manifest name {name:?}"
            )));
        }
        fs::read(self.manifests_dir().join(name)).map_err(|e| {
            read_io_error(PluginStateStoreOperation::ManifestRead, &e, |error| {
                format!("read manifest {name}: {error}")
            })
        })
    }

    fn put_blob(
        &mut self,
        digest: &ContentDigest,
        bytes: &[u8],
    ) -> Result<(), PluginStateStoreError> {
        Self::publish_immutable(
            &self.blobs_dir().join(digest_hex(digest)),
            bytes,
            PluginStateStoreOperation::BlobPublish,
        )
    }

    fn read_blob(&self, digest: &ContentDigest) -> Result<Vec<u8>, PluginStateStoreError> {
        fs::read(self.blobs_dir().join(digest_hex(digest))).map_err(|e| {
            read_io_error(PluginStateStoreOperation::BlobRead, &e, |error| {
                format!("read blob {digest}: {error}")
            })
        })
    }

    fn read_blob_bounded(
        &self,
        digest: &ContentDigest,
        max_len: usize,
    ) -> Result<Vec<u8>, PluginStateStoreError> {
        let read_error = |error: std::io::Error| {
            read_io_error(PluginStateStoreOperation::BlobRead, &error, |e| {
                format!("read blob {digest}: {e}")
            })
        };
        let file = fs::File::open(self.blobs_dir().join(digest_hex(digest))).map_err(read_error)?;
        let bound = u64::try_from(max_len).unwrap_or(u64::MAX).saturating_add(1);
        let mut bytes = Vec::new();
        file.take(bound)
            .read_to_end(&mut bytes)
            .map_err(read_error)?;
        if bytes.len() > max_len {
            return Err(PluginStateStoreError::Failed(
                "plugin state blob exceeds requested bound".into(),
            ));
        }
        Ok(bytes)
    }
}

// ── Session ──────────────────────────────────────────────────────

/// Inputs for one plugin-state save.
pub struct PluginStateSaveRequest<'a> {
    /// Live project — its `routing.processors` are captured in
    /// `ProcessorId` order.
    pub project: &'a Project,
    /// Live project revision the capture corresponds to.
    pub project_revision: u64,
    /// Project HEAD snapshot name at save time (`None` = unsaved).
    pub project_head: Option<String>,
    /// Requested capture guarantee.
    pub mode: CaptureMode,
    /// Save quality policy.
    pub policy: StateQualityPolicy,
    /// Timestamp token recorded on every record of this save.
    pub stored_at: String,
}

/// Inputs for one plugin-state restore.
pub struct PluginStateRestoreRequest<'a> {
    /// Explicit manifest name; `None` restores from HEAD.
    pub manifest: Option<String>,
    /// Live project — processors absent from the manifest are
    /// reported in `missing_states`.
    pub project: &'a Project,
}

type StrictBlobPreflight = (
    BTreeMap<ContentDigest, Vec<u8>>,
    Vec<PluginStateRestoreAdmissionFailure>,
);

/// Save/restore orchestration over a [`PluginStatePort`] +
/// [`PluginStateStore`]. All methods are non-RT.
pub struct PluginStateSession<P, S> {
    port: P,
    store: S,
}

impl<P: PluginStatePort, S: PluginStateStore> PluginStateSession<P, S> {
    /// A session over `port` + `store`.
    pub fn new(port: P, store: S) -> Self {
        Self { port, store }
    }

    /// The underlying port.
    #[must_use]
    pub const fn port(&self) -> &P {
        &self.port
    }

    /// Mutable port access (e.g. rebinding after a generation
    /// change).
    pub const fn port_mut(&mut self) -> &mut P {
        &mut self.port
    }

    /// The underlying store.
    #[must_use]
    pub const fn store(&self) -> &S {
        &self.store
    }

    /// Splits the session back into port + store.
    #[must_use]
    pub fn into_parts(self) -> (P, S) {
        (self.port, self.store)
    }

    /// Captures every processor's plugin state and publishes a
    /// manifest + blobs.
    ///
    /// Order: capture all → build manifest → `Strict` quality gate
    /// (rejects before any store write) → blob puts (indeterminate
    /// puts reconcile by readback; unreconciled aborts before the
    /// manifest publish, leaving HEAD untouched) → manifest publish
    /// → indeterminate publish reconciles by HEAD readback.
    ///
    /// # Errors
    /// [`PluginStateError::QualityRejected`] under `Strict` when any
    /// record is not exact-eligible; [`PluginStateError::Store`]
    /// when a publish effect cannot be proven; [`PluginStateError::Manifest`]
    /// on serialization failure.
    pub fn save(
        &mut self,
        request: &PluginStateSaveRequest<'_>,
    ) -> Result<PluginStateReceipt, PluginStateError> {
        let mut records = Vec::with_capacity(request.project.routing.processors.len());
        let mut blobs: Vec<(ContentDigest, Vec<u8>)> = Vec::new();
        for processor in request.project.routing.processors.values() {
            records.push(self.capture_record(processor, request, &mut blobs));
        }
        let summary = PluginStateQualitySummary::of(&records);
        if request.policy == StateQualityPolicy::Strict && !summary.exact_eligible() {
            return Err(PluginStateError::QualityRejected { summary });
        }
        let ordering_key =
            self.allocate_ordering_key(request.project.project_id, request.project_revision)?;
        let manifest = PluginStateManifest {
            schema_version: PLUGIN_STATE_SCHEMA_VERSION,
            project_id: request.project.project_id,
            project_revision: request.project_revision,
            project_head: request.project_head.clone(),
            ordering_key: Some(ordering_key),
            entries: records.clone(),
        };
        let manifest_bytes = serde_json::to_vec(&manifest)
            .map_err(|e| PluginStateError::Manifest(format!("serialize: {e}")))?;
        let manifest_digest = ContentDigest::sha256(&manifest_bytes);

        for (digest, bytes) in &blobs {
            self.put_blob_reconciled(digest, bytes)?;
        }

        let (manifest_name, reconciled) = match self.store.save_manifest(&manifest_bytes) {
            Ok(name) => (Some(name), false),
            Err(error) if error.requires_readback() => {
                let name = self.reconcile_manifest(&manifest_bytes, error)?;
                (Some(name), true)
            }
            Err(e) => return Err(PluginStateError::Store(e)),
        };

        Ok(PluginStateReceipt {
            manifest_name,
            manifest_digest: Some(manifest_digest),
            project_revision: request.project_revision,
            project_head: request.project_head.clone(),
            policy: request.policy,
            records,
            summary,
            reconciled,
        })
    }

    /// Restores every captured record of a manifest through the
    /// port under the `Standard` policy, verifying each blob against
    /// its recorded digest first. Live processors absent from the
    /// manifest land in `missing_states` — never silently skipped.
    ///
    /// # Errors
    /// [`PluginStateError::NotFound`] when no manifest exists;
    /// [`PluginStateError::Manifest`] on read/parse/schema failure;
    /// [`PluginStateError::Store`] on store read failures.
    pub fn restore(
        &mut self,
        request: &PluginStateRestoreRequest<'_>,
    ) -> Result<PluginStateRestoreReceipt, PluginStateError> {
        self.restore_with_policy(request, StateQualityPolicy::Standard)
    }

    /// Restores a manifest under `policy` through the port. This is the
    /// direct-port compatibility surface; production attach-time restore
    /// uses [`Self::prepare_restore_with_policy`] and then performs its
    /// lifecycle orchestration itself.
    ///
    /// # Errors
    /// [`PluginStateError::RestoreAdmissionRejected`] under `Strict`
    /// when manifest admission fails; otherwise the same errors as
    /// [`Self::restore`].
    pub fn restore_with_policy(
        &mut self,
        request: &PluginStateRestoreRequest<'_>,
        policy: StateQualityPolicy,
    ) -> Result<PluginStateRestoreReceipt, PluginStateError> {
        let plan = self.prepare_restore_with_policy(request, policy)?;
        let mut records = Vec::with_capacity(plan.records.len());
        for planned in plan.records {
            let outcome = match planned.action {
                PluginStateRestorePlanAction::Apply { bytes } => {
                    self.restore_verified_blob(planned.processor_id, &bytes)
                }
                PluginStateRestorePlanAction::Skip { outcome } => outcome,
            };
            records.push(PluginStateRestoreRecord {
                processor_id: planned.processor_id,
                outcome,
                external_dependencies: planned.external_dependencies,
            });
        }
        Ok(PluginStateRestoreReceipt {
            manifest_name: plan.manifest_name,
            manifest_digest: plan.manifest_digest,
            records,
            missing_states: plan.missing_states,
        })
    }

    /// Loads and validates the requested manifest object.
    fn load_restore_manifest(
        &mut self,
        request: &PluginStateRestoreRequest<'_>,
    ) -> Result<(String, ContentDigest, PluginStateManifest), PluginStateError> {
        let name = match &request.manifest {
            Some(name) => name.clone(),
            None => self
                .store
                .head()
                .map_err(PluginStateError::Store)?
                .ok_or(PluginStateError::NotFound)?,
        };
        let bytes = self
            .store
            .read_manifest(&name)
            .map_err(PluginStateError::Store)?;
        let manifest_digest = ContentDigest::sha256(&bytes);
        let manifest: PluginStateManifest = parse_plugin_state_manifest(&bytes)
            .map_err(|e| PluginStateError::Manifest(format!("parse {name}: {e}")))?;
        if manifest.schema_version != PLUGIN_STATE_SCHEMA_VERSION {
            return Err(PluginStateError::Manifest(format!(
                "{name}: unsupported schema_version {}",
                manifest.schema_version
            )));
        }
        Ok((name, manifest_digest, manifest))
    }

    /// Prepares a lifecycle-neutral restore plan under `policy` without
    /// calling any plugin restore hook.
    ///
    /// `Standard` keeps the conditional per-record semantics of
    /// [`Self::restore`]: blob-less save outcomes, stable-identity
    /// rejection, missing/corrupt blobs and store failures become typed
    /// per-record skips. `Strict` first evaluates the same whole-manifest
    /// admission as [`Self::restore_with_policy`]; any admission failure
    /// is a typed session error before execution planning completes.
    ///
    /// # Errors
    /// Same session-level errors as [`Self::restore_with_policy`]. The
    /// difference is execution: this method never mutates plugin state.
    pub fn prepare_restore_with_policy(
        &mut self,
        request: &PluginStateRestoreRequest<'_>,
        policy: StateQualityPolicy,
    ) -> Result<PluginStateRestorePlan, PluginStateError> {
        let (name, manifest_digest, manifest) = self.load_restore_manifest(request)?;

        let mut verified_blobs = None;
        if policy == StateQualityPolicy::Strict {
            let (summary, mut failures) = self.strict_restore_admission(&manifest, request.project);
            let (blobs, blob_failures) = self.strict_blob_integrity_preflight(&manifest)?;
            failures.extend(blob_failures);
            if failures.is_empty() {
                verified_blobs = Some(blobs);
            }
            if !failures.is_empty() {
                return Err(PluginStateError::RestoreAdmissionRejected { summary, failures });
            }
        }

        let mut records = Vec::with_capacity(manifest.entries.len());
        for entry in &manifest.entries {
            let action = match (&verified_blobs, &entry.outcome) {
                (Some(blobs), PluginStateOutcome::Captured { blob_digest, .. }) => {
                    self.plan_verified_record(request.project, entry, blobs, blob_digest)
                }
                _ => self.plan_record(request.project, entry),
            };
            let capture_quality = match &entry.outcome {
                PluginStateOutcome::Captured { quality, .. } => Some(*quality),
                PluginStateOutcome::Unsupported | PluginStateOutcome::Failed { .. } => None,
            };
            records.push(PluginStateRestorePlanRecord {
                processor_id: entry.processor_id,
                action,
                external_dependencies: entry.external_dependencies.clone(),
                capture_quality,
            });
        }
        let manifest_processors: std::collections::BTreeSet<ProcessorId> = manifest
            .entries
            .iter()
            .map(|entry| entry.processor_id)
            .collect();
        let missing_states = request
            .project
            .routing
            .processors
            .keys()
            .filter(|id| !manifest_processors.contains(id))
            .copied()
            .collect();

        Ok(PluginStateRestorePlan {
            manifest_name: name,
            manifest_digest,
            records,
            missing_states,
        })
    }

    /// Allocates the next ordering key visible to this store for one
    /// `(project_id, project_revision)` correlation class.
    ///
    /// The scan is deliberately fail-closed: an unreadable, wrongly
    /// named, unparsable, or unsupported visible manifest means the
    /// session cannot prove that its next sequence is monotonic, so it
    /// does not publish an ordered manifest by guessing. Legacy
    /// unordered manifests do not contribute a sequence. Stores written
    /// before historical enumeration existed expose only HEAD through
    /// the trait's compatibility default; persistent stores that retain
    /// immutable history override `manifest_names` and are scanned in
    /// full. Gaps are valid. Independent concurrent writers can still
    /// allocate the same sequence because this trait has no atomic
    /// ordering allocator; copy restore treats that collision as
    /// ambiguous instead of choosing by arrival, name, digest, or time.
    fn allocate_ordering_key(
        &self,
        project_id: ProjectId,
        project_revision: u64,
    ) -> Result<PluginStateOrderingKey, PluginStateError> {
        let mut highest = 0_u64;
        for name in self
            .store
            .manifest_names()
            .map_err(PluginStateError::Store)?
        {
            let bytes = self
                .store
                .read_manifest(&name)
                .map_err(PluginStateError::Store)?;
            let expected = plugin_state_manifest_name(&bytes);
            if expected != name {
                return Err(PluginStateError::Manifest(format!(
                    "ordering allocation candidate {name:?} does not match its content-derived name {expected:?}"
                )));
            }
            let manifest = parse_plugin_state_manifest(&bytes).map_err(|error| {
                PluginStateError::Manifest(format!(
                    "ordering allocation candidate {name:?} parse: {error}"
                ))
            })?;
            if manifest.schema_version != PLUGIN_STATE_SCHEMA_VERSION {
                return Err(PluginStateError::Manifest(format!(
                    "ordering allocation candidate {name:?} has unsupported schema_version {}",
                    manifest.schema_version
                )));
            }
            if manifest.project_id == project_id
                && manifest.project_revision == project_revision
                && let Some(key) = manifest.ordering_key
            {
                highest = highest.max(key.sequence().get());
            }
        }
        let sequence = highest.checked_add(1).ok_or_else(|| {
            PluginStateError::Manifest(format!(
                "ordering key sequence exhausted for project {project_id} revision {project_revision}"
            ))
        })?;
        let Some(sequence) = NonZeroU64::new(sequence) else {
            return Err(PluginStateError::Manifest(
                "ordering key sequence zero is invalid".into(),
            ));
        };
        Ok(PluginStateOrderingKey::new(sequence))
    }

    /// One save record: an `Unresolved` binding or absent live
    /// instance → `Failed(Unavailable)`; port `Unsupported`/`Failed`
    /// map to the matching blob-less outcome; `Ok` digests the blob
    /// for later publish. The port is never asked to capture an
    /// `Unresolved` binding — there is no live instance to ask.
    fn capture_record(
        &mut self,
        processor: &crate::routing::Processor,
        request: &PluginStateSaveRequest<'_>,
        blobs: &mut Vec<(ContentDigest, Vec<u8>)>,
    ) -> PluginStateRecord {
        let binding = self.port.describe(processor.id);
        let unresolved = matches!(
            processor.binding,
            crate::routing::ProcessorBinding::Unresolved { .. }
        );
        let mut external_dependencies = PluginStateExternalDependencyEvidence::Unknown;
        let outcome = if unresolved || binding.is_none() {
            PluginStateOutcome::Failed {
                kind: PluginStateFailureKind::Unavailable,
            }
        } else {
            match self.port.capture(processor.id, request.mode) {
                Err(PluginStateCaptureError::Unsupported) => PluginStateOutcome::Unsupported,
                Err(PluginStateCaptureError::Failed(kind)) => PluginStateOutcome::Failed { kind },
                Ok(capture) => {
                    external_dependencies = capture.external_dependencies.clone();
                    let digest = ContentDigest::sha256(&capture.blob);
                    blobs.push((digest, capture.blob.clone()));
                    PluginStateOutcome::Captured {
                        quality: capture.achieved,
                        blob_digest: digest,
                        blob_len: capture.blob.len() as u64,
                    }
                }
            }
        };
        PluginStateRecord {
            processor_id: processor.id,
            binding,
            project_revision: request.project_revision,
            stored_at: request.stored_at.clone(),
            outcome,
            external_dependencies,
            detail: None,
        }
    }

    /// `put_blob` with indeterminate reconciliation: an
    /// `Indeterminate` put is proven by reading the blob back and
    /// re-hashing; an unproven put aborts the save *before* the
    /// manifest publish, so HEAD still points at the previous
    /// manifest (old state/recovery blob protected).
    fn put_blob_reconciled(
        &mut self,
        digest: &ContentDigest,
        bytes: &[u8],
    ) -> Result<(), PluginStateError> {
        match self.store.put_blob(digest, bytes) {
            Ok(()) => Ok(()),
            Err(error) if error.requires_readback() => match self.store.read_blob(digest) {
                Ok(existing) if ContentDigest::sha256(&existing) == *digest => Ok(()),
                // `NotFound` is negative readback evidence: the
                // indeterminate effect is proven absent, so the
                // original publish error remains the outcome rather
                // than a readback failure. A digest mismatch is also
                // proof that the intended publish is not available.
                Ok(_) | Err(PluginStateStoreError::NotFound) => Err(PluginStateError::Store(error)),
                Err(readback_error) => Err(PluginStateError::ReadbackFailed {
                    publish_error: error,
                    readback_error,
                }),
            },
            Err(e) => Err(PluginStateError::Store(e)),
        }
    }

    /// Reconciles an indeterminate manifest publish or HEAD update:
    /// HEAD must name a manifest whose bytes equal what we tried to
    /// publish. Anything else stays unreconciled — indeterminate is
    /// never asserted as success or definite failure without
    /// readback. A failed readback is reported separately from the
    /// publish error so permission denial remains structural.
    fn reconcile_manifest(
        &mut self,
        bytes: &[u8],
        publish_error: PluginStateStoreError,
    ) -> Result<String, PluginStateError> {
        let expected = plugin_state_manifest_name(bytes);
        let head = match self.store.head() {
            Ok(Some(head)) => head,
            Ok(None) => return Err(PluginStateError::Store(publish_error)),
            Err(readback_error) => {
                return Err(PluginStateError::ReadbackFailed {
                    publish_error,
                    readback_error,
                });
            }
        };
        if head != expected {
            return Err(PluginStateError::Store(publish_error));
        }
        let stored = match self.store.read_manifest(&head) {
            Ok(stored) => stored,
            Err(readback_error) => {
                return Err(PluginStateError::ReadbackFailed {
                    publish_error,
                    readback_error,
                });
            }
        };
        if stored != bytes {
            return Err(PluginStateError::Store(publish_error));
        }
        Ok(head)
    }

    /// Whole-manifest admission for `Strict` restore. The aggregate
    /// exactness/coverage rule reuses
    /// [`PluginStateQualitySummary::exact_eligible_for_processors`];
    /// structural checks then cover what the aggregate cannot mean:
    /// duplicate records, distinct-processor coverage and stable
    /// identity admission. The port is only described here, never
    /// restored, so admission cannot mutate plugin state.
    fn strict_restore_admission(
        &self,
        manifest: &PluginStateManifest,
        project: &Project,
    ) -> (
        PluginStateQualitySummary,
        Vec<PluginStateRestoreAdmissionFailure>,
    ) {
        let summary = PluginStateQualitySummary::of(&manifest.entries);
        let live_processors = project.routing.processors.len() as u64;
        let exact_quality_coverage = summary.exact_eligible_for_processors(live_processors);
        let mut failures = Vec::new();
        let mut seen = std::collections::BTreeSet::new();

        for entry in &manifest.entries {
            if !seen.insert(entry.processor_id) {
                failures.push(
                    PluginStateRestoreAdmissionFailure::DuplicateProcessorRecord {
                        processor_id: entry.processor_id,
                    },
                );
            }
            if !exact_quality_coverage {
                match &entry.outcome {
                    PluginStateOutcome::Captured { quality, .. } if !quality.exact_eligible() => {
                        failures.push(PluginStateRestoreAdmissionFailure::Degraded {
                            processor_id: entry.processor_id,
                        });
                    }
                    PluginStateOutcome::Unsupported => {
                        failures.push(PluginStateRestoreAdmissionFailure::Unsupported {
                            processor_id: entry.processor_id,
                        });
                    }
                    PluginStateOutcome::Failed { .. } => {
                        failures.push(PluginStateRestoreAdmissionFailure::Failed {
                            processor_id: entry.processor_id,
                        });
                    }
                    PluginStateOutcome::Captured { .. } => {}
                }
            }
            if matches!(entry.outcome, PluginStateOutcome::Captured { .. }) {
                if let Some(reason) = entry.external_dependencies.non_exact_reason() {
                    failures.push(PluginStateRestoreAdmissionFailure::ExternalDependency {
                        processor_id: entry.processor_id,
                        reason,
                    });
                }
                if let Err(reason) = self.restore_identity_admission(project, entry) {
                    failures.push(PluginStateRestoreAdmissionFailure::NeedsRebind {
                        processor_id: entry.processor_id,
                        reason,
                    });
                }
            }
        }

        for processor_id in project
            .routing
            .processors
            .keys()
            .filter(|id| !seen.contains(*id))
        {
            failures.push(PluginStateRestoreAdmissionFailure::MissingLiveCoverage {
                processor_id: *processor_id,
            });
        }

        let records = manifest.entries.len() as u64;
        let distinct_processors = seen.len() as u64;
        if records != live_processors || distinct_processors != live_processors {
            failures.push(PluginStateRestoreAdmissionFailure::CoverageCountMismatch {
                records,
                distinct_processors,
                live_processors,
            });
        }

        (summary, failures)
    }

    /// Reads and verifies every captured blob needed by an admitted
    /// `Strict` restore before the first plugin mutation. Missing or
    /// corrupt content is aggregated as admission failure; other store
    /// read failures stay typed store errors. The returned bytes are
    /// the only bytes the subsequent restore may pass to the port.
    fn strict_blob_integrity_preflight(
        &self,
        manifest: &PluginStateManifest,
    ) -> Result<StrictBlobPreflight, PluginStateError> {
        let mut blobs = BTreeMap::new();
        let mut failures = Vec::new();
        for entry in &manifest.entries {
            let PluginStateOutcome::Captured { blob_digest, .. } = &entry.outcome else {
                continue;
            };
            match self.store.read_blob(blob_digest) {
                Ok(blob) if ContentDigest::sha256(&blob) == *blob_digest => {
                    blobs.insert(*blob_digest, blob);
                }
                Ok(_) => failures.push(PluginStateRestoreAdmissionFailure::BlobCorrupt {
                    processor_id: entry.processor_id,
                }),
                Err(PluginStateStoreError::NotFound) => {
                    failures.push(PluginStateRestoreAdmissionFailure::BlobMissing {
                        processor_id: entry.processor_id,
                    });
                }
                Err(error) => return Err(PluginStateError::Store(error)),
            }
        }
        Ok((blobs, failures))
    }

    /// Stable authored identity admission for one captured record.
    /// `descriptor`/`version`/`capability_revision` must match both
    /// the current project binding and the live port binding. Runtime
    /// volatility (`host_runtime_instance`, `graph_generation`) is
    /// deliberately ignored: process restart and graph re-publication
    /// are the normal reload path, not a plugin substitution.
    fn restore_identity_admission(
        &self,
        project: &Project,
        entry: &PluginStateRecord,
    ) -> Result<(), PluginStateRebindReason> {
        let captured = entry
            .binding
            .as_ref()
            .ok_or(PluginStateRebindReason::MissingCapturedBinding)?;
        let processor = project
            .routing
            .processors
            .get(&entry.processor_id)
            .ok_or(PluginStateRebindReason::ProcessorRemoved)?;
        let crate::routing::ProcessorBinding::Resolved(project_ref) = &processor.binding else {
            return Err(PluginStateRebindReason::ProjectBindingUnresolved);
        };
        let live = self
            .port
            .describe(entry.processor_id)
            .ok_or(PluginStateRebindReason::LiveBindingAbsent)?;

        if captured.descriptor != project_ref.descriptor || captured.descriptor != live.descriptor {
            return Err(PluginStateRebindReason::DescriptorMismatch);
        }
        if captured.version != project_ref.version || captured.version != live.version {
            return Err(PluginStateRebindReason::VersionMismatch);
        }
        if captured.capability_revision != project_ref.capability_revision
            || captured.capability_revision != live.capability_revision
        {
            return Err(PluginStateRebindReason::CapabilityRevisionMismatch);
        }
        Ok(())
    }

    /// Plans one restore record without calling the port's restore hook:
    /// blob-less save outcomes become `NotCaptured`/`Unsupported`;
    /// captured records pass stable identity admission and verify the
    /// blob digest before bytes enter the returned plan.
    fn plan_record(
        &self,
        project: &Project,
        entry: &PluginStateRecord,
    ) -> PluginStateRestorePlanAction {
        let PluginStateOutcome::Captured { blob_digest, .. } = &entry.outcome else {
            return PluginStateRestorePlanAction::Skip {
                outcome: match &entry.outcome {
                    PluginStateOutcome::Unsupported => PluginStateRestoreOutcome::Unsupported,
                    PluginStateOutcome::Failed { .. } => PluginStateRestoreOutcome::NotCaptured,
                    PluginStateOutcome::Captured { .. } => unreachable!(),
                },
            };
        };
        if let Err(reason) = self.restore_identity_admission(project, entry) {
            return PluginStateRestorePlanAction::Skip {
                outcome: PluginStateRestoreOutcome::NeedsRebind { reason },
            };
        }
        let blob = match self.store.read_blob(blob_digest) {
            Ok(blob) => blob,
            Err(PluginStateStoreError::NotFound) => {
                return PluginStateRestorePlanAction::Skip {
                    outcome: PluginStateRestoreOutcome::Failed {
                        kind: PluginStateFailureKind::Missing,
                    },
                };
            }
            Err(error) => {
                let kind = match error {
                    PluginStateStoreError::PermissionDenied { .. } => {
                        PluginStateFailureKind::PermissionDenied
                    }
                    _ => PluginStateFailureKind::CaptureFailed,
                };
                return PluginStateRestorePlanAction::Skip {
                    outcome: PluginStateRestoreOutcome::StoreFailed {
                        operation: PluginStateStoreOperation::BlobRead,
                        kind,
                    },
                };
            }
        };
        if ContentDigest::sha256(&blob) != *blob_digest {
            return PluginStateRestorePlanAction::Skip {
                outcome: PluginStateRestoreOutcome::Failed {
                    kind: PluginStateFailureKind::Corrupt,
                },
            };
        }
        PluginStateRestorePlanAction::Apply { bytes: blob }
    }

    /// Plans one record from bytes already verified during `Strict`
    /// admission. Identity admission is evaluated again at the use
    /// boundary; a missing cache entry is fail-closed `Missing` rather
    /// than a second store read or an empty byte slice.
    fn plan_verified_record(
        &self,
        project: &Project,
        entry: &PluginStateRecord,
        blobs: &BTreeMap<ContentDigest, Vec<u8>>,
        blob_digest: &ContentDigest,
    ) -> PluginStateRestorePlanAction {
        if let Err(reason) = self.restore_identity_admission(project, entry) {
            return PluginStateRestorePlanAction::Skip {
                outcome: PluginStateRestoreOutcome::NeedsRebind { reason },
            };
        }
        let Some(blob) = blobs.get(blob_digest) else {
            return PluginStateRestorePlanAction::Skip {
                outcome: PluginStateRestoreOutcome::Failed {
                    kind: PluginStateFailureKind::Missing,
                },
            };
        };
        PluginStateRestorePlanAction::Apply {
            bytes: blob.clone(),
        }
    }

    /// Applies verified blob bytes and maps the port outcome without
    /// relabeling plugin-port failure as a store failure.
    fn restore_verified_blob(
        &mut self,
        processor_id: ProcessorId,
        blob: &[u8],
    ) -> PluginStateRestoreOutcome {
        match self.port.restore(processor_id, blob) {
            Ok(()) => PluginStateRestoreOutcome::Restored,
            Err(PluginStateCaptureError::Unsupported) => PluginStateRestoreOutcome::Unsupported,
            Err(PluginStateCaptureError::Failed(kind)) => {
                PluginStateRestoreOutcome::Failed { kind }
            }
        }
    }
}
