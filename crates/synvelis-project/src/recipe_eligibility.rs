//! TIM-04/RCP-01 Recipe/Eligibility handoff for plugin-state and
//! plugin-external-asset evidence.
//!
//! This module is the project-side typed seam between the TIM-04
//! save/reload receipts owned by [`crate::plugin_state`] and the offline
//! render recipe eligibility consumer owned by `synvelis-render`. It does
//! not read stores, invoke plugin hooks, construct render recipes, or
//! depend on `synvelis-render`. Its only authority is the exactness
//! decision for the evidence handed across that boundary.
//!
//! The seam is conservative: exact evidence requires a captured blob at
//! `Quiescent`/`Coordinated` quality, a verified reload of that same
//! manifest record, and pinned external assets. `BestEffort`,
//! `Unsupported`, typed failures, missing reload evidence, and unknown,
//! unpinned, live, or unresolvable external assets remain typed
//! non-exact outcomes. Blob-less outcomes never acquire a digest.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use serde::{Deserialize, Serialize};

use crate::id::ProcessorId;
use crate::plugin_state::{
    PluginStateFailureKind, PluginStateOutcome, PluginStateQualitySummary, PluginStateRebindReason,
    PluginStateReceipt, PluginStateRestoreOutcome, PluginStateRestoreReceipt,
    PluginStateStoreOperation, StateCaptureQuality,
};
use crate::snapshot::ContentDigest;

/// The plugin-owned external asset families the TIM-04/RCP-01 seam can
/// carry without reducing them to strings or booleans.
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

/// Pin status supplied for one plugin external asset.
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

/// One external asset pin supplied to the seam.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginExternalAssetPinInput {
    /// Typed asset identity.
    pub reference: PluginExternalAssetRef,
    /// Pin evidence for that identity.
    pub pin: PluginExternalAssetPin,
}

/// Exact plugin-state evidence that may enter an exact recipe input.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PluginStateExactEvidence {
    /// Verified digest of captured plugin-state bytes.
    pub blob_digest: ContentDigest,
    /// Observed exact-eligible capture quality.
    pub quality: StateCaptureQuality,
}

/// Why plugin-state evidence remains unknown rather than exact.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "cause", rename_all = "snake_case", deny_unknown_fields)]
pub enum PluginStateRecipeUnknown {
    /// The capture exists but its observed quality is not exact-eligible.
    CaptureNotExact {
        /// Observed capture quality.
        quality: StateCaptureQuality,
        /// Digest of the captured bytes. This is evidence identity, not
        /// exact eligibility.
        blob_digest: ContentDigest,
    },
    /// Capture failed with a typed kind and carries no blob.
    CaptureFailed {
        /// Capture failure kind.
        kind: PluginStateFailureKind,
    },
    /// No reload receipt evidence was supplied for the record.
    ReloadMissing,
    /// Reload evidence says no state was captured.
    ReloadNotCaptured,
    /// Stable plugin identity admission rejected reload.
    ReloadNeedsRebind {
        /// Identity admission failure.
        reason: PluginStateRebindReason,
    },
    /// Reload failed with a typed kind.
    ReloadFailed {
        /// Reload failure kind.
        kind: PluginStateFailureKind,
    },
    /// Reading the persisted blob/manifest needed for reload failed.
    ReloadStoreFailed {
        /// Store operation that failed.
        operation: PluginStateStoreOperation,
        /// Store failure kind.
        kind: PluginStateFailureKind,
    },
}

/// Why plugin-state evidence is unsupported rather than exact.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "cause", rename_all = "snake_case", deny_unknown_fields)]
pub enum PluginStateRecipeUnsupported {
    /// The plugin does not support state capture.
    CaptureUnsupported,
    /// The plugin does not support applying the captured state.
    ReloadUnsupported,
}

/// Per-processor plugin-state eligibility handed to Recipe/Eligibility.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "eligibility", rename_all = "snake_case", deny_unknown_fields)]
pub enum PluginStateRecipeEligibility {
    /// Exact capture and reload evidence exists.
    Exact {
        /// Exact evidence.
        evidence: PluginStateExactEvidence,
    },
    /// Exactness cannot be proven; never treat as exact.
    Unknown {
        /// Typed unknown cause.
        cause: PluginStateRecipeUnknown,
    },
    /// The capability needed for exact state use is unsupported.
    Unsupported {
        /// Typed unsupported cause.
        cause: PluginStateRecipeUnsupported,
    },
}

