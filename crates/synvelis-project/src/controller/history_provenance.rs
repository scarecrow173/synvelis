//! Undo/history content provenance model and manifest correlation.
//!
//! This module is the authoritative, pure boundary for TIM-04 undo/history
//! provenance. It performs no filesystem IO and never upgrades manifest
//! correlation into save success, plugin-state exactness, or runtime
//! restoration evidence.

use serde::Serialize;
use serde_json::Value;

use crate::controller::ProjectRevision;
use crate::id::ProjectId;
use crate::plugin_state::{
    PLUGIN_STATE_SCHEMA_VERSION, PluginStateManifest, plugin_state_manifest_name,
};
use crate::project::Project;
use crate::snapshot::ContentDigest;

/// Exact saved-content correlation known for one history content state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SavedContentState {
    /// Revision under which this content was saved.
    pub revision: ProjectRevision,
    /// Immutable snapshot HEAD name under which it was saved.
    pub head: String,
}

/// Why a canonical content digest could not be produced honestly.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CanonicalDigestUnavailableReason {
    /// A non-finite float was rejected instead of being normalized.
    NonFiniteFloat,
    /// Project serialization failed.
    SerializationFailure,
    /// JSON parse/sort/canonical re-serialization failed.
    CanonicalizationFailure,
}

/// Canonical digest evidence for one project content state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CanonicalContentDigestEvidence {
    /// SHA-256 digest of the canonical whole-project content bytes.
    Digest(ContentDigest),
    /// No honest digest exists for this state.
    Unavailable {
        /// Typed failure class.
        reason: CanonicalDigestUnavailableReason,
        /// Diagnostic detail for audit.
        detail: String,
    },
}

impl CanonicalContentDigestEvidence {
    /// Returns the digest when one was computed.
    #[must_use]
    pub const fn digest(&self) -> Option<ContentDigest> {
        match self {
            Self::Digest(digest) => Some(*digest),
            Self::Unavailable { .. } => None,
        }
    }
}

/// Positive evidence behind [`ManifestCorrelation::NotCaptured`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotCapturedEvidence {
    /// Capture never ran for this save.
    CaptureNotAttempted,
    /// The quality gate rejected publication before any store write.
    QualityRejected,
    /// Capture/publish failed and a complete scan found no matching manifest.
    CaptureOrPublishFailed,
}

/// Evidence behind [`ManifestCorrelation::Ambiguous`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ManifestAmbiguityEvidence {
    /// More than one valid manifest matches project/revision/head.
    MultipleMatchingManifests {
        /// Content-derived names of the matching candidates.
        candidate_names: Vec<String>,
    },
}

/// Evidence behind [`ManifestCorrelation::Unknown`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ManifestUnknownEvidence {
    /// No correlation evidence has been supplied for this state.
    CorrelationEvidenceMissing,
    /// A scan was required but not supplied.
    ScanMissing,
    /// Manifest enumeration or candidate reading failed.
    ScanFailed {
        /// Diagnostic detail.
        detail: String,
    },
    /// A candidate was malformed or its content-derived name did not match.
    CandidateUnreadable {
        /// Candidate object name.
        manifest_name: String,
        /// Diagnostic detail.
        detail: String,
    },
    /// A candidate used an unsupported manifest schema.
    CandidateUnsupportedSchema {
        /// Candidate object name.
        manifest_name: String,
        /// Schema version found in the bytes.
        schema_version: u32,
    },
    /// A schema-v1 candidate lacks required correlation metadata.
    CandidateMetadataUnknown {
        /// Candidate object name.
        manifest_name: String,
        /// Diagnostic detail.
        detail: String,
    },
    /// Publish receipt evidence and scan readback disagree.
    PublishEvidenceInconsistent {
        /// Diagnostic detail.
        detail: String,
    },
}

/// Plugin-state manifest correlation for one history content state.
///
/// `Selected` is only the fact that one manifest uniquely correlates with
/// the saved project revision/head. It is not plugin-state exactness or
/// runtime restoration evidence.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ManifestCorrelation {
    /// This content is positively known to be unsaved.
    Unsaved,
    /// Saved content has no usable captured/published manifest.
    NotCaptured {
        /// Typed evidence for the negative result.
        evidence: NotCapturedEvidence,
    },
    /// Exactly one valid schema-v1 manifest correlates with the save.
    Selected {
        /// Content-derived manifest object name.
        manifest_name: String,
        /// Digest of the manifest bytes read back during correlation.
        manifest_digest: ContentDigest,
    },
    /// Multiple valid candidates match and schema v1 cannot order them.
    Ambiguous {
        /// Typed ambiguity evidence.
        evidence: ManifestAmbiguityEvidence,
    },
    /// Uniqueness or existence cannot be proven fail-closed.
    Unknown {
        /// Typed reason uniqueness cannot be proven.
        evidence: ManifestUnknownEvidence,
    },
}

