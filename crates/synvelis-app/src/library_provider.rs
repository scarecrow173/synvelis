//! Stable provider identity for filesystem-rooted library providers
//! (ALIB-CACHE-UX-1, synvelis#89).
//!
//! The catalog cache keys every index by `ProviderId` — a fixed
//! `ProviderId::new(1)` would make two different
//! `SYNVELIS_LIBRARY_DIR` roots collide on one cache entry. The
//! composition root therefore derives the id from the provider's
//! *canonical* root: SHA-256 over the canonical path bytes, first
//! 16 bytes read as a big-endian `u128`. Two spellings of one
//! directory canonicalize to one path and share one identity;
//! distinct roots get distinct ids by construction.

pub mod settings;

use std::path::Path;

use sha2::{Digest, Sha256};
use synvelis_library::ProviderId;

/// Derives the stable [`ProviderId`] for a local-folder provider
/// rooted at `canonical_root` — the path *after* filesystem
/// canonicalization, i.e. the same spelling
/// [`synvelis_library::LocalFolderProvider::root`] publishes.
///
/// The hash binds the exact canonical byte spelling: callers must
/// canonicalize first (`std::fs::canonicalize`) so alias spellings
/// (`dir/../dir`, case variants, junctions) converge before hashing.
#[must_use]
pub fn provider_id_for_root(canonical_root: &Path) -> ProviderId {
    let digest = Sha256::digest(canonical_root.as_os_str().as_encoded_bytes());
    let mut raw = [0u8; 16];
    raw.copy_from_slice(&digest[..16]);
    ProviderId::new(u128::from_be_bytes(raw))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distinct_roots_get_distinct_ids() {
        let a = provider_id_for_root(Path::new("G:/library/a"));
        let b = provider_id_for_root(Path::new("G:/library/b"));
        assert_ne!(a, b);
        assert_ne!(a.raw(), 1, "derived ids never reuse the legacy fixed id");
        assert_ne!(b.raw(), 1);
    }

    #[test]
    fn same_canonical_spelling_is_stable() {
        let path = Path::new("G:/library/root");
        assert_eq!(provider_id_for_root(path), provider_id_for_root(path));
    }

    #[test]
    fn canonicalize_converges_alias_spellings() {
        // `foo/../foo` and the bare dir canonicalize identically, so
        // the derived identity is root-stable across env spellings.
        let dir = synvelis_test_support::test_tmp_dir().join(format!(
            "sv89-pid-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(dir.join("sub")).expect("fixture dirs");
        let alias = dir.join("sub").join("..");
        let canon_alias = alias.canonicalize().expect("canonicalize alias");
        let canon_root = dir.canonicalize().expect("canonicalize root");
        assert_eq!(canon_alias, canon_root);
        assert_eq!(
            provider_id_for_root(&canon_alias),
            provider_id_for_root(&canon_root)
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