/// Why external asset evidence remains unknown rather than exact.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "cause", rename_all = "snake_case", deny_unknown_fields)]
pub enum ExternalAssetRecipeUnknown {
    /// No trustworthy pin evidence is available.
    PinUnknown,
    /// The asset is not pinned to verified bytes.
    Unpinned,
    /// The asset reference could not be resolved.
    Unresolvable,
}

/// Why external asset evidence is unsupported rather than exact.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "cause", rename_all = "snake_case", deny_unknown_fields)]
pub enum ExternalAssetRecipeUnsupported {
    /// A live input or stream cannot be pinned to fixed bytes.
    Live,
}

/// Per-asset eligibility handed to Recipe/Eligibility.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "eligibility", rename_all = "snake_case", deny_unknown_fields)]
pub enum ExternalAssetRecipeEligibility {
    /// Bytes are pinned and verified.
    Exact {
        /// Verified content digest.
        digest: ContentDigest,
    },
    /// Exactness cannot be proven; never treat as exact.
    Unknown {
        /// Typed unknown cause.
        cause: ExternalAssetRecipeUnknown,
    },
    /// The asset cannot support exact pinning.
    Unsupported {
        /// Typed unsupported cause.
        cause: ExternalAssetRecipeUnsupported,
    },
}

/// One assessed external asset.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExternalAssetEligibilityEntry {
    /// Typed asset identity.
    pub reference: PluginExternalAssetRef,
    /// Assessed eligibility.
    pub eligibility: ExternalAssetRecipeEligibility,
}

/// Exact external asset evidence.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExternalAssetExactEvidence {
    /// Typed asset identity.
    pub reference: PluginExternalAssetRef,
    /// Verified content digest.
    pub digest: ContentDigest,
}

/// The complete exact evidence handoff for one recipe eligibility input.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecipeExactEvidence {
    /// Content-addressed plugin-state manifest name.
    pub manifest_name: String,
    /// Digest of the plugin-state manifest bytes.
    pub manifest_digest: ContentDigest,
    /// Project revision captured by the manifest.
    pub project_revision: u64,
    /// Exact evidence by processor.
    pub plugin_states: BTreeMap<ProcessorId, PluginStateExactEvidence>,
    /// Exact evidence for every declared external asset.
    pub external_assets: Vec<ExternalAssetExactEvidence>,
}

/// The typed assessment produced from save/reload receipts and external
/// asset pins. Non-exact entries remain present here; callers never need
/// to infer absence as success.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecipeEligibilityAssessment {
    /// Content-addressed plugin-state manifest name.
    pub manifest_name: String,
    /// Digest of the plugin-state manifest bytes.
    pub manifest_digest: ContentDigest,
    /// Project revision captured by the manifest.
    pub project_revision: u64,
    /// Per-processor plugin-state eligibility.
    pub plugin_states: BTreeMap<ProcessorId, PluginStateRecipeEligibility>,
    /// Per-asset external dependency eligibility, sorted by reference.
    pub external_assets: Vec<ExternalAssetEligibilityEntry>,
}

/// One exactness blocker returned by
/// [`RecipeEligibilityAssessment::exact_evidence`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RecipeEligibilityBlocker {
    /// A processor's plugin-state evidence is not exact.
    PluginState {
        /// Processor whose evidence blocks exactness.
        processor_id: ProcessorId,
        /// Non-exact eligibility.
        eligibility: PluginStateRecipeEligibility,
    },
    /// An external asset's pin evidence is not exact.
    ExternalAsset {
        /// Asset whose evidence blocks exactness.
        reference: PluginExternalAssetRef,
        /// Non-exact eligibility.
        eligibility: ExternalAssetRecipeEligibility,
    },
}