/// Provenance metadata carried with one undo/history project content state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoryContentProvenance {
    content_revision: ProjectRevision,
    saved_state: Option<SavedContentState>,
    canonical_digest: CanonicalContentDigestEvidence,
    manifest_correlation: ManifestCorrelation,
}

impl HistoryContentProvenance {
    /// Creates provenance for content with no saved-state claim.
    #[must_use]
    pub fn unsaved(project: &Project, content_revision: ProjectRevision) -> Self {
        Self {
            content_revision,
            saved_state: None,
            canonical_digest: canonical_project_content_digest(project),
            manifest_correlation: ManifestCorrelation::Unsaved,
        }
    }

    /// Creates provenance for a baseline whose save/correlation facts are unknown.
    #[must_use]
    pub fn unknown_baseline(project: &Project, content_revision: ProjectRevision) -> Self {
        Self {
            content_revision,
            saved_state: None,
            canonical_digest: canonical_project_content_digest(project),
            manifest_correlation: ManifestCorrelation::Unknown {
                evidence: ManifestUnknownEvidence::CorrelationEvidenceMissing,
            },
        }
    }

    /// Creates provenance for content exactly loaded from a saved snapshot.
    #[must_use]
    pub fn saved_baseline(
        project: &Project,
        content_revision: ProjectRevision,
        saved_state: SavedContentState,
    ) -> Self {
        Self {
            content_revision,
            saved_state: Some(saved_state),
            canonical_digest: canonical_project_content_digest(project),
            manifest_correlation: ManifestCorrelation::Unknown {
                evidence: ManifestUnknownEvidence::CorrelationEvidenceMissing,
            },
        }
    }

    /// Revision at which this content first became live in this controller lineage.
    #[must_use]
    pub const fn content_revision(&self) -> ProjectRevision {
        self.content_revision
    }

    /// Exact saved revision/head evidence, when known.
    #[must_use]
    pub const fn saved_state(&self) -> Option<&SavedContentState> {
        self.saved_state.as_ref()
    }

    /// Canonical whole-project content digest evidence.
    #[must_use]
    pub const fn canonical_digest(&self) -> &CanonicalContentDigestEvidence {
        &self.canonical_digest
    }

    /// Plugin-state manifest correlation status.
    #[must_use]
    pub const fn manifest_correlation(&self) -> &ManifestCorrelation {
        &self.manifest_correlation
    }
    /// Records a successful project save for this content. Correlation remains
    /// unknown until plugin-state save/scan evidence is annotated.
    pub(crate) fn mark_saved(&mut self, saved_state: SavedContentState) {
        self.saved_state = Some(saved_state);
        self.manifest_correlation = ManifestCorrelation::Unknown {
            evidence: ManifestUnknownEvidence::CorrelationEvidenceMissing,
        };
    }

    /// Replaces the manifest correlation after authoritative evaluation.
    pub(crate) fn set_manifest_correlation(&mut self, correlation: ManifestCorrelation) {
        self.manifest_correlation = correlation;
    }
}

/// One immutable manifest candidate collected read-only by an IO boundary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ManifestCandidate {
    /// Candidate object name.
    pub name: String,
    /// Candidate object bytes.
    pub bytes: Vec<u8>,
}

/// Read-only manifest scan evidence supplied by an IO boundary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ManifestScanEvidence {
    /// No scan is required for the save outcome.
    NotRequired,
    /// A scan was required but not performed.
    Missing,
    /// Enumeration and candidate reads completed.
    Complete {
        /// Every candidate visible to the scan.
        candidates: Vec<ManifestCandidate>,
    },
    /// Enumeration or candidate reading failed.
    Failed {
        /// Diagnostic detail.
        detail: String,
    },
}

/// Minimal plugin-state save outcome evidence needed for correlation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PluginStateSaveEvidence {
    /// Capture never ran.
    NotCaptured,
    /// The quality gate rejected publication before any store write.
    QualityRejected,
    /// Capture or publication failed.
    CaptureOrPublishFailed,
    /// The capture session reported a published manifest.
    Published {
        /// Manifest name in the publish receipt, when present.
        manifest_name: Option<String>,
        /// Manifest digest in the publish receipt, when present.
        manifest_digest: Option<ContentDigest>,
    },
}

