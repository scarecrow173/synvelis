# sv942 fmt path ordering POSIX/WTF-8 edge parity hardening の検証記録

- 対象 Issue: `scarecrow173/synvelis#942`
- 対象ブランチ: `scarecrow173/sv942-fmt-posix-wtf8`
- base SHA: `a2dc384fabe59a373aee7ab3d50dc9ff598638a6`
- 実装 SHA: `e277ea106f350d0e6a1736d18753a455177913b1`
- ローカル OS/Arch: Windows 11 x86_64（10.0.26300.10248）
- toolchain: rustc 1.99.1、cargo 1.99.1、rustfmt 1.10.0-stable、node v26.12.1
- 記録日: 2026-12-10 UTC

## 実装した修正

`tools/cargo-fmt-batched.mjs` の POSIX component parsing は、leading `CurDir` 判定でも `/` だけを separator とみなす。`\` は POSIX の normal component の一部なので、`.\\x` や `.\\` を `CurDir` + 後続 component に分解しない。Windows prefix/component parsing、canonicalization boundary、batching 契約は変更していない。

POSIX edge fixture は 34 入力の全組合せで、empty path、`.`、`..`、`./`、`./x`、`.\\x`、`.\\`、repeated separator、trailing separator、rooted path、normalized-away `.` / empty segment を含む。checked-in matrix は `-` / `0` / `+` の ordering sign を行ごとに保持する。POSIX host では `rustOrderingOracleSource(POSIX_ORACLE_PATHS)` が生成する Rust program を `rustc` で compile し、`PathBuf::cmp` の direct oracle と全組合せを照合する。Windows host では host `std::path` が Windows semantics なのでこの direct oracle は NotRun とし、checked-in fixture を照合する。

Windows oracle は `rustWindowsWideOrderingOracleSource(WINDOWS_ORACLE_PATHS)` が各 path の UTF-16 code unit列から `OsString::from_wide` を経由して `PathBuf` を作る。lone surrogate を文字列 literal へ正規化せずに保持するため、valid Unicode scalar に加えて high/low lone surrogate を normal component に含む 55 入力の全組合せを `PathBuf::cmp` と照合する。server/share boundary、drive-relative、drive-prefix、UNC、verbatim UNC、mixed prefix、case、Unicode scalar、length、normalization の PR #940 coverage を残したままである。

## Coverage boundary

この検証は lexical な `PathBuf::cmp` component ordering を対象とし、filesystem existence、symlink、canonicalization、OS がファイル名を受け付けるかどうかは対象外である。POSIX fixture は Linux Docker 内の Rust oracle で direct に検証した。WTF-8 の lone surrogate coverage は Windows `OsString::from_wide` 経由の `OsStr`/`PathBuf` ordering に限り、POSIX arbitrary non-UTF-8 bytes や実ファイル作成への主張はしない。実運用の fmt inventory は canonical absolute path を使うため、`./` や repeated separator は通常入力ではなく、raw comparator の契約硬化として扱う。

## 検証 ledger

| command | result | evidence |
| --- | --- | --- |
| `mise run test-fmt-batched` | Pass、exit 0、14 tests / 13 passed / 0 failed / 1 skipped。Windows generated `OsString::from_wide` + `PathBuf` oracle、POSIX checked-in fixture、UNC/prefix matrix、cross-drive/UNC recursive mock metadata、batching、target identity、CLI controls を含む。skip は POSIX direct oracle で、Windows host semantics では POSIX oracle を実行できないため NotRun | `lane-logs/test-fmt-batched.log.txt` |
| `node tools/cargo-fmt-target-identity.mjs evidence/sv942/target-identity.json` | Pass、exit 0、cargo 410、wrapper 410、missing 0、extra 0、target sequence / edition parity / within-edition order すべて match。`cargoFmtExitCode` は unbatched cargo fmt の Windows `os error 206` により 1 だが、verbose target inventory 自体は 410 行そろっている | `target-identity.json`、`lane-logs/target-identity.log.txt` |
| `mise run fmt-check` | Pass、exit 0、410 target roots、1 edition、2 batches | `lane-logs/fmt-check.log.txt` |
| `node --check` × 3、`mise exec -- prek run --files ...` | Pass、exit 0。対象は変更した JS tool/test/target-identity helper と `evidence/sv942` の証跡ファイル。ただし実行中の `syntax-and-prek` lane log 自体は対象外で、最終 commit hook が同じ hook を staged file へ適用する | `lane-logs/syntax-and-prek.log.txt` |
| Linux Docker smoke | Pass、exit 0、`rust:1.99-bookworm`、unit tests 14 tests / 13 passed / 0 failed / 1 skipped、POSIX direct Rust oracle を実行、fmt-check exit 0、410 target roots、1 batch。skip は Windows-only `OsString::from_wide` oracle | `lane-logs/linux-docker-smoke.log.txt` |

macOS は利用できないため NotRun、GUI-L2 / EXT-L3 は fmt 検証 wrapper の変更に関係しないため NotApplicable とする。Rust package lanes（`mise run check <package>` / `lint <package>` / `test <package>`）は Rust crate、dependency graph、public API、永続化形式を変更しない JS tool/test/evidence-only の変更なので NotRun とし、この wrapper の正規入口である `fmt-check` / `test-fmt-batched` / target identity / Linux smoke を証拠とする。
