Refs #659

## Why

K-GJ-01 の trailing fixed-length short-tail 分解を進め、slice47 後に coverage 上 Required/NotRun のまま残っていた T=8 系列（P00〜P16）の最後の2 parent `p01_t08`、`p00_t08` を coverage-preserving に first outcome shard へ置き換える。T=8 系列はこれで完結する。Issue #659 は umbrella なので、この PR では close しない。

## What changed

- `short_tail_outcomes!` macro invocation を2件追加した。helper、oracle、wire format、wire 検査順、production seam、`unwind=48` は変更していない。
- 6 child shard は各 parent の `first_bad_checksum`、`first_sequence_gap`、`first_accepted`。accepted expectation は `p01_t08`=TornTail/prefix 21/records 1、`p00_t08`=TornTail/prefix 20/records 1。
- coverage accounting は baseline 529 rows・219 Pass / 310 Required-or-NotRun / 0 Fail から、533 rows・225 Pass / 308 Required-or-NotRun / 0 Fail になった。short-tail Required/NotRun 残数は 225 件。
- solver attribute、solver 導入、runner、CI、mise、依存、docs index の変更はない。

## Scope

編集範囲は `crates/synvelis-gateway/tests/formal_journal/`、`docs/specs/formal-verification.md`、`docs/designs/issue-659-verification-redesign.md`、`docs/test-specs/issue-659-verification-redesign.md`、`evidence/sv659/`、`crates/synvelis-gateway/src/journal.rs` の mutation 一時差分だけである。`journal.rs` の恒久 diff はなく、mutation 用差分は byte-exact revert 済み。lease deviation はない。

## Blast Radius

影響は Kani harness の追加と証跡・検証 docs に限られる。製品実行経路、wire 契約、Authorization/Recording/Recovery 契約、Sync Commit は変更しない。K-GJ-01 全域、44 byte 超、cap 近傍、file/FS/recovery、製品全体保証は未証明のまま残る。

## Verification

ローカル検証は worker 実測である。統合検証は merge後の対象 SHA に対する CI 証拠であり、本 PR の local Pass を統合受入へ転用しない。branch `scarecrow173/sv659-slice48` の verified head は `aafbacf29a23cfee37093174c250bded25086725`（lane 証拠を確定した HEAD）。final PR head は verified head に evidence/docs-only commit を積んだ branch tip であり、その SHA は本 PR の headRefOid を正本とする（本ファイルは自己 commit の SHA を埋め込めない）。`ci.yml` は workflow_dispatch 専用で pull_request/push trigger がないため branch CI checks は起動していない。手動 dispatch は routine gate にせず、main 検証は Daily CI に委譲する。

### pstack Verification

- Runtime Verification: native `fmt-check`/`check`/`lint`/`test`/`test-formal` の実走結果を lane table に記録する。`mise run fmt-check` は今回 exit 0 で Pass した。
- Formal Verification: 新規6 child は default CaDiCaL、34 regression exact filter は canonical selective Kani で実走した結果を lane table に記録する。既存の p12_t00 first_accepted regression 2 lane は slice37 由来の kissat attribute を使う。slice48 で solver 変更はなく、timeout/inconclusive は Pass にしない。

### Lane disclosure

mismatch 0 が必要な ledger/raw log/exit artifact 機械照合の結果は `0` 件。全 lane の詳細な raw artifact と process monitor artifact は `evidence/sv659/` にある。digest は SHA-256 の先頭12桁。

