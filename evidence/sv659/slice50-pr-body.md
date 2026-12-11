Refs #659

## Why

K-GJ-01 の trailing fixed-length short-tail 分解を進め、slice49 merge 後に coverage 上 Required/NotRun のまま残っていた T=0 系列（P00〜P24、P23 は直接 Pass）の最後の7 parent `p22_t00`、`p21_t00`、`p20_t00`、`p19_t00`、`p18_t00`、`p17_t00`、`p16_t00` を coverage-preserving に first outcome shard へ置き換える。T=0 系列はこれで完結する。slice48（PR #979、T=8 系列）と slice49（PR #980、T=14 系列）は merge 済みで、本 slice はその merge head ec608f13 を base として lane を実行した。対象 parent は重複しない。Issue #659 は umbrella なので、この PR では close しない。

## What changed

- `short_tail_outcomes!` macro invocation を7件追加した。helper、oracle、wire format、wire 検査順、production seam、`unwind=48` は変更していない。
- 21 child shard は各 parent の `first_bad_checksum`、`first_sequence_gap`、`first_accepted`。accepted expectation は `p22_t00`=CleanEnd/prefix 42/records 1、`p21_t00`=prefix 41、`p20_t00`=prefix 40、`p19_t00`=prefix 39、`p18_t00`=prefix 38、`p17_t00`=prefix 37、`p16_t00`=prefix 36。
- coverage accounting は baseline 543 rows・240 Pass / 303 Required-or-NotRun / 0 Fail（slice49 merged coverage）から、557 rows・261 Pass / 296 Required-or-NotRun / 0 Fail になった。short-tail Required/NotRun 残数は 213 件。
- solver attribute、solver 導入、runner、CI、mise、依存、docs index の変更はない。

## Scope

編集範囲は `crates/synvelis-gateway/tests/formal_journal/`、`docs/specs/formal-verification.md`、`docs/designs/issue-659-verification-redesign.md`、`docs/test-specs/issue-659-verification-redesign.md`、`evidence/sv659/`、`crates/synvelis-gateway/src/journal.rs` の mutation 一時差分だけである。`journal.rs` の恒久 diff はなく、mutation 用差分は byte-exact revert 済み。lease deviation はない。

## Blast Radius

影響は Kani harness の追加と証跡・検証 docs に限られる。製品実行経路、wire 契約、Authorization/Recording/Recovery 契約、Sync Commit は変更しない。K-GJ-01 全域、44 byte 超、cap 近傍、file/FS/recovery、製品全体保証は未証明のまま残る。coverage は本 PR の evidence で 557 rows・261 Pass / 296 Required-or-NotRun / 0 Fail へ更新済み。

## Verification

ローカル検証は worker 実測である。統合検証は merge後の対象 SHA に対する CI 証拠であり、本 PR の local Pass を統合受入へ転用しない。branch `scarecrow173/sv659-slice50` の verified head は `93a4a6e904e4a82312f430e259015772ede45f32`（lane 証拠を確定した HEAD）。final PR head は verified head に evidence/docs-only commit を積んだ branch tip であり、その SHA は本 PR の headRefOid を正本とする（本ファイルは自己 commit の SHA を埋め込めない）。`ci.yml` は workflow_dispatch 専用で pull_request/push trigger がないため branch CI checks は起動していない。手動 dispatch は routine gate にせず、main 検証は Daily CI に委譲する。

### pstack Verification

- Runtime Verification: native `fmt-check`/`check`/`lint`/`test`/`test-formal` の実走結果を lane table に記録する。`mise run fmt-check` は今回 exit 0 で Pass した。
- Formal Verification: 新規21 child は default CaDiCaL、36 regression exact filter は canonical selective Kani で実走した結果を lane table に記録する。既存の p12_t00 first_accepted regression 2 lane は slice37 由来の kissat attribute を使う。slice50 で solver 変更はなく、timeout/inconclusive は Pass にしない。

### Lane disclosure

mismatch 0 が必要な ledger/raw log/exit artifact 機械照合の結果は `0` 件。全 lane の詳細な raw artifact と process monitor artifact は `evidence/sv659/` にある。digest は SHA-256 の先頭12桁。

