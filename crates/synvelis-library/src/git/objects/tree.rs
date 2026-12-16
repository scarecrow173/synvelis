//! Product policy for bytes already returned by a bounded Git tree query.

use ruviform_vcs::{
    GitTreeDecodeError, GitTreeEntry as DecodedTreeEntry, GitTreeLimits, GitTreeMode, ObjectFormat,
    decode_ls_tree_zl,
};

/// Above this many rows a browse result is Partial. Keep all captured rows
/// for subsequent filtering, sorting and paging.
pub(crate) const LS_TREE_MAX_RECORDS: usize = 100_000;
const CAPTURE_BYTES: usize = 64 * 1024 * 1024;
pub(crate) const LS_TREE_MAX_BYTES: u64 = CAPTURE_BYTES as u64;
const LIMITS: GitTreeLimits = GitTreeLimits {
    max_bytes: CAPTURE_BYTES,
    // Every record consumes at least its NUL. The browse threshold is
    // a coverage signal, never an earlier cap on the selected page.
    max_records: CAPTURE_BYTES,
};

/// One tree entry in the product's existing UTF-8 locator/display domain.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct GitTreeEntry {
    pub mode: GitEntryMode,
    pub oid: String,
    pub size: Option<u64>,
    pub name: String,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum GitEntryMode {
    Tree,
    Blob { executable: bool },
    Symlink,
    Gitlink,
}

fn product_fields(row: DecodedTreeEntry<'_>) -> Option<(GitEntryMode, &str)> {
    let mode = match row.mode {
        GitTreeMode::Tree => GitEntryMode::Tree,
        GitTreeMode::Blob { executable } => GitEntryMode::Blob { executable },
        GitTreeMode::Symlink => GitEntryMode::Symlink,
        GitTreeMode::Gitlink => GitEntryMode::Gitlink,
        _ => return None,
    };
    Some((mode, std::str::from_utf8(row.name).ok()?))
}

fn own(row: DecodedTreeEntry<'_>, mode: GitEntryMode, name: &str) -> GitTreeEntry {
    GitTreeEntry {
        mode,
        oid: row.oid.to_owned(),
        size: row.size,
        name: name.to_owned(),
    }
}