| lane id | command | verdict | OS/arch | start HEAD | exit | class | reason | raw/exit digest |
| --- | --- | --- | --- | --- | ---: | --- | --- | --- |
| `native-fmt-check` | `mise run fmt-check` | Pass | Windows x64 | `cb544403a84779ba1e19f582849599d814062a5e` | 0 | canonical | - | `0BC63C671741` / `9A271F2A916B` |
| `native-fmt-aux` | `mise exec -- cargo fmt -p synvelis-gateway -- --check` | Pass | Windows x64 | `cb544403a84779ba1e19f582849599d814062a5e` | 0 | auxiliary | - | `A7F546B2A950` / `9A271F2A916B` |
| `native-check` | `mise run check synvelis-gateway` | Pass | Windows x64 | `cb544403a84779ba1e19f582849599d814062a5e` | 0 | canonical | - | `D6F9E9D60278` / `9A271F2A916B` |
| `native-lint` | `mise run lint synvelis-gateway` | Pass | Windows x64 | `cb544403a84779ba1e19f582849599d814062a5e` | 0 | canonical | - | `B49E5C3DC765` / `9A271F2A916B` |
| `native-test` | `mise run test synvelis-gateway` | Pass | Windows x64 | `cb544403a84779ba1e19f582849599d814062a5e` | 0 | canonical | - | `C8D0BA2938BA` / `9A271F2A916B` |
| `native-test-formal` | `mise run test-formal` | Pass | Windows x64 | `cb544403a84779ba1e19f582849599d814062a5e` | 0 | canonical | - | `FD18F1858D1A` / `9A271F2A916B` |
| `native-prek` | `mise exec -- prek run --all-files` | Pass | Windows x64 | `cb544403a84779ba1e19f582849599d814062a5e` | 0 | canonical | - | `90452145BAA3` / `9A271F2A916B` |
| `slice48-bad-header` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=replay_partition_bad_header_bounded KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `cb544403a84779ba1e19f582849599d814062a5e` | 0 | canonical | - | `50E34A12D49B` / `13BF7B3039C6` |
| `slice48-class-p00-bad-checksum` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=proofs::replay_class_payload00_outcomes::bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `cb544403a84779ba1e19f582849599d814062a5e` | 0 | canonical | - | `26E2262AE135` / `13BF7B3039C6` |
| `slice48-exact-len00-single` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=proofs::replay_exact_len00_bounded KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `cb544403a84779ba1e19f582849599d814062a5e` | 0 | canonical | - | `ECE427B00415` / `13BF7B3039C6` |
| `slice48-exact-len01-single` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=proofs::replay_exact_len01_bounded KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `cb544403a84779ba1e19f582849599d814062a5e` | 0 | canonical | - | `DACA642CA2E0` / `13BF7B3039C6` |
| `slice48-incomplete-first` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=replay_partition_incomplete_first_frame_bounded KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `cb544403a84779ba1e19f582849599d814062a5e` | 0 | canonical | - | `51E47F6710B3` / `13BF7B3039C6` |
| `slice48-kgj02` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=encode_replay_roundtrip_bounded KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `cb544403a84779ba1e19f582849599d814062a5e` | 0 | canonical | - | `6E74727A6FCB` / `13BF7B3039C6` |
| `slice48-kgj03` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=nonzero_seq_is_gap_bounded KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `cb544403a84779ba1e19f582849599d814062a5e` | 0 | canonical | - | `16AF377783BD` / `13BF7B3039C6` |
| `slice48-mutant-p01-t08-first-accepted` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p01_t08::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Fail | Windows x64 host / WSL2 Ubuntu x86_64 | `cb544403a84779ba1e19f582849599d814062a5e` | 1 | canonical | Counterexample | `9EFC3941F962` / `F1B2F6628001` |
| `slice48-p00-t08-first-accepted` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p00_t08::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `cb544403a84779ba1e19f582849599d814062a5e` | 0 | canonical | - | `B8C75AD2AAD9` / `13BF7B3039C6` |
| `slice48-p00-t08-first-bad-checksum` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p00_t08::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `cb544403a84779ba1e19f582849599d814062a5e` | 0 | canonical | - | `5FC354B80142` / `13BF7B3039C6` |
| `slice48-p00-t08-first-sequence-gap` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p00_t08::first_sequence_gap KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `cb544403a84779ba1e19f582849599d814062a5e` | 0 | canonical | - | `D1ECCCA4A182` / `13BF7B3039C6` |
| `slice48-p01-t08-first-accepted` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p01_t08::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `cb544403a84779ba1e19f582849599d814062a5e` | 0 | canonical | - | `7983632A90F8` / `13BF7B3039C6` |
| `slice48-p01-t08-first-bad-checksum` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p01_t08::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `cb544403a84779ba1e19f582849599d814062a5e` | 0 | canonical | - | `D2D467543626` / `13BF7B3039C6` |
| `slice48-p01-t08-first-sequence-gap` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p01_t08::first_sequence_gap KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `cb544403a84779ba1e19f582849599d814062a5e` | 0 | canonical | - | `95C069C4B7D0` / `13BF7B3039C6` |
| `slice48-postrevert-p01-t08-first-accepted` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p01_t08::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `cb544403a84779ba1e19f582849599d814062a5e` | 0 | canonical | - | `B6A24B0C075F` / `13BF7B3039C6` |
| `slice48-regression-p05-t08-first-accepted` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p05_t08::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `cb544403a84779ba1e19f582849599d814062a5e` | 0 | canonical | - | `752473C1DFFA` / `13BF7B3039C6` |
| `slice48-regression-p08-t14-first-accepted` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p08_t14::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `cb544403a84779ba1e19f582849599d814062a5e` | 0 | canonical | - | `1E6896039E0F` / `13BF7B3039C6` |
| `slice48-regression-p11-t00-first-accepted` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p11_t00::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `cb544403a84779ba1e19f582849599d814062a5e` | 0 | canonical | - | `EB983CDB02C5` / `13BF7B3039C6` |
| `slice48-regression-p12-t00-first-accepted` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p12_t00::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `cb544403a84779ba1e19f582849599d814062a5e` | 0 | canonical | - | `FC43FDDB80B3` / `13BF7B3039C6` |
| `slice48-regression-p12-t00-first-bad-checksum` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p12_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `cb544403a84779ba1e19f582849599d814062a5e` | 0 | canonical | - | `9D89DB0F030F` / `13BF7B3039C6` |
| `slice48-regression-p12-t00-first-sequence-gap` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p12_t00::first_sequence_gap KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `cb544403a84779ba1e19f582849599d814062a5e` | 0 | canonical | - | `90A291685A5C` / `13BF7B3039C6` |
| `slice48-slice20-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p20_t04::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `cb544403a84779ba1e19f582849599d814062a5e` | 0 | canonical | - | `165BF6F11F85` / `13BF7B3039C6` |
| `slice48-slice21-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p00_t16::accepted_declared_length KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `cb544403a84779ba1e19f582849599d814062a5e` | 0 | canonical | - | `309DB19A7ED6` / `13BF7B3039C6` |
| `slice48-slice22-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p01_t17::accepted_bad_version KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `cb544403a84779ba1e19f582849599d814062a5e` | 0 | canonical | - | `DB4CB2392A15` / `13BF7B3039C6` |
| `slice48-slice23-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p05_t07::first_sequence_gap KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `cb544403a84779ba1e19f582849599d814062a5e` | 0 | canonical | - | `E9A553732A88` / `13BF7B3039C6` |
| `slice48-slice24-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p01_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `cb544403a84779ba1e19f582849599d814062a5e` | 0 | canonical | - | `4B00C22DAA7A` / `13BF7B3039C6` |
| `slice48-slice25-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p02_t00::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `cb544403a84779ba1e19f582849599d814062a5e` | 0 | canonical | - | `66667E77E6AC` / `13BF7B3039C6` |
| `slice48-slice26-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=proofs::replay_class_payload24_outcomes::accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `cb544403a84779ba1e19f582849599d814062a5e` | 0 | canonical | - | `696E996FCBF5` / `13BF7B3039C6` |
| `slice48-slice27-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p03_t00::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `cb544403a84779ba1e19f582849599d814062a5e` | 0 | canonical | - | `FD926C7DE1EE` / `13BF7B3039C6` |
| `slice48-slice28-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p04_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `cb544403a84779ba1e19f582849599d814062a5e` | 0 | canonical | - | `BC6FE3607BD7` / `13BF7B3039C6` |
| `slice48-slice29-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p05_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `cb544403a84779ba1e19f582849599d814062a5e` | 0 | canonical | - | `9B4BEA14BC84` / `13BF7B3039C6` |
| `slice48-slice30-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p06_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `cb544403a84779ba1e19f582849599d814062a5e` | 0 | canonical | - | `EAEA416AA91E` / `13BF7B3039C6` |
| `slice48-slice31-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p07_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `cb544403a84779ba1e19f582849599d814062a5e` | 0 | canonical | - | `6A664BCD6CE1` / `13BF7B3039C6` |
| `slice48-slice32-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p08_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `cb544403a84779ba1e19f582849599d814062a5e` | 0 | canonical | - | `3654AB88353B` / `13BF7B3039C6` |
| `slice48-slice33-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p09_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `cb544403a84779ba1e19f582849599d814062a5e` | 0 | canonical | - | `5D88E09A0F88` / `13BF7B3039C6` |
| `slice48-slice34-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p10_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `cb544403a84779ba1e19f582849599d814062a5e` | 0 | canonical | - | `8C522A6756C0` / `13BF7B3039C6` |
| `slice48-slice35-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p11_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `cb544403a84779ba1e19f582849599d814062a5e` | 0 | canonical | - | `D82F4CAE5296` / `13BF7B3039C6` |
| `slice48-slice36-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p12_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `cb544403a84779ba1e19f582849599d814062a5e` | 0 | canonical | - | `F98D86A45162` / `13BF7B3039C6` |
| `slice48-slice37-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p12_t00::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `cb544403a84779ba1e19f582849599d814062a5e` | 0 | canonical | - | `C62BCF2375A1` / `13BF7B3039C6` |
| `slice48-slice38-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p13_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `cb544403a84779ba1e19f582849599d814062a5e` | 0 | canonical | - | `AB3EA1578324` / `13BF7B3039C6` |
| `slice48-slice39-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p14_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `cb544403a84779ba1e19f582849599d814062a5e` | 0 | canonical | - | `0CBD7EAA68C7` / `13BF7B3039C6` |
| `slice48-slice47-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p15_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `cb544403a84779ba1e19f582849599d814062a5e` | 0 | canonical | - | `A36EA1263B4C` / `13BF7B3039C6` |
| `mutation-native-baseline` | `mise run test-formal` | Pass | Windows x64 | `cb544403a84779ba1e19f582849599d814062a5e` | 0 | canonical | - | `279A72952E6D` / `9A271F2A916B` |
| `mutation-native-mutant` | `mise run test-formal` | Fail | Windows x64 | `cb544403a84779ba1e19f582849599d814062a5e` | 101 | canonical | mutation detected | `D4C7185A070E` / `39B8DC3FC8B4` |
| `mutation-native-postrevert` | `mise run test-formal` | Pass | Windows x64 | `cb544403a84779ba1e19f582849599d814062a5e` | 0 | canonical | - | `3EFC7320A5D8` / `9A271F2A916B` |

### Fixed-point and dirty-worktree measurement

canonical Kani/native lane は measurement surface を commit 済み HEAD `cb544403a84779ba1e19f582849599d814062a5e` に固定して実行した。verified head `aafbacf29a23cfee37093174c250bded25086725` 以降に積まれる commit は evidence/docs-only であり、measurement surface diff は lane head から final PR head まで empty である。final PR head の SHA は本ファイルに埋め込めないため本 PR の headRefOid を正本とし、final PR head で lane を実行したとは主張しない。mutation mutant だけは意図的な dirty-worktree measurementで、baseline/revert/mutant を hash で区別する。lane head から verified head までの commit chain は次のとおりである。

```text
aafbacf2 test(verification): slice48 証拠を main merge head cb544403 へ再束縛する
```

verified head 以降の commit chain（この本文を確定する commit を除く）は次のとおりであり、いずれも evidence/docs-only で measurement surface を変更しない。

```text
none
```

measurement surface diff の exact command と結果は次のとおりである。`empty` は差分なしを意味する。final PR head で同じ command を実行しても empty である。

```text
$ git diff --name-only cb544403a84779ba1e19f582849599d814062a5e..HEAD -- crates/synvelis-gateway/src/journal.rs crates/synvelis-gateway/tests/formal_journal/ tools/run-formal-kani.mjs mise.toml mise.ci.toml Cargo.toml Cargo.lock
empty
```

### Mutation

`M-SV659-GATEWAY-PAYLOAD-COPY-SLICE48` verdict: `killed`。native `mise run test-formal` と `trailing::outcomes::p01_t08::first_accepted` selective Kani の両方で検出し、byte-exact revert 後の再 Pass 条件を `mutation-runs.jsonl` で確認した。実行できない条件があった場合は verdict を killed にしない。

### Cost note

regression の `slice48-slice26-representative`（class payload24 accepted）は並列 lane で external CBMC timeout（cbmc_process_budget 300 秒）を観測し、artifact を破棄して serial で再実行した。dedup 後の verdict は Pass（Verification Time 165.3 秒）で、cost spike は再現しなかった。新規6 child では cost spike・external timeout は観測されていない。

### 残件

- K-GJ-01 全域は Required / NotRun で、T=0/T=14 などに残余 parent がある（short-tail 残 225 件）。全域 Sync Commit は更新しない。
- p01_t08/p00_t08 は medium cost risk。cost の支配因と runner full cause classifier、exact peak memory 計測、solver CLI 入口は lease 外残件である。
- docs index は Coordinator が統合時に整備する。
