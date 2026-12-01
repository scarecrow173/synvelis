//! Provider-neutral validation and redaction of local commit requests.

use synvelis_project::IndexGeneration;
use synvelis_project::vcs::VcsObjectFormat;
use synvelis_project::vcs::write::{
    CommitIdentity, CommitIntent, CommitOutcome, CommitReceipt, CommitViolation, StageApproval,
    StageHead,
};

fn intent() -> CommitIntent {
    let identity = CommitIdentity {
        name: "sensitive-identity".into(),
        email: "sensitive-email".into(),
        unix_seconds: 1_700_000_000,
        offset_minutes: 0,
    };
    CommitIntent {
        repository_id: "sensitive-repo".into(),
        branch: "refs/heads/sensitive-branch".into(),
        index_tree_oid: "a".repeat(40),
        expected_index_generation: IndexGeneration("sensitive-generation".into()),
        parent: StageHead::Unborn,
        expected_head: StageHead::Unborn,
        author: identity.clone(),
        committer: identity,
        message: "sensitive-message".into(),
        approval: StageApproval {
            ticket: "sensitive-ticket".into(),
        },
    }
}

#[test]
fn commit_validation_pins_parent_to_the_expected_head_and_checks_object_format() {
    let mut request = intent();
    assert_eq!(request.validate(VcsObjectFormat::Sha1), Ok(()));
    request.parent = StageHead::Commit("B".repeat(40));
    assert_eq!(
        request.validate(VcsObjectFormat::Sha1),
        Err(CommitViolation::InvalidParent)
    );
    request.expected_head = StageHead::Commit("b".repeat(40));
    assert_eq!(request.validate(VcsObjectFormat::Sha1), Ok(()));
    assert_eq!(
        request.validate(VcsObjectFormat::Sha256),
        Err(CommitViolation::InvalidIndex)
    );
    request.index_tree_oid = "a".repeat(64);
    assert_eq!(
        request.validate(VcsObjectFormat::Sha256),
        Err(CommitViolation::InvalidParent)
    );
}

#[test]
fn commit_validation_rejects_object_header_injection_and_unapproved_inputs() {
    let mut request = intent();
    request.approval.ticket.clear();
    assert_eq!(
        request.validate(VcsObjectFormat::Sha1),
        Err(CommitViolation::Unapproved)
    );
    request.approval = intent().approval;
    request.author.name.push_str("\nparent other");
    assert_eq!(
        request.validate(VcsObjectFormat::Sha1),
        Err(CommitViolation::InvalidIdentity)
    );
    request.author = intent().author;
    request.message.push('\0');
    assert_eq!(
        request.validate(VcsObjectFormat::Sha1),
        Err(CommitViolation::InvalidMessage)
    );
    request.message = intent().message;
    request.branch = "refs/tags/other".into();
    assert_eq!(
        request.validate(VcsObjectFormat::Sha1),
        Err(CommitViolation::InvalidBranch)
    );
}

#[test]
fn debug_and_unsupported_receipt_do_not_echo_request_inputs() {
    let request = intent();
    let receipt = CommitReceipt::unsupported();
    assert!(!format!("{request:?}{:?}{receipt:?}", request.author).contains("sensitive-"));
    assert_eq!(receipt.outcome, CommitOutcome::Unsupported);
    assert_eq!(receipt.commit_oid, None);
}