/// One save-time provenance annotation supplied to the controller.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginStateProvenanceAnnotation {
    /// Project revision the save landed.
    pub project_revision: ProjectRevision,
    /// Project snapshot HEAD the save landed.
    pub project_head: String,
    /// Save outcome evidence.
    pub outcome: PluginStateSaveEvidence,
    /// Read-only scan evidence.
    pub scan: ManifestScanEvidence,
}

/// Result of applying a provenance annotation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProvenanceAnnotationOutcome {
    /// The annotation matched the live saved state and was applied.
    Applied,
    /// The annotation named a stale or different save target.
    StaleTarget,
}

struct FiniteFormatter;

impl serde_json::ser::Formatter for FiniteFormatter {
    fn write_f64<W>(&mut self, writer: &mut W, value: f64) -> std::io::Result<()>
    where
        W: ?Sized + std::io::Write,
    {
        if value.is_finite() {
            serde_json::ser::CompactFormatter.write_f64(writer, value)
        } else {
            Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "non-finite f64 in canonical project content",
            ))
        }
    }

    fn write_f32<W>(&mut self, writer: &mut W, value: f32) -> std::io::Result<()>
    where
        W: ?Sized + std::io::Write,
    {
        if value.is_finite() {
            serde_json::ser::CompactFormatter.write_f32(writer, value)
        } else {
            Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "non-finite f32 in canonical project content",
            ))
        }
    }
}

fn serialize_finite<T: Serialize>(value: &T) -> Result<Vec<u8>, serde_json::Error> {
    let mut bytes = Vec::new();
    {
        let mut serializer = serde_json::Serializer::with_formatter(&mut bytes, FiniteFormatter);
        value.serialize(&mut serializer)?;
    }
    Ok(bytes)
}

fn sort_json_keys(value: &mut Value) {
    match value {
        Value::Array(items) => {
            for item in items {
                sort_json_keys(item);
            }
        }
        Value::Object(map) => {
            for item in map.values_mut() {
                sort_json_keys(item);
            }
            map.sort_keys();
        }
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
    }
}

/// Computes the canonical whole-project history-provenance digest.
#[must_use]
pub fn canonical_project_content_digest(project: &Project) -> CanonicalContentDigestEvidence {
    let mut canonical_project = project.clone();
    canonical_project.id_watermark = 0;
    let first = match serialize_finite(&canonical_project) {
        Ok(bytes) => bytes,
        Err(error) => {
            let reason = if error.to_string().contains("non-finite") {
                CanonicalDigestUnavailableReason::NonFiniteFloat
            } else {
                CanonicalDigestUnavailableReason::SerializationFailure
            };
            return CanonicalContentDigestEvidence::Unavailable {
                reason,
                detail: error.to_string(),
            };
        }
    };
    let mut value: Value = match serde_json::from_slice(&first) {
        Ok(value) => value,
        Err(error) => {
            return CanonicalContentDigestEvidence::Unavailable {
                reason: CanonicalDigestUnavailableReason::CanonicalizationFailure,
                detail: error.to_string(),
            };
        }
    };
    sort_json_keys(&mut value);
    match serialize_finite(&value) {
        Ok(bytes) => CanonicalContentDigestEvidence::Digest(ContentDigest::sha256(&bytes)),
        Err(error) => CanonicalContentDigestEvidence::Unavailable {
            reason: CanonicalDigestUnavailableReason::CanonicalizationFailure,
            detail: error.to_string(),
        },
    }
}

fn receipt_matches(outcome: &PluginStateSaveEvidence, name: &str, digest: &ContentDigest) -> bool {
    match outcome {
        PluginStateSaveEvidence::Published {
            manifest_name,
            manifest_digest,
        } => {
            manifest_name
                .as_deref()
                .is_none_or(|expected| expected == name)
                && manifest_digest.is_none_or(|expected| expected == *digest)
        }
        _ => true,
    }
}

enum CandidateClass {
    Match(String, ContentDigest),
    Irrelevant,
    Unknown(ManifestUnknownEvidence),
}

