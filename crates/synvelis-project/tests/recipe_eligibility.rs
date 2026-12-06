//! TIM-04/RCP-01 (issue #128): plugin-state save/reload receipts and
//! plugin external asset pins form a typed Recipe/Eligibility handoff.
//! The negative oracle is exactness-focused: degraded, unknown,
//! unsupported, or failed evidence never becomes Exact evidence.

use synvelis_project::plugin_state::{
    PluginStateExternalDependencyEvidence, PluginStateExternalDependencyNonExact,
    PluginStateRebindReason, PluginStateStoreOperation,
};
use synvelis_project::recipe_eligibility::{
    ExternalAssetRecipeEligibility, ExternalAssetRecipeUnknown, ExternalAssetRecipeUnsupported,
    PluginExternalAssetKind, PluginExternalAssetPin, PluginExternalAssetPinInput,
    PluginExternalAssetRef, PluginStateExactEvidence, PluginStateRecipeEligibility,
    PluginStateRecipeUnknown, PluginStateRecipeUnsupported, RecipeEligibilityInput,
    RecipeEligibilityInputError, assess_recipe_eligibility,
};
use synvelis_project::snapshot::ContentDigest;
use synvelis_project::{
    PluginStateFailureKind, PluginStateOutcome, PluginStateQualitySummary, PluginStateReceipt,
    PluginStateRecord, PluginStateRestoreOutcome, PluginStateRestoreReceipt,
    PluginStateRestoreRecord, ProcessorId, StateCaptureQuality, StateQualityPolicy,
};

fn digest(bytes: &[u8]) -> ContentDigest {
    ContentDigest::sha256(bytes)
}

fn captured_record(
    processor: ProcessorId,
    quality: StateCaptureQuality,
    blob: &[u8],
) -> PluginStateRecord {
    PluginStateRecord {
        processor_id: processor,
        binding: None,
        project_revision: 1,
        stored_at: "2026-12-05T00:00:00Z".into(),
        outcome: PluginStateOutcome::Captured {
            quality,
            blob_digest: digest(blob),
            blob_len: blob.len() as u64,
        },
        detail: None,
        external_dependencies: PluginStateExternalDependencyEvidence::SelfContained,
    }
}

fn outcome_record(processor: ProcessorId, outcome: PluginStateOutcome) -> PluginStateRecord {
    PluginStateRecord {
        processor_id: processor,
        binding: None,
        project_revision: 1,
        stored_at: "2026-12-05T00:00:00Z".into(),
        outcome,
        detail: None,
        external_dependencies: PluginStateExternalDependencyEvidence::SelfContained,
    }
}

fn save_receipt(records: Vec<PluginStateRecord>) -> PluginStateReceipt {
    PluginStateReceipt {
        manifest_name: Some("ps-manifest.json".into()),
        manifest_digest: Some(digest(b"manifest")),
        project_revision: 1,
        project_head: Some("snapshot-head".into()),
        policy: StateQualityPolicy::Standard,
        summary: PluginStateQualitySummary::of(&records),
        records,
        reconciled: false,
    }
}

fn restore_receipt(
    records: Vec<PluginStateRestoreRecord>,
    manifest_name: &str,
) -> PluginStateRestoreReceipt {
    PluginStateRestoreReceipt {
        manifest_name: manifest_name.into(),
        manifest_digest: digest(b"manifest"),
        records,
        missing_states: Vec::new(),
    }
}

fn restored_record(processor: ProcessorId) -> PluginStateRestoreRecord {
    PluginStateRestoreRecord {
        processor_id: processor,
        outcome: PluginStateRestoreOutcome::Restored,
        external_dependencies: PluginStateExternalDependencyEvidence::SelfContained,
    }
}

fn input<'a>(
    save: &'a PluginStateReceipt,
    reload: Option<&'a PluginStateRestoreReceipt>,
) -> RecipeEligibilityInput<'a> {
    RecipeEligibilityInput {
        save,
        reload,
        expected_processors: save.records.len() as u64,
    }
}