impl RecipeEligibilityAssessment {
    /// Returns the complete exact handoff only when every declared
    /// plugin-state record and external asset is exact. Any non-exact
    /// entry produces typed blockers instead of partial exact evidence.
    ///
    /// # Errors
    /// A non-empty vector of typed blockers when any entry is unknown or
    /// unsupported. The error never contains fabricated evidence.
    pub fn exact_evidence(&self) -> Result<RecipeExactEvidence, Vec<RecipeEligibilityBlocker>> {
        let mut exact_plugins = BTreeMap::new();
        let mut exact_assets = Vec::new();
        let mut blockers = Vec::new();

        for (processor_id, eligibility) in &self.plugin_states {
            match eligibility {
                PluginStateRecipeEligibility::Exact { evidence } => {
                    exact_plugins.insert(*processor_id, *evidence);
                }
                _ => blockers.push(RecipeEligibilityBlocker::PluginState {
                    processor_id: *processor_id,
                    eligibility: *eligibility,
                }),
            }
        }
        for entry in &self.external_assets {
            match entry.eligibility {
                ExternalAssetRecipeEligibility::Exact { digest } => {
                    exact_assets.push(ExternalAssetExactEvidence {
                        reference: entry.reference.clone(),
                        digest,
                    });
                }
                _ => blockers.push(RecipeEligibilityBlocker::ExternalAsset {
                    reference: entry.reference.clone(),
                    eligibility: entry.eligibility,
                }),
            }
        }

        if blockers.is_empty() {
            Ok(RecipeExactEvidence {
                manifest_name: self.manifest_name.clone(),
                manifest_digest: self.manifest_digest,
                project_revision: self.project_revision,
                plugin_states: exact_plugins,
                external_assets: exact_assets,
            })
        } else {
            Err(blockers)
        }
    }
}

/// Inputs assessed by the project-side Recipe/Eligibility seam.
pub struct RecipeEligibilityInput<'a> {
    /// Save receipt whose records provide capture outcomes.
    pub save: &'a PluginStateReceipt,
    /// Optional reload receipt for the same manifest. Absence is typed
    /// unknown evidence, not success.
    pub reload: Option<&'a PluginStateRestoreReceipt>,
    /// Number of live processors the save evidence must cover.
    pub expected_processors: u64,
    /// External asset references and their pin evidence.
    pub external_assets: Vec<PluginExternalAssetPinInput>,
}

/// Structural input failure. The seam returns these errors instead of
/// treating inconsistent or incomplete receipts as empty exact evidence.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RecipeEligibilityInputError {
    /// The receipt summary does not match the receipt records.
    InconsistentQualitySummary,
    /// The save receipt lacks the manifest name or digest needed to bind
    /// save and reload evidence to the same object.
    MissingSaveManifestIdentity,
    /// Save evidence does not cover the expected processor count.
    ProcessorCoverageMismatch {
        /// Live processors the evidence must cover.
        expected_processors: u64,
        /// Records present in the save receipt.
        save_records: u64,
    },
    /// One processor appears twice in the save receipt.
    DuplicateSaveProcessor {
        /// Duplicated processor.
        processor_id: ProcessorId,
    },
    /// Save and reload receipts do not name the same manifest object.
    SaveRestoreManifestMismatch {
        /// Save receipt manifest name.
        save_manifest: String,
        /// Reload receipt manifest name.
        restore_manifest: String,
        /// Save receipt manifest digest.
        save_digest: ContentDigest,
        /// Reload receipt manifest digest.
        restore_digest: ContentDigest,
    },
    /// One processor appears twice in the reload receipt.
    DuplicateRestoreProcessor {
        /// Duplicated processor.
        processor_id: ProcessorId,
    },
    /// The reload receipt names a processor absent from the save receipt.
    RestoreRecordWithoutSave {
        /// Unknown processor.
        processor_id: ProcessorId,
    },
    /// The same external asset reference was supplied more than once.
    DuplicateExternalAsset {
        /// Duplicated asset reference.
        reference: PluginExternalAssetRef,
    },
}

