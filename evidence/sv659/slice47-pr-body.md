Refs #659

## Why

K-GJ-01 の trailing fixed-length short-tail 分解を進め、slice39 後に残る `p15_t00`、`p02_t08`、`p05_t14` を coverage-preserving に first outcome shard へ置き換える。Issue #659 は umbrella なので、この PR では close しない。

## What changed

- `short_tail_outcomes!` macro invocation を3件追加した。helper、oracle、wire format、wire 検査順、production seam、`unwind=48` は変更していない。
- 9 child shard は `first_bad_checksum`、`first_sequence_gap`、`first_accepted` を各 parent に持つ。accepted expectation は `p15_t00`=CleanEnd/prefix 35/records 1、`p02_t08`=TornTail/prefix 22/records 1、`p05_t14`=TornTail/prefix 25/records 1。
- coverage accounting は baseline 523 rows・210 Pass / 313 Required-or-NotRun / 0 Fail から、529 rows・219 Pass / 310 Required-or-NotRun / 0 Fail になった。
- solver attribute、solver 導入、runner、CI、mise、依存、docs index の変更はない。

## Scope

編集範囲は `crates/synvelis-gateway/tests/formal_journal/`、`docs/specs/formal-verification.md`、`docs/designs/issue-659-verification-redesign.md`、`docs/test-specs/issue-659-verification-redesign.md`、`evidence/sv659/`、`crates/synvelis-gateway/src/journal.rs` の mutation 一時差分だけである。`journal.rs` の恒久 diff はなく、mutation 用差分は byte-exact revert 済み。lease deviation はない。

## Blast Radius

影響は Kani harness の追加と証跡・検証 docs に限られる。製品実行経路、wire 契約、Authorization/Recording/Recovery 契約、Sync Commit は変更しない。K-GJ-01 全域、44 byte 超、cap 近傍、file/FS/recovery、製品全体保証は未証明のまま残る。

## Verification

ローカル検証は worker 実測である。統合検証は merge後の対象 SHA に対する CI 証拠であり、本 PR の local Pass を統合受入へ転用しない。branch `scarecrow173/sv659-slice47` の検証対象 HEAD は `21f67b6439c8dcb0ce5076021377eb105e95882b`。`ci.yml` は workflow_dispatch 専用で pull_request/push trigger がないため branch CI checks は起動していない。手動 dispatch は routine gate にせず、main 検証は Daily CI に委譲する。

### pstack Verification

- Runtime Verification: native `check`/`lint`/`test`/`test-formal` の実走結果を lane table に記録する。
- Formal Verification: 新規9 child は default CaDiCaL、33 regression exact filter は canonical selective Kani で実走した結果を lane table に記録する。既存の p12_t00 first_accepted regression 2 lane は slice37 由来の kissat attribute を使う。slice47 で solver 変更はなく、timeout/inconclusive は Pass にしない。
- session-subagent/独立 review: Pass。Orca sub-dispatch 禁止とは別に、pstack session subagent は契約上許可されるため `pstack-swe-2-1-high-ro` の read-only review を実施した。verdict は Passで、限界（raw gzip 伸長と PR 本文全文の独立確認は NotVerified、Kani/native 再実行なし）を `evidence/sv659/slice47-independent-review.md` に記録する。

### Lane disclosure

mismatch 0 が必要な ledger/raw log/exit artifact 機械照合の結果は `0` 件。全 lane の詳細な raw artifact と process monitor artifact は `evidence/sv659/` にある。digest は SHA-256 の先頭12桁。