fn attach_assets(save: &mut PluginStateReceipt, assets: Vec<PluginExternalAssetPinInput>) {
    for asset in assets {
        let processor = asset.reference.processor;
        let record = save
            .records
            .iter_mut()
            .find(|record| record.processor_id == processor)
            .expect("asset fixture references a saved processor");
        match &mut record.external_dependencies {
            PluginStateExternalDependencyEvidence::Referenced { assets: existing } => {
                existing.push(asset);
            }
            evidence @ (PluginStateExternalDependencyEvidence::Unknown
            | PluginStateExternalDependencyEvidence::SelfContained) => {
                *evidence = PluginStateExternalDependencyEvidence::Referenced {
                    assets: vec![asset],
                };
            }
        }
    }
}

fn asset_input(
    processor: ProcessorId,
    kind: PluginExternalAssetKind,
    locator: &str,
    pin: PluginExternalAssetPin,
) -> PluginExternalAssetPinInput {
    PluginExternalAssetPinInput {
        reference: PluginExternalAssetRef {
            processor,
            kind,
            locator: locator.into(),
        },
        pin,
    }
}

#[test]
fn exact_capture_and_restore_with_pinned_assets_is_exact_eligible() {
    let coordinated = ProcessorId::new(1);
    let quiescent = ProcessorId::new(2);
    let mut save = save_receipt(vec![
        captured_record(
            coordinated,
            StateCaptureQuality::Coordinated,
            b"coordinated-state",
        ),
        captured_record(
            quiescent,
            StateCaptureQuality::Quiescent,
            b"quiescent-state",
        ),
    ]);
    let restore = restore_receipt(
        vec![restored_record(coordinated), restored_record(quiescent)],
        "ps-manifest.json",
    );
    let external_assets = vec![
        asset_input(
            coordinated,
            PluginExternalAssetKind::Preset,
            "factory/preset-a",
            PluginExternalAssetPin::Pinned {
                digest: digest(b"preset-a"),
            },
        ),
        asset_input(
            coordinated,
            PluginExternalAssetKind::ImpulseResponse,
            "ir/hall",
            PluginExternalAssetPin::Pinned {
                digest: digest(b"hall-ir"),
            },
        ),
        asset_input(
            quiescent,
            PluginExternalAssetKind::Sample,
            "samples/kit",
            PluginExternalAssetPin::Pinned {
                digest: digest(b"kit-sample"),
            },
        ),
    ];
    attach_assets(&mut save, external_assets);

    let assessment = assess_recipe_eligibility(input(&save, Some(&restore)))
        .expect("consistent exact input assesses");
    let exact = assessment
        .exact_evidence()
        .expect("exact captures, verified reloads and pinned assets produce exact evidence");

    assert_eq!(
        exact.plugin_states.get(&coordinated),
        Some(&PluginStateExactEvidence {
            blob_digest: digest(b"coordinated-state"),
            quality: StateCaptureQuality::Coordinated,
        })
    );
    assert_eq!(
        exact.plugin_states.get(&quiescent),
        Some(&PluginStateExactEvidence {
            blob_digest: digest(b"quiescent-state"),
            quality: StateCaptureQuality::Quiescent,
        })
    );
    assert_eq!(exact.external_assets.len(), 3);
    assert!(exact.external_assets.iter().any(|entry| {
        entry.reference.kind == PluginExternalAssetKind::Preset
            && entry.digest == digest(b"preset-a")
    }));
    assert!(exact.external_assets.iter().any(|entry| {
        entry.reference.kind == PluginExternalAssetKind::ImpulseResponse
            && entry.digest == digest(b"hall-ir")
    }));
    assert!(exact.external_assets.iter().any(|entry| {
        entry.reference.kind == PluginExternalAssetKind::Sample
            && entry.digest == digest(b"kit-sample")
    }));
}

#[test]
fn best_effort_capture_with_correct_digest_is_not_exact_eligible() {
    let processor = ProcessorId::new(10);
    let save = save_receipt(vec![captured_record(
        processor,
        StateCaptureQuality::BestEffort,
        b"best-effort-state",
    )]);
    let restore = restore_receipt(vec![restored_record(processor)], "ps-manifest.json");

    let assessment = assess_recipe_eligibility(input(&save, Some(&restore)))
        .expect("BestEffort input is valid evidence");
    let blockers = assessment
        .exact_evidence()
        .expect_err("BestEffort must not become exact even when its digest is correct");

    assert_eq!(blockers.len(), 1);
    assert!(matches!(
        assessment.plugin_states[&processor],
        PluginStateRecipeEligibility::Unknown {
            cause: PluginStateRecipeUnknown::CaptureNotExact {
                quality: StateCaptureQuality::BestEffort,
                blob_digest,
            },
        } if blob_digest == digest(b"best-effort-state")
    ));
    assert!(
        !assessment
            .plugin_states
            .values()
            .any(|eligibility| matches!(eligibility, PluginStateRecipeEligibility::Exact { .. }))
    );
}

