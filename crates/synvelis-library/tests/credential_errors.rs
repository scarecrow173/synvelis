//! Typed credential failure plumbing: `CredentialMissing` and
//! `CredentialStoreUnavailable` are distinct machine-readable kinds
//! with their own default retry advice and `std::io` conversion, and
//! the typed error survives the io conversion as the source.
//!
//! Behavior contract, not implementation: a reader downstream of the
//! provider boundary must be able to tell "no credential on file"
//! (re-authentication can fix it) apart from "the store itself cannot
//! be used" (retry or platform support decides), without parsing
//! human detail strings.

use synvelis_library::{ProviderError, ProviderErrorKind, RetryAdvice};

/// Sentinel details — no real secrets, hosts, or store names.
const MISSING_DETAIL: &str = "no entry for sentinel-credential-key";
const STORE_DETAIL: &str = "sentinel-store backend unavailable";

#[test]
fn credential_kinds_are_distinct_failure_classes() {
    let missing = ProviderError::new(ProviderErrorKind::CredentialMissing, MISSING_DETAIL);
    let store = ProviderError::new(ProviderErrorKind::CredentialStoreUnavailable, STORE_DETAIL);

    // The kinds discriminate: a missing entry is not a store failure,
    // and neither collapses into the catch-all or the revoked/expired
    // class.
    assert_ne!(missing.kind(), store.kind());
    assert_ne!(missing.kind(), ProviderErrorKind::AuthExpired);
    assert_ne!(store.kind(), ProviderErrorKind::AuthExpired);
    assert_ne!(missing.kind(), ProviderErrorKind::Internal);
    assert_ne!(store.kind(), ProviderErrorKind::Internal);
}

#[test]
fn credential_missing_defaults_to_reauth_advice() {
    let err = ProviderError::new(ProviderErrorKind::CredentialMissing, MISSING_DETAIL);
    // A missing entry can be supplied by re-authenticating — same
    // recovery shape as an expired/revoked credential.
    assert_eq!(err.retry(), RetryAdvice::AfterAuth);
}

#[test]
fn credential_store_unavailable_defaults_to_retryable() {
    let err = ProviderError::new(ProviderErrorKind::CredentialStoreUnavailable, STORE_DETAIL);
    // The lookup never completed — a transient store outage may clear,
    // so retrying may succeed without re-authenticating.
    assert_eq!(err.retry(), RetryAdvice::After(None));
}

#[test]
fn credential_missing_converts_to_io_permission_denied_with_typed_source() {
    let err = ProviderError::new(ProviderErrorKind::CredentialMissing, MISSING_DETAIL);
    let io: std::io::Error = err.into();
    assert_eq!(io.kind(), std::io::ErrorKind::PermissionDenied);
    // The typed error survives as the source — readers can downcast
    // and recover the exact kind without parsing strings.
    let typed = io
        .get_ref()
        .and_then(|inner| inner.downcast_ref::<ProviderError>())
        .expect("typed provider error must be the io error source");
    assert_eq!(typed.kind(), ProviderErrorKind::CredentialMissing);
    assert_eq!(typed.detail(), MISSING_DETAIL);
}

#[test]
fn credential_store_unavailable_converts_to_io_unsupported_with_typed_source() {
    let err = ProviderError::new(ProviderErrorKind::CredentialStoreUnavailable, STORE_DETAIL);
    let io: std::io::Error = err.into();
    assert_eq!(io.kind(), std::io::ErrorKind::Unsupported);
    let typed = io
        .get_ref()
        .and_then(|inner| inner.downcast_ref::<ProviderError>())
        .expect("typed provider error must be the io error source");
    assert_eq!(typed.kind(), ProviderErrorKind::CredentialStoreUnavailable);
    assert_eq!(typed.detail(), STORE_DETAIL);
}

#[test]
fn store_unavailable_retry_override_to_never_stays_possible() {
    // A platform with no credential-store backend at all fails
    // deterministically: the provider must be able to override the
    // default retryable advice to `Never` for that construction.
    let err = ProviderError::new(
        ProviderErrorKind::CredentialStoreUnavailable,
        "sentinel-store unsupported on this platform",
    )
    .with_retry(RetryAdvice::Never);
    assert_eq!(err.kind(), ProviderErrorKind::CredentialStoreUnavailable);
    assert_eq!(err.retry(), RetryAdvice::Never);
}
