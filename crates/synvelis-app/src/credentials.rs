//! Production credential resolution for remote asset/VCS providers.
//!
//! The resolver is deliberately narrow: it reads an already-provisioned
//! credential key from the OS credential store at provider-use time,
//! strips Synvelis' app-owned state/expiry envelope, and returns only
//! the remaining opaque `Authorization` header value in
//! [`OpaqueCredential::context`]. It does not cache secrets, interpret
//! authentication schemes, refresh tokens, or persist anything into the
//! project.

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use sha2::{Digest, Sha256};
use synvelis_library::{
    CredentialKey, CredentialResolver, OpaqueCredential, ProviderError, ProviderErrorKind,
    RetryAdvice,
};

/// OS credential-store service namespace shared by production
/// provisioning and resolution. The per-entry user name is the digest
/// produced by [`credential_store_user`].
pub const CREDENTIAL_STORE_SERVICE: &str = "synvelis/asset-credentials";

/// Versioned prefix of the app-owned credential envelope.
///
/// Stored payloads starting with this prefix are decoded strictly as
/// the v1 envelope. Payloads without the prefix are externally
/// provisioned raw active credentials.
pub const CREDENTIAL_ENVELOPE_PREFIX: &str = "synvelis-credential/v1";

/// Failure classes reported by a credential-store backend.
///
/// Backends intentionally return only the class, not the platform
/// error text: OS/keyring diagnostics may contain account- or
/// entry-specific detail that does not belong in provider errors,
/// journals, or logs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CredentialStoreFailure {
    /// The store exists but could not be read (locked, unreachable,
    /// or otherwise failing).
    Unavailable,
    /// This platform has no supported credential-store backend.
    Unsupported,
}

/// Read-only boundary between the resolver and a credential-store
/// backend. Tests inject an in-memory implementation; production uses
/// the OS store backend selected by [`AssetCredentialResolver::system`].
pub trait CredentialStore: Send + Sync {
    /// Reads the stored payload for `key`. `Ok(None)` means the store
    /// was read successfully and has no entry for the key.
    ///
    /// # Errors
    /// [`CredentialStoreFailure`] when the store cannot be read or is
    /// unsupported on this platform.
    fn read_credential(
        &self,
        key: &CredentialKey,
    ) -> Result<Option<String>, CredentialStoreFailure>;
}

/// Lifecycle state carried by Synvelis' versioned credential envelope.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CredentialEntryState {
    /// The credential is usable unless its optional expiry has passed.
    Active,
    /// The credential was explicitly revoked. Revocation is distinct
    /// from a missing entry and from store failure.
    Revoked,
}

impl CredentialEntryState {
    fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Revoked => "revoked",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        match text {
            "active" => Some(Self::Active),
            "revoked" => Some(Self::Revoked),
            _ => None,
        }
    }
}

/// Encodes the app-owned credential envelope stored as one OS-store
/// payload.
///
/// `expires_at` is a Unix timestamp in seconds. The `context` must be
/// the complete opaque `Authorization` header value, ASCII printable
/// text or spaces with no line breaks; it is not parsed beyond that
/// transport-safety validation.
///
/// # Errors
/// [`ProviderErrorKind::InvalidRequest`] when `context` cannot be used
/// as one HTTP header value.
pub fn encode_credential_envelope(
    state: CredentialEntryState,
    expires_at: Option<u64>,
    context: &str,
) -> Result<String, ProviderError> {
    if !valid_authorization_context(context) {
        return Err(ProviderError::new(
            ProviderErrorKind::InvalidRequest,
            "credential context is not a single-line ASCII Authorization header value",
        ));
    }
    let expiry = expires_at.map_or_else(|| "none".to_string(), |at| at.to_string());
    Ok(format!(
        "{CREDENTIAL_ENVELOPE_PREFIX}\nstate={}\nexpires-at={expiry}\n\n{context}",
        state.as_str()
    ))
}

/// Deterministic OS-store user name for a credential key.
///
/// The encoding is exactly the lowercase hexadecimal SHA-256 digest of
/// the key's UTF-8 bytes: 64 ASCII characters, with no raw key text.
/// The key itself is an identifier rather than a secret, but omitting
/// it from the OS entry name avoids disclosing provider/account
/// structure; the digest keeps the encoding collision-resistant and
/// bounded for the store's flat namespace. External provisioners must
/// use this helper (or a byte-for-byte equivalent) with
/// [`CREDENTIAL_STORE_SERVICE`].
#[must_use]
pub fn credential_store_user(key: &CredentialKey) -> String {
    let digest = Sha256::digest(key.as_str().as_bytes());
    let mut encoded = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(encoded, "{byte:02x}");
    }
    encoded
}