| lane id | command | verdict | OS/arch | start HEAD | exit | class | reason | raw/exit digest |
| --- | --- | --- | --- | --- | ---: | --- | --- | --- |
| `native-fmt-check` | `mise run fmt-check` | Pass | Windows x64 | `0a92eee85b2695b8a4f3005b79bf4f91fb61d4ac` | 0 | canonical | - | `3514973CE6BA` / `9A271F2A916B` |
| `native-fmt-aux` | `mise exec -- cargo fmt -p synvelis-gateway -- --check` | Pass | Windows x64 | `0a92eee85b2695b8a4f3005b79bf4f91fb61d4ac` | 0 | auxiliary | - | `C590A935C7FF` / `9A271F2A916B` |
| `native-check` | `mise run check synvelis-gateway` | Pass | Windows x64 | `0a92eee85b2695b8a4f3005b79bf4f91fb61d4ac` | 0 | canonical | - | `DC1FA8B2B625` / `9A271F2A916B` |
| `native-lint` | `mise run lint synvelis-gateway` | Pass | Windows x64 | `0a92eee85b2695b8a4f3005b79bf4f91fb61d4ac` | 0 | canonical | - | `CEB9D47F3CAD` / `9A271F2A916B` |
| `native-test` | `mise run test synvelis-gateway` | Pass | Windows x64 | `0a92eee85b2695b8a4f3005b79bf4f91fb61d4ac` | 0 | canonical | - | `936E5C002961` / `9A271F2A916B` |
| `native-test-formal` | `mise run test-formal` | Pass | Windows x64 | `0a92eee85b2695b8a4f3005b79bf4f91fb61d4ac` | 0 | canonical | - | `2152653A593D` / `9A271F2A916B` |
| `native-prek` | `mise exec -- prek run --all-files` | Pass | Windows x64 | `0a92eee85b2695b8a4f3005b79bf4f91fb61d4ac` | 0 | canonical | - | `F88346DDFD99` / `9A271F2A916B` |
| `slice47-bad-header` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=replay_partition_bad_header_bounded KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `0a92eee85b2695b8a4f3005b79bf4f91fb61d4ac` | 0 | canonical | - | `F1E6E96CA181` / `13BF7B3039C6` |
| `slice47-class-p00-bad-checksum` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=proofs::replay_class_payload00_outcomes::bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `0a92eee85b2695b8a4f3005b79bf4f91fb61d4ac` | 0 | canonical | - | `50DF98D4EC7B` / `13BF7B3039C6` |
| `slice47-exact-len00-single` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=proofs::replay_exact_len00_bounded KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `0a92eee85b2695b8a4f3005b79bf4f91fb61d4ac` | 0 | canonical | - | `3D50FEC5204B` / `13BF7B3039C6` |
| `slice47-exact-len01-single` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=proofs::replay_exact_len01_bounded KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `0a92eee85b2695b8a4f3005b79bf4f91fb61d4ac` | 0 | canonical | - | `EF1C36CBDEA5` / `13BF7B3039C6` |
| `slice47-incomplete-first` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=replay_partition_incomplete_first_frame_bounded KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `0a92eee85b2695b8a4f3005b79bf4f91fb61d4ac` | 0 | canonical | - | `C44BC3385FA8` / `13BF7B3039C6` |
| `slice47-kgj02` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=encode_replay_roundtrip_bounded KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `0a92eee85b2695b8a4f3005b79bf4f91fb61d4ac` | 0 | canonical | - | `40CF286170C5` / `13BF7B3039C6` |
| `slice47-kgj03` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=nonzero_seq_is_gap_bounded KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `0a92eee85b2695b8a4f3005b79bf4f91fb61d4ac` | 0 | canonical | - | `52DD29326972` / `13BF7B3039C6` |
| `slice47-mutant-p02-t08-first-accepted` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p02_t08::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Fail | Windows x64 host / WSL2 Ubuntu x86_64 | `0a92eee85b2695b8a4f3005b79bf4f91fb61d4ac` | 1 | canonical | Counterexample | `B4BB83E1FECD` / `F1B2F6628001` |
| `slice47-p02-t08-first-accepted` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p02_t08::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `0a92eee85b2695b8a4f3005b79bf4f91fb61d4ac` | 0 | canonical | - | `33188723A698` / `13BF7B3039C6` |
| `slice47-p02-t08-first-bad-checksum` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p02_t08::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `0a92eee85b2695b8a4f3005b79bf4f91fb61d4ac` | 0 | canonical | - | `FFDD6BCE783C` / `13BF7B3039C6` |
| `slice47-p02-t08-first-sequence-gap` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p02_t08::first_sequence_gap KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `0a92eee85b2695b8a4f3005b79bf4f91fb61d4ac` | 0 | canonical | - | `EF1ABE54FA88` / `13BF7B3039C6` |
| `slice47-p05-t14-first-accepted` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p05_t14::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `0a92eee85b2695b8a4f3005b79bf4f91fb61d4ac` | 0 | canonical | - | `DD70BAE6305E` / `13BF7B3039C6` |
| `slice47-p05-t14-first-bad-checksum` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p05_t14::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `0a92eee85b2695b8a4f3005b79bf4f91fb61d4ac` | 0 | canonical | - | `A90D8AC38E34` / `13BF7B3039C6` |
| `slice47-p05-t14-first-sequence-gap` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p05_t14::first_sequence_gap KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `0a92eee85b2695b8a4f3005b79bf4f91fb61d4ac` | 0 | canonical | - | `6FED7F52C7BF` / `13BF7B3039C6` |
| `slice47-p15-t00-first-accepted` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p15_t00::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `0a92eee85b2695b8a4f3005b79bf4f91fb61d4ac` | 0 | canonical | - | `C3F4EDDBE667` / `13BF7B3039C6` |
| `slice47-p15-t00-first-bad-checksum` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p15_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `0a92eee85b2695b8a4f3005b79bf4f91fb61d4ac` | 0 | canonical | - | `5C69B756B165` / `13BF7B3039C6` |
| `slice47-p15-t00-first-sequence-gap` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p15_t00::first_sequence_gap KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `0a92eee85b2695b8a4f3005b79bf4f91fb61d4ac` | 0 | canonical | - | `897948A0E286` / `13BF7B3039C6` |
| `slice47-postrevert-p02-t08-first-accepted` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p02_t08::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `0a92eee85b2695b8a4f3005b79bf4f91fb61d4ac` | 0 | canonical | - | `B5AFDFCAEB9E` / `13BF7B3039C6` |
| `slice47-regression-p05-t08-first-accepted` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p05_t08::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `0a92eee85b2695b8a4f3005b79bf4f91fb61d4ac` | 0 | canonical | - | `A986DB253071` / `13BF7B3039C6` |
| `slice47-regression-p08-t14-first-accepted` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p08_t14::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `0a92eee85b2695b8a4f3005b79bf4f91fb61d4ac` | 0 | canonical | - | `DF7C49F185AA` / `13BF7B3039C6` |
| `slice47-regression-p11-t00-first-accepted` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p11_t00::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `0a92eee85b2695b8a4f3005b79bf4f91fb61d4ac` | 0 | canonical | - | `524BEA7AF2FC` / `13BF7B3039C6` |
| `slice47-regression-p12-t00-first-accepted` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p12_t00::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `0a92eee85b2695b8a4f3005b79bf4f91fb61d4ac` | 0 | canonical | - | `19BF78140E22` / `13BF7B3039C6` |
| `slice47-regression-p12-t00-first-bad-checksum` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p12_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `0a92eee85b2695b8a4f3005b79bf4f91fb61d4ac` | 0 | canonical | - | `C2AC58489DCD` / `13BF7B3039C6` |
| `slice47-regression-p12-t00-first-sequence-gap` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p12_t00::first_sequence_gap KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `0a92eee85b2695b8a4f3005b79bf4f91fb61d4ac` | 0 | canonical | - | `9C858EB8366E` / `13BF7B3039C6` |
| `slice47-slice20-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p20_t04::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `0a92eee85b2695b8a4f3005b79bf4f91fb61d4ac` | 0 | canonical | - | `9D25BD32B284` / `13BF7B3039C6` |
| `slice47-slice21-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p00_t16::accepted_declared_length KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `0a92eee85b2695b8a4f3005b79bf4f91fb61d4ac` | 0 | canonical | - | `22780FA2B38A` / `13BF7B3039C6` |
| `slice47-slice22-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p01_t17::accepted_bad_version KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `0a92eee85b2695b8a4f3005b79bf4f91fb61d4ac` | 0 | canonical | - | `C31E8E4A4FDF` / `13BF7B3039C6` |
| `slice47-slice23-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p05_t07::first_sequence_gap KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `0a92eee85b2695b8a4f3005b79bf4f91fb61d4ac` | 0 | canonical | - | `F8CC57F2D3BE` / `13BF7B3039C6` |
| `slice47-slice24-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p01_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `0a92eee85b2695b8a4f3005b79bf4f91fb61d4ac` | 0 | canonical | - | `570AB41EAFE3` / `13BF7B3039C6` |
| `slice47-slice25-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p02_t00::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `0a92eee85b2695b8a4f3005b79bf4f91fb61d4ac` | 0 | canonical | - | `62E024E96BDF` / `13BF7B3039C6` |
| `slice47-slice26-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=proofs::replay_class_payload24_outcomes::accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `0a92eee85b2695b8a4f3005b79bf4f91fb61d4ac` | 0 | canonical | - | `2E7848ACA5A8` / `13BF7B3039C6` |
| `slice47-slice27-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p03_t00::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `0a92eee85b2695b8a4f3005b79bf4f91fb61d4ac` | 0 | canonical | - | `2641093C89A8` / `13BF7B3039C6` |
| `slice47-slice28-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p04_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `0a92eee85b2695b8a4f3005b79bf4f91fb61d4ac` | 0 | canonical | - | `D94081417345` / `13BF7B3039C6` |
| `slice47-slice29-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p05_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `0a92eee85b2695b8a4f3005b79bf4f91fb61d4ac` | 0 | canonical | - | `2A7F9D359AEB` / `13BF7B3039C6` |
| `slice47-slice30-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p06_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `0a92eee85b2695b8a4f3005b79bf4f91fb61d4ac` | 0 | canonical | - | `6B183FD080F0` / `13BF7B3039C6` |
| `slice47-slice31-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p07_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `0a92eee85b2695b8a4f3005b79bf4f91fb61d4ac` | 0 | canonical | - | `4DD43C541521` / `13BF7B3039C6` |
| `slice47-slice32-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p08_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `0a92eee85b2695b8a4f3005b79bf4f91fb61d4ac` | 0 | canonical | - | `F822C8A6A90C` / `13BF7B3039C6` |
| `slice47-slice33-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p09_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `0a92eee85b2695b8a4f3005b79bf4f91fb61d4ac` | 0 | canonical | - | `04E4DE8174B2` / `13BF7B3039C6` |
| `slice47-slice34-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p10_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `0a92eee85b2695b8a4f3005b79bf4f91fb61d4ac` | 0 | canonical | - | `431532ECD5CF` / `13BF7B3039C6` |
| `slice47-slice35-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p11_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `0a92eee85b2695b8a4f3005b79bf4f91fb61d4ac` | 0 | canonical | - | `BB34291BE5C4` / `13BF7B3039C6` |
| `slice47-slice36-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p12_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `0a92eee85b2695b8a4f3005b79bf4f91fb61d4ac` | 0 | canonical | - | `CDD4819AA52B` / `13BF7B3039C6` |
| `slice47-slice37-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p12_t00::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `0a92eee85b2695b8a4f3005b79bf4f91fb61d4ac` | 0 | canonical | - | `7775B480565C` / `13BF7B3039C6` |
| `slice47-slice38-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p13_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `0a92eee85b2695b8a4f3005b79bf4f91fb61d4ac` | 0 | canonical | - | `9648D58AB218` / `13BF7B3039C6` |
| `slice47-slice39-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p14_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `0a92eee85b2695b8a4f3005b79bf4f91fb61d4ac` | 0 | canonical | - | `6569A74E42CE` / `13BF7B3039C6` |
| `mutation-native-baseline` | `mise run test-formal` | Pass | Windows x64 | `0a92eee85b2695b8a4f3005b79bf4f91fb61d4ac` | 0 | canonical | - | `D452C738519D` / `9A271F2A916B` |
| `mutation-native-mutant` | `mise run test-formal` | Fail | Windows x64 | `0a92eee85b2695b8a4f3005b79bf4f91fb61d4ac` | 101 | canonical | mutation detected | `EEEE7EAC5B75` / `39B8DC3FC8B4` |
| `mutation-native-postrevert` | `mise run test-formal` | Pass | Windows x64 | `0a92eee85b2695b8a4f3005b79bf4f91fb61d4ac` | 0 | canonical | - | `056DC3F0B256` / `9A271F2A916B` |