/// Returns (rows, truncated, skipped). Only a known capture cut can
/// recover the NUL-terminated prefix. Unparseable or unaddressable rows
/// never become paths, including the unfinished tail of a cut record.
pub(crate) fn browse_ls_tree(
    bytes: &[u8],
    format: ObjectFormat,
    capture_cut: bool,
    partial_after: usize,
) -> (Vec<GitTreeEntry>, bool, usize) {
    let bytes = if capture_cut {
        let end = bytes.iter().rposition(|&b| b == 0).map_or(0, |i| i + 1);
        &bytes[..end]
    } else {
        bytes
    };
    let Ok(rows) = decode_ls_tree_zl(bytes, format, LIMITS) else {
        return (Vec::new(), true, 1);
    };
    let mut entries = Vec::new();
    let mut skipped = 0;
    for row in rows {
        if let Some((row, mode, name)) = row
            .ok()
            .and_then(|row| product_fields(row).map(|(mode, name)| (row, mode, name)))
        {
            entries.push(own(row, mode, name));
        } else {
            skipped += 1;
        }
    }
    let truncated = capture_cut || entries.len() + skipped > partial_after;
    (entries, truncated, skipped)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FixedTreeError {
    BudgetExceeded,
    Unparseable,
    PathMismatch,
}

/// A fixed read may conclude absence only from a fully decoded empty
/// listing. Any malformed record takes precedence over a path mismatch.
pub(crate) fn fixed_ls_tree(
    bytes: &[u8],
    format: ObjectFormat,
    capture_cut: bool,
    path: &str,
) -> Result<Option<GitTreeEntry>, FixedTreeError> {
    if capture_cut {
        return Err(FixedTreeError::BudgetExceeded);
    }
    let rows = decode_ls_tree_zl(bytes, format, LIMITS).map_err(|e| match e {
        GitTreeDecodeError::ByteLimit | GitTreeDecodeError::RecordLimit => {
            FixedTreeError::BudgetExceeded
        }
        _ => FixedTreeError::Unparseable,
    })?;
    let mut first = None;
    let mut multiple = false;
    for row in rows {
        let row = row.map_err(|_| FixedTreeError::Unparseable)?;
        let (mode, name) = product_fields(row).ok_or(FixedTreeError::Unparseable)?;
        if first.is_some() {
            multiple = true;
        } else {
            first = Some((row, mode, name));
        }
    }
    match first {
        None => Ok(None),
        Some((row, mode, name)) if !multiple && name == path => Ok(Some(own(row, mode, name))),
        Some(_) => Err(FixedTreeError::PathMismatch),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(format: ObjectFormat, mode: &str, kind: &str, size: &str, name: &[u8]) -> Vec<u8> {
        let oid = "a".repeat(format.hex_len());
        let mut bytes = format!("{mode} {kind} {oid} {size:>7}\t").into_bytes();
        bytes.extend(name);
        bytes.push(0);
        bytes
    }

    #[test]
    fn product_tree_limits_keep_capture_cap_separate_from_partial_threshold() {
        assert_eq!(LS_TREE_MAX_BYTES, 64 * 1024 * 1024);
        assert_eq!(LS_TREE_MAX_RECORDS, 100_000);
        assert_eq!(LIMITS.max_records, LIMITS.max_bytes);
    }

    #[test]
    fn decodes_both_object_formats_and_preserves_product_fields() {
        for format in [ObjectFormat::Sha1, ObjectFormat::Sha256] {
            for (mode, kind, length, expected, size) in [
                ("040000", "tree", "-", GitEntryMode::Tree, None),
                ("160000", "commit", "-", GitEntryMode::Gitlink, None),
                ("120000", "blob", "9", GitEntryMode::Symlink, Some(9)),
                (
                    "100644",
                    "blob",
                    "0",
                    GitEntryMode::Blob { executable: false },
                    Some(0),
                ),
                (
                    "100755",
                    "blob",
                    "3",
                    GitEntryMode::Blob { executable: true },
                    Some(3),
                ),
            ] {
                let bytes = row(format, mode, kind, length, b"raw\t spaced");
                let entry = fixed_ls_tree(&bytes, format, false, "raw\t spaced")
                    .unwrap()
                    .unwrap();
                assert_eq!(
                    entry,
                    GitTreeEntry {
                        mode: expected,
                        oid: "a".repeat(format.hex_len()),
                        size,
                        name: "raw\t spaced".into(),
                    }
                );
                assert_eq!(
                    browse_ls_tree(&bytes, format, false, 1),
                    (vec![entry], false, 0)
                );
            }
        }
    }

    #[test]
    fn only_a_confirmed_empty_listing_is_absent() {
        let f = ObjectFormat::Sha1;
        assert_eq!(fixed_ls_tree(b"", f, false, "file"), Ok(None));
        let good = row(f, "100644", "blob", "0", b"file");
        for bytes in [
            &good[..good.len() - 1],
            b"\0",
            b"malformed\0",
            &row(f, "100644", "blob", "0", b"\xff"),
            &row(ObjectFormat::Sha256, "100644", "blob", "0", b"file"),
        ] {
            assert_eq!(
                fixed_ls_tree(bytes, f, false, "file"),
                Err(FixedTreeError::Unparseable)
            );
            assert_eq!(browse_ls_tree(bytes, f, false, 100).2, 1);
        }
        assert_eq!(
            fixed_ls_tree(&good, f, true, "file"),
            Err(FixedTreeError::BudgetExceeded)
        );
        assert_eq!(
            fixed_ls_tree(&good, f, false, "else"),
            Err(FixedTreeError::PathMismatch)
        );
        assert_eq!(
            fixed_ls_tree(&[good.as_slice(), &good].concat(), f, false, "file"),
            Err(FixedTreeError::PathMismatch)
        );
        assert_eq!(
            fixed_ls_tree(
                &[good.as_slice(), &good, b"bad\0"].concat(),
                f,
                false,
                "file"
            ),
            Err(FixedTreeError::Unparseable)
        );
    }

    #[test]
    fn browse_keeps_complete_prefix_on_known_cut_and_all_rows_past_threshold() {
        let f = ObjectFormat::Sha1;
        let z = row(f, "100644", "blob", "1", b"zebra");
        let a = row(f, "100644", "blob", "2", b"aardvark");
        let partial = row(f, "100644", "blob", "5", b"not complete");
        let listing = [z.as_slice(), &a, b"bad\0"].concat();
        let (rows, truncated, skipped) = browse_ls_tree(&listing, f, false, 1);
        assert!(truncated);
        assert_eq!(skipped, 1);
        assert_eq!(
            rows.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(),
            ["zebra", "aardvark"]
        );

        let cut = [listing.as_slice(), &partial[..partial.len() - 6]].concat();
        assert_eq!(browse_ls_tree(&cut, f, true, 100), (rows, true, 1));
        assert_eq!(browse_ls_tree(&cut, f, false, 100), (Vec::new(), true, 1));
        assert_eq!(
            browse_ls_tree(&partial[..20], f, true, 100),
            (Vec::new(), true, 0)
        );
        assert_eq!(
            fixed_ls_tree(&cut, f, true, "zebra"),
            Err(FixedTreeError::BudgetExceeded)
        );
    }
}
