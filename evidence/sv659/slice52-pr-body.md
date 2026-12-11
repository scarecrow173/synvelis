Refs #659

## Why

K-GJ-01 の trailing fixed-length short-tail（`T < 16`）分解を進め、slice51 merge 後に coverage 上 Required/NotRun のまま残っていた T=13 系列（P00〜P11、12 parent）を coverage-preserving に outcome shard へ置き換える。T=13 系列はこれで完結系列となる（T=15 は slice34、T=8 は slice48、T=14 は slice49、T=0 は slice50、T=19 header-only は slice51 で完結済み）。slice51（PR #984）は merge 済みで、本 slice はその merge head 52e8bcc8 を base として lane を実行した。対象 parent は重複しない。Issue #659 は umbrella なので、この PR では close しない。

## What changed

- `short_tail_outcomes!` macro invocation を12件追加した。helper、oracle、wire format、wire 検査順、production seam、`unwind=48` は変更していない。
- 36 child shard は各 parent の `first_bad_checksum`、`first_sequence_gap`、`first_accepted`。accepted expectation は prefix=FIRST_END（`p00_t13`=20、`p11_t13`=31）・records 1・stop=TornTail。
- coverage accounting は baseline 581 rows・289 Pass / 292 Required-or-NotRun / 0 Fail（slice51 merged coverage）から、605 rows・325 Pass / 280 Required-or-NotRun / 0 Fail になった。short-tail Required/NotRun 残数は 201 件、header-only（T16〜T19）残数は 20 件。
- solver attribute、solver 導入、runner、CI、mise、依存、docs index の変更はない。

## Scope

編集範囲は `crates/synvelis-gateway/tests/formal_journal/`、`docs/specs/formal-verification.md`、`docs/designs/issue-659-verification-redesign.md`、`docs/test-specs/issue-659-verification-redesign.md`、`evidence/sv659/`、`crates/synvelis-gateway/src/journal.rs` の mutation 一時差分だけである。`journal.rs` の恒久 diff はなく、mutation 用差分は byte-exact revert 済み。lease deviation はない。

## Blast Radius

影響は Kani harness の追加と証跡・検証 docs に限られる。製品実行経路、wire 契約、Authorization/Recording/Recovery 契約、Sync Commit は変更しない。K-GJ-01 全域、44 byte 超、cap 近傍、file/FS/recovery、製品全体保証は未証明のまま残る。coverage は本 PR の evidence で 605 rows・325 Pass / 280 Required-or-NotRun / 0 Fail へ更新済み。

## Verification

ローカル検証は worker 実測である。統合検証は merge後の対象 SHA に対する CI 証拠であり、本 PR の local Pass を統合受入へ転用しない。branch `scarecrow173/sv659-slice52` の verified head は `36e5240b3aa0ec1a869ba408a116c9484f447836`（lane 証拠を確定した HEAD）。final PR head は verified head に evidence/docs-only commit を積んだ branch tip であり、その SHA は本 PR の headRefOid を正本とする（本ファイルは自己 commit の SHA を埋め込めない）。`ci.yml` は workflow_dispatch 専用で pull_request/push trigger がないため branch CI checks は起動していない。手動 dispatch は routine gate にせず、main 検証は Daily CI に委譲する。

### pstack Verification

- Runtime Verification: native `fmt-check`/`check`/`lint`/`test`/`test-formal` の実走結果を lane table に記録する。`mise run fmt-check` は今回 exit 0 で Pass した。
- Formal Verification: 新規36 child は default CaDiCaL、38 regression exact filter は canonical selective Kani で実走した結果を lane table に記録する。既存の p12_t00 first_accepted regression 2 lane は slice37 由来の kissat attribute を使う。slice52 で solver 変更はなく、timeout/inconclusive は Pass にしない。

### Lane disclosure