### Fixed-point and dirty-worktree measurement

canonical Kani/native lane は measurement surface を commit 済み HEAD `0a92eee85b2695b8a4f3005b79bf4f91fb61d4ac` に固定して実行した。evidence/docs-only commit 後の final HEAD は `21f67b6439c8dcb0ce5076021377eb105e95882b` であり、final HEAD で lane を実行したとは主張しない。mutation mutant だけは意図的な dirty-worktree measurementで、baseline/revert/mutant を hash で区別する。lane head から final HEAD までの commit chain は次のとおりである。

```text
26851931 test(verification): slice47 Kani/native/mutation 証拠と docs を確定する
21f67b64 test(verification): slice47 target-audit freeze sequencing を訂正する
```

measurement surface diff の exact command と結果は次のとおりである。`empty` は差分なしを意味する。

```text
$ git diff --name-only 0a92eee85b2695b8a4f3005b79bf4f91fb61d4ac..HEAD -- crates/synvelis-gateway/src/journal.rs crates/synvelis-gateway/tests/formal_journal/ tools/run-formal-kani.mjs mise.toml mise.ci.toml Cargo.toml Cargo.lock
empty
```

### Mutation

`M-SV659-GATEWAY-PAYLOAD-COPY-SLICE47` verdict: `killed`。native `mise run test-formal` と `trailing::outcomes::p02_t08::first_accepted` selective Kani の両方で検出し、byte-exact revert 後の再 Pass 条件を `mutation-runs.jsonl` で確認した。実行できない条件があった場合は verdict を killed にしない。

### InfrastructureFailure / NotRun

今回 `mise run fmt-check` は Windows os error 206 で失敗したため InfrastructureFailure であり、proof/product failure に混同しない。`mise exec -- cargo fmt -p synvelis-gateway -- --check` は補助証拠（canonical = mise）である。mirror worktree は使用していない。未実行 lane は省略せず lane table で NotRun/Missing として扱う。

### 残件

- K-GJ-01 全域は Required / NotRun で、T=0/T=8/T=14 に残余 parent がある。全域 Sync Commit は更新しない。
- p15_t00 は high cost risk、p02_t08/p05_t14 は medium cost risk。cost の支配因と runner full cause classifier、exact peak memory 計測、solver CLI 入口は lease 外残件である。
- docs index は Coordinator が統合時に整備する。
