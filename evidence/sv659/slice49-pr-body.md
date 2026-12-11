Refs #659

## Why

K-GJ-01 の trailing fixed-length short-tail 分解を進め、slice47 後に coverage 上 Required/NotRun のまま残っていた T=14 系列（P00〜P10）の最後の5 parent `p04_t14`、`p03_t14`、`p02_t14`、`p01_t14`、`p00_t14` を coverage-preserving に first outcome shard へ置き換える。T=14 系列はこれで完結する。並行する slice48（PR #979、T=8 系列の残り2 parent）は open/unmerged で本 branch の base に含まれず、対象 parent は重複しない。Issue #659 は umbrella なので、この PR では close しない。

## What changed

- `short_tail_outcomes!` macro invocation を5件追加した。helper、oracle、wire format、wire 検査順、production seam、`unwind=48` は変更していない。
- 15 child shard は各 parent の `first_bad_checksum`、`first_sequence_gap`、`first_accepted`。accepted expectation は `p04_t14`=TornTail/prefix 24/records 1、`p03_t14`=prefix 23、`p02_t14`=prefix 22、`p01_t14`=prefix 21、`p00_t14`=prefix 20。
- coverage accounting は baseline 529 rows・219 Pass / 310 Required-or-NotRun / 0 Fail から、539 rows・234 Pass / 305 Required-or-NotRun / 0 Fail になった。short-tail Required/NotRun 残数は 222 件。
- solver attribute、solver 導入、runner、CI、mise、依存、docs index の変更はない。

## Scope

編集範囲は `crates/synvelis-gateway/tests/formal_journal/`、`docs/specs/formal-verification.md`、`docs/designs/issue-659-verification-redesign.md`、`docs/test-specs/issue-659-verification-redesign.md`、`evidence/sv659/`、`crates/synvelis-gateway/src/journal.rs` の mutation 一時差分だけである。`journal.rs` の恒久 diff はなく、mutation 用差分は byte-exact revert 済み。lease deviation はない。

## Blast Radius

影響は Kani harness の追加と証跡・検証 docs に限られる。製品実行経路、wire 契約、Authorization/Recording/Recovery 契約、Sync Commit は変更しない。K-GJ-01 全域、44 byte 超、cap 近傍、file/FS/recovery、製品全体保証は未証明のまま残る。slice48 merge 後は両 slice が同一 baseline を起点とするため coverage の再計上が必要になる。

## Verification

ローカル検証は worker 実測である。統合検証は merge後の対象 SHA に対する CI 証拠であり、本 PR の local Pass を統合受入へ転用しない。branch `scarecrow173/sv659-slice49` の verified head は `29afb3ebbc7c57bf8a705515ada54b4702c8bd03`（lane 証拠を確定した HEAD）。final PR head は verified head に evidence/docs-only commit を積んだ branch tip であり、その SHA は本 PR の headRefOid を正本とする（本ファイルは自己 commit の SHA を埋め込めない）。`ci.yml` は workflow_dispatch 専用で pull_request/push trigger がないため branch CI checks は起動していない。手動 dispatch は routine gate にせず、main 検証は Daily CI に委譲する。

### pstack Verification

- Runtime Verification: native `fmt-check`/`check`/`lint`/`test`/`test-formal` の実走結果を lane table に記録する。`mise run fmt-check` は今回 exit 0 で Pass した。
- Formal Verification: 新規15 child は default CaDiCaL、34 regression exact filter は canonical selective Kani で実走した結果を lane table に記録する。既存の p12_t00 first_accepted regression 2 lane は slice37 由来の kissat attribute を使う。slice49 で solver 変更はなく、timeout/inconclusive は Pass にしない。

### Lane disclosure

mismatch 0 が必要な ledger/raw log/exit artifact 機械照合の結果は `0` 件。全 lane の詳細な raw artifact と process monitor artifact は `evidence/sv659/` にある。digest は SHA-256 の先頭12桁。

