Refs #659

## Why

K-GJ-01 の trailing fixed-length short-tail 分解を進め、slice47 後に coverage 上 Required/NotRun のまま残っていた T=14 系列（P00〜P10）の最後の5 parent `p04_t14`、`p03_t14`、`p02_t14`、`p01_t14`、`p00_t14` を coverage-preserving に first outcome shard へ置き換える。T=14 系列はこれで完結する。並行する slice48（PR #979、T=8 系列の残り2 parent）は merge 済みで、本 branch は origin/main を merge した head で lane を再実行し coverage を再計上した。対象 parent は重複しない。Issue #659 は umbrella なので、この PR では close しない。

## What changed

- `short_tail_outcomes!` macro invocation を5件追加した。helper、oracle、wire format、wire 検査順、production seam、`unwind=48` は変更していない。
- 15 child shard は各 parent の `first_bad_checksum`、`first_sequence_gap`、`first_accepted`。accepted expectation は `p04_t14`=TornTail/prefix 24/records 1、`p03_t14`=prefix 23、`p02_t14`=prefix 22、`p01_t14`=prefix 21、`p00_t14`=prefix 20。
- coverage accounting は baseline 533 rows・225 Pass / 308 Required-or-NotRun / 0 Fail（slice48 merged coverage）から、543 rows・240 Pass / 303 Required-or-NotRun / 0 Fail になった。short-tail Required/NotRun 残数は 220 件。旧値 539/234/305 は pre-#979 基準。
- solver attribute、solver 導入、runner、CI、mise、依存、docs index の変更はない。

## Scope

編集範囲は `crates/synvelis-gateway/tests/formal_journal/`、`docs/specs/formal-verification.md`、`docs/designs/issue-659-verification-redesign.md`、`docs/test-specs/issue-659-verification-redesign.md`、`evidence/sv659/`、`crates/synvelis-gateway/src/journal.rs` の mutation 一時差分だけである。`journal.rs` の恒久 diff はなく、mutation 用差分は byte-exact revert 済み。lease deviation はない。

## Blast Radius

影響は Kani harness の追加と証跡・検証 docs に限られる。製品実行経路、wire 契約、Authorization/Recording/Recovery 契約、Sync Commit は変更しない。K-GJ-01 全域、44 byte 超、cap 近傍、file/FS/recovery、製品全体保証は未証明のまま残る。slice48 merge に伴う coverage 再計上は本 PR の evidence で 543 rows・240 Pass / 303 Required-or-NotRun / 0 Fail へ更新済み。

## Verification

ローカル検証は worker 実測である。統合検証は merge後の対象 SHA に対する CI 証拠であり、本 PR の local Pass を統合受入へ転用しない。branch `scarecrow173/sv659-slice49` の verified head は `04ae6ef8160e8ffed31467d6ff6a4fd40ddd1861`（lane 証拠を確定した HEAD）。final PR head は verified head に evidence/docs-only commit を積んだ branch tip であり、その SHA は本 PR の headRefOid を正本とする（本ファイルは自己 commit の SHA を埋め込めない）。`ci.yml` は workflow_dispatch 専用で pull_request/push trigger がないため branch CI checks は起動していない。手動 dispatch は routine gate にせず、main 検証は Daily CI に委譲する。

### pstack Verification

- Runtime Verification: native `fmt-check`/`check`/`lint`/`test`/`test-formal` の実走結果を lane table に記録する。`mise run fmt-check` は今回 exit 0 で Pass した。
- Formal Verification: 新規15 child は default CaDiCaL、34 regression exact filter は canonical selective Kani で実走した結果を lane table に記録する。既存の p12_t00 first_accepted regression 2 lane は slice37 由来の kissat attribute を使う。slice49 で solver 変更はなく、timeout/inconclusive は Pass にしない。

### Lane disclosure

mismatch 0 が必要な ledger/raw log/exit artifact 機械照合の結果は `0` 件。全 lane の詳細な raw artifact と process monitor artifact は `evidence/sv659/` にある。digest は SHA-256 の先頭12桁。