impl fmt::Display for RecipeEligibilityInputError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InconsistentQualitySummary => {
                f.write_str("plugin-state receipt quality summary does not match its records")
            }
            Self::MissingSaveManifestIdentity => {
                f.write_str("plugin-state save receipt lacks manifest identity")
            }
            Self::ProcessorCoverageMismatch {
                expected_processors,
                save_records,
            } => write!(
                f,
                "plugin-state save covers {save_records} records, expected {expected_processors}"
            ),
            Self::DuplicateSaveProcessor { processor_id } => {
                write!(f, "duplicate save receipt record for {processor_id}")
            }
            Self::SaveRestoreManifestMismatch {
                save_manifest,
                restore_manifest,
                ..
            } => write!(
                f,
                "save manifest {save_manifest} does not match reload manifest {restore_manifest}"
            ),
            Self::DuplicateRestoreProcessor { processor_id } => {
                write!(f, "duplicate reload receipt record for {processor_id}")
            }
            Self::RestoreRecordWithoutSave { processor_id } => {
                write!(
                    f,
                    "reload receipt record for {processor_id} has no save record"
                )
            }
            Self::DuplicateExternalAsset { reference } => {
                write!(f, "duplicate external asset reference {reference:?}")
            }
        }
    }
}

impl std::error::Error for RecipeEligibilityInputError {}

fn plugin_eligibility(
    outcome: &PluginStateOutcome,
    reload: Option<&PluginStateRestoreOutcome>,
) -> PluginStateRecipeEligibility {
    match outcome {
        PluginStateOutcome::Captured {
            quality,
            blob_digest,
            ..
        } if quality.exact_eligible() => {
            let evidence = PluginStateExactEvidence {
                blob_digest: *blob_digest,
                quality: *quality,
            };
            match reload {
                Some(PluginStateRestoreOutcome::Restored) => {
                    PluginStateRecipeEligibility::Exact { evidence }
                }
                Some(PluginStateRestoreOutcome::Unsupported) => {
                    PluginStateRecipeEligibility::Unsupported {
                        cause: PluginStateRecipeUnsupported::ReloadUnsupported,
                    }
                }
                Some(PluginStateRestoreOutcome::NotCaptured) => {
                    PluginStateRecipeEligibility::Unknown {
                        cause: PluginStateRecipeUnknown::ReloadNotCaptured,
                    }
                }
                Some(PluginStateRestoreOutcome::NeedsRebind { reason }) => {
                    PluginStateRecipeEligibility::Unknown {
                        cause: PluginStateRecipeUnknown::ReloadNeedsRebind { reason: *reason },
                    }
                }
                Some(PluginStateRestoreOutcome::Failed { kind }) => {
                    PluginStateRecipeEligibility::Unknown {
                        cause: PluginStateRecipeUnknown::ReloadFailed { kind: *kind },
                    }
                }
                Some(PluginStateRestoreOutcome::StoreFailed { operation, kind }) => {
                    PluginStateRecipeEligibility::Unknown {
                        cause: PluginStateRecipeUnknown::ReloadStoreFailed {
                            operation: *operation,
                            kind: *kind,
                        },
                    }
                }
                None => PluginStateRecipeEligibility::Unknown {
                    cause: PluginStateRecipeUnknown::ReloadMissing,
                },
            }
        }
        PluginStateOutcome::Captured {
            quality,
            blob_digest,
            ..
        } => PluginStateRecipeEligibility::Unknown {
            cause: PluginStateRecipeUnknown::CaptureNotExact {
                quality: *quality,
                blob_digest: *blob_digest,
            },
        },
        PluginStateOutcome::Unsupported => PluginStateRecipeEligibility::Unsupported {
            cause: PluginStateRecipeUnsupported::CaptureUnsupported,
        },
        PluginStateOutcome::Failed { kind } => PluginStateRecipeEligibility::Unknown {
            cause: PluginStateRecipeUnknown::CaptureFailed { kind: *kind },
        },
    }
}