| lane id | command | verdict | OS/arch | start HEAD | exit | class | reason | raw/exit digest |
| --- | --- | --- | --- | --- | ---: | --- | --- | --- |
| `native-fmt-check` | `mise run fmt-check` | Pass | Windows x64 | `07cefc4ff2846ba4652ee99220143a16a7c74a06` | 0 | canonical | - | `D5D417460273` / `9A271F2A916B` |
| `native-fmt-aux` | `mise exec -- cargo fmt -p synvelis-gateway -- --check` | Pass | Windows x64 | `07cefc4ff2846ba4652ee99220143a16a7c74a06` | 0 | auxiliary | - | `263AA30D4B52` / `9A271F2A916B` |
| `native-check` | `mise run check synvelis-gateway` | Pass | Windows x64 | `07cefc4ff2846ba4652ee99220143a16a7c74a06` | 0 | canonical | - | `0A089A5163AA` / `9A271F2A916B` |
| `native-lint` | `mise run lint synvelis-gateway` | Pass | Windows x64 | `07cefc4ff2846ba4652ee99220143a16a7c74a06` | 0 | canonical | - | `3F8B289114DC` / `9A271F2A916B` |
| `native-test` | `mise run test synvelis-gateway` | Pass | Windows x64 | `07cefc4ff2846ba4652ee99220143a16a7c74a06` | 0 | canonical | - | `9229D17193B6` / `9A271F2A916B` |
| `native-test-formal` | `mise run test-formal` | Pass | Windows x64 | `07cefc4ff2846ba4652ee99220143a16a7c74a06` | 0 | canonical | - | `488DED2D03FC` / `9A271F2A916B` |
| `native-prek` | `mise exec -- prek run --all-files` | Pass | Windows x64 | `07cefc4ff2846ba4652ee99220143a16a7c74a06` | 0 | canonical | - | `39A836F51C91` / `9A271F2A916B` |
| `slice49-bad-header` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=replay_partition_bad_header_bounded KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `07cefc4ff2846ba4652ee99220143a16a7c74a06` | 0 | canonical | - | `6E06F4787514` / `13BF7B3039C6` |
| `slice49-class-p00-bad-checksum` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=proofs::replay_class_payload00_outcomes::bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `07cefc4ff2846ba4652ee99220143a16a7c74a06` | 0 | canonical | - | `33FE4F0F18EE` / `13BF7B3039C6` |
| `slice49-exact-len00-single` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=proofs::replay_exact_len00_bounded KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `07cefc4ff2846ba4652ee99220143a16a7c74a06` | 0 | canonical | - | `CD50738CF5B1` / `13BF7B3039C6` |
| `slice49-exact-len01-single` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=proofs::replay_exact_len01_bounded KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `07cefc4ff2846ba4652ee99220143a16a7c74a06` | 0 | canonical | - | `F96BF698C5F4` / `13BF7B3039C6` |
| `slice49-incomplete-first` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=replay_partition_incomplete_first_frame_bounded KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `07cefc4ff2846ba4652ee99220143a16a7c74a06` | 0 | canonical | - | `3AFB5F3F8BCC` / `13BF7B3039C6` |
| `slice49-kgj02` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=encode_replay_roundtrip_bounded KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `07cefc4ff2846ba4652ee99220143a16a7c74a06` | 0 | canonical | - | `30159CB3BDE2` / `13BF7B3039C6` |
| `slice49-kgj03` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=nonzero_seq_is_gap_bounded KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `07cefc4ff2846ba4652ee99220143a16a7c74a06` | 0 | canonical | - | `DDAD6CB23E51` / `13BF7B3039C6` |
| `slice49-mutant-p04-t14-first-accepted` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p04_t14::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Fail | Windows x64 host / WSL2 Ubuntu x86_64 | `07cefc4ff2846ba4652ee99220143a16a7c74a06` | 1 | canonical | Counterexample | `71EDD800A5A3` / `F1B2F6628001` |
| `slice49-p00-t14-first-accepted` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p00_t14::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `07cefc4ff2846ba4652ee99220143a16a7c74a06` | 0 | canonical | - | `76DB687798C0` / `13BF7B3039C6` |
| `slice49-p00-t14-first-bad-checksum` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p00_t14::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `07cefc4ff2846ba4652ee99220143a16a7c74a06` | 0 | canonical | - | `44680D9C3920` / `13BF7B3039C6` |
| `slice49-p00-t14-first-sequence-gap` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p00_t14::first_sequence_gap KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `07cefc4ff2846ba4652ee99220143a16a7c74a06` | 0 | canonical | - | `C39470E0EF52` / `13BF7B3039C6` |
| `slice49-p01-t14-first-accepted` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p01_t14::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `07cefc4ff2846ba4652ee99220143a16a7c74a06` | 0 | canonical | - | `BDECC17D01B1` / `13BF7B3039C6` |
| `slice49-p01-t14-first-bad-checksum` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p01_t14::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `07cefc4ff2846ba4652ee99220143a16a7c74a06` | 0 | canonical | - | `F86AC1AC38BC` / `13BF7B3039C6` |
| `slice49-p01-t14-first-sequence-gap` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p01_t14::first_sequence_gap KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `07cefc4ff2846ba4652ee99220143a16a7c74a06` | 0 | canonical | - | `436F05EC3C41` / `13BF7B3039C6` |
| `slice49-p02-t14-first-accepted` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p02_t14::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `07cefc4ff2846ba4652ee99220143a16a7c74a06` | 0 | canonical | - | `A3D8635BB384` / `13BF7B3039C6` |
| `slice49-p02-t14-first-bad-checksum` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p02_t14::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `07cefc4ff2846ba4652ee99220143a16a7c74a06` | 0 | canonical | - | `E2B2C74EE57E` / `13BF7B3039C6` |
| `slice49-p02-t14-first-sequence-gap` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p02_t14::first_sequence_gap KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `07cefc4ff2846ba4652ee99220143a16a7c74a06` | 0 | canonical | - | `42C5B47998E3` / `13BF7B3039C6` |
| `slice49-p03-t14-first-accepted` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p03_t14::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `07cefc4ff2846ba4652ee99220143a16a7c74a06` | 0 | canonical | - | `D0077461B1D2` / `13BF7B3039C6` |
| `slice49-p03-t14-first-bad-checksum` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p03_t14::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `07cefc4ff2846ba4652ee99220143a16a7c74a06` | 0 | canonical | - | `D6857FEBC049` / `13BF7B3039C6` |
| `slice49-p03-t14-first-sequence-gap` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p03_t14::first_sequence_gap KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `07cefc4ff2846ba4652ee99220143a16a7c74a06` | 0 | canonical | - | `86D4849D2171` / `13BF7B3039C6` |
| `slice49-p04-t14-first-accepted` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p04_t14::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `07cefc4ff2846ba4652ee99220143a16a7c74a06` | 0 | canonical | - | `B14AF4AAF499` / `13BF7B3039C6` |
| `slice49-p04-t14-first-bad-checksum` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p04_t14::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `07cefc4ff2846ba4652ee99220143a16a7c74a06` | 0 | canonical | - | `6A272B96A13D` / `13BF7B3039C6` |
| `slice49-p04-t14-first-sequence-gap` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p04_t14::first_sequence_gap KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `07cefc4ff2846ba4652ee99220143a16a7c74a06` | 0 | canonical | - | `35D05E554AA3` / `13BF7B3039C6` |
| `slice49-postrevert-p04-t14-first-accepted` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p04_t14::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `07cefc4ff2846ba4652ee99220143a16a7c74a06` | 0 | canonical | - | `3A74BB559623` / `13BF7B3039C6` |
| `slice49-regression-p05-t08-first-accepted` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p05_t08::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `07cefc4ff2846ba4652ee99220143a16a7c74a06` | 0 | canonical | - | `63CC99FE32AB` / `13BF7B3039C6` |
| `slice49-regression-p08-t14-first-accepted` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p08_t14::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `07cefc4ff2846ba4652ee99220143a16a7c74a06` | 0 | canonical | - | `235CB46E42FD` / `13BF7B3039C6` |
| `slice49-regression-p11-t00-first-accepted` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p11_t00::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `07cefc4ff2846ba4652ee99220143a16a7c74a06` | 0 | canonical | - | `681B3FA04EFE` / `13BF7B3039C6` |
| `slice49-regression-p12-t00-first-accepted` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p12_t00::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `07cefc4ff2846ba4652ee99220143a16a7c74a06` | 0 | canonical | - | `7BCCDF7AC81A` / `13BF7B3039C6` |
| `slice49-regression-p12-t00-first-bad-checksum` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p12_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `07cefc4ff2846ba4652ee99220143a16a7c74a06` | 0 | canonical | - | `B53C8874DB30` / `13BF7B3039C6` |
| `slice49-regression-p12-t00-first-sequence-gap` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p12_t00::first_sequence_gap KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `07cefc4ff2846ba4652ee99220143a16a7c74a06` | 0 | canonical | - | `000C8F7CCBB4` / `13BF7B3039C6` |
| `slice49-slice20-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p20_t04::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `07cefc4ff2846ba4652ee99220143a16a7c74a06` | 0 | canonical | - | `2EE727DFDF3E` / `13BF7B3039C6` |
| `slice49-slice21-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p00_t16::accepted_declared_length KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `07cefc4ff2846ba4652ee99220143a16a7c74a06` | 0 | canonical | - | `128CB19990EA` / `13BF7B3039C6` |
| `slice49-slice22-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p01_t17::accepted_bad_version KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `07cefc4ff2846ba4652ee99220143a16a7c74a06` | 0 | canonical | - | `01BC537EBB3C` / `13BF7B3039C6` |
| `slice49-slice23-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p05_t07::first_sequence_gap KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `07cefc4ff2846ba4652ee99220143a16a7c74a06` | 0 | canonical | - | `169B0321EF4C` / `13BF7B3039C6` |
| `slice49-slice24-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p01_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `07cefc4ff2846ba4652ee99220143a16a7c74a06` | 0 | canonical | - | `697C63720F4B` / `13BF7B3039C6` |
| `slice49-slice25-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p02_t00::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `07cefc4ff2846ba4652ee99220143a16a7c74a06` | 0 | canonical | - | `501F17584C27` / `13BF7B3039C6` |
| `slice49-slice26-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=proofs::replay_class_payload24_outcomes::accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `07cefc4ff2846ba4652ee99220143a16a7c74a06` | 0 | canonical | - | `8B41E8B3A6AC` / `13BF7B3039C6` |
| `slice49-slice27-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p03_t00::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `07cefc4ff2846ba4652ee99220143a16a7c74a06` | 0 | canonical | - | `133F0BBC3A19` / `13BF7B3039C6` |
| `slice49-slice28-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p04_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `07cefc4ff2846ba4652ee99220143a16a7c74a06` | 0 | canonical | - | `8BACC08FF45E` / `13BF7B3039C6` |
| `slice49-slice29-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p05_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `07cefc4ff2846ba4652ee99220143a16a7c74a06` | 0 | canonical | - | `4098CDD6C5B0` / `13BF7B3039C6` |
| `slice49-slice30-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p06_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `07cefc4ff2846ba4652ee99220143a16a7c74a06` | 0 | canonical | - | `F7702102636A` / `13BF7B3039C6` |
| `slice49-slice31-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p07_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `07cefc4ff2846ba4652ee99220143a16a7c74a06` | 0 | canonical | - | `A6C22B4CF805` / `13BF7B3039C6` |
| `slice49-slice32-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p08_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `07cefc4ff2846ba4652ee99220143a16a7c74a06` | 0 | canonical | - | `171CB189F452` / `13BF7B3039C6` |
| `slice49-slice33-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p09_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `07cefc4ff2846ba4652ee99220143a16a7c74a06` | 0 | canonical | - | `D49DB317D731` / `13BF7B3039C6` |
| `slice49-slice34-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p10_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `07cefc4ff2846ba4652ee99220143a16a7c74a06` | 0 | canonical | - | `00A21DCECDD9` / `13BF7B3039C6` |
| `slice49-slice35-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p11_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `07cefc4ff2846ba4652ee99220143a16a7c74a06` | 0 | canonical | - | `DE3C1FC28B99` / `13BF7B3039C6` |
| `slice49-slice36-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p12_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `07cefc4ff2846ba4652ee99220143a16a7c74a06` | 0 | canonical | - | `01C3ACF5592A` / `13BF7B3039C6` |
| `slice49-slice37-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p12_t00::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `07cefc4ff2846ba4652ee99220143a16a7c74a06` | 0 | canonical | - | `2E4B00285C40` / `13BF7B3039C6` |
| `slice49-slice38-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p13_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `07cefc4ff2846ba4652ee99220143a16a7c74a06` | 0 | canonical | - | `E63E8DBB89E4` / `13BF7B3039C6` |
| `slice49-slice39-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p14_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `07cefc4ff2846ba4652ee99220143a16a7c74a06` | 0 | canonical | - | `E2617A3B5236` / `13BF7B3039C6` |
| `slice49-slice47-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p15_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `07cefc4ff2846ba4652ee99220143a16a7c74a06` | 0 | canonical | - | `501C895B4FF6` / `13BF7B3039C6` |
| `mutation-native-baseline` | `mise run test-formal` | Pass | Windows x64 | `07cefc4ff2846ba4652ee99220143a16a7c74a06` | 0 | canonical | - | `B8C940EDE4D2` / `9A271F2A916B` |
| `mutation-native-mutant` | `mise run test-formal` | Fail | Windows x64 | `07cefc4ff2846ba4652ee99220143a16a7c74a06` | 101 | canonical | mutation detected | `5C6D2AAAFFDD` / `39B8DC3FC8B4` |
| `mutation-native-postrevert` | `mise run test-formal` | Pass | Windows x64 | `07cefc4ff2846ba4652ee99220143a16a7c74a06` | 0 | canonical | - | `16475EB51FA6` / `9A271F2A916B` |

### Fixed-point and dirty-worktree measurement

canonical Kani/native lane は measurement surface を commit 済み HEAD `07cefc4ff2846ba4652ee99220143a16a7c74a06` に固定して実行した。verified head `29afb3ebbc7c57bf8a705515ada54b4702c8bd03` 以降に積まれる commit は evidence/docs-only であり、measurement surface diff は lane head から final PR head まで empty である。final PR head の SHA は本ファイルに埋め込めないため本 PR の headRefOid を正本とし、final PR head で lane を実行したとは主張しない。mutation mutant だけは意図的な dirty-worktree measurementで、baseline/revert/mutant を hash で区別する。lane head から verified head までの commit chain は次のとおりである。

```text
29afb3eb test(verification): slice49 Kani/native/mutation 証拠と docs を確定する
```

verified head 以降の commit chain（この本文を確定する commit を除く）は次のとおりであり、いずれも evidence/docs-only で measurement surface を変更しない。

```text
none
```

measurement surface diff の exact command と結果は次のとおりである。`empty` は差分なしを意味する。final PR head で同じ command を実行しても empty である。

```text
$ git diff --name-only 07cefc4ff2846ba4652ee99220143a16a7c74a06..HEAD -- crates/synvelis-gateway/src/journal.rs crates/synvelis-gateway/tests/formal_journal/ tools/run-formal-kani.mjs mise.toml mise.ci.toml Cargo.toml Cargo.lock
empty
```

### Mutation

`M-SV659-GATEWAY-PAYLOAD-COPY-SLICE49` verdict: `killed`。native `mise run test-formal` と `trailing::outcomes::p04_t14::first_accepted` selective Kani の両方で検出し、byte-exact revert 後の再 Pass 条件を `mutation-runs.jsonl` で確認した。実行できない条件があった場合は verdict を killed にしない。

### Cost note

新規15 child では cost spike・external timeout は観測されていない。予防的 solver 変更はない。regression `slice49-regression-p11-t00-first-accepted` は初回 Fail/Counterexample（VT 116.4s、1/688 checks）を記録したが、同一 harness が slice37/38/39/47 と並行 slice48（同一 base）で Pass していること、serial rerun が Pass したことから、同時稼働していた sibling Kani lane を含む環境要因の疑似失敗と評価した。初回 artifact は `*.attempt1-fail.*` として保全し、dedup 後の verdict のみを coverage/lane 集計に使う。詳細は slice49-report.md の rerun 切り分けを参照。

### 残件

- K-GJ-01 全域は Required / NotRun で、T=0/T=1〜T=13 などに残余 parent がある（short-tail 残 222 件）。T=14 系列は本 slice で完結、T=8 系列は slice48（PR #979、open/unmerged）で完結予定。全域 Sync Commit は更新しない。
- 5 parent は medium cost risk。cost の支配因と runner full cause classifier、exact peak memory 計測、solver CLI 入口は lease 外残件である。
- slice48 merge 後は coverage baseline の再計上が必要である。
- docs index は Coordinator が統合時に整備する。