#[test]
fn blobless_save_outcomes_never_produce_exact_evidence_or_fake_digest() {
    let mut outcomes = vec![PluginStateOutcome::Unsupported];
    outcomes.extend(
        [
            PluginStateFailureKind::CaptureFailed,
            PluginStateFailureKind::Timeout,
            PluginStateFailureKind::PermissionDenied,
            PluginStateFailureKind::Crashed,
            PluginStateFailureKind::Corrupt,
            PluginStateFailureKind::Unavailable,
            PluginStateFailureKind::Missing,
        ]
        .into_iter()
        .map(|kind| PluginStateOutcome::Failed { kind }),
    );

    for (index, outcome) in outcomes.into_iter().enumerate() {
        let processor = ProcessorId::new(index as u128 + 1);
        let expected_kind = match outcome {
            PluginStateOutcome::Failed { kind } => Some(kind),
            PluginStateOutcome::Unsupported => None,
            PluginStateOutcome::Captured { .. } => unreachable!(),
        };
        let save = save_receipt(vec![outcome_record(processor, outcome)]);
        let assessment = assess_recipe_eligibility(input(&save, None))
            .expect("blob-less outcomes are valid receipt evidence");
        let blockers = assessment
            .exact_evidence()
            .expect_err("blob-less outcome must not produce exact evidence");
        assert_eq!(blockers.len(), 1);

        match expected_kind {
            None => assert!(matches!(
                assessment.plugin_states[&processor],
                PluginStateRecipeEligibility::Unsupported {
                    cause: PluginStateRecipeUnsupported::CaptureUnsupported,
                }
            )),
            Some(kind) => assert!(matches!(
                assessment.plugin_states[&processor],
                PluginStateRecipeEligibility::Unknown {
                    cause: PluginStateRecipeUnknown::CaptureFailed { kind: actual },
                } if actual == kind
            )),
        }
        assert!(
            !assessment
                .plugin_states
                .values()
                .any(|eligibility| matches!(
                    eligibility,
                    PluginStateRecipeEligibility::Exact { .. }
                )),
            "blob-less outcome must not use empty, zero, or fake digest evidence"
        );
        let serialized = serde_json::to_string(&assessment.plugin_states[&processor])
            .expect("eligibility serializes");
        assert!(!serialized.contains("blob_digest"));
        assert!(!serialized.contains("\"digest\""));
    }
}

