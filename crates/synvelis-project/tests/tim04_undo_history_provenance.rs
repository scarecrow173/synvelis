//! TIM-04 undo/history provenance: typed content revision, saved head,
//! canonical digest, and fail-closed manifest correlation oracles.

use std::num::NonZeroU64;
use synvelis_project::controller::history_provenance::{
    CanonicalContentDigestEvidence, ManifestAmbiguityEvidence, ManifestCandidate,
    ManifestCorrelation, ManifestScanEvidence, ManifestUnknownEvidence, NotCapturedEvidence,
    PluginStateProvenanceAnnotation, PluginStateSaveEvidence, ProvenanceAnnotationOutcome,
    SavedContentState, canonical_project_content_digest, correlate_manifest,
};

use synvelis_project::plugin_state::{
    PLUGIN_STATE_SCHEMA_VERSION, PluginStateManifest, PluginStateOrderingKey,
    plugin_state_manifest_name,
};
use synvelis_project::*;

fn controller() -> ProjectController {
    ProjectController::new(
        Project::new(ProjectId::new(0), "p"),
        Box::new(CounterIdGenerator::new(1)),
    )
}

fn cmd(c: &ProjectController, op: ProjectOp) -> Command<ProjectOp> {
    Command {
        expected_revision: c.live_revision(),
        op,
    }
}

fn manifest_bytes_with_ordering(
    project_id: ProjectId,
    revision: u64,
    head: Option<&str>,
    schema_version: u32,
    ordering_key: Option<PluginStateOrderingKey>,
) -> Vec<u8> {
    serde_json::to_vec(&PluginStateManifest {
        schema_version,
        project_id,
        project_revision: revision,
        project_head: head.map(str::to_owned),
        ordering_key,
        entries: Vec::new(),
    })
    .unwrap()
}

fn manifest_bytes(
    project_id: ProjectId,
    revision: u64,
    head: Option<&str>,
    schema_version: u32,
) -> Vec<u8> {
    manifest_bytes_with_ordering(project_id, revision, head, schema_version, None)
}

fn candidate_with_ordering(
    project_id: ProjectId,
    revision: u64,
    head: Option<&str>,
    schema_version: u32,
    ordering_key: Option<PluginStateOrderingKey>,
) -> ManifestCandidate {
    let bytes =
        manifest_bytes_with_ordering(project_id, revision, head, schema_version, ordering_key);
    ManifestCandidate {
        name: plugin_state_manifest_name(&bytes),
        bytes,
    }
}

fn candidate(
    project_id: ProjectId,
    revision: u64,
    head: Option<&str>,
    schema_version: u32,
) -> ManifestCandidate {
    candidate_with_ordering(project_id, revision, head, schema_version, None)
}

fn ordered_candidate(
    project_id: ProjectId,
    revision: u64,
    head: Option<&str>,
    sequence: u64,
) -> ManifestCandidate {
    candidate_with_ordering(
        project_id,
        revision,
        head,
        PLUGIN_STATE_SCHEMA_VERSION,
        Some(PluginStateOrderingKey::new(
            NonZeroU64::new(sequence).unwrap(),
        )),
    )
}

fn saved(revision: u64, head: &str) -> SavedContentState {
    SavedContentState {
        revision: ProjectRevision(revision),
        head: head.into(),
    }
}

fn scan(candidates: Vec<ManifestCandidate>) -> ManifestScanEvidence {
    ManifestScanEvidence::Complete { candidates }
}

fn published_receipt(candidate: &ManifestCandidate) -> PluginStateSaveEvidence {
    PluginStateSaveEvidence::Published {
        manifest_name: Some(candidate.name.clone()),
        manifest_digest: Some(ContentDigest::sha256(&candidate.bytes)),
    }
}