fn external_asset_eligibility(pin: PluginExternalAssetPin) -> ExternalAssetRecipeEligibility {
    match pin {
        PluginExternalAssetPin::Pinned { digest } => {
            ExternalAssetRecipeEligibility::Exact { digest }
        }
        PluginExternalAssetPin::Unpinned => ExternalAssetRecipeEligibility::Unknown {
            cause: ExternalAssetRecipeUnknown::Unpinned,
        },
        PluginExternalAssetPin::Unresolvable => ExternalAssetRecipeEligibility::Unknown {
            cause: ExternalAssetRecipeUnknown::Unresolvable,
        },
        PluginExternalAssetPin::Unknown => ExternalAssetRecipeEligibility::Unknown {
            cause: ExternalAssetRecipeUnknown::PinUnknown,
        },
        PluginExternalAssetPin::Live => ExternalAssetRecipeEligibility::Unsupported {
            cause: ExternalAssetRecipeUnsupported::Live,
        },
    }
}

/// Assesses save/reload receipts and external asset pins as one typed
/// Recipe/Eligibility handoff.
///
/// # Errors
/// [`RecipeEligibilityInputError`] when the input is structurally
/// inconsistent: mismatched aggregate evidence, duplicate records,
/// incomplete processor coverage, save/reload manifest mismatch, or
/// duplicated external references. Missing reload evidence inside an
/// otherwise consistent input is not an error; it becomes typed
/// [`PluginStateRecipeUnknown::ReloadMissing`].
pub fn assess_recipe_eligibility(
    input: RecipeEligibilityInput<'_>,
) -> Result<RecipeEligibilityAssessment, RecipeEligibilityInputError> {
    let save = input.save;
    if PluginStateQualitySummary::of(&save.records) != save.summary {
        return Err(RecipeEligibilityInputError::InconsistentQualitySummary);
    }

    let mut save_processors = BTreeSet::new();
    for record in &save.records {
        if !save_processors.insert(record.processor_id) {
            return Err(RecipeEligibilityInputError::DuplicateSaveProcessor {
                processor_id: record.processor_id,
            });
        }
    }
    let save_records = save.records.len() as u64;
    if save_records != input.expected_processors {
        return Err(RecipeEligibilityInputError::ProcessorCoverageMismatch {
            expected_processors: input.expected_processors,
            save_records,
        });
    }

    let (Some(manifest_name), Some(manifest_digest)) =
        (save.manifest_name.clone(), save.manifest_digest)
    else {
        return Err(RecipeEligibilityInputError::MissingSaveManifestIdentity);
    };

    let mut restore_records = BTreeMap::new();
    if let Some(restore) = input.reload {
        if restore.manifest_name != manifest_name || restore.manifest_digest != manifest_digest {
            return Err(RecipeEligibilityInputError::SaveRestoreManifestMismatch {
                save_manifest: manifest_name,
                restore_manifest: restore.manifest_name.clone(),
                save_digest: manifest_digest,
                restore_digest: restore.manifest_digest,
            });
        }
        for record in &restore.records {
            if !save_processors.contains(&record.processor_id) {
                return Err(RecipeEligibilityInputError::RestoreRecordWithoutSave {
                    processor_id: record.processor_id,
                });
            }
            if restore_records
                .insert(record.processor_id, &record.outcome)
                .is_some()
            {
                return Err(RecipeEligibilityInputError::DuplicateRestoreProcessor {
                    processor_id: record.processor_id,
                });
            }
        }
    }

    let plugin_states = save
        .records
        .iter()
        .map(|record| {
            let reload = restore_records.get(&record.processor_id).copied();
            (
                record.processor_id,
                plugin_eligibility(&record.outcome, reload),
            )
        })
        .collect();

    let mut seen_assets = BTreeSet::new();
    let mut external_assets = Vec::with_capacity(input.external_assets.len());
    for asset in input.external_assets {
        if !seen_assets.insert(asset.reference.clone()) {
            return Err(RecipeEligibilityInputError::DuplicateExternalAsset {
                reference: asset.reference,
            });
        }
        external_assets.push(ExternalAssetEligibilityEntry {
            eligibility: external_asset_eligibility(asset.pin),
            reference: asset.reference,
        });
    }
    external_assets.sort_by(|left, right| left.reference.cmp(&right.reference));

    Ok(RecipeEligibilityAssessment {
        manifest_name,
        manifest_digest,
        project_revision: save.project_revision,
        plugin_states,
        external_assets,
    })
}