fn classify_candidate(
    candidate: &ManifestCandidate,
    project_id: ProjectId,
    saved: &SavedContentState,
) -> CandidateClass {
    if plugin_state_manifest_name(&candidate.bytes) != candidate.name {
        return CandidateClass::Unknown(ManifestUnknownEvidence::CandidateUnreadable {
            manifest_name: candidate.name.clone(),
            detail: "manifest name is not the content-derived name of its bytes".into(),
        });
    }
    let manifest: PluginStateManifest = match serde_json::from_slice(&candidate.bytes) {
        Ok(manifest) => manifest,
        Err(error) => {
            return CandidateClass::Unknown(ManifestUnknownEvidence::CandidateUnreadable {
                manifest_name: candidate.name.clone(),
                detail: error.to_string(),
            });
        }
    };
    if manifest.schema_version != PLUGIN_STATE_SCHEMA_VERSION {
        return CandidateClass::Unknown(ManifestUnknownEvidence::CandidateUnsupportedSchema {
            manifest_name: candidate.name.clone(),
            schema_version: manifest.schema_version,
        });
    }
    if manifest.project_id != project_id || manifest.project_revision != saved.revision.0 {
        return CandidateClass::Irrelevant;
    }
    match &manifest.project_head {
        None => CandidateClass::Unknown(ManifestUnknownEvidence::CandidateMetadataUnknown {
            manifest_name: candidate.name.clone(),
            detail: "schema v1 candidate has no project_head".into(),
        }),
        Some(head) if head == &saved.head => CandidateClass::Match(
            candidate.name.clone(),
            ContentDigest::sha256(&candidate.bytes),
        ),
        Some(_) => CandidateClass::Irrelevant,
    }
}

fn evaluate_matches(
    outcome: &PluginStateSaveEvidence,
    mut matches: Vec<(String, ContentDigest)>,
) -> ManifestCorrelation {
    match matches.len() {
        0 => match outcome {
            PluginStateSaveEvidence::NotCaptured => ManifestCorrelation::NotCaptured {
                evidence: NotCapturedEvidence::CaptureNotAttempted,
            },
            PluginStateSaveEvidence::QualityRejected => ManifestCorrelation::NotCaptured {
                evidence: NotCapturedEvidence::QualityRejected,
            },
            PluginStateSaveEvidence::CaptureOrPublishFailed => ManifestCorrelation::NotCaptured {
                evidence: NotCapturedEvidence::CaptureOrPublishFailed,
            },
            PluginStateSaveEvidence::Published { .. } => ManifestCorrelation::Unknown {
                evidence: ManifestUnknownEvidence::PublishEvidenceInconsistent {
                    detail: "published receipt has no matching manifest in scan".into(),
                },
            },
        },
        1 => {
            let (manifest_name, manifest_digest) = matches.remove(0);
            let inconsistent = match outcome {
                PluginStateSaveEvidence::CaptureOrPublishFailed => Some(
                    "capture/publish failure receipt conflicts with matching manifest".to_string(),
                ),
                PluginStateSaveEvidence::Published { .. }
                    if !receipt_matches(outcome, &manifest_name, &manifest_digest) =>
                {
                    Some("scan-selected manifest does not match publish receipt".to_string())
                }
                _ => None,
            };
            if let Some(detail) = inconsistent {
                ManifestCorrelation::Unknown {
                    evidence: ManifestUnknownEvidence::PublishEvidenceInconsistent { detail },
                }
            } else {
                ManifestCorrelation::Selected {
                    manifest_name,
                    manifest_digest,
                }
            }
        }
        _ => {
            let candidate_names = matches.into_iter().map(|(name, _)| name).collect();
            ManifestCorrelation::Ambiguous {
                evidence: ManifestAmbiguityEvidence::MultipleMatchingManifests { candidate_names },
            }
        }
    }
}

/// Evaluates schema-v1 manifest correlation for one saved content state.
///
/// This pure function is the authoritative selection policy. Callers supply
/// read-only scan evidence; they never supply a preselected answer.
#[must_use]
pub fn correlate_manifest(
    project_id: ProjectId,
    saved: &SavedContentState,
    outcome: &PluginStateSaveEvidence,
    scan: &ManifestScanEvidence,
) -> ManifestCorrelation {
    let candidates = match scan {
        ManifestScanEvidence::Complete { candidates } => candidates,
        ManifestScanEvidence::Failed { detail } => {
            return ManifestCorrelation::Unknown {
                evidence: ManifestUnknownEvidence::ScanFailed {
                    detail: detail.clone(),
                },
            };
        }
        ManifestScanEvidence::Missing | ManifestScanEvidence::NotRequired => {
            return ManifestCorrelation::Unknown {
                evidence: ManifestUnknownEvidence::ScanMissing,
            };
        }
    };

    let mut matches = Vec::new();
    let mut unknown = None;
    for candidate in candidates {
        match classify_candidate(candidate, project_id, saved) {
            CandidateClass::Match(name, digest) => matches.push((name, digest)),
            CandidateClass::Irrelevant => {}
            CandidateClass::Unknown(evidence) => {
                unknown.get_or_insert(evidence);
            }
        }
    }

    if let Some(evidence) = unknown {
        return ManifestCorrelation::Unknown { evidence };
    }

    evaluate_matches(outcome, matches)
}