#[test]
fn history_entries_carry_revision_digest_and_survive_undo_redo() {
    let mut c = controller();
    assert!(matches!(
        c.live_content_provenance().manifest_correlation(),
        ManifestCorrelation::Unsaved
    ));
    assert_eq!(
        c.live_content_provenance().content_revision(),
        ProjectRevision(0)
    );

    c.apply(cmd(&c, ProjectOp::AddTrack { name: "a".into() }))
        .unwrap();
    c.apply(cmd(&c, ProjectOp::AddTrack { name: "b".into() }))
        .unwrap();
    assert_eq!(
        c.live_content_provenance().content_revision(),
        ProjectRevision(2)
    );
    assert!(matches!(
        c.live_content_provenance().manifest_correlation(),
        ManifestCorrelation::Unsaved
    ));
    let history: Vec<_> = c.history_content_provenance().collect();
    assert_eq!(history.len(), 2);
    assert_eq!(history[0].content_revision(), ProjectRevision(0));
    assert_eq!(history[1].content_revision(), ProjectRevision(1));
    assert!(matches!(
        history[0].canonical_digest(),
        CanonicalContentDigestEvidence::Digest(_)
    ));
    let track_counts: Vec<_> = c
        .history_states()
        .map(|project| project.tracks.len())
        .collect();
    assert_eq!(
        track_counts,
        vec![0, 1],
        "history_states remains Project items in undo oldest-first order"
    );

    assert!(c.undo().unwrap());
    assert_eq!(c.live_revision(), ProjectRevision(3));
    assert_eq!(
        c.live_content_provenance().content_revision(),
        ProjectRevision(1),
        "undo must not rewrite content revision to the undo event revision"
    );
    assert_eq!(c.live().tracks.len(), 1);
    let track_counts: Vec<_> = c
        .history_states()
        .map(|project| project.tracks.len())
        .collect();
    assert_eq!(
        track_counts,
        vec![0, 2],
        "redo states follow undo states in the existing iterator contract"
    );
    assert!(c.redo().unwrap());
    assert_eq!(c.live_revision(), ProjectRevision(4));
    assert_eq!(
        c.live_content_provenance().content_revision(),
        ProjectRevision(2)
    );

    assert!(c.undo().unwrap());
    c.apply(cmd(
        &c,
        ProjectOp::SetProjectName {
            name: "renamed".into(),
        },
    ))
    .unwrap();
    assert!(!c.redo().unwrap(), "apply must clear redo");
    while c.undo().unwrap() {}
    assert!(!c.undo().unwrap(), "empty undo remains Ok(false)");
    assert!(matches!(
        c.live_content_provenance().manifest_correlation(),
        ManifestCorrelation::Unsaved
    ));
}

#[test]
fn save_annotation_selects_unique_manifest_and_undo_carries_it() {
    let mut c = controller();
    c.apply(cmd(&c, ProjectOp::AddTrack { name: "a".into() }))
        .unwrap();
    let mut store = InMemoryStore::new();
    let saved_state = c.save(&mut store).unwrap();
    assert!(matches!(
        c.live_content_provenance().manifest_correlation(),
        ManifestCorrelation::Unknown {
            evidence: ManifestUnknownEvidence::CorrelationEvidenceMissing
        }
    ));

    let candidate = candidate(
        c.live().project_id,
        saved_state.revision.0,
        Some(&saved_state.head),
        PLUGIN_STATE_SCHEMA_VERSION,
    );
    let digest = ContentDigest::sha256(&candidate.bytes);
    let annotation = PluginStateProvenanceAnnotation {
        project_revision: saved_state.revision,
        project_head: saved_state.head.clone(),
        outcome: PluginStateSaveEvidence::Published {
            manifest_name: Some(candidate.name.clone()),
            manifest_digest: Some(digest),
        },
        scan: scan(vec![candidate.clone()]),
    };
    assert_eq!(
        c.annotate_plugin_state_provenance(&annotation),
        ProvenanceAnnotationOutcome::Applied
    );
    assert!(matches!(
        c.live_content_provenance().manifest_correlation(),
        ManifestCorrelation::Selected {
            manifest_name,
            manifest_digest
        } if manifest_name == &candidate.name && *manifest_digest == digest
    ));

    c.apply(cmd(&c, ProjectOp::AddTrack { name: "b".into() }))
        .unwrap();
    assert!(c.undo().unwrap());
    assert_eq!(c.live_revision(), ProjectRevision(3));
    assert_eq!(
        c.live_content_provenance().content_revision(),
        ProjectRevision(1)
    );
    assert_eq!(
        c.live_content_provenance().saved_state().unwrap().head,
        saved_state.head
    );
    assert!(matches!(
        c.live_content_provenance().manifest_correlation(),
        ManifestCorrelation::Selected { .. }
    ));

    let stale = PluginStateProvenanceAnnotation {
        project_revision: ProjectRevision(99),
        project_head: "snapshot-other.psnap".into(),
        outcome: PluginStateSaveEvidence::NotCaptured,
        scan: ManifestScanEvidence::NotRequired,
    };
    assert_eq!(
        c.annotate_plugin_state_provenance(&stale),
        ProvenanceAnnotationOutcome::StaleTarget
    );
}