mismatch 0 が必要な ledger/raw log/exit artifact 機械照合の結果は `0` 件。全 lane の詳細な raw artifact と process monitor artifact は `evidence/sv659/` にある。digest は SHA-256 の先頭12桁。text artifact（`.exit`/`.seconds`/`.metadata.json`）は committed blob bytes（eol=lf）と一致するよう lane runner が LF で書き出しており、rebind 後の mismatch は 0 である。

| lane id | command | verdict | OS/arch | start HEAD | exit | class | reason | raw/exit digest |
| --- | --- | --- | --- | --- | ---: | --- | --- | --- |
| `native-fmt-check` | `mise run fmt-check` | Pass | Windows x64 | `36e5240b3aa0ec1a869ba408a116c9484f447836` | 0 | canonical | - | `D49FDD98C268` / `9A271F2A916B` |
| `native-fmt-aux` | `mise exec -- cargo fmt -p synvelis-gateway -- --check` | Pass | Windows x64 | `36e5240b3aa0ec1a869ba408a116c9484f447836` | 0 | auxiliary | - | `C6B9F06F8D42` / `9A271F2A916B` |
| `native-check` | `mise run check synvelis-gateway` | Pass | Windows x64 | `36e5240b3aa0ec1a869ba408a116c9484f447836` | 0 | canonical | - | `F95DC25F6CCF` / `9A271F2A916B` |
| `native-lint` | `mise run lint synvelis-gateway` | Pass | Windows x64 | `36e5240b3aa0ec1a869ba408a116c9484f447836` | 0 | canonical | - | `8212BEF1F12B` / `9A271F2A916B` |
| `native-test` | `mise run test synvelis-gateway` | Pass | Windows x64 | `36e5240b3aa0ec1a869ba408a116c9484f447836` | 0 | canonical | - | `5F2081EBA56E` / `9A271F2A916B` |
| `native-test-formal` | `mise run test-formal` | Pass | Windows x64 | `36e5240b3aa0ec1a869ba408a116c9484f447836` | 0 | canonical | - | `3E863F8FBB61` / `9A271F2A916B` |
| `native-prek` | `mise exec -- prek run --all-files` | Pass | Windows x64 | `36e5240b3aa0ec1a869ba408a116c9484f447836` | 0 | canonical | - | `B9EE403787BC` / `9A271F2A916B` |
| `slice52-bad-header` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=replay_partition_bad_header_bounded KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `36e5240b3aa0ec1a869ba408a116c9484f447836` | 0 | canonical | - | `3455CD316462` / `9A271F2A916B` |
| `slice52-class-p00-bad-checksum` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=proofs::replay_class_payload00_outcomes::bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `36e5240b3aa0ec1a869ba408a116c9484f447836` | 0 | canonical | - | `7A6B9B90C043` / `9A271F2A916B` |
| `slice52-exact-len00-single` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=proofs::replay_exact_len00_bounded KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `36e5240b3aa0ec1a869ba408a116c9484f447836` | 0 | canonical | - | `2DDDF56396FE` / `9A271F2A916B` |
| `slice52-exact-len01-single` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=proofs::replay_exact_len01_bounded KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `36e5240b3aa0ec1a869ba408a116c9484f447836` | 0 | canonical | - | `47A8EBCCBEFC` / `9A271F2A916B` |
| `slice52-incomplete-first` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=replay_partition_incomplete_first_frame_bounded KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `36e5240b3aa0ec1a869ba408a116c9484f447836` | 0 | canonical | - | `9368E251D4D9` / `9A271F2A916B` |
| `slice52-kgj02` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=encode_replay_roundtrip_bounded KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `36e5240b3aa0ec1a869ba408a116c9484f447836` | 0 | canonical | - | `5C0F6CE325C4` / `9A271F2A916B` |
| `slice52-kgj03` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=nonzero_seq_is_gap_bounded KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `36e5240b3aa0ec1a869ba408a116c9484f447836` | 0 | canonical | - | `0DB94BC9FAF7` / `9A271F2A916B` |
| `slice52-mutant-p11-t13-first-accepted` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p11_t13::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Fail | Windows x64 host / WSL2 Ubuntu x86_64 | `36e5240b3aa0ec1a869ba408a116c9484f447836` | 1 | canonical | Counterexample | `74135E125154` / `4355A46B19D3` |
| `slice52-p00-t13-first-accepted` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p00_t13::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `36e5240b3aa0ec1a869ba408a116c9484f447836` | 0 | canonical | - | `09F40A41F1F4` / `9A271F2A916B` |
| `slice52-p00-t13-first-bad-checksum` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p00_t13::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `36e5240b3aa0ec1a869ba408a116c9484f447836` | 0 | canonical | - | `A37726977C16` / `9A271F2A916B` |
| `slice52-p00-t13-first-sequence-gap` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p00_t13::first_sequence_gap KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `36e5240b3aa0ec1a869ba408a116c9484f447836` | 0 | canonical | - | `5A889839BCF1` / `9A271F2A916B` |
| `slice52-p01-t13-first-accepted` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p01_t13::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `36e5240b3aa0ec1a869ba408a116c9484f447836` | 0 | canonical | - | `5C048E144CEB` / `9A271F2A916B` |
| `slice52-p01-t13-first-bad-checksum` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p01_t13::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `36e5240b3aa0ec1a869ba408a116c9484f447836` | 0 | canonical | - | `C62B688D1A70` / `9A271F2A916B` |
| `slice52-p01-t13-first-sequence-gap` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p01_t13::first_sequence_gap KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `36e5240b3aa0ec1a869ba408a116c9484f447836` | 0 | canonical | - | `502F390370CA` / `9A271F2A916B` |
| `slice52-p02-t13-first-accepted` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p02_t13::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `36e5240b3aa0ec1a869ba408a116c9484f447836` | 0 | canonical | - | `90E0EA9E5702` / `9A271F2A916B` |
| `slice52-p02-t13-first-bad-checksum` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p02_t13::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `36e5240b3aa0ec1a869ba408a116c9484f447836` | 0 | canonical | - | `63DA47FF2669` / `9A271F2A916B` |
| `slice52-p02-t13-first-sequence-gap` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p02_t13::first_sequence_gap KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `36e5240b3aa0ec1a869ba408a116c9484f447836` | 0 | canonical | - | `6320EBE9C4C6` / `9A271F2A916B` |
| `slice52-p03-t13-first-accepted` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p03_t13::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `36e5240b3aa0ec1a869ba408a116c9484f447836` | 0 | canonical | - | `05B09F64698E` / `9A271F2A916B` |
| `slice52-p03-t13-first-bad-checksum` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p03_t13::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `36e5240b3aa0ec1a869ba408a116c9484f447836` | 0 | canonical | - | `3B7F4064C051` / `9A271F2A916B` |
| `slice52-p03-t13-first-sequence-gap` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p03_t13::first_sequence_gap KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `36e5240b3aa0ec1a869ba408a116c9484f447836` | 0 | canonical | - | `B027C1D1469B` / `9A271F2A916B` |
| `slice52-p04-t13-first-accepted` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p04_t13::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `36e5240b3aa0ec1a869ba408a116c9484f447836` | 0 | canonical | - | `204A0EC43F38` / `9A271F2A916B` |
| `slice52-p04-t13-first-bad-checksum` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p04_t13::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `36e5240b3aa0ec1a869ba408a116c9484f447836` | 0 | canonical | - | `7A2A02501EB4` / `9A271F2A916B` |
| `slice52-p04-t13-first-sequence-gap` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p04_t13::first_sequence_gap KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `36e5240b3aa0ec1a869ba408a116c9484f447836` | 0 | canonical | - | `BFFE6596A541` / `9A271F2A916B` |
| `slice52-p05-t13-first-accepted` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p05_t13::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `36e5240b3aa0ec1a869ba408a116c9484f447836` | 0 | canonical | - | `20901B7333CC` / `9A271F2A916B` |
| `slice52-p05-t13-first-bad-checksum` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p05_t13::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `36e5240b3aa0ec1a869ba408a116c9484f447836` | 0 | canonical | - | `0EB5F8427ACB` / `9A271F2A916B` |
| `slice52-p05-t13-first-sequence-gap` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p05_t13::first_sequence_gap KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `36e5240b3aa0ec1a869ba408a116c9484f447836` | 0 | canonical | - | `BCF0D1593BF3` / `9A271F2A916B` |
| `slice52-p06-t13-first-accepted` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p06_t13::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `36e5240b3aa0ec1a869ba408a116c9484f447836` | 0 | canonical | - | `42473A042395` / `9A271F2A916B` |
| `slice52-p06-t13-first-bad-checksum` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p06_t13::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `36e5240b3aa0ec1a869ba408a116c9484f447836` | 0 | canonical | - | `ED54196FBB93` / `9A271F2A916B` |
| `slice52-p06-t13-first-sequence-gap` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p06_t13::first_sequence_gap KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `36e5240b3aa0ec1a869ba408a116c9484f447836` | 0 | canonical | - | `84C3198ABC12` / `9A271F2A916B` |
| `slice52-p07-t13-first-accepted` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p07_t13::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `36e5240b3aa0ec1a869ba408a116c9484f447836` | 0 | canonical | - | `E783A4DE3D85` / `9A271F2A916B` |
| `slice52-p07-t13-first-bad-checksum` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p07_t13::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `36e5240b3aa0ec1a869ba408a116c9484f447836` | 0 | canonical | - | `04A9635B25A5` / `9A271F2A916B` |
| `slice52-p07-t13-first-sequence-gap` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p07_t13::first_sequence_gap KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `36e5240b3aa0ec1a869ba408a116c9484f447836` | 0 | canonical | - | `EA57D2950637` / `9A271F2A916B` |
| `slice52-p08-t13-first-accepted` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p08_t13::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `36e5240b3aa0ec1a869ba408a116c9484f447836` | 0 | canonical | - | `8CEC65F75A13` / `9A271F2A916B` |
| `slice52-p08-t13-first-bad-checksum` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p08_t13::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `36e5240b3aa0ec1a869ba408a116c9484f447836` | 0 | canonical | - | `751C840579CC` / `9A271F2A916B` |
| `slice52-p08-t13-first-sequence-gap` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p08_t13::first_sequence_gap KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `36e5240b3aa0ec1a869ba408a116c9484f447836` | 0 | canonical | - | `CC3F5A2F8A7E` / `9A271F2A916B` |
| `slice52-p09-t13-first-accepted` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p09_t13::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `36e5240b3aa0ec1a869ba408a116c9484f447836` | 0 | canonical | - | `CA82E5CE64A5` / `9A271F2A916B` |
| `slice52-p09-t13-first-bad-checksum` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p09_t13::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `36e5240b3aa0ec1a869ba408a116c9484f447836` | 0 | canonical | - | `D130404749B5` / `9A271F2A916B` |
| `slice52-p09-t13-first-sequence-gap` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p09_t13::first_sequence_gap KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `36e5240b3aa0ec1a869ba408a116c9484f447836` | 0 | canonical | - | `E200E8B3AD3D` / `9A271F2A916B` |
| `slice52-p10-t13-first-accepted` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p10_t13::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `36e5240b3aa0ec1a869ba408a116c9484f447836` | 0 | canonical | - | `15D28477D121` / `9A271F2A916B` |
| `slice52-p10-t13-first-bad-checksum` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p10_t13::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `36e5240b3aa0ec1a869ba408a116c9484f447836` | 0 | canonical | - | `A5D53E6E3A58` / `9A271F2A916B` |
| `slice52-p10-t13-first-sequence-gap` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p10_t13::first_sequence_gap KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `36e5240b3aa0ec1a869ba408a116c9484f447836` | 0 | canonical | - | `04D5E7AF3AB9` / `9A271F2A916B` |
| `slice52-p11-t13-first-accepted` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p11_t13::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `36e5240b3aa0ec1a869ba408a116c9484f447836` | 0 | canonical | - | `B63D5C70B705` / `9A271F2A916B` |
| `slice52-p11-t13-first-bad-checksum` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p11_t13::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `36e5240b3aa0ec1a869ba408a116c9484f447836` | 0 | canonical | - | `C63CBE4765E6` / `9A271F2A916B` |
| `slice52-p11-t13-first-sequence-gap` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p11_t13::first_sequence_gap KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `36e5240b3aa0ec1a869ba408a116c9484f447836` | 0 | canonical | - | `174081CC8719` / `9A271F2A916B` |
| `slice52-postrevert-p11-t13-first-accepted` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p11_t13::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `36e5240b3aa0ec1a869ba408a116c9484f447836` | 0 | canonical | - | `4BA27B293B5B` / `9A271F2A916B` |
| `slice52-regression-p05-t08-first-accepted` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p05_t08::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `36e5240b3aa0ec1a869ba408a116c9484f447836` | 0 | canonical | - | `3CC56A1059E2` / `9A271F2A916B` |
| `slice52-regression-p08-t14-first-accepted` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p08_t14::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `36e5240b3aa0ec1a869ba408a116c9484f447836` | 0 | canonical | - | `AB4BB0984DEA` / `9A271F2A916B` |
| `slice52-regression-p11-t00-first-accepted` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p11_t00::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `36e5240b3aa0ec1a869ba408a116c9484f447836` | 0 | canonical | - | `46B5EA3E05D5` / `9A271F2A916B` |
| `slice52-regression-p12-t00-first-accepted` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p12_t00::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `36e5240b3aa0ec1a869ba408a116c9484f447836` | 0 | canonical | - | `B10BA379A6BF` / `9A271F2A916B` |
| `slice52-regression-p12-t00-first-bad-checksum` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p12_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `36e5240b3aa0ec1a869ba408a116c9484f447836` | 0 | canonical | - | `CCAEC2515D11` / `9A271F2A916B` |
| `slice52-regression-p12-t00-first-sequence-gap` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p12_t00::first_sequence_gap KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `36e5240b3aa0ec1a869ba408a116c9484f447836` | 0 | canonical | - | `3CD7F25C456C` / `9A271F2A916B` |
| `slice52-slice20-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p20_t04::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `36e5240b3aa0ec1a869ba408a116c9484f447836` | 0 | canonical | - | `8850227C6CDD` / `9A271F2A916B` |
| `slice52-slice21-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p00_t16::accepted_declared_length KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `36e5240b3aa0ec1a869ba408a116c9484f447836` | 0 | canonical | - | `9BC6B84FA476` / `9A271F2A916B` |
| `slice52-slice22-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p01_t17::accepted_bad_version KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `36e5240b3aa0ec1a869ba408a116c9484f447836` | 0 | canonical | - | `B9D280AFA0E8` / `9A271F2A916B` |
| `slice52-slice23-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p05_t07::first_sequence_gap KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `36e5240b3aa0ec1a869ba408a116c9484f447836` | 0 | canonical | - | `C88B0BB7AC0F` / `9A271F2A916B` |
| `slice52-slice24-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p01_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `36e5240b3aa0ec1a869ba408a116c9484f447836` | 0 | canonical | - | `2F70E4953AB3` / `9A271F2A916B` |
| `slice52-slice25-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p02_t00::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `36e5240b3aa0ec1a869ba408a116c9484f447836` | 0 | canonical | - | `C808BE3BF607` / `9A271F2A916B` |
| `slice52-slice26-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=proofs::replay_class_payload24_outcomes::accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `36e5240b3aa0ec1a869ba408a116c9484f447836` | 0 | canonical | - | `95196FB7BF6E` / `9A271F2A916B` |
| `slice52-slice27-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p03_t00::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `36e5240b3aa0ec1a869ba408a116c9484f447836` | 0 | canonical | - | `5F5BDA81C7FA` / `9A271F2A916B` |
| `slice52-slice28-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p04_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `36e5240b3aa0ec1a869ba408a116c9484f447836` | 0 | canonical | - | `511F73D17BE9` / `9A271F2A916B` |
| `slice52-slice29-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p05_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `36e5240b3aa0ec1a869ba408a116c9484f447836` | 0 | canonical | - | `6E3F624A2847` / `9A271F2A916B` |
| `slice52-slice30-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p06_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `36e5240b3aa0ec1a869ba408a116c9484f447836` | 0 | canonical | - | `DF1EABE8B8B1` / `9A271F2A916B` |
| `slice52-slice31-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p07_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `36e5240b3aa0ec1a869ba408a116c9484f447836` | 0 | canonical | - | `C4DC37E4AC7D` / `9A271F2A916B` |
| `slice52-slice32-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p08_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `36e5240b3aa0ec1a869ba408a116c9484f447836` | 0 | canonical | - | `03B76C693EB3` / `9A271F2A916B` |
| `slice52-slice33-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p09_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `36e5240b3aa0ec1a869ba408a116c9484f447836` | 0 | canonical | - | `1D101F0F5AA5` / `9A271F2A916B` |
| `slice52-slice34-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p10_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `36e5240b3aa0ec1a869ba408a116c9484f447836` | 0 | canonical | - | `A52B80FDB6BE` / `9A271F2A916B` |
| `slice52-slice35-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p11_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `36e5240b3aa0ec1a869ba408a116c9484f447836` | 0 | canonical | - | `069FF2841C98` / `9A271F2A916B` |
| `slice52-slice36-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p12_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `36e5240b3aa0ec1a869ba408a116c9484f447836` | 0 | canonical | - | `F6DFB963C7E8` / `9A271F2A916B` |
| `slice52-slice37-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p12_t00::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `36e5240b3aa0ec1a869ba408a116c9484f447836` | 0 | canonical | - | `4085D0106281` / `9A271F2A916B` |
| `slice52-slice38-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p13_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `36e5240b3aa0ec1a869ba408a116c9484f447836` | 0 | canonical | - | `445D05171865` / `9A271F2A916B` |
| `slice52-slice39-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p14_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `36e5240b3aa0ec1a869ba408a116c9484f447836` | 0 | canonical | - | `962993EBC9CE` / `9A271F2A916B` |
| `slice52-slice47-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p15_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `36e5240b3aa0ec1a869ba408a116c9484f447836` | 0 | canonical | - | `B2F1A1F74892` / `9A271F2A916B` |
| `slice52-slice48-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p01_t08::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `36e5240b3aa0ec1a869ba408a116c9484f447836` | 0 | canonical | - | `2ABDBE13D45B` / `9A271F2A916B` |
| `slice52-slice49-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p04_t14::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `36e5240b3aa0ec1a869ba408a116c9484f447836` | 0 | canonical | - | `87AD7F3E3224` / `9A271F2A916B` |
| `slice52-slice50-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p22_t00::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `36e5240b3aa0ec1a869ba408a116c9484f447836` | 0 | canonical | - | `E1911F8D6C10` / `9A271F2A916B` |
| `slice52-slice51-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p03_t19::accepted_declared_length KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `36e5240b3aa0ec1a869ba408a116c9484f447836` | 0 | canonical | - | `182F056777EB` / `9A271F2A916B` |
| `slice52-smoke-p00-t13-first-bad-checksum` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p00_t13::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `36e5240b3aa0ec1a869ba408a116c9484f447836` | 0 | canonical | - | `498C150F489F` / `9A271F2A916B` |
| `mutation-native-baseline` | `mise run test-formal` | Pass | Windows x64 | `36e5240b3aa0ec1a869ba408a116c9484f447836` | 0 | canonical | - | `12575DB28F56` / `9A271F2A916B` |
| `mutation-native-mutant` | `mise run test-formal` | Fail | Windows x64 | `36e5240b3aa0ec1a869ba408a116c9484f447836` | 101 | canonical | mutation detected | `447CCC373650` / `39B8DC3FC8B4` |
| `mutation-native-postrevert` | `mise run test-formal` | Pass | Windows x64 | `36e5240b3aa0ec1a869ba408a116c9484f447836` | 0 | canonical | - | `CC61CD80AF67` / `9A271F2A916B` |

### Fixed-point and dirty-worktree measurement

canonical Kani/native lane は measurement surface を commit 済み HEAD `36e5240b3aa0ec1a869ba408a116c9484f447836` に固定して実行した。verified head `36e5240b3aa0ec1a869ba408a116c9484f447836` 以降に積まれる commit は evidence/docs-only であり、measurement surface diff は lane head から final PR head まで empty である。final PR head の SHA は本ファイルに埋め込めないため本 PR の headRefOid を正本とし、final PR head で lane を実行したとは主張しない。mutation mutant だけは意図的な dirty-worktree measurementで、baseline/revert/mutant を hash で区別する。lane head から verified head までの commit chain は次のとおりである。

```text
none
```

verified head 以降の commit chain（この本文を確定する commit を除く）は次のとおりであり、いずれも evidence/docs-only で measurement surface を変更しない。

```text
b223b9e9 test(verification): slice52 Kani/native/mutation 証拠と docs を確定する
```

measurement surface diff の exact command と結果は次のとおりである。`empty` は差分なしを意味する。final PR head で同じ command を実行しても empty である。

```text
$ git diff --name-only 36e5240b3aa0ec1a869ba408a116c9484f447836..HEAD -- crates/synvelis-gateway/src/journal.rs crates/synvelis-gateway/tests/formal_journal/ tools/run-formal-kani.mjs mise.toml mise.ci.toml Cargo.toml Cargo.lock
empty
```

### Mutation

`M-SV659-GATEWAY-PAYLOAD-COPY-SLICE52` verdict: `killed`。native `mise run test-formal` と `trailing::outcomes::p11_t13::first_accepted` selective Kani の両方で検出し、byte-exact revert 後の再 Pass 条件を `mutation-runs.jsonl` で確認した。実行できない条件があった場合は verdict を killed にしない。

### Cost note

新規36 child では cost spike・external timeout は観測されていない。予防的 solver 変更はない。全 lane を serial（KANI_JOBS=1・同時1 stream）で実行し、rerun・control 比較・solver probe は発生しなかった。

### 残件

- K-GJ-01 全域は Required / NotRun で、T=1〜T=12 の short-tail 大半と T=16〜T=18 の header-only 残り、T=20〜T=24 の second-frame 領域に残余 parent がある（short-tail 残 201 件、header-only T16〜T19 残 20 件）。T=13 系列は本 slice で完結、T=19 系列は slice51（PR #984、merge 済み）、T=0 系列は slice50（PR #981、merge 済み）、T=14 系列は slice49（PR #980、merge 済み）、T=8 系列は slice48（PR #979、merge 済み）、T=15 系列は slice34 で完結済み。全域 Sync Commit は更新しない。
- 12 parent は medium cost risk。cost の支配因と runner full cause classifier、exact peak memory 計測、solver CLI 入口は lease 外残件である。
- coverage accounting は slice51 merged coverage（581/289/292、PR #984 取込済み）を baseline に 605/325/280 へ更新済み。target audit の freeze 記録は同 base 52e8bcc8 のものとして保持する。
- docs index は Coordinator が統合時に整備する。
