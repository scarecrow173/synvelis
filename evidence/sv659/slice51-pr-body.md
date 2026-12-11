Refs #659

## Why

K-GJ-01 の trailing fixed-length header-only（`16 <= T <= 19`）分解を進め、slice50 merge 後に coverage 上 Required/NotRun のまま残っていた T=19 系列（P00〜P05、p04_t19 は slice21 で分解済み、p05_t19 は slice18 で直接 Pass）の最後の4 parent `p00_t19`、`p01_t19`、`p02_t19`、`p03_t19` を coverage-preserving に outcome shard へ置き換える。T=19 系列はこれで header-only 領域初の完結系列となる。slice50（PR #981、T=0 系列）は merge 済みで、本 slice はその merge head 9d467a27 を base として lane を実行した。対象 parent は重複しない。Issue #659 は umbrella なので、この PR では close しない。

## What changed

- `header_without_crc_outcomes!` macro invocation を4件追加した。helper、oracle、wire format、wire 検査順、production seam、`unwind=48` は変更していない。
- 28 child shard は各 parent の `first_bad_checksum`、`first_sequence_gap`、`accepted_bad_magic`、`accepted_bad_version`、`accepted_bad_reserved`、`accepted_declared_length`、`accepted_truncated_payload_or_crc`。accepted expectation は prefix=FIRST_END（`p00_t19`=20、`p01_t19`=21、`p02_t19`=22、`p03_t19`=23）・records 1 で、stop は BadMagic/BadVersion/BadReserved/BadLength/TornTail。
- coverage accounting は baseline 557 rows・261 Pass / 296 Required-or-NotRun / 0 Fail（slice50 merged coverage）から、581 rows・289 Pass / 292 Required-or-NotRun / 0 Fail になった。short-tail Required/NotRun 残数は 213 件、header-only（T16〜T19）残数は 20 件。
- solver attribute、solver 導入、runner、CI、mise、依存、docs index の変更はない。

## Scope

編集範囲は `crates/synvelis-gateway/tests/formal_journal/`、`docs/specs/formal-verification.md`、`docs/designs/issue-659-verification-redesign.md`、`docs/test-specs/issue-659-verification-redesign.md`、`evidence/sv659/`、`crates/synvelis-gateway/src/journal.rs` の mutation 一時差分だけである。`journal.rs` の恒久 diff はなく、mutation 用差分は byte-exact revert 済み。lease deviation はない。

## Blast Radius

影響は Kani harness の追加と証跡・検証 docs に限られる。製品実行経路、wire 契約、Authorization/Recording/Recovery 契約、Sync Commit は変更しない。K-GJ-01 全域、44 byte 超、cap 近傍、file/FS/recovery、製品全体保証は未証明のまま残る。coverage は本 PR の evidence で 581 rows・289 Pass / 292 Required-or-NotRun / 0 Fail へ更新済み。

## Verification

ローカル検証は worker 実測である。統合検証は merge後の対象 SHA に対する CI 証拠であり、本 PR の local Pass を統合受入へ転用しない。branch `scarecrow173/sv659-slice51` の verified head は `72421a9b15dd7048d9872b4a63b4fff21d818718`（lane 証拠を確定した HEAD）。final PR head は verified head に evidence/docs-only commit を積んだ branch tip であり、その SHA は本 PR の headRefOid を正本とする（本ファイルは自己 commit の SHA を埋め込めない）。`ci.yml` は workflow_dispatch 専用で pull_request/push trigger がないため branch CI checks は起動していない。手動 dispatch は routine gate にせず、main 検証は Daily CI に委譲する。

### pstack Verification

- Runtime Verification: native `fmt-check`/`check`/`lint`/`test`/`test-formal` の実走結果を lane table に記録する。`mise run fmt-check` は今回 exit 0 で Pass した。
- Formal Verification: 新規28 child は default CaDiCaL、37 regression exact filter は canonical selective Kani で実走した結果を lane table に記録する。既存の p12_t00 first_accepted regression 2 lane は slice37 由来の kissat attribute を使う。slice51 で solver 変更はなく、timeout/inconclusive は Pass にしない。

### Lane disclosure