#[test]
fn correlation_is_unique_only_and_fail_closed() {
    let project = ProjectId::new(0);
    let saved_state = saved(7, "snapshot-r7.psnap");
    let valid = candidate(
        project,
        7,
        Some("snapshot-r7.psnap"),
        PLUGIN_STATE_SCHEMA_VERSION,
    );
    let result = correlate_manifest(
        project,
        &saved_state,
        &published_receipt(&valid),
        &scan(vec![valid.clone()]),
    );
    assert!(matches!(result, ManifestCorrelation::Selected { .. }));

    let foreign = candidate(
        ProjectId::new(9),
        7,
        Some("snapshot-r7.psnap"),
        PLUGIN_STATE_SCHEMA_VERSION,
    );
    let wrong_revision = candidate(
        project,
        8,
        Some("snapshot-r7.psnap"),
        PLUGIN_STATE_SCHEMA_VERSION,
    );
    let wrong_head = candidate(
        project,
        7,
        Some("snapshot-r8.psnap"),
        PLUGIN_STATE_SCHEMA_VERSION,
    );
    let result = correlate_manifest(
        project,
        &saved_state,
        &published_receipt(&valid),
        &scan(vec![foreign, wrong_revision, wrong_head, valid]),
    );
    assert!(
        matches!(result, ManifestCorrelation::Selected { .. }),
        "foreign/wrong revision/wrong head candidates are irrelevant"
    );

    let mut second_bytes = manifest_bytes(
        project,
        7,
        Some("snapshot-r7.psnap"),
        PLUGIN_STATE_SCHEMA_VERSION,
    );
    second_bytes.pop();
    second_bytes.extend_from_slice(b" ");
    second_bytes.push(b'}');
    let second = ManifestCandidate {
        name: plugin_state_manifest_name(&second_bytes),
        bytes: second_bytes,
    };
    let result = correlate_manifest(
        project,
        &saved_state,
        &PluginStateSaveEvidence::CaptureOrPublishFailed,
        &scan(vec![
            candidate(
                project,
                7,
                Some("snapshot-r7.psnap"),
                PLUGIN_STATE_SCHEMA_VERSION,
            ),
            second,
        ]),
    );
    assert!(matches!(
        result,
        ManifestCorrelation::Ambiguous {
            evidence: ManifestAmbiguityEvidence::MultipleMatchingManifests { .. }
        }
    ));
}

#[test]
fn publish_receipt_must_match_unique_scan_readback() {
    let project = ProjectId::new(0);
    let saved_state = saved(7, "snapshot-r7.psnap");
    let receipt_candidate = candidate(
        project,
        7,
        Some("snapshot-r7.psnap"),
        PLUGIN_STATE_SCHEMA_VERSION,
    );
    for receipt in [
        PluginStateSaveEvidence::Published {
            manifest_name: None,
            manifest_digest: None,
        },
        PluginStateSaveEvidence::Published {
            manifest_name: Some("ps-not-the-scanned-manifest.json".into()),
            manifest_digest: Some(ContentDigest::sha256(&receipt_candidate.bytes)),
        },
        PluginStateSaveEvidence::Published {
            manifest_name: Some(receipt_candidate.name.clone()),
            manifest_digest: Some(ContentDigest::sha256(b"different bytes")),
        },
    ] {
        let inconsistent = correlate_manifest(
            project,
            &saved_state,
            &receipt,
            &scan(vec![receipt_candidate.clone()]),
        );
        assert!(
            matches!(
                inconsistent,
                ManifestCorrelation::Unknown {
                    evidence: ManifestUnknownEvidence::PublishEvidenceInconsistent { .. }
                }
            ),
            "a missing or mismatched publish receipt cannot prove selection: {receipt:?}"
        );
    }
}