| lane id | command | verdict | OS/arch | start HEAD | exit | class | reason | raw/exit digest |
| --- | --- | --- | --- | --- | ---: | --- | --- | --- |
| `native-fmt-check` | `mise run fmt-check` | Pass | Windows x64 | `93a4a6e904e4a82312f430e259015772ede45f32` | 0 | canonical | - | `2A0EC8500286` / `9A271F2A916B` |
| `native-fmt-aux` | `mise exec -- cargo fmt -p synvelis-gateway -- --check` | Pass | Windows x64 | `93a4a6e904e4a82312f430e259015772ede45f32` | 0 | auxiliary | - | `C0D3E18A6BEA` / `9A271F2A916B` |
| `native-check` | `mise run check synvelis-gateway` | Pass | Windows x64 | `93a4a6e904e4a82312f430e259015772ede45f32` | 0 | canonical | - | `E9B1D7D5344A` / `9A271F2A916B` |
| `native-lint` | `mise run lint synvelis-gateway` | Pass | Windows x64 | `93a4a6e904e4a82312f430e259015772ede45f32` | 0 | canonical | - | `574E1E51D032` / `9A271F2A916B` |
| `native-test` | `mise run test synvelis-gateway` | Pass | Windows x64 | `93a4a6e904e4a82312f430e259015772ede45f32` | 0 | canonical | - | `2325F93549FE` / `9A271F2A916B` |
| `native-test-formal` | `mise run test-formal` | Pass | Windows x64 | `93a4a6e904e4a82312f430e259015772ede45f32` | 0 | canonical | - | `ACA04EEA6C51` / `9A271F2A916B` |
| `native-prek` | `mise exec -- prek run --all-files` | Pass | Windows x64 | `93a4a6e904e4a82312f430e259015772ede45f32` | 0 | canonical | - | `60C79C118D4E` / `9A271F2A916B` |
| `slice50-bad-header` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=replay_partition_bad_header_bounded KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `93a4a6e904e4a82312f430e259015772ede45f32` | 0 | canonical | - | `386D17781E96` / `9A271F2A916B` |
| `slice50-class-p00-bad-checksum` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=proofs::replay_class_payload00_outcomes::bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `93a4a6e904e4a82312f430e259015772ede45f32` | 0 | canonical | - | `54B5678DFC76` / `9A271F2A916B` |
| `slice50-exact-len00-single` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=proofs::replay_exact_len00_bounded KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `93a4a6e904e4a82312f430e259015772ede45f32` | 0 | canonical | - | `9CF9306933B0` / `9A271F2A916B` |
| `slice50-exact-len01-single` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=proofs::replay_exact_len01_bounded KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `93a4a6e904e4a82312f430e259015772ede45f32` | 0 | canonical | - | `CA4C87D3613B` / `9A271F2A916B` |
| `slice50-incomplete-first` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=replay_partition_incomplete_first_frame_bounded KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `93a4a6e904e4a82312f430e259015772ede45f32` | 0 | canonical | - | `3683E8F0B6AB` / `9A271F2A916B` |
| `slice50-kgj02` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=encode_replay_roundtrip_bounded KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `93a4a6e904e4a82312f430e259015772ede45f32` | 0 | canonical | - | `9BB6CEC914A8` / `9A271F2A916B` |
| `slice50-kgj03` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=nonzero_seq_is_gap_bounded KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `93a4a6e904e4a82312f430e259015772ede45f32` | 0 | canonical | - | `5695135F75AE` / `9A271F2A916B` |
| `slice50-mutant-p22-t00-first-accepted` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p22_t00::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Fail | Windows x64 host / WSL2 Ubuntu x86_64 | `93a4a6e904e4a82312f430e259015772ede45f32` | 1 | canonical | Counterexample | `FBC44DD62AE8` / `4355A46B19D3` |
| `slice50-p16-t00-first-accepted` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p16_t00::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `93a4a6e904e4a82312f430e259015772ede45f32` | 0 | canonical | - | `EDC79E320E41` / `9A271F2A916B` |
| `slice50-p16-t00-first-bad-checksum` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p16_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `93a4a6e904e4a82312f430e259015772ede45f32` | 0 | canonical | - | `7B84914CFCE8` / `9A271F2A916B` |
| `slice50-p16-t00-first-sequence-gap` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p16_t00::first_sequence_gap KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `93a4a6e904e4a82312f430e259015772ede45f32` | 0 | canonical | - | `162737BB8D1C` / `9A271F2A916B` |
| `slice50-p17-t00-first-accepted` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p17_t00::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `93a4a6e904e4a82312f430e259015772ede45f32` | 0 | canonical | - | `5C2FDE5B6365` / `9A271F2A916B` |
| `slice50-p17-t00-first-bad-checksum` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p17_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `93a4a6e904e4a82312f430e259015772ede45f32` | 0 | canonical | - | `C917F2C1AA20` / `9A271F2A916B` |
| `slice50-p17-t00-first-sequence-gap` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p17_t00::first_sequence_gap KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `93a4a6e904e4a82312f430e259015772ede45f32` | 0 | canonical | - | `BA49C6C6E9DF` / `9A271F2A916B` |
| `slice50-p18-t00-first-accepted` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p18_t00::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `93a4a6e904e4a82312f430e259015772ede45f32` | 0 | canonical | - | `61F8EE1C3B40` / `9A271F2A916B` |
| `slice50-p18-t00-first-bad-checksum` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p18_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `93a4a6e904e4a82312f430e259015772ede45f32` | 0 | canonical | - | `4929D7453464` / `9A271F2A916B` |
| `slice50-p18-t00-first-sequence-gap` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p18_t00::first_sequence_gap KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `93a4a6e904e4a82312f430e259015772ede45f32` | 0 | canonical | - | `81A05FB18672` / `9A271F2A916B` |
| `slice50-p19-t00-first-accepted` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p19_t00::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `93a4a6e904e4a82312f430e259015772ede45f32` | 0 | canonical | - | `344753AC75E4` / `9A271F2A916B` |
| `slice50-p19-t00-first-bad-checksum` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p19_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `93a4a6e904e4a82312f430e259015772ede45f32` | 0 | canonical | - | `A80D5249AFDA` / `9A271F2A916B` |
| `slice50-p19-t00-first-sequence-gap` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p19_t00::first_sequence_gap KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `93a4a6e904e4a82312f430e259015772ede45f32` | 0 | canonical | - | `4444A3023585` / `9A271F2A916B` |
| `slice50-p20-t00-first-accepted` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p20_t00::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `93a4a6e904e4a82312f430e259015772ede45f32` | 0 | canonical | - | `0C44CA45E542` / `9A271F2A916B` |
| `slice50-p20-t00-first-bad-checksum` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p20_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `93a4a6e904e4a82312f430e259015772ede45f32` | 0 | canonical | - | `B2BDB49C93BB` / `9A271F2A916B` |
| `slice50-p20-t00-first-sequence-gap` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p20_t00::first_sequence_gap KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `93a4a6e904e4a82312f430e259015772ede45f32` | 0 | canonical | - | `32C966B1509C` / `9A271F2A916B` |
| `slice50-p21-t00-first-accepted` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p21_t00::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `93a4a6e904e4a82312f430e259015772ede45f32` | 0 | canonical | - | `B68B58F08D3E` / `9A271F2A916B` |
| `slice50-p21-t00-first-bad-checksum` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p21_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `93a4a6e904e4a82312f430e259015772ede45f32` | 0 | canonical | - | `8870AD139294` / `9A271F2A916B` |
| `slice50-p21-t00-first-sequence-gap` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p21_t00::first_sequence_gap KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `93a4a6e904e4a82312f430e259015772ede45f32` | 0 | canonical | - | `D1B5AFE17264` / `9A271F2A916B` |
| `slice50-p22-t00-first-accepted` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p22_t00::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `93a4a6e904e4a82312f430e259015772ede45f32` | 0 | canonical | - | `22037036D655` / `9A271F2A916B` |
| `slice50-p22-t00-first-bad-checksum` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p22_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `93a4a6e904e4a82312f430e259015772ede45f32` | 0 | canonical | - | `2DC3B1E75A47` / `9A271F2A916B` |
| `slice50-p22-t00-first-sequence-gap` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p22_t00::first_sequence_gap KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `93a4a6e904e4a82312f430e259015772ede45f32` | 0 | canonical | - | `B19023D5EE21` / `9A271F2A916B` |
| `slice50-postrevert-p22-t00-first-accepted` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p22_t00::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `93a4a6e904e4a82312f430e259015772ede45f32` | 0 | canonical | - | `FC112C111060` / `9A271F2A916B` |
| `slice50-regression-p05-t08-first-accepted` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p05_t08::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `93a4a6e904e4a82312f430e259015772ede45f32` | 0 | canonical | - | `3D3A843435DB` / `9A271F2A916B` |
| `slice50-regression-p08-t14-first-accepted` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p08_t14::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `93a4a6e904e4a82312f430e259015772ede45f32` | 0 | canonical | - | `71AB7140BE0E` / `9A271F2A916B` |
| `slice50-regression-p11-t00-first-accepted` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p11_t00::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `93a4a6e904e4a82312f430e259015772ede45f32` | 0 | canonical | - | `9A4B46BFBC93` / `9A271F2A916B` |
| `slice50-regression-p12-t00-first-accepted` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p12_t00::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `93a4a6e904e4a82312f430e259015772ede45f32` | 0 | canonical | - | `9725B8B2F244` / `9A271F2A916B` |
| `slice50-regression-p12-t00-first-bad-checksum` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p12_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `93a4a6e904e4a82312f430e259015772ede45f32` | 0 | canonical | - | `56C3BBE2E68C` / `9A271F2A916B` |
| `slice50-regression-p12-t00-first-sequence-gap` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p12_t00::first_sequence_gap KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `93a4a6e904e4a82312f430e259015772ede45f32` | 0 | canonical | - | `EF9EF526CA06` / `9A271F2A916B` |
| `slice50-slice20-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p20_t04::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `93a4a6e904e4a82312f430e259015772ede45f32` | 0 | canonical | - | `7B4269191B57` / `9A271F2A916B` |
| `slice50-slice21-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p00_t16::accepted_declared_length KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `93a4a6e904e4a82312f430e259015772ede45f32` | 0 | canonical | - | `22BA1BBA4E70` / `9A271F2A916B` |
| `slice50-slice22-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p01_t17::accepted_bad_version KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `93a4a6e904e4a82312f430e259015772ede45f32` | 0 | canonical | - | `CBE58311F8B8` / `9A271F2A916B` |
| `slice50-slice23-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p05_t07::first_sequence_gap KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `93a4a6e904e4a82312f430e259015772ede45f32` | 0 | canonical | - | `3D27DAF84EAA` / `9A271F2A916B` |
| `slice50-slice24-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p01_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `93a4a6e904e4a82312f430e259015772ede45f32` | 0 | canonical | - | `CED72D01FC89` / `9A271F2A916B` |
| `slice50-slice25-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p02_t00::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `93a4a6e904e4a82312f430e259015772ede45f32` | 0 | canonical | - | `F6BAB804BE8B` / `9A271F2A916B` |
| `slice50-slice26-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=proofs::replay_class_payload24_outcomes::accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `93a4a6e904e4a82312f430e259015772ede45f32` | 0 | canonical | - | `6D9C6097CEB3` / `9A271F2A916B` |
| `slice50-slice27-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p03_t00::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `93a4a6e904e4a82312f430e259015772ede45f32` | 0 | canonical | - | `22019B1445C3` / `9A271F2A916B` |
| `slice50-slice28-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p04_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `93a4a6e904e4a82312f430e259015772ede45f32` | 0 | canonical | - | `A26AE0068769` / `9A271F2A916B` |
| `slice50-slice29-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p05_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `93a4a6e904e4a82312f430e259015772ede45f32` | 0 | canonical | - | `8DED5F514A38` / `9A271F2A916B` |
| `slice50-slice30-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p06_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `93a4a6e904e4a82312f430e259015772ede45f32` | 0 | canonical | - | `0D42C5631B40` / `9A271F2A916B` |
| `slice50-slice31-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p07_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `93a4a6e904e4a82312f430e259015772ede45f32` | 0 | canonical | - | `96EAD19E9884` / `9A271F2A916B` |
| `slice50-slice32-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p08_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `93a4a6e904e4a82312f430e259015772ede45f32` | 0 | canonical | - | `77FA32E28DAE` / `9A271F2A916B` |
| `slice50-slice33-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p09_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `93a4a6e904e4a82312f430e259015772ede45f32` | 0 | canonical | - | `1144BCA939BF` / `9A271F2A916B` |
| `slice50-slice34-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p10_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `93a4a6e904e4a82312f430e259015772ede45f32` | 0 | canonical | - | `E6BD984DFAE3` / `9A271F2A916B` |
| `slice50-slice35-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p11_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `93a4a6e904e4a82312f430e259015772ede45f32` | 0 | canonical | - | `4C8422CAF1F6` / `9A271F2A916B` |
| `slice50-slice36-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p12_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `93a4a6e904e4a82312f430e259015772ede45f32` | 0 | canonical | - | `B5EAB048C0FD` / `9A271F2A916B` |
| `slice50-slice37-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p12_t00::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `93a4a6e904e4a82312f430e259015772ede45f32` | 0 | canonical | - | `92CFDDDE8A65` / `9A271F2A916B` |
| `slice50-slice38-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p13_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `93a4a6e904e4a82312f430e259015772ede45f32` | 0 | canonical | - | `5BD87E85F543` / `9A271F2A916B` |
| `slice50-slice39-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p14_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `93a4a6e904e4a82312f430e259015772ede45f32` | 0 | canonical | - | `59E6EEEA0B81` / `9A271F2A916B` |
| `slice50-slice47-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p15_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `93a4a6e904e4a82312f430e259015772ede45f32` | 0 | canonical | - | `777A6DB4B8B5` / `9A271F2A916B` |
| `slice50-slice48-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p01_t08::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `93a4a6e904e4a82312f430e259015772ede45f32` | 0 | canonical | - | `342CC7E20590` / `9A271F2A916B` |
| `slice50-slice49-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p04_t14::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `93a4a6e904e4a82312f430e259015772ede45f32` | 0 | canonical | - | `D8052071E3E4` / `9A271F2A916B` |
| `mutation-native-baseline` | `mise run test-formal` | Pass | Windows x64 | `93a4a6e904e4a82312f430e259015772ede45f32` | 0 | canonical | - | `B671B7A2904E` / `9A271F2A916B` |
| `mutation-native-mutant` | `mise run test-formal` | Fail | Windows x64 | `93a4a6e904e4a82312f430e259015772ede45f32` | 101 | canonical | mutation detected | `E29CCC0CF296` / `39B8DC3FC8B4` |
| `mutation-native-postrevert` | `mise run test-formal` | Pass | Windows x64 | `93a4a6e904e4a82312f430e259015772ede45f32` | 0 | canonical | - | `FF8C8A4FB929` / `9A271F2A916B` |

### Fixed-point and dirty-worktree measurement

canonical Kani/native lane は measurement surface を commit 済み HEAD `93a4a6e904e4a82312f430e259015772ede45f32` に固定して実行した。verified head `93a4a6e904e4a82312f430e259015772ede45f32` 以降に積まれる commit は evidence/docs-only であり、measurement surface diff は lane head から final PR head まで empty である。final PR head の SHA は本ファイルに埋め込めないため本 PR の headRefOid を正本とし、final PR head で lane を実行したとは主張しない。mutation mutant だけは意図的な dirty-worktree measurementで、baseline/revert/mutant を hash で区別する。lane head から verified head までの commit chain は次のとおりである。

```text
none
```

verified head 以降の commit chain（この本文を確定する commit を除く）は次のとおりであり、いずれも evidence/docs-only で measurement surface を変更しない。

```text
6b0e321a test(verification): slice50 PR 本文生成スクリプトと本文を追加する
782cec6d test(verification): slice50 Kani/native/mutation 証拠と docs を確定する
```

measurement surface diff の exact command と結果は次のとおりである。`empty` は差分なしを意味する。final PR head で同じ command を実行しても empty である。

```text
$ git diff --name-only 93a4a6e904e4a82312f430e259015772ede45f32..HEAD -- crates/synvelis-gateway/src/journal.rs crates/synvelis-gateway/tests/formal_journal/ tools/run-formal-kani.mjs mise.toml mise.ci.toml Cargo.toml Cargo.lock
empty
```

### Mutation

`M-SV659-GATEWAY-PAYLOAD-COPY-SLICE50` verdict: `killed`。native `mise run test-formal` と `trailing::outcomes::p22_t00::first_accepted` selective Kani の両方で検出し、byte-exact revert 後の再 Pass 条件を `mutation-runs.jsonl` で確認した。実行できない条件があった場合は verdict を killed にしない。

### Cost note

新規21 child では cost spike・external timeout は観測されていない。予防的 solver 変更はない。全 lane を serial（KANI_JOBS=1・同時1 stream）で実行し、rerun・control 比較・solver probe は発生しなかった。

### 残件

- K-GJ-01 全域は Required / NotRun で、T=1〜T=13 の大半と T=16〜T=24 の header-only/second-frame 領域に残余 parent がある（short-tail 残 213 件）。T=0 系列は本 slice で完結、T=14 系列は slice49（PR #980、merge 済み）、T=8 系列は slice48（PR #979、merge 済み）、T=15 系列は slice34 で完結済み。全域 Sync Commit は更新しない。
- 7 parent は medium cost risk。cost の支配因と runner full cause classifier、exact peak memory 計測、solver CLI 入口は lease 外残件である。
- coverage accounting は slice49 merged coverage（543/240/303、PR #980 取込済み）を baseline に 557/261/296 へ更新済み。target audit の freeze 記録は同 base ec608f13 のものとして保持する。
- docs index は Coordinator が統合時に整備する。