#[test]
fn missing_or_failed_reload_blocks_exact_even_when_capture_quality_is_exact() {
    let processor = ProcessorId::new(20);
    let make_save = || {
        save_receipt(vec![captured_record(
            processor,
            StateCaptureQuality::Coordinated,
            b"exact-state",
        )])
    };

    let save = make_save();
    let assessment = assess_recipe_eligibility(input(&save, None))
        .expect("missing reload evidence is typed input");
    assert!(matches!(
        assessment.plugin_states[&processor],
        PluginStateRecipeEligibility::Unknown {
            cause: PluginStateRecipeUnknown::ReloadMissing,
        }
    ));
    assessment
        .exact_evidence()
        .expect_err("missing reload evidence is not exact");

    let cases = [
        (
            PluginStateRestoreOutcome::NotCaptured,
            PluginStateRecipeUnknown::ReloadNotCaptured,
        ),
        (
            PluginStateRestoreOutcome::NeedsRebind {
                reason: PluginStateRebindReason::DescriptorMismatch,
            },
            PluginStateRecipeUnknown::ReloadNeedsRebind {
                reason: PluginStateRebindReason::DescriptorMismatch,
            },
        ),
        (
            PluginStateRestoreOutcome::Failed {
                kind: PluginStateFailureKind::Timeout,
            },
            PluginStateRecipeUnknown::ReloadFailed {
                kind: PluginStateFailureKind::Timeout,
            },
        ),
        (
            PluginStateRestoreOutcome::StoreFailed {
                operation: PluginStateStoreOperation::BlobRead,
                kind: PluginStateFailureKind::PermissionDenied,
            },
            PluginStateRecipeUnknown::ReloadStoreFailed {
                operation: PluginStateStoreOperation::BlobRead,
                kind: PluginStateFailureKind::PermissionDenied,
            },
        ),
    ];

    for (outcome, expected) in cases {
        let save = make_save();
        let restore = restore_receipt(
            vec![PluginStateRestoreRecord {
                processor_id: processor,
                outcome,
                external_dependencies: PluginStateExternalDependencyEvidence::SelfContained,
            }],
            "ps-manifest.json",
        );
        let assessment = assess_recipe_eligibility(input(&save, Some(&restore)))
            .expect("restore outcome is valid typed evidence");
        assert!(matches!(
            assessment.plugin_states[&processor],
            PluginStateRecipeEligibility::Unknown { ref cause } if *cause == expected
        ));
        assessment
            .exact_evidence()
            .expect_err("failed reload evidence is not exact");
    }

    let save = make_save();
    let restore = restore_receipt(
        vec![PluginStateRestoreRecord {
            processor_id: processor,
            outcome: PluginStateRestoreOutcome::Unsupported,
            external_dependencies: PluginStateExternalDependencyEvidence::SelfContained,
        }],
        "ps-manifest.json",
    );
    let assessment = assess_recipe_eligibility(input(&save, Some(&restore)))
        .expect("reload unsupported is typed evidence");
    assert!(matches!(
        assessment.plugin_states[&processor],
        PluginStateRecipeEligibility::Unsupported {
            cause: PluginStateRecipeUnsupported::ReloadUnsupported,
        }
    ));
    assessment
        .exact_evidence()
        .expect_err("unsupported reload evidence is not exact");
}

#[test]
fn external_asset_unknown_unpinned_live_and_unresolvable_are_not_exact() {
    let processor = ProcessorId::new(30);
    let make_save = || {
        save_receipt(vec![captured_record(
            processor,
            StateCaptureQuality::Quiescent,
            b"exact-state",
        )])
    };
    let pins = [
        PluginExternalAssetPin::Unknown,
        PluginExternalAssetPin::Unpinned,
        PluginExternalAssetPin::Live,
        PluginExternalAssetPin::Unresolvable,
    ];

    for pin in pins {
        let mut save = make_save();
        let restore = restore_receipt(vec![restored_record(processor)], "ps-manifest.json");
        let external_assets = vec![asset_input(
            processor,
            PluginExternalAssetKind::Preset,
            "factory/preset-a",
            pin,
        )];
        attach_assets(&mut save, external_assets);
        let assessment = assess_recipe_eligibility(input(&save, Some(&restore)))
            .expect("external pin status is valid typed evidence");
        let blockers = assessment
            .exact_evidence()
            .expect_err("non-pinned external asset must not become exact evidence");
        assert_eq!(blockers.len(), 2);
        let expected_dependency_reason = match pin {
            PluginExternalAssetPin::Unknown => {
                PluginStateExternalDependencyNonExact::AssetPinUnknown
            }
            PluginExternalAssetPin::Unpinned => {
                PluginStateExternalDependencyNonExact::AssetUnpinned
            }
            PluginExternalAssetPin::Live => PluginStateExternalDependencyNonExact::AssetLive,
            PluginExternalAssetPin::Unresolvable => {
                PluginStateExternalDependencyNonExact::AssetUnresolvable
            }
            PluginExternalAssetPin::Pinned { .. } => unreachable!(),
        };
        assert!(matches!(
            assessment.plugin_states[&processor],
            PluginStateRecipeEligibility::Unknown {
                cause: PluginStateRecipeUnknown::ExternalDependencyNotExact { reason },
            } if reason == expected_dependency_reason
        ));

        let entry = &assessment.external_assets[0];
        match pin {
            PluginExternalAssetPin::Unknown => assert!(matches!(
                entry.eligibility,
                ExternalAssetRecipeEligibility::Unknown {
                    cause: ExternalAssetRecipeUnknown::PinUnknown,
                }
            )),
            PluginExternalAssetPin::Unpinned => assert!(matches!(
                entry.eligibility,
                ExternalAssetRecipeEligibility::Unknown {
                    cause: ExternalAssetRecipeUnknown::Unpinned,
                }
            )),
            PluginExternalAssetPin::Unresolvable => assert!(matches!(
                entry.eligibility,
                ExternalAssetRecipeEligibility::Unknown {
                    cause: ExternalAssetRecipeUnknown::Unresolvable,
                }
            )),
            PluginExternalAssetPin::Live => assert!(matches!(
                entry.eligibility,
                ExternalAssetRecipeEligibility::Unsupported {
                    cause: ExternalAssetRecipeUnsupported::Live,
                }
            )),
            PluginExternalAssetPin::Pinned { .. } => unreachable!(),
        }
    }
}