mismatch 0 が必要な ledger/raw log/exit artifact 機械照合の結果は `0` 件。全 lane の詳細な raw artifact と process monitor artifact は `evidence/sv659/` にある。digest は SHA-256 の先頭12桁。text artifact（`.exit`/`.seconds`/`.metadata.json`）は committed blob bytes（eol=lf）と一致するよう lane runner が LF で書き出しており、rebind 後の mismatch は 0 である。

| lane id | command | verdict | OS/arch | start HEAD | exit | class | reason | raw/exit digest |
| --- | --- | --- | --- | --- | ---: | --- | --- | --- |
| `native-fmt-check` | `mise run fmt-check` | Pass | Windows x64 | `72421a9b15dd7048d9872b4a63b4fff21d818718` | 0 | canonical | - | `5B7082E16DF1` / `9A271F2A916B` |
| `native-fmt-aux` | `mise exec -- cargo fmt -p synvelis-gateway -- --check` | Pass | Windows x64 | `72421a9b15dd7048d9872b4a63b4fff21d818718` | 0 | auxiliary | - | `1A93C9616609` / `9A271F2A916B` |
| `native-check` | `mise run check synvelis-gateway` | Pass | Windows x64 | `72421a9b15dd7048d9872b4a63b4fff21d818718` | 0 | canonical | - | `CBD507D02FEF` / `9A271F2A916B` |
| `native-lint` | `mise run lint synvelis-gateway` | Pass | Windows x64 | `72421a9b15dd7048d9872b4a63b4fff21d818718` | 0 | canonical | - | `74F1D3C837BB` / `9A271F2A916B` |
| `native-test` | `mise run test synvelis-gateway` | Pass | Windows x64 | `72421a9b15dd7048d9872b4a63b4fff21d818718` | 0 | canonical | - | `4F1980808FE0` / `9A271F2A916B` |
| `native-test-formal` | `mise run test-formal` | Pass | Windows x64 | `72421a9b15dd7048d9872b4a63b4fff21d818718` | 0 | canonical | - | `C8A05F258777` / `9A271F2A916B` |
| `native-prek` | `mise exec -- prek run --all-files` | Pass | Windows x64 | `72421a9b15dd7048d9872b4a63b4fff21d818718` | 0 | canonical | - | `59A2DC5BB2F4` / `9A271F2A916B` |
| `slice51-bad-header` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=replay_partition_bad_header_bounded KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `72421a9b15dd7048d9872b4a63b4fff21d818718` | 0 | canonical | - | `8ADF8451DABD` / `9A271F2A916B` |
| `slice51-class-p00-bad-checksum` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=proofs::replay_class_payload00_outcomes::bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `72421a9b15dd7048d9872b4a63b4fff21d818718` | 0 | canonical | - | `E030B212B7B9` / `9A271F2A916B` |
| `slice51-exact-len00-single` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=proofs::replay_exact_len00_bounded KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `72421a9b15dd7048d9872b4a63b4fff21d818718` | 0 | canonical | - | `07108888D70A` / `9A271F2A916B` |
| `slice51-exact-len01-single` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=proofs::replay_exact_len01_bounded KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `72421a9b15dd7048d9872b4a63b4fff21d818718` | 0 | canonical | - | `9C11FF66DB18` / `9A271F2A916B` |
| `slice51-incomplete-first` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=replay_partition_incomplete_first_frame_bounded KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `72421a9b15dd7048d9872b4a63b4fff21d818718` | 0 | canonical | - | `386B99A23671` / `9A271F2A916B` |
| `slice51-kgj02` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=encode_replay_roundtrip_bounded KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `72421a9b15dd7048d9872b4a63b4fff21d818718` | 0 | canonical | - | `63746265480B` / `9A271F2A916B` |
| `slice51-kgj03` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=nonzero_seq_is_gap_bounded KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `72421a9b15dd7048d9872b4a63b4fff21d818718` | 0 | canonical | - | `E14FAD91168C` / `9A271F2A916B` |
| `slice51-mutant-p03-t19-accepted-declared-length` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p03_t19::accepted_declared_length KANI_JOBS=1 mise run test-formal-kani` | Fail | Windows x64 host / WSL2 Ubuntu x86_64 | `72421a9b15dd7048d9872b4a63b4fff21d818718` | 1 | canonical | Counterexample | `0CC5873F7D71` / `4355A46B19D3` |
| `slice51-p00-t19-accepted-bad-magic` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p00_t19::accepted_bad_magic KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `72421a9b15dd7048d9872b4a63b4fff21d818718` | 0 | canonical | - | `CCC6B45FECDD` / `9A271F2A916B` |
| `slice51-p00-t19-accepted-bad-reserved` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p00_t19::accepted_bad_reserved KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `72421a9b15dd7048d9872b4a63b4fff21d818718` | 0 | canonical | - | `015C8A4238C0` / `9A271F2A916B` |
| `slice51-p00-t19-accepted-bad-version` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p00_t19::accepted_bad_version KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `72421a9b15dd7048d9872b4a63b4fff21d818718` | 0 | canonical | - | `638A02379E61` / `9A271F2A916B` |
| `slice51-p00-t19-accepted-declared-length` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p00_t19::accepted_declared_length KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `72421a9b15dd7048d9872b4a63b4fff21d818718` | 0 | canonical | - | `88042697693A` / `9A271F2A916B` |
| `slice51-p00-t19-accepted-truncated-payload-or-crc` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p00_t19::accepted_truncated_payload_or_crc KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `72421a9b15dd7048d9872b4a63b4fff21d818718` | 0 | canonical | - | `35C7EE2DD11B` / `9A271F2A916B` |
| `slice51-p00-t19-first-bad-checksum` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p00_t19::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `72421a9b15dd7048d9872b4a63b4fff21d818718` | 0 | canonical | - | `2E34CCA4CB92` / `9A271F2A916B` |
| `slice51-p00-t19-first-sequence-gap` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p00_t19::first_sequence_gap KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `72421a9b15dd7048d9872b4a63b4fff21d818718` | 0 | canonical | - | `5D2975F57884` / `9A271F2A916B` |
| `slice51-p01-t19-accepted-bad-magic` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p01_t19::accepted_bad_magic KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `72421a9b15dd7048d9872b4a63b4fff21d818718` | 0 | canonical | - | `A60C80BA83F4` / `9A271F2A916B` |
| `slice51-p01-t19-accepted-bad-reserved` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p01_t19::accepted_bad_reserved KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `72421a9b15dd7048d9872b4a63b4fff21d818718` | 0 | canonical | - | `9E62CE85E8A4` / `9A271F2A916B` |
| `slice51-p01-t19-accepted-bad-version` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p01_t19::accepted_bad_version KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `72421a9b15dd7048d9872b4a63b4fff21d818718` | 0 | canonical | - | `92CA998B12EA` / `9A271F2A916B` |
| `slice51-p01-t19-accepted-declared-length` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p01_t19::accepted_declared_length KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `72421a9b15dd7048d9872b4a63b4fff21d818718` | 0 | canonical | - | `B30133862096` / `9A271F2A916B` |
| `slice51-p01-t19-accepted-truncated-payload-or-crc` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p01_t19::accepted_truncated_payload_or_crc KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `72421a9b15dd7048d9872b4a63b4fff21d818718` | 0 | canonical | - | `D766DEB1926E` / `9A271F2A916B` |
| `slice51-p01-t19-first-bad-checksum` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p01_t19::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `72421a9b15dd7048d9872b4a63b4fff21d818718` | 0 | canonical | - | `E249BCFDF47C` / `9A271F2A916B` |
| `slice51-p01-t19-first-sequence-gap` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p01_t19::first_sequence_gap KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `72421a9b15dd7048d9872b4a63b4fff21d818718` | 0 | canonical | - | `309F1196C157` / `9A271F2A916B` |
| `slice51-p02-t19-accepted-bad-magic` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p02_t19::accepted_bad_magic KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `72421a9b15dd7048d9872b4a63b4fff21d818718` | 0 | canonical | - | `B4279FAD0D87` / `9A271F2A916B` |
| `slice51-p02-t19-accepted-bad-reserved` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p02_t19::accepted_bad_reserved KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `72421a9b15dd7048d9872b4a63b4fff21d818718` | 0 | canonical | - | `2FCE6A2A9968` / `9A271F2A916B` |
| `slice51-p02-t19-accepted-bad-version` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p02_t19::accepted_bad_version KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `72421a9b15dd7048d9872b4a63b4fff21d818718` | 0 | canonical | - | `CF58F53BB109` / `9A271F2A916B` |
| `slice51-p02-t19-accepted-declared-length` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p02_t19::accepted_declared_length KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `72421a9b15dd7048d9872b4a63b4fff21d818718` | 0 | canonical | - | `3136A258A89C` / `9A271F2A916B` |
| `slice51-p02-t19-accepted-truncated-payload-or-crc` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p02_t19::accepted_truncated_payload_or_crc KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `72421a9b15dd7048d9872b4a63b4fff21d818718` | 0 | canonical | - | `17FA46D791C5` / `9A271F2A916B` |
| `slice51-p02-t19-first-bad-checksum` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p02_t19::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `72421a9b15dd7048d9872b4a63b4fff21d818718` | 0 | canonical | - | `98D2FC18A8F4` / `9A271F2A916B` |
| `slice51-p02-t19-first-sequence-gap` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p02_t19::first_sequence_gap KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `72421a9b15dd7048d9872b4a63b4fff21d818718` | 0 | canonical | - | `F217DCF5D355` / `9A271F2A916B` |
| `slice51-p03-t19-accepted-bad-magic` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p03_t19::accepted_bad_magic KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `72421a9b15dd7048d9872b4a63b4fff21d818718` | 0 | canonical | - | `DC01F4B302A2` / `9A271F2A916B` |
| `slice51-p03-t19-accepted-bad-reserved` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p03_t19::accepted_bad_reserved KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `72421a9b15dd7048d9872b4a63b4fff21d818718` | 0 | canonical | - | `12C1BFB8EB94` / `9A271F2A916B` |
| `slice51-p03-t19-accepted-bad-version` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p03_t19::accepted_bad_version KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `72421a9b15dd7048d9872b4a63b4fff21d818718` | 0 | canonical | - | `8AFB57B60A76` / `9A271F2A916B` |
| `slice51-p03-t19-accepted-declared-length` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p03_t19::accepted_declared_length KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `72421a9b15dd7048d9872b4a63b4fff21d818718` | 0 | canonical | - | `1B3A5EC22BD3` / `9A271F2A916B` |
| `slice51-p03-t19-accepted-truncated-payload-or-crc` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p03_t19::accepted_truncated_payload_or_crc KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `72421a9b15dd7048d9872b4a63b4fff21d818718` | 0 | canonical | - | `8873F10EE39D` / `9A271F2A916B` |
| `slice51-p03-t19-first-bad-checksum` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p03_t19::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `72421a9b15dd7048d9872b4a63b4fff21d818718` | 0 | canonical | - | `52DA56D9B3EA` / `9A271F2A916B` |
| `slice51-p03-t19-first-sequence-gap` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p03_t19::first_sequence_gap KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `72421a9b15dd7048d9872b4a63b4fff21d818718` | 0 | canonical | - | `0FFEF170FFE5` / `9A271F2A916B` |
| `slice51-postrevert-p03-t19-accepted-declared-length` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p03_t19::accepted_declared_length KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `72421a9b15dd7048d9872b4a63b4fff21d818718` | 0 | canonical | - | `0510B284CED2` / `9A271F2A916B` |
| `slice51-regression-p05-t08-first-accepted` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p05_t08::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `72421a9b15dd7048d9872b4a63b4fff21d818718` | 0 | canonical | - | `D87006576871` / `9A271F2A916B` |
| `slice51-regression-p08-t14-first-accepted` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p08_t14::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `72421a9b15dd7048d9872b4a63b4fff21d818718` | 0 | canonical | - | `A59A9AC491B7` / `9A271F2A916B` |
| `slice51-regression-p11-t00-first-accepted` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p11_t00::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `72421a9b15dd7048d9872b4a63b4fff21d818718` | 0 | canonical | - | `04E4120A4993` / `9A271F2A916B` |
| `slice51-regression-p12-t00-first-accepted` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p12_t00::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `72421a9b15dd7048d9872b4a63b4fff21d818718` | 0 | canonical | - | `62464C4025E1` / `9A271F2A916B` |
| `slice51-regression-p12-t00-first-bad-checksum` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p12_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `72421a9b15dd7048d9872b4a63b4fff21d818718` | 0 | canonical | - | `55F9946D632C` / `9A271F2A916B` |
| `slice51-regression-p12-t00-first-sequence-gap` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p12_t00::first_sequence_gap KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `72421a9b15dd7048d9872b4a63b4fff21d818718` | 0 | canonical | - | `595E78762306` / `9A271F2A916B` |
| `slice51-slice20-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p20_t04::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `72421a9b15dd7048d9872b4a63b4fff21d818718` | 0 | canonical | - | `1E1D1CED6B98` / `9A271F2A916B` |
| `slice51-slice21-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p00_t16::accepted_declared_length KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `72421a9b15dd7048d9872b4a63b4fff21d818718` | 0 | canonical | - | `CCD1EAB40064` / `9A271F2A916B` |
| `slice51-slice22-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p01_t17::accepted_bad_version KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `72421a9b15dd7048d9872b4a63b4fff21d818718` | 0 | canonical | - | `2D0E5A0B9537` / `9A271F2A916B` |
| `slice51-slice23-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p05_t07::first_sequence_gap KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `72421a9b15dd7048d9872b4a63b4fff21d818718` | 0 | canonical | - | `216CEABB97AE` / `9A271F2A916B` |
| `slice51-slice24-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p01_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `72421a9b15dd7048d9872b4a63b4fff21d818718` | 0 | canonical | - | `F68A077FBF90` / `9A271F2A916B` |
| `slice51-slice25-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p02_t00::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `72421a9b15dd7048d9872b4a63b4fff21d818718` | 0 | canonical | - | `F2D5B0F4DCCE` / `9A271F2A916B` |
| `slice51-slice26-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=proofs::replay_class_payload24_outcomes::accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `72421a9b15dd7048d9872b4a63b4fff21d818718` | 0 | canonical | - | `CD0F415E80A2` / `9A271F2A916B` |
| `slice51-slice27-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p03_t00::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `72421a9b15dd7048d9872b4a63b4fff21d818718` | 0 | canonical | - | `5523BE803889` / `9A271F2A916B` |
| `slice51-slice28-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p04_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `72421a9b15dd7048d9872b4a63b4fff21d818718` | 0 | canonical | - | `3213EF8EAB75` / `9A271F2A916B` |
| `slice51-slice29-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p05_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `72421a9b15dd7048d9872b4a63b4fff21d818718` | 0 | canonical | - | `9C49E0D4A6E6` / `9A271F2A916B` |
| `slice51-slice30-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p06_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `72421a9b15dd7048d9872b4a63b4fff21d818718` | 0 | canonical | - | `476B171533FE` / `9A271F2A916B` |
| `slice51-slice31-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p07_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `72421a9b15dd7048d9872b4a63b4fff21d818718` | 0 | canonical | - | `F30AB3216294` / `9A271F2A916B` |
| `slice51-slice32-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p08_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `72421a9b15dd7048d9872b4a63b4fff21d818718` | 0 | canonical | - | `F27217F24D25` / `9A271F2A916B` |
| `slice51-slice33-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p09_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `72421a9b15dd7048d9872b4a63b4fff21d818718` | 0 | canonical | - | `889A4B94D0E6` / `9A271F2A916B` |
| `slice51-slice34-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p10_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `72421a9b15dd7048d9872b4a63b4fff21d818718` | 0 | canonical | - | `64EE8020B3D2` / `9A271F2A916B` |
| `slice51-slice35-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p11_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `72421a9b15dd7048d9872b4a63b4fff21d818718` | 0 | canonical | - | `841FE282B081` / `9A271F2A916B` |
| `slice51-slice36-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p12_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `72421a9b15dd7048d9872b4a63b4fff21d818718` | 0 | canonical | - | `B8DA2432AEEC` / `9A271F2A916B` |
| `slice51-slice37-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p12_t00::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `72421a9b15dd7048d9872b4a63b4fff21d818718` | 0 | canonical | - | `130E8D42B78A` / `9A271F2A916B` |
| `slice51-slice38-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p13_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `72421a9b15dd7048d9872b4a63b4fff21d818718` | 0 | canonical | - | `B64D9B553910` / `9A271F2A916B` |
| `slice51-slice39-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p14_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `72421a9b15dd7048d9872b4a63b4fff21d818718` | 0 | canonical | - | `79F1D63F62E1` / `9A271F2A916B` |
| `slice51-slice47-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p15_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `72421a9b15dd7048d9872b4a63b4fff21d818718` | 0 | canonical | - | `9F6981ED9538` / `9A271F2A916B` |
| `slice51-slice48-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p01_t08::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `72421a9b15dd7048d9872b4a63b4fff21d818718` | 0 | canonical | - | `E46B3045A25D` / `9A271F2A916B` |
| `slice51-slice49-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p04_t14::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `72421a9b15dd7048d9872b4a63b4fff21d818718` | 0 | canonical | - | `A3650D35BA1A` / `9A271F2A916B` |
| `slice51-slice50-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p22_t00::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `72421a9b15dd7048d9872b4a63b4fff21d818718` | 0 | canonical | - | `7188EF6002C1` / `9A271F2A916B` |
| `mutation-native-baseline` | `mise run test-formal` | Pass | Windows x64 | `72421a9b15dd7048d9872b4a63b4fff21d818718` | 0 | canonical | - | `2011E1357490` / `9A271F2A916B` |
| `mutation-native-mutant` | `mise run test-formal` | Fail | Windows x64 | `72421a9b15dd7048d9872b4a63b4fff21d818718` | 101 | canonical | mutation detected | `B7E7158EDF51` / `39B8DC3FC8B4` |
| `mutation-native-postrevert` | `mise run test-formal` | Pass | Windows x64 | `72421a9b15dd7048d9872b4a63b4fff21d818718` | 0 | canonical | - | `A9F630E942ED` / `9A271F2A916B` |

### Fixed-point and dirty-worktree measurement

canonical Kani/native lane は measurement surface を commit 済み HEAD `72421a9b15dd7048d9872b4a63b4fff21d818718` に固定して実行した。verified head `72421a9b15dd7048d9872b4a63b4fff21d818718` 以降に積まれる commit は evidence/docs-only であり、measurement surface diff は lane head から final PR head まで empty である。final PR head の SHA は本ファイルに埋め込めないため本 PR の headRefOid を正本とし、final PR head で lane を実行したとは主張しない。mutation mutant だけは意図的な dirty-worktree measurementで、baseline/revert/mutant を hash で区別する。lane head から verified head までの commit chain は次のとおりである。

```text
none
```

verified head 以降の commit chain（この本文を確定する commit を除く）は次のとおりであり、いずれも evidence/docs-only で measurement surface を変更しない。

```text
cf1b4619 test(verification): slice51 Kani/native/mutation 証拠と docs を確定する
```

measurement surface diff の exact command と結果は次のとおりである。`empty` は差分なしを意味する。final PR head で同じ command を実行しても empty である。

```text
$ git diff --name-only 72421a9b15dd7048d9872b4a63b4fff21d818718..HEAD -- crates/synvelis-gateway/src/journal.rs crates/synvelis-gateway/tests/formal_journal/ tools/run-formal-kani.mjs mise.toml mise.ci.toml Cargo.toml Cargo.lock
empty
```

### Mutation

`M-SV659-GATEWAY-PAYLOAD-COPY-SLICE51` verdict: `killed`。native `mise run test-formal` と `trailing::outcomes::p03_t19::accepted_declared_length` selective Kani の両方で検出し、byte-exact revert 後の再 Pass 条件を `mutation-runs.jsonl` で確認した。実行できない条件があった場合は verdict を killed にしない。

### Cost note

新規28 child では cost spike・external timeout は観測されていない。予防的 solver 変更はない。全 lane を serial（KANI_JOBS=1・同時1 stream）で実行し、rerun・control 比較・solver probe は発生しなかった。

### 残件

- K-GJ-01 全域は Required / NotRun で、T=1〜T=13 の大半と T=16〜T=18 の header-only 残り、T=20〜T=24 の second-frame 領域に残余 parent がある（short-tail 残 213 件、header-only T16〜T19 残 20 件）。T=19 系列は本 slice で完結、T=0 系列は slice50（PR #981、merge 済み）、T=14 系列は slice49（PR #980、merge 済み）、T=8 系列は slice48（PR #979、merge 済み）、T=15 系列は slice34 で完結済み。全域 Sync Commit は更新しない。
- 4 parent は medium cost risk。cost の支配因と runner full cause classifier、exact peak memory 計測、solver CLI 入口は lease 外残件である。
- coverage accounting は slice50 merged coverage（557/261/296、PR #981 取込済み）を baseline に 581/289/292 へ更新済み。target audit の freeze 記録は同 base 9d467a27 のものとして保持する。
- docs index は Coordinator が統合時に整備する。