/// Production application credential resolver.
///
/// The resolver owns only the store backend handle. Every `resolve`
/// performs a fresh short-lived read so revocation or expiry changes
/// are observed without restarting the app; resolved secret material is
/// never cached in this object.
pub struct AssetCredentialResolver {
    store: Arc<dyn CredentialStore>,
}

impl AssetCredentialResolver {
    /// Builds a resolver over an injected backend. This constructor is
    /// the headless-test seam; it is public so app-level tests can use
    /// exactly the production parsing/error boundary.
    #[must_use]
    pub fn with_backend(store: Arc<dyn CredentialStore>) -> Self {
        Self { store }
    }

    /// Builds the production backend for this operating system.
    ///
    /// Windows uses Credential Manager through the existing workspace
    /// `keyring` dependency. Other platforms deliberately have no
    /// plaintext or environment fallback and resolve as typed
    /// store-unavailable/unsupported failures.
    #[must_use]
    pub fn system() -> Self {
        #[cfg(windows)]
        {
            Self::with_backend(Arc::new(WindowsCredentialStore))
        }
        #[cfg(not(windows))]
        {
            Self::with_backend(Arc::new(UnsupportedCredentialStore))
        }
    }
}

impl CredentialResolver for AssetCredentialResolver {
    fn resolve(&self, key: &CredentialKey) -> Result<OpaqueCredential, ProviderError> {
        let stored = self
            .store
            .read_credential(key)
            .map_err(|failure| match failure {
                CredentialStoreFailure::Unavailable => ProviderError::new(
                    ProviderErrorKind::CredentialStoreUnavailable,
                    format!("credential store unavailable for key {:?}", key.as_str()),
                ),
                CredentialStoreFailure::Unsupported => ProviderError::new(
                    ProviderErrorKind::CredentialStoreUnavailable,
                    format!(
                        "credential store unsupported on this platform for key {:?}",
                        key.as_str()
                    ),
                )
                .with_retry(RetryAdvice::Never),
            })?;
        let Some(stored) = stored else {
            return Err(ProviderError::new(
                ProviderErrorKind::CredentialMissing,
                format!("no credential entry for key {:?}", key.as_str()),
            ));
        };
        let context = decode_stored_credential(key, &stored)?;
        Ok(OpaqueCredential::new(key.clone(), context))
    }
}

#[cfg(windows)]
struct WindowsCredentialStore;

#[cfg(windows)]
impl CredentialStore for WindowsCredentialStore {
    fn read_credential(
        &self,
        key: &CredentialKey,
    ) -> Result<Option<String>, CredentialStoreFailure> {
        let user = credential_store_user(key);
        let entry = keyring::Entry::new(CREDENTIAL_STORE_SERVICE, &user)
            .map_err(|_| CredentialStoreFailure::Unavailable)?;
        match entry.get_password() {
            Ok(secret) => Ok(Some(secret)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(_) => Err(CredentialStoreFailure::Unavailable),
        }
    }
}

#[cfg(not(windows))]
struct UnsupportedCredentialStore;

#[cfg(not(windows))]
impl CredentialStore for UnsupportedCredentialStore {
    fn read_credential(
        &self,
        _key: &CredentialKey,
    ) -> Result<Option<String>, CredentialStoreFailure> {
        Err(CredentialStoreFailure::Unsupported)
    }
}

fn decode_stored_credential(key: &CredentialKey, stored: &str) -> Result<String, ProviderError> {
    if !stored.starts_with(CREDENTIAL_ENVELOPE_PREFIX) {
        // Externally provisioned raw entries are active credentials.
        // They carry no Synvelis expiry/revocation metadata.
        return validated_store_context(key, stored);
    }
    let envelope = stored
        .strip_prefix(CREDENTIAL_ENVELOPE_PREFIX)
        .and_then(|rest| rest.strip_prefix('\n'))
        .ok_or_else(|| malformed_envelope_error(key))?;

    let mut lines = envelope.split('\n');
    let state = lines
        .next()
        .and_then(|line| line.strip_prefix("state="))
        .and_then(CredentialEntryState::parse)
        .ok_or_else(|| malformed_envelope_error(key))?;
    let expires_at = lines
        .next()
        .and_then(|line| line.strip_prefix("expires-at="))
        .ok_or_else(|| malformed_envelope_error(key))?;
    let expires_at = match expires_at {
        "none" => None,
        raw if !raw.is_empty() && raw.bytes().all(|byte| byte.is_ascii_digit()) => Some(
            raw.parse::<u64>()
                .map_err(|_| malformed_envelope_error(key))?,
        ),
        _ => return Err(malformed_envelope_error(key)),
    };
    if lines.next() != Some("") {
        return Err(malformed_envelope_error(key));
    }
    let context_line = lines.next().ok_or_else(|| malformed_envelope_error(key))?;
    if lines.next().is_some() {
        return Err(malformed_envelope_error(key));
    }
    // Revocation/expiry metadata is authoritative even when the stored
    // payload is unusable: inactive credentials must never be flattened
    // into store-unavailable merely because their payload also fails
    // validation.
    if state == CredentialEntryState::Revoked {
        return Err(ProviderError::new(
            ProviderErrorKind::AuthExpired,
            format!("credential for key {:?} was revoked", key.as_str()),
        ));
    }
    if let Some(expires_at) = expires_at {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| {
                ProviderError::new(
                    ProviderErrorKind::CredentialStoreUnavailable,
                    format!(
                        "credential expiry time unavailable for key {:?}",
                        key.as_str()
                    ),
                )
            })?
            .as_secs();
        if now >= expires_at {
            return Err(ProviderError::new(
                ProviderErrorKind::AuthExpired,
                format!("credential for key {:?} expired", key.as_str()),
            ));
        }
    }
    validated_store_context(key, context_line)
}