| lane id | command | verdict | OS/arch | start HEAD | exit | class | reason | raw/exit digest |
| --- | --- | --- | --- | --- | ---: | --- | --- | --- |
| `native-fmt-check` | `mise run fmt-check` | Pass | Windows x64 | `04ae6ef8160e8ffed31467d6ff6a4fd40ddd1861` | 0 | canonical | - | `6CD253C4F067` / `9A271F2A916B` |
| `native-fmt-aux` | `mise exec -- cargo fmt -p synvelis-gateway -- --check` | Pass | Windows x64 | `04ae6ef8160e8ffed31467d6ff6a4fd40ddd1861` | 0 | auxiliary | - | `649B9CB76654` / `9A271F2A916B` |
| `native-check` | `mise run check synvelis-gateway` | Pass | Windows x64 | `04ae6ef8160e8ffed31467d6ff6a4fd40ddd1861` | 0 | canonical | - | `B7C6504F4E10` / `9A271F2A916B` |
| `native-lint` | `mise run lint synvelis-gateway` | Pass | Windows x64 | `04ae6ef8160e8ffed31467d6ff6a4fd40ddd1861` | 0 | canonical | - | `490A8D146817` / `9A271F2A916B` |
| `native-test` | `mise run test synvelis-gateway` | Pass | Windows x64 | `04ae6ef8160e8ffed31467d6ff6a4fd40ddd1861` | 0 | canonical | - | `C2627DB63459` / `9A271F2A916B` |
| `native-test-formal` | `mise run test-formal` | Pass | Windows x64 | `04ae6ef8160e8ffed31467d6ff6a4fd40ddd1861` | 0 | canonical | - | `5655B1AF105C` / `9A271F2A916B` |
| `native-prek` | `mise exec -- prek run --all-files` | Pass | Windows x64 | `04ae6ef8160e8ffed31467d6ff6a4fd40ddd1861` | 0 | canonical | - | `5A91CE7A48AD` / `9A271F2A916B` |
| `slice49-bad-header` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=replay_partition_bad_header_bounded KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `04ae6ef8160e8ffed31467d6ff6a4fd40ddd1861` | 0 | canonical | - | `1F2AFC264F28` / `13BF7B3039C6` |
| `slice49-class-p00-bad-checksum` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=proofs::replay_class_payload00_outcomes::bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `04ae6ef8160e8ffed31467d6ff6a4fd40ddd1861` | 0 | canonical | - | `49A4C8B75E02` / `13BF7B3039C6` |
| `slice49-exact-len00-single` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=proofs::replay_exact_len00_bounded KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `04ae6ef8160e8ffed31467d6ff6a4fd40ddd1861` | 0 | canonical | - | `C72B53ED9123` / `13BF7B3039C6` |
| `slice49-exact-len01-single` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=proofs::replay_exact_len01_bounded KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `04ae6ef8160e8ffed31467d6ff6a4fd40ddd1861` | 0 | canonical | - | `4DE7A11CC573` / `13BF7B3039C6` |
| `slice49-incomplete-first` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=replay_partition_incomplete_first_frame_bounded KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `04ae6ef8160e8ffed31467d6ff6a4fd40ddd1861` | 0 | canonical | - | `052B1178CCC4` / `13BF7B3039C6` |
| `slice49-kgj02` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=encode_replay_roundtrip_bounded KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `04ae6ef8160e8ffed31467d6ff6a4fd40ddd1861` | 0 | canonical | - | `A39B01F0338A` / `13BF7B3039C6` |
| `slice49-kgj03` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=nonzero_seq_is_gap_bounded KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `04ae6ef8160e8ffed31467d6ff6a4fd40ddd1861` | 0 | canonical | - | `562D8246AF6E` / `13BF7B3039C6` |
| `slice49-mutant-p04-t14-first-accepted` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p04_t14::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Fail | Windows x64 host / WSL2 Ubuntu x86_64 | `04ae6ef8160e8ffed31467d6ff6a4fd40ddd1861` | 1 | canonical | Counterexample | `2AF0726C052A` / `F1B2F6628001` |
| `slice49-p00-t14-first-accepted` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p00_t14::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `04ae6ef8160e8ffed31467d6ff6a4fd40ddd1861` | 0 | canonical | - | `8AD01541E538` / `13BF7B3039C6` |
| `slice49-p00-t14-first-bad-checksum` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p00_t14::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `04ae6ef8160e8ffed31467d6ff6a4fd40ddd1861` | 0 | canonical | - | `733E5C6E159D` / `13BF7B3039C6` |
| `slice49-p00-t14-first-sequence-gap` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p00_t14::first_sequence_gap KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `04ae6ef8160e8ffed31467d6ff6a4fd40ddd1861` | 0 | canonical | - | `7B6A0BE6AAD1` / `13BF7B3039C6` |
| `slice49-p01-t14-first-accepted` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p01_t14::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `04ae6ef8160e8ffed31467d6ff6a4fd40ddd1861` | 0 | canonical | - | `5928889F229C` / `13BF7B3039C6` |
| `slice49-p01-t14-first-bad-checksum` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p01_t14::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `04ae6ef8160e8ffed31467d6ff6a4fd40ddd1861` | 0 | canonical | - | `5190D22553C9` / `13BF7B3039C6` |
| `slice49-p01-t14-first-sequence-gap` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p01_t14::first_sequence_gap KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `04ae6ef8160e8ffed31467d6ff6a4fd40ddd1861` | 0 | canonical | - | `9416C61895E6` / `13BF7B3039C6` |
| `slice49-p02-t14-first-accepted` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p02_t14::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `04ae6ef8160e8ffed31467d6ff6a4fd40ddd1861` | 0 | canonical | - | `30C92B3B1F7F` / `13BF7B3039C6` |
| `slice49-p02-t14-first-bad-checksum` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p02_t14::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `04ae6ef8160e8ffed31467d6ff6a4fd40ddd1861` | 0 | canonical | - | `92FDEE392442` / `13BF7B3039C6` |
| `slice49-p02-t14-first-sequence-gap` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p02_t14::first_sequence_gap KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `04ae6ef8160e8ffed31467d6ff6a4fd40ddd1861` | 0 | canonical | - | `F2085AC1566E` / `13BF7B3039C6` |
| `slice49-p03-t14-first-accepted` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p03_t14::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `04ae6ef8160e8ffed31467d6ff6a4fd40ddd1861` | 0 | canonical | - | `DB9C91E1BDAE` / `13BF7B3039C6` |
| `slice49-p03-t14-first-bad-checksum` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p03_t14::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `04ae6ef8160e8ffed31467d6ff6a4fd40ddd1861` | 0 | canonical | - | `6BD27745AE09` / `13BF7B3039C6` |
| `slice49-p03-t14-first-sequence-gap` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p03_t14::first_sequence_gap KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `04ae6ef8160e8ffed31467d6ff6a4fd40ddd1861` | 0 | canonical | - | `060DB4673D0A` / `13BF7B3039C6` |
| `slice49-p04-t14-first-accepted` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p04_t14::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `04ae6ef8160e8ffed31467d6ff6a4fd40ddd1861` | 0 | canonical | - | `6E9B4E7CAA4B` / `13BF7B3039C6` |
| `slice49-p04-t14-first-bad-checksum` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p04_t14::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `04ae6ef8160e8ffed31467d6ff6a4fd40ddd1861` | 0 | canonical | - | `7B7A0435A606` / `13BF7B3039C6` |
| `slice49-p04-t14-first-sequence-gap` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p04_t14::first_sequence_gap KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `04ae6ef8160e8ffed31467d6ff6a4fd40ddd1861` | 0 | canonical | - | `36CE2950A425` / `13BF7B3039C6` |
| `slice49-postrevert-p04-t14-first-accepted` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p04_t14::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `04ae6ef8160e8ffed31467d6ff6a4fd40ddd1861` | 0 | canonical | - | `D660302F75AD` / `13BF7B3039C6` |
| `slice49-regression-p05-t08-first-accepted` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p05_t08::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `04ae6ef8160e8ffed31467d6ff6a4fd40ddd1861` | 0 | canonical | - | `603791002C35` / `13BF7B3039C6` |
| `slice49-regression-p08-t14-first-accepted` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p08_t14::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `04ae6ef8160e8ffed31467d6ff6a4fd40ddd1861` | 0 | canonical | - | `2D214AA670E9` / `13BF7B3039C6` |
| `slice49-regression-p11-t00-first-accepted` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p11_t00::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `04ae6ef8160e8ffed31467d6ff6a4fd40ddd1861` | 0 | canonical | - | `DF450573284D` / `13BF7B3039C6` |
| `slice49-regression-p12-t00-first-accepted` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p12_t00::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `04ae6ef8160e8ffed31467d6ff6a4fd40ddd1861` | 0 | canonical | - | `301E21FC7C9D` / `13BF7B3039C6` |
| `slice49-regression-p12-t00-first-bad-checksum` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p12_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `04ae6ef8160e8ffed31467d6ff6a4fd40ddd1861` | 0 | canonical | - | `7D50BE7BDD81` / `13BF7B3039C6` |
| `slice49-regression-p12-t00-first-sequence-gap` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p12_t00::first_sequence_gap KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `04ae6ef8160e8ffed31467d6ff6a4fd40ddd1861` | 0 | canonical | - | `164E68AFAA19` / `13BF7B3039C6` |
| `slice49-slice20-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p20_t04::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `04ae6ef8160e8ffed31467d6ff6a4fd40ddd1861` | 0 | canonical | - | `9A3C60496652` / `13BF7B3039C6` |
| `slice49-slice21-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p00_t16::accepted_declared_length KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `04ae6ef8160e8ffed31467d6ff6a4fd40ddd1861` | 0 | canonical | - | `37C88B17FF65` / `13BF7B3039C6` |
| `slice49-slice22-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p01_t17::accepted_bad_version KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `04ae6ef8160e8ffed31467d6ff6a4fd40ddd1861` | 0 | canonical | - | `CF382A04EEE5` / `13BF7B3039C6` |
| `slice49-slice23-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p05_t07::first_sequence_gap KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `04ae6ef8160e8ffed31467d6ff6a4fd40ddd1861` | 0 | canonical | - | `DD32CEB1F653` / `13BF7B3039C6` |
| `slice49-slice24-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p01_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `04ae6ef8160e8ffed31467d6ff6a4fd40ddd1861` | 0 | canonical | - | `A93AF861E540` / `13BF7B3039C6` |
| `slice49-slice25-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p02_t00::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `04ae6ef8160e8ffed31467d6ff6a4fd40ddd1861` | 0 | canonical | - | `9C398150A800` / `13BF7B3039C6` |
| `slice49-slice26-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=proofs::replay_class_payload24_outcomes::accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `04ae6ef8160e8ffed31467d6ff6a4fd40ddd1861` | 0 | canonical | - | `F6513C711ED1` / `13BF7B3039C6` |
| `slice49-slice27-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p03_t00::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `04ae6ef8160e8ffed31467d6ff6a4fd40ddd1861` | 0 | canonical | - | `A8867AC31466` / `13BF7B3039C6` |
| `slice49-slice28-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p04_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `04ae6ef8160e8ffed31467d6ff6a4fd40ddd1861` | 0 | canonical | - | `A35A41E6DAD8` / `13BF7B3039C6` |
| `slice49-slice29-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p05_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `04ae6ef8160e8ffed31467d6ff6a4fd40ddd1861` | 0 | canonical | - | `C44DFC1C5C46` / `13BF7B3039C6` |
| `slice49-slice30-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p06_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `04ae6ef8160e8ffed31467d6ff6a4fd40ddd1861` | 0 | canonical | - | `EE3125E50842` / `13BF7B3039C6` |
| `slice49-slice31-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p07_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `04ae6ef8160e8ffed31467d6ff6a4fd40ddd1861` | 0 | canonical | - | `6287E1EC8C38` / `13BF7B3039C6` |
| `slice49-slice32-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p08_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `04ae6ef8160e8ffed31467d6ff6a4fd40ddd1861` | 0 | canonical | - | `31790A4A7B94` / `13BF7B3039C6` |
| `slice49-slice33-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p09_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `04ae6ef8160e8ffed31467d6ff6a4fd40ddd1861` | 0 | canonical | - | `BB0BD11C024D` / `13BF7B3039C6` |
| `slice49-slice34-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p10_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `04ae6ef8160e8ffed31467d6ff6a4fd40ddd1861` | 0 | canonical | - | `AEC0D7F6B1A1` / `13BF7B3039C6` |
| `slice49-slice35-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p11_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `04ae6ef8160e8ffed31467d6ff6a4fd40ddd1861` | 0 | canonical | - | `716E645037EF` / `13BF7B3039C6` |
| `slice49-slice36-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p12_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `04ae6ef8160e8ffed31467d6ff6a4fd40ddd1861` | 0 | canonical | - | `D2A8D54A7A5C` / `13BF7B3039C6` |
| `slice49-slice37-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p12_t00::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `04ae6ef8160e8ffed31467d6ff6a4fd40ddd1861` | 0 | canonical | - | `C2E8405DE5BE` / `13BF7B3039C6` |
| `slice49-slice38-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p13_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `04ae6ef8160e8ffed31467d6ff6a4fd40ddd1861` | 0 | canonical | - | `D31F4D30933E` / `13BF7B3039C6` |
| `slice49-slice39-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p14_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `04ae6ef8160e8ffed31467d6ff6a4fd40ddd1861` | 0 | canonical | - | `CDF2301D167F` / `13BF7B3039C6` |
| `slice49-slice47-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p15_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `04ae6ef8160e8ffed31467d6ff6a4fd40ddd1861` | 0 | canonical | - | `3F1794E70489` / `13BF7B3039C6` |
| `mutation-native-baseline` | `mise run test-formal` | Pass | Windows x64 | `04ae6ef8160e8ffed31467d6ff6a4fd40ddd1861` | 0 | canonical | - | `41A4C3823DFB` / `9A271F2A916B` |
| `mutation-native-mutant` | `mise run test-formal` | Fail | Windows x64 | `04ae6ef8160e8ffed31467d6ff6a4fd40ddd1861` | 101 | canonical | mutation detected | `E82B03EF9EFB` / `39B8DC3FC8B4` |
| `mutation-native-postrevert` | `mise run test-formal` | Pass | Windows x64 | `04ae6ef8160e8ffed31467d6ff6a4fd40ddd1861` | 0 | canonical | - | `DFBA9AF4226E` / `9A271F2A916B` |

### Fixed-point and dirty-worktree measurement

canonical Kani/native lane は measurement surface を commit 済み HEAD `04ae6ef8160e8ffed31467d6ff6a4fd40ddd1861` に固定して実行した。verified head `04ae6ef8160e8ffed31467d6ff6a4fd40ddd1861` 以降に積まれる commit は evidence/docs-only であり、measurement surface diff は lane head から final PR head まで empty である。final PR head の SHA は本ファイルに埋め込めないため本 PR の headRefOid を正本とし、final PR head で lane を実行したとは主張しない。mutation mutant だけは意図的な dirty-worktree measurementで、baseline/revert/mutant を hash で区別する。lane head から verified head までの commit chain は次のとおりである。

```text
none
```

verified head 以降の commit chain（この本文を確定する commit を除く）は次のとおりであり、いずれも evidence/docs-only で measurement surface を変更しない。

```text
none
```

measurement surface diff の exact command と結果は次のとおりである。`empty` は差分なしを意味する。final PR head で同じ command を実行しても empty である。

```text
$ git diff --name-only 04ae6ef8160e8ffed31467d6ff6a4fd40ddd1861..HEAD -- crates/synvelis-gateway/src/journal.rs crates/synvelis-gateway/tests/formal_journal/ tools/run-formal-kani.mjs mise.toml mise.ci.toml Cargo.toml Cargo.lock
empty
```

### Mutation

`M-SV659-GATEWAY-PAYLOAD-COPY-SLICE49` verdict: `killed`。native `mise run test-formal` と `trailing::outcomes::p04_t14::first_accepted` selective Kani の両方で検出し、byte-exact revert 後の再 Pass 条件を `mutation-runs.jsonl` で確認した。実行できない条件があった場合は verdict を killed にしない。

### Cost note

新規15 child では cost spike・external timeout は観測されていない。予防的 solver 変更はない。regression `slice49-regression-p11-t00-first-accepted` は初回 Fail/Counterexample（VT 116.4s、1/688 checks）を記録したが、同一 harness が slice37/38/39/47/48 の regression lane で Pass していること（slice35 でも parent module 一括 run の一部として Pass）、初回実行時に sibling slice48/audio-lens lane が同一 WSL2 distro で並行稼働し shared target dir の file lock 待機が記録されていること、serial rerun と origin/main merge 後 head での全 lane serial 再実行でも Pass したことから、並行 build/load 下の環境要因の疑似失敗と評価した。初回 artifact は `*.attempt1-fail.*` として保全し、dedup 後の verdict のみを coverage/lane 集計に使う。詳細は slice49-report.md の rerun 切り分けを参照。

### 残件

- K-GJ-01 全域は Required / NotRun で、T=0/T=1〜T=13 などに残余 parent がある（short-tail 残 220 件）。T=14 系列は本 slice で完結、T=8 系列は slice48（PR #979、merge 済み）で完結済み。全域 Sync Commit は更新しない。
- 5 parent は medium cost risk。cost の支配因と runner full cause classifier、exact peak memory 計測、solver CLI 入口は lease 外残件である。
- coverage accounting は post-#979 main 基準（slice48 merged 533/225/308 起点）で 543/240/303 へ再計上済み。target audit の freeze 記録は pre-#979 base のものとして保持する。
- docs index は Coordinator が統合時に整備する。