#[test]
fn structurally_inconsistent_receipt_input_fails_closed() {
    let processor = ProcessorId::new(40);
    let mut save = save_receipt(vec![captured_record(
        processor,
        StateCaptureQuality::Coordinated,
        b"exact-state",
    )]);

    let mut wrong_coverage = input(&save, None);
    wrong_coverage.expected_processors = 2;
    assert!(matches!(
        assess_recipe_eligibility(wrong_coverage),
        Err(RecipeEligibilityInputError::ProcessorCoverageMismatch {
            expected_processors: 2,
            save_records: 1,
        })
    ));

    let mut inconsistent = save_receipt(vec![captured_record(
        processor,
        StateCaptureQuality::Coordinated,
        b"exact-state",
    )]);
    inconsistent.summary.exact = 0;
    assert!(matches!(
        assess_recipe_eligibility(input(&inconsistent, None)),
        Err(RecipeEligibilityInputError::InconsistentQualitySummary)
    ));

    let mut missing_identity = save_receipt(vec![captured_record(
        processor,
        StateCaptureQuality::Coordinated,
        b"exact-state",
    )]);
    missing_identity.manifest_name = None;
    assert!(matches!(
        assess_recipe_eligibility(input(&missing_identity, None)),
        Err(RecipeEligibilityInputError::MissingSaveManifestIdentity)
    ));

    let restore = restore_receipt(vec![restored_record(processor)], "other-manifest.json");
    assert!(matches!(
        assess_recipe_eligibility(input(&save, Some(&restore))),
        Err(RecipeEligibilityInputError::SaveRestoreManifestMismatch { .. })
    ));

    let duplicate_save = save_receipt(vec![
        captured_record(processor, StateCaptureQuality::Coordinated, b"one"),
        captured_record(processor, StateCaptureQuality::Quiescent, b"two"),
    ]);
    assert!(matches!(
        assess_recipe_eligibility(input(&duplicate_save, None)),
        Err(RecipeEligibilityInputError::DuplicateSaveProcessor { processor_id }) if processor_id == processor
    ));

    let duplicate_restore = restore_receipt(
        vec![restored_record(processor), restored_record(processor)],
        "ps-manifest.json",
    );
    assert!(matches!(
        assess_recipe_eligibility(input(&save, Some(&duplicate_restore))),
        Err(RecipeEligibilityInputError::DuplicateRestoreProcessor { processor_id }) if processor_id == processor
    ));

    let extra_restore = restore_receipt(
        vec![
            restored_record(processor),
            restored_record(ProcessorId::new(41)),
        ],
        "ps-manifest.json",
    );
    assert!(matches!(
        assess_recipe_eligibility(input(&save, Some(&extra_restore))),
        Err(RecipeEligibilityInputError::RestoreRecordWithoutSave { processor_id }) if processor_id == ProcessorId::new(41)
    ));

    let duplicate_assets = vec![
        asset_input(
            processor,
            PluginExternalAssetKind::Preset,
            "factory/preset-a",
            PluginExternalAssetPin::Unknown,
        ),
        asset_input(
            processor,
            PluginExternalAssetKind::Preset,
            "factory/preset-a",
            PluginExternalAssetPin::Unpinned,
        ),
    ];
    attach_assets(&mut save, duplicate_assets);
    assert!(matches!(
        assess_recipe_eligibility(input(&save, None)),
        Err(RecipeEligibilityInputError::DuplicateExternalAsset { .. })
    ));
}