fn malformed_envelope_error(key: &CredentialKey) -> ProviderError {
    ProviderError::new(
        ProviderErrorKind::CredentialStoreUnavailable,
        format!("malformed credential envelope for key {:?}", key.as_str()),
    )
}

fn validated_store_context(key: &CredentialKey, context: &str) -> Result<String, ProviderError> {
    if valid_authorization_context(context) {
        Ok(context.to_string())
    } else {
        Err(ProviderError::new(
            ProviderErrorKind::CredentialStoreUnavailable,
            format!(
                "stored credential for key {:?} is not a valid Authorization header value",
                key.as_str()
            ),
        ))
    }
}

fn valid_authorization_context(context: &str) -> bool {
    !context.is_empty()
        && context
            .bytes()
            .all(|byte| byte == b' ' || (0x21..=0x7e).contains(&byte))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::Mutex;

    struct MemoryStore {
        entries: Mutex<HashMap<String, String>>,
    }

    impl MemoryStore {
        fn empty() -> Self {
            Self {
                entries: Mutex::new(HashMap::new()),
            }
        }

        fn with_entry(key: &CredentialKey, value: &str) -> Self {
            let store = Self::empty();
            store.set(key, value);
            store
        }

        fn set(&self, key: &CredentialKey, value: &str) {
            self.entries
                .lock()
                .expect("memory store lock")
                .insert(key.as_str().to_string(), value.to_string());
        }
    }

    struct FailingStore(CredentialStoreFailure);

    impl CredentialStore for FailingStore {
        fn read_credential(
            &self,
            _key: &CredentialKey,
        ) -> Result<Option<String>, CredentialStoreFailure> {
            Err(self.0)
        }
    }

    impl CredentialStore for MemoryStore {
        fn read_credential(
            &self,
            key: &CredentialKey,
        ) -> Result<Option<String>, CredentialStoreFailure> {
            Ok(self
                .entries
                .lock()
                .expect("memory store lock")
                .get(key.as_str())
                .cloned())
        }
    }

    fn key(text: &str) -> CredentialKey {
        CredentialKey::new(text).expect("test credential key")
    }

    #[test]
    fn raw_entry_is_active_external_credential() {
        let key = key("raw-key");
        let resolver = AssetCredentialResolver::with_backend(Arc::new(MemoryStore::with_entry(
            &key,
            "Bearer sentinel-secret",
        )));
        let credential = resolver.resolve(&key).expect("raw credential resolves");
        assert_eq!(credential.context(), "Bearer sentinel-secret");
        assert!(format!("{credential:?}").contains("<redacted>"));
        assert!(!format!("{credential:?}").contains("sentinel-secret"));
    }

    #[test]
    fn envelope_state_and_expiry_are_decoded_once_per_resolve() {
        let key = key("enveloped-key");
        let stored = encode_credential_envelope(
            CredentialEntryState::Active,
            Some(u64::MAX),
            "Bearer sentinel-secret",
        )
        .expect("encode envelope");
        let resolver =
            AssetCredentialResolver::with_backend(Arc::new(MemoryStore::with_entry(&key, &stored)));
        assert_eq!(
            resolver.resolve(&key).expect("active credential").context(),
            "Bearer sentinel-secret"
        );
    }

    #[test]
    fn revoked_and_expired_entries_are_auth_expired_not_missing() {
        for (stored, word) in [
            (
                encode_credential_envelope(CredentialEntryState::Revoked, None, "Bearer x")
                    .expect("encode revoked"),
                "revoked",
            ),
            (
                encode_credential_envelope(CredentialEntryState::Active, Some(1), "Bearer x")
                    .expect("encode expired"),
                "expired",
            ),
        ] {
            let key = key("state-key");
            let resolver = AssetCredentialResolver::with_backend(Arc::new(
                MemoryStore::with_entry(&key, &stored),
            ));
            let err = resolver.resolve(&key).expect_err("inactive credential");
            assert_eq!(err.kind(), ProviderErrorKind::AuthExpired);
            assert!(err.detail().contains(word));
        }
    }

    #[test]
    fn malformed_envelope_is_store_unavailable_not_missing() {
        let key = key("bad-key");
        let resolver = AssetCredentialResolver::with_backend(Arc::new(MemoryStore::with_entry(
            &key,
            "synvelis-credential/v1\nstate=unknown\nexpires-at=none\n\nBearer x",
        )));
        let err = resolver.resolve(&key).expect_err("malformed envelope");
        assert_eq!(err.kind(), ProviderErrorKind::CredentialStoreUnavailable);
    }

    #[test]
    fn store_user_is_bounded_hex_digest() {
        let user = credential_store_user(&key("credential-key"));
        assert_eq!(
            user,
            "3ff126c951acc3da3c87946d4784390da1d4aed84d8679977a3319eda8762e2f"
        );
        assert_eq!(user.len(), 64);
        assert!(user.bytes().all(|b| b.is_ascii_hexdigit()));
        assert!(!user.contains("credential-key"));
    }

    #[test]
    fn missing_and_store_failures_keep_distinct_typed_mapping() {
        let key = key("failure-key");
        let missing = AssetCredentialResolver::with_backend(Arc::new(MemoryStore::empty()))
            .resolve(&key)
            .expect_err("missing entry");
        assert_eq!(missing.kind(), ProviderErrorKind::CredentialMissing);
        assert_eq!(missing.retry(), RetryAdvice::AfterAuth);

        let unavailable = AssetCredentialResolver::with_backend(Arc::new(FailingStore(
            CredentialStoreFailure::Unavailable,
        )))
        .resolve(&key)
        .expect_err("unavailable store");
        assert_eq!(
            unavailable.kind(),
            ProviderErrorKind::CredentialStoreUnavailable
        );
        assert_eq!(unavailable.retry(), RetryAdvice::After(None));

        let unsupported = AssetCredentialResolver::with_backend(Arc::new(FailingStore(
            CredentialStoreFailure::Unsupported,
        )))
        .resolve(&key)
        .expect_err("unsupported store");
        assert_eq!(
            unsupported.kind(),
            ProviderErrorKind::CredentialStoreUnavailable
        );
        assert_eq!(unsupported.retry(), RetryAdvice::Never);
    }

    #[test]
    fn resolver_does_not_cache_stored_secret() {
        let key = key("refresh-key");
        let store = Arc::new(MemoryStore::with_entry(&key, "Bearer first"));
        let resolver = AssetCredentialResolver::with_backend(store.clone());
        assert_eq!(
            resolver.resolve(&key).expect("first credential").context(),
            "Bearer first"
        );

        store.set(&key, "Bearer second");
        assert_eq!(
            resolver.resolve(&key).expect("second credential").context(),
            "Bearer second"
        );
    }

    #[test]
    fn malformed_envelope_variants_are_store_unavailable() {
        let key = key("bad-key");
        for stored in [
            CREDENTIAL_ENVELOPE_PREFIX.to_string(),
            format!("{CREDENTIAL_ENVELOPE_PREFIX}x"),
            format!("{CREDENTIAL_ENVELOPE_PREFIX}\nstate=unknown\nexpires-at=none\n\nBearer x"),
            format!("{CREDENTIAL_ENVELOPE_PREFIX}\nstate=active\nexpires-at=+1\n\nBearer x"),
            format!("{CREDENTIAL_ENVELOPE_PREFIX}\nstate=active\nexpires-at=none\nBearer x"),
            format!("{CREDENTIAL_ENVELOPE_PREFIX}\nstate=active\nexpires-at=none\n\n"),
        ] {
            let resolver = AssetCredentialResolver::with_backend(Arc::new(
                MemoryStore::with_entry(&key, &stored),
            ));
            let err = resolver.resolve(&key).expect_err("malformed envelope");
            assert_eq!(err.kind(), ProviderErrorKind::CredentialStoreUnavailable);
            assert!(!err.detail().contains("Bearer x"));
        }
    }

    #[test]
    fn invalid_payload_is_unavailable_but_revocation_stays_auth_expired() {
        for (state, expected) in [
            ("active", ProviderErrorKind::CredentialStoreUnavailable),
            ("revoked", ProviderErrorKind::AuthExpired),
        ] {
            let key = key("invalid-payload-key");
            let stored = format!(
                "{CREDENTIAL_ENVELOPE_PREFIX}\nstate={state}\nexpires-at=none\n\nBearer\tinvalid"
            );
            let resolver = AssetCredentialResolver::with_backend(Arc::new(
                MemoryStore::with_entry(&key, &stored),
            ));
            let err = resolver.resolve(&key).expect_err("invalid payload");
            assert_eq!(err.kind(), expected);
        }
    }
}