#[test]
fn ordering_metadata_uses_canonical_parser_without_provenance_promotion() {
    let project = ProjectId::new(0);
    let saved_state = saved(7, "snapshot-r7.psnap");
    let ordered = ordered_candidate(project, 7, Some("snapshot-r7.psnap"), 1);
    let result = correlate_manifest(
        project,
        &saved_state,
        &published_receipt(&ordered),
        &scan(vec![ordered.clone()]),
    );
    assert!(
        matches!(result, ManifestCorrelation::Selected { .. }),
        "one valid ordered manifest remains selectable"
    );

    let newer = ordered_candidate(project, 7, Some("snapshot-r7.psnap"), 2);
    let result = correlate_manifest(
        project,
        &saved_state,
        &published_receipt(&newer),
        &scan(vec![ordered, newer]),
    );
    assert!(
        matches!(
            result,
            ManifestCorrelation::Ambiguous {
                evidence: ManifestAmbiguityEvidence::MultipleMatchingManifests { .. }
            }
        ),
        "undo/history provenance does not promote ordering keys into unique content correlation"
    );

    for ordering_key in [
        serde_json::Value::Null,
        serde_json::json!(0),
        serde_json::json!("1"),
    ] {
        let bytes = serde_json::to_vec(&serde_json::json!({
            "schema_version": PLUGIN_STATE_SCHEMA_VERSION,
            "project_id": project.to_tagged(),
            "project_revision": 7,
            "project_head": "snapshot-r7.psnap",
            "ordering_key": ordering_key,
            "entries": [],
        }))
        .unwrap();
        let malformed = ManifestCandidate {
            name: plugin_state_manifest_name(&bytes),
            bytes,
        };
        let result = correlate_manifest(
            project,
            &saved_state,
            &PluginStateSaveEvidence::NotCaptured,
            &scan(vec![malformed]),
        );
        assert!(
            matches!(
                result,
                ManifestCorrelation::Unknown {
                    evidence: ManifestUnknownEvidence::CandidateUnreadable { .. }
                }
            ),
            "malformed ordering metadata must use the canonical fail-closed parser: {result:?}"
        );
    }
}

#[test]
fn malformed_unsupported_missing_metadata_and_scan_failures_are_unknown() {
    let project = ProjectId::new(0);
    let saved_state = saved(7, "snapshot-r7.psnap");
    let outcome = PluginStateSaveEvidence::Published {
        manifest_name: None,
        manifest_digest: None,
    };

    for bad in [
        ManifestCandidate {
            name: "ps-0000000000000000000000000000000000000000000000000000000000000000.json".into(),
            bytes: manifest_bytes(project, 7, Some("snapshot-r7.psnap"), 1),
        },
        {
            let bytes = b"not json".to_vec();
            ManifestCandidate {
                name: plugin_state_manifest_name(&bytes),
                bytes,
            }
        },
        candidate(project, 7, Some("snapshot-r7.psnap"), 2),
        candidate(project, 7, None, PLUGIN_STATE_SCHEMA_VERSION),
    ] {
        let result = correlate_manifest(project, &saved_state, &outcome, &scan(vec![bad]));
        assert!(
            matches!(result, ManifestCorrelation::Unknown { .. }),
            "suspect candidate must fail closed: {result:?}"
        );
    }

    let result = correlate_manifest(
        project,
        &saved_state,
        &outcome,
        &ManifestScanEvidence::Failed {
            detail: "read failed".into(),
        },
    );
    assert!(matches!(
        result,
        ManifestCorrelation::Unknown {
            evidence: ManifestUnknownEvidence::ScanFailed { .. }
        }
    ));
    let result = correlate_manifest(
        project,
        &saved_state,
        &outcome,
        &ManifestScanEvidence::Missing,
    );
    assert!(matches!(
        result,
        ManifestCorrelation::Unknown {
            evidence: ManifestUnknownEvidence::ScanMissing
        }
    ));
}

