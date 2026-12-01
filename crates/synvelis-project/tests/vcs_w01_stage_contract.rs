//! Provider-neutral stage request and receipt contract tests.

use synvelis_project::vcs::write::{
    StageApproval, StageHead, StageOutcome, StagePath, StagePathOutcome, StagePathResult,
    StagePlanIntent, StageReceipt, StageRecovery, StageViolation,
};
use synvelis_project::vcs::{ProjectRelativePath, ProjectScope, VcsObjectFormat};
use synvelis_project::{IndexGeneration, ProjectRevision};

fn intent() -> StagePlanIntent {
    StagePlanIntent {
        scope: ProjectScope::root(),
        paths: vec![StagePath {
            path: ProjectRelativePath::new("main.json").unwrap(),
            role: synvelis_project::vcs::write::StagePathRole::ProjectDocument,
        }],
        expected_index_generation: IndexGeneration("opaque:version-1".into()),
        expected_head: StageHead::Unborn,
        expected_project_revision: ProjectRevision(1),
        approval: StageApproval {
            ticket: "approval".into(),
        },
    }
}

fn validate(intent: &StagePlanIntent) -> Result<(), StageViolation> {
    intent.validate(ProjectRevision(1), VcsObjectFormat::Sha1)
}

#[test]
fn validates_expected_generation_and_head_in_distinct_namespaces() {
    let mut request = intent();
    assert_eq!(validate(&request), Ok(()));
    for invalid in ["", " index", "any token", "index\0", "index\u{85}"] {
        request.expected_index_generation = IndexGeneration(invalid.into());
        assert_eq!(
            validate(&request),
            Err(StageViolation::MalformedIndexGeneration)
        );
    }
    request.expected_index_generation = intent().expected_index_generation;
    for invalid in [
        String::new(),
        "0".repeat(39),
        "Z".repeat(40),
        "a".repeat(64),
    ] {
        request.expected_head = StageHead::Commit(invalid);
        assert_eq!(validate(&request), Err(StageViolation::MalformedHead));
    }
    assert_eq!(
        request.validate(ProjectRevision(1), VcsObjectFormat::Sha256),
        Ok(())
    );
    request.expected_head = StageHead::Commit("A".repeat(40));
    assert_eq!(validate(&request), Ok(()));
}

#[test]
fn approval_revision_and_explicit_unique_paths_are_required() {
    let mut request = intent();
    request.approval.ticket = " \t".into();
    assert_eq!(validate(&request), Err(StageViolation::Unapproved));
    request.approval = intent().approval;
    request.expected_project_revision = ProjectRevision(2);
    assert_eq!(
        validate(&request),
        Err(StageViolation::ProjectRevisionChanged)
    );
    request.expected_project_revision = ProjectRevision(1);
    request.paths.push(request.paths[0].clone());
    assert_eq!(validate(&request), Err(StageViolation::DuplicatePath));
    request.paths.clear();
    assert_eq!(validate(&request), Err(StageViolation::EmptySelection));
}

#[test]
fn validates_paths_even_when_deserialized_without_the_constructor() {
    for invalid in [
        "/abs",
        "C:/abs",
        "../escape",
        "a/../b",
        "a\\b",
        "a\nb",
        "a:stream",
    ] {
        let mut request = intent();
        request.paths[0].path = serde_json::from_value(serde_json::json!(invalid)).unwrap();
        assert_eq!(validate(&request), Err(StageViolation::UnsafePath));
    }
    let mut request = intent();
    request.scope = serde_json::from_value(serde_json::json!("../outside")).unwrap();
    assert_eq!(validate(&request), Err(StageViolation::UnsafePath));
}

#[test]
fn partial_write_and_recovery_are_distinct_in_the_receipt_contract() {
    let receipt = StageReceipt {
        outcome: StageOutcome::PartiallyStaged,
        paths: vec![
            StagePathResult {
                selection_index: 0,
                outcome: StagePathOutcome::Staged,
            },
            StagePathResult {
                selection_index: 1,
                outcome: StagePathOutcome::Failed(StageViolation::PermissionDenied),
            },
        ],
        violations: vec![],
        deferred_checks: vec![],
        before_index_generation: Some(IndexGeneration("before".into())),
        after_index_generation: Some(IndexGeneration("after-failure".into())),
        recovery: StageRecovery::Required,
    };
    assert_ne!(receipt.outcome, StageOutcome::Staged);
    assert_eq!(receipt.recovery, StageRecovery::Required);
    assert_ne!(
        receipt.before_index_generation,
        receipt.after_index_generation
    );
}

#[test]
fn intent_debug_keeps_untrusted_values_out_of_diagnostics() {
    let mut intent = intent();
    intent.approval.ticket = "secret-ticket".into();
    intent.scope = ProjectScope::new("secret-scope").unwrap();
    intent.paths[0].path = ProjectRelativePath::new("secret-path").unwrap();
    intent.expected_index_generation = IndexGeneration("secret-generation".into());
    let debug = format!("{intent:?} {:?}", intent.approval);
    assert!(debug.contains("selection_count: 1"));
    assert!(!debug.contains("secret-"));
}
