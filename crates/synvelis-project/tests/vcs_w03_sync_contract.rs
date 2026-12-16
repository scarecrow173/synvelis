//! Provider-neutral sync approval and redaction contract.

use synvelis_project::vcs::VcsObjectFormat;
use synvelis_project::vcs::write::{
    StageApproval, SyncOutcome, SyncPreview, SyncRelation, SyncRequest, SyncTracking,
};

fn request() -> SyncRequest {
    SyncRequest {
        remote: "fixture-remote".into(),
        branch: "refs/heads/sensitive-branch".into(),
        local_oid: "a".repeat(40),
    }
}

fn preview(relation: SyncRelation) -> SyncPreview {
    SyncPreview::new(
        request(),
        "b".repeat(40),
        relation,
        SyncTracking::Absent,
        "sensitive-endpoint-binding".into(),
    )
}

#[test]
fn rejects_urls_ref_expressions_and_non_fixed_oids() {
    let mut req = request();
    assert_eq!(req.validate(VcsObjectFormat::Sha1), Ok(()));
    req.remote = "https://user:secret@host/repo".into();
    assert_eq!(
        req.validate(VcsObjectFormat::Sha1),
        Err(SyncOutcome::InvalidRequest)
    );
    req.remote = "origin".into();
    req.branch = "refs/tags/v1".into();
    assert_eq!(
        req.validate(VcsObjectFormat::Sha1),
        Err(SyncOutcome::InvalidRequest)
    );
    req.branch = "refs/heads/main".into();
    req.local_oid = "HEAD".into();
    assert_eq!(
        req.validate(VcsObjectFormat::Sha1),
        Err(SyncOutcome::InvalidRequest)
    );
}

#[test]
fn approval_pins_the_preview_and_rejects_missing_consent_or_conflict() {
    let blank = StageApproval {
        ticket: " \t ".into(),
    };
    assert_eq!(
        preview(SyncRelation::Ahead).approve(&blank).unwrap_err(),
        SyncOutcome::Unapproved
    );
    let ticket = StageApproval {
        ticket: "sensitive-ticket".into(),
    };
    for relation in [SyncRelation::Behind, SyncRelation::Diverged] {
        assert_eq!(
            preview(relation).approve(&ticket).unwrap_err(),
            SyncOutcome::RejectedNonFastForward
        );
    }
    let snapshot = preview(SyncRelation::Ahead);
    let intent = snapshot.clone().approve(&ticket).unwrap();
    assert_eq!(intent.preview(), &snapshot);
    let debug = format!("{snapshot:?} {intent:?}");
    for secret in [
        "fixture-remote",
        "sensitive-branch",
        "sensitive-ticket",
        "sensitive-endpoint-binding",
    ] {
        assert!(!debug.contains(secret));
    }
    assert_eq!(intent.into_recheck().preview(), &snapshot);
}

#[test]
fn sync_requires_nonzero_full_ascii_provider_oid_but_allows_uppercase() {
    for format in [VcsObjectFormat::Sha1, VcsObjectFormat::Sha256] {
        let n = format.oid_len();
        let mut req = request();
        req.local_oid = "A".repeat(n);
        assert_eq!(req.validate(format), Ok(()));
        for bad in ["0".repeat(n), "é".repeat(n / 2), "a".repeat(n - 1)] {
            req.local_oid = bad;
            assert_eq!(req.validate(format), Err(SyncOutcome::InvalidRequest));
        }
    }
}