#[test]
fn not_captured_and_failed_outcomes_are_distinct_negative_evidence() {
    let project = ProjectId::new(0);
    let saved_state = saved(7, "snapshot-r7.psnap");
    for (outcome, evidence) in [
        (
            PluginStateSaveEvidence::NotCaptured,
            NotCapturedEvidence::CaptureNotAttempted,
        ),
        (
            PluginStateSaveEvidence::QualityRejected,
            NotCapturedEvidence::QualityRejected,
        ),
        (
            PluginStateSaveEvidence::CaptureOrPublishFailed,
            NotCapturedEvidence::CaptureOrPublishFailed,
        ),
    ] {
        let result = correlate_manifest(project, &saved_state, &outcome, &scan(vec![]));
        assert!(matches!(
            result,
            ManifestCorrelation::NotCaptured { evidence: actual } if actual == evidence
        ));
    }

    let existing = candidate(
        project,
        7,
        Some("snapshot-r7.psnap"),
        PLUGIN_STATE_SCHEMA_VERSION,
    );
    let result = correlate_manifest(
        project,
        &saved_state,
        &PluginStateSaveEvidence::NotCaptured,
        &scan(vec![existing.clone()]),
    );
    assert!(
        matches!(result, ManifestCorrelation::Selected { .. }),
        "a pre-existing unique manifest is correlation evidence even when this save did not capture"
    );
    let result = correlate_manifest(
        project,
        &saved_state,
        &PluginStateSaveEvidence::CaptureOrPublishFailed,
        &scan(vec![existing]),
    );
    assert!(
        matches!(
            result,
            ManifestCorrelation::Unknown {
                evidence: ManifestUnknownEvidence::PublishEvidenceInconsistent { .. }
            }
        ),
        "a failure receipt must not be upgraded to selected when it conflicts with readback"
    );
}

#[test]
fn digest_is_deterministic_and_baselines_do_not_leak_save_provenance() {
    let mut c = controller();
    c.apply(cmd(&c, ProjectOp::AddTrack { name: "a".into() }))
        .unwrap();
    let original = canonical_project_content_digest(c.live());
    assert_eq!(original, canonical_project_content_digest(c.live()));

    let mut watermark_only = c.live().clone();
    watermark_only.id_watermark += 100;
    assert_eq!(original, canonical_project_content_digest(&watermark_only));

    let mut renamed = c.live().clone();
    renamed.name = "different".into();
    assert_ne!(original, canonical_project_content_digest(&renamed));

    let mut store = InMemoryStore::new();
    let saved_state = c.save(&mut store).unwrap();
    c.apply(cmd(&c, ProjectOp::AddTrack { name: "b".into() }))
        .unwrap();
    assert!(c.history_content_provenance().count() > 0);
    c.load(&store).unwrap();
    assert_eq!(
        c.live_content_provenance().saved_state().unwrap().head,
        saved_state.head
    );
    assert!(matches!(
        c.live_content_provenance().manifest_correlation(),
        ManifestCorrelation::Unknown {
            evidence: ManifestUnknownEvidence::CorrelationEvidenceMissing
        }
    ));
    assert_eq!(
        c.history_content_provenance().count(),
        0,
        "load must not leak pre-load undo provenance"
    );

    let dry = ProjectController::new_at_revision(
        c.live().clone(),
        c.live_revision(),
        Box::new(CounterIdGenerator::new(c.live().id_watermark)),
    );
    assert!(dry.live_content_provenance().saved_state().is_none());
    assert!(matches!(
        dry.live_content_provenance().manifest_correlation(),
        ManifestCorrelation::Unknown {
            evidence: ManifestUnknownEvidence::CorrelationEvidenceMissing
        }
    ));
}
