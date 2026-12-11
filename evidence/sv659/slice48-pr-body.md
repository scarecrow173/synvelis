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

ローカル検証は worker 実測である。統合検証は merge後の対象 SHA に対する CI 証拠であり、本 PR の local Pass を統合受入へ転用しない。branch `scarecrow173/sv659-slice48` の verified head は `e6392a5ca9733bacfeb322cc281690faa7ab6357`（lane 証拠を確定した HEAD）。final PR head は verified head に evidence/docs-only commit を積んだ branch tip であり、その SHA は本 PR の headRefOid を正本とする（本ファイルは自己 commit の SHA を埋め込めない）。`ci.yml` は workflow_dispatch 専用で pull_request/push trigger がないため branch CI checks は起動していない。手動 dispatch は routine gate にせず、main 検証は Daily CI に委譲する。

### pstack Verification

- Runtime Verification: native `fmt-check`/`check`/`lint`/`test`/`test-formal` の実走結果を lane table に記録する。`mise run fmt-check` は今回 exit 0 で Pass した。
- Formal Verification: 新規6 child は default CaDiCaL、34 regression exact filter は canonical selective Kani で実走した結果を lane table に記録する。既存の p12_t00 first_accepted regression 2 lane は slice37 由来の kissat attribute を使う。slice48 で solver 変更はなく、timeout/inconclusive は Pass にしない。

### Lane disclosure

mismatch 0 が必要な ledger/raw log/exit artifact 機械照合の結果は `0` 件。全 lane の詳細な raw artifact と process monitor artifact は `evidence/sv659/` にある。digest は SHA-256 の先頭12桁。

| lane id | command | verdict | OS/arch | start HEAD | exit | class | reason | raw/exit digest |
| --- | --- | --- | --- | --- | ---: | --- | --- | --- |
| `native-fmt-check` | `mise run fmt-check` | Pass | Windows x64 | `90ecd840d2e8675e533f972cd0a471b2b3ea0fbf` | 0 | canonical | - | `A17165A919BA` / `9A271F2A916B` |
| `native-fmt-aux` | `mise exec -- cargo fmt -p synvelis-gateway -- --check` | Pass | Windows x64 | `90ecd840d2e8675e533f972cd0a471b2b3ea0fbf` | 0 | auxiliary | - | `389B145A0575` / `9A271F2A916B` |
| `native-check` | `mise run check synvelis-gateway` | Pass | Windows x64 | `90ecd840d2e8675e533f972cd0a471b2b3ea0fbf` | 0 | canonical | - | `1D33D7FDFE40` / `9A271F2A916B` |
| `native-lint` | `mise run lint synvelis-gateway` | Pass | Windows x64 | `90ecd840d2e8675e533f972cd0a471b2b3ea0fbf` | 0 | canonical | - | `4B2879CC355E` / `9A271F2A916B` |
| `native-test` | `mise run test synvelis-gateway` | Pass | Windows x64 | `90ecd840d2e8675e533f972cd0a471b2b3ea0fbf` | 0 | canonical | - | `84D1239BB08B` / `9A271F2A916B` |
| `native-test-formal` | `mise run test-formal` | Pass | Windows x64 | `90ecd840d2e8675e533f972cd0a471b2b3ea0fbf` | 0 | canonical | - | `9AA969D1BE13` / `9A271F2A916B` |
| `native-prek` | `mise exec -- prek run --all-files` | Pass | Windows x64 | `90ecd840d2e8675e533f972cd0a471b2b3ea0fbf` | 0 | canonical | - | `EA7150F6BB8E` / `9A271F2A916B` |
| `slice48-bad-header` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=replay_partition_bad_header_bounded KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `90ecd840d2e8675e533f972cd0a471b2b3ea0fbf` | 0 | canonical | - | `9036133C17E9` / `13BF7B3039C6` |
| `slice48-class-p00-bad-checksum` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=proofs::replay_class_payload00_outcomes::bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `90ecd840d2e8675e533f972cd0a471b2b3ea0fbf` | 0 | canonical | - | `8CB30594D888` / `13BF7B3039C6` |
| `slice48-exact-len00-single` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=proofs::replay_exact_len00_bounded KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `90ecd840d2e8675e533f972cd0a471b2b3ea0fbf` | 0 | canonical | - | `3D0C6978E302` / `13BF7B3039C6` |
| `slice48-exact-len01-single` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=proofs::replay_exact_len01_bounded KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `90ecd840d2e8675e533f972cd0a471b2b3ea0fbf` | 0 | canonical | - | `F080F63B71B4` / `13BF7B3039C6` |
| `slice48-incomplete-first` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=replay_partition_incomplete_first_frame_bounded KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `90ecd840d2e8675e533f972cd0a471b2b3ea0fbf` | 0 | canonical | - | `9CCCA1601725` / `13BF7B3039C6` |
| `slice48-kgj02` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=encode_replay_roundtrip_bounded KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `90ecd840d2e8675e533f972cd0a471b2b3ea0fbf` | 0 | canonical | - | `69DC17A75789` / `13BF7B3039C6` |
| `slice48-kgj03` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=nonzero_seq_is_gap_bounded KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `90ecd840d2e8675e533f972cd0a471b2b3ea0fbf` | 0 | canonical | - | `CFC8D0968AFA` / `13BF7B3039C6` |
| `slice48-mutant-p01-t08-first-accepted` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p01_t08::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Fail | Windows x64 host / WSL2 Ubuntu x86_64 | `90ecd840d2e8675e533f972cd0a471b2b3ea0fbf` | 1 | canonical | Counterexample | `99A47A701B11` / `F1B2F6628001` |
| `slice48-p00-t08-first-accepted` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p00_t08::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `90ecd840d2e8675e533f972cd0a471b2b3ea0fbf` | 0 | canonical | - | `7A467F68895F` / `13BF7B3039C6` |
| `slice48-p00-t08-first-bad-checksum` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p00_t08::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `90ecd840d2e8675e533f972cd0a471b2b3ea0fbf` | 0 | canonical | - | `109F79CAE850` / `13BF7B3039C6` |
| `slice48-p00-t08-first-sequence-gap` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p00_t08::first_sequence_gap KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `90ecd840d2e8675e533f972cd0a471b2b3ea0fbf` | 0 | canonical | - | `8BBF1324B335` / `13BF7B3039C6` |
| `slice48-p01-t08-first-accepted` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p01_t08::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `90ecd840d2e8675e533f972cd0a471b2b3ea0fbf` | 0 | canonical | - | `210325F8A34F` / `13BF7B3039C6` |
| `slice48-p01-t08-first-bad-checksum` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p01_t08::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `90ecd840d2e8675e533f972cd0a471b2b3ea0fbf` | 0 | canonical | - | `2573E782AC2D` / `13BF7B3039C6` |
| `slice48-p01-t08-first-sequence-gap` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p01_t08::first_sequence_gap KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `90ecd840d2e8675e533f972cd0a471b2b3ea0fbf` | 0 | canonical | - | `C778A094581B` / `13BF7B3039C6` |
| `slice48-postrevert-p01-t08-first-accepted` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p01_t08::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `90ecd840d2e8675e533f972cd0a471b2b3ea0fbf` | 0 | canonical | - | `DCB91F62EA33` / `13BF7B3039C6` |
| `slice48-regression-p05-t08-first-accepted` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p05_t08::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `90ecd840d2e8675e533f972cd0a471b2b3ea0fbf` | 0 | canonical | - | `54859A002993` / `13BF7B3039C6` |
| `slice48-regression-p08-t14-first-accepted` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p08_t14::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `90ecd840d2e8675e533f972cd0a471b2b3ea0fbf` | 0 | canonical | - | `861C60EEC78B` / `13BF7B3039C6` |
| `slice48-regression-p11-t00-first-accepted` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p11_t00::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `90ecd840d2e8675e533f972cd0a471b2b3ea0fbf` | 0 | canonical | - | `D32D567C1C9B` / `13BF7B3039C6` |
| `slice48-regression-p12-t00-first-accepted` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p12_t00::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `90ecd840d2e8675e533f972cd0a471b2b3ea0fbf` | 0 | canonical | - | `843F67855A9D` / `13BF7B3039C6` |
| `slice48-regression-p12-t00-first-bad-checksum` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p12_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `90ecd840d2e8675e533f972cd0a471b2b3ea0fbf` | 0 | canonical | - | `6CC8BA6FECCF` / `13BF7B3039C6` |
| `slice48-regression-p12-t00-first-sequence-gap` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p12_t00::first_sequence_gap KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `90ecd840d2e8675e533f972cd0a471b2b3ea0fbf` | 0 | canonical | - | `9052A49296AA` / `13BF7B3039C6` |
| `slice48-slice20-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p20_t04::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `90ecd840d2e8675e533f972cd0a471b2b3ea0fbf` | 0 | canonical | - | `C23CADB956E9` / `13BF7B3039C6` |
| `slice48-slice21-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p00_t16::accepted_declared_length KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `90ecd840d2e8675e533f972cd0a471b2b3ea0fbf` | 0 | canonical | - | `D7416A84B945` / `13BF7B3039C6` |
| `slice48-slice22-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p01_t17::accepted_bad_version KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `90ecd840d2e8675e533f972cd0a471b2b3ea0fbf` | 0 | canonical | - | `62A7545193A2` / `13BF7B3039C6` |
| `slice48-slice23-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p05_t07::first_sequence_gap KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `90ecd840d2e8675e533f972cd0a471b2b3ea0fbf` | 0 | canonical | - | `4440DA36773D` / `13BF7B3039C6` |
| `slice48-slice24-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p01_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `90ecd840d2e8675e533f972cd0a471b2b3ea0fbf` | 0 | canonical | - | `B705A7813789` / `13BF7B3039C6` |
| `slice48-slice25-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p02_t00::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `90ecd840d2e8675e533f972cd0a471b2b3ea0fbf` | 0 | canonical | - | `D85F7893FF85` / `13BF7B3039C6` |
| `slice48-slice26-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=proofs::replay_class_payload24_outcomes::accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `90ecd840d2e8675e533f972cd0a471b2b3ea0fbf` | 0 | canonical | - | `832E5DD35481` / `13BF7B3039C6` |
| `slice48-slice27-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p03_t00::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `90ecd840d2e8675e533f972cd0a471b2b3ea0fbf` | 0 | canonical | - | `423DFA11AD0E` / `13BF7B3039C6` |
| `slice48-slice28-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p04_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `90ecd840d2e8675e533f972cd0a471b2b3ea0fbf` | 0 | canonical | - | `11DAAFF032B6` / `13BF7B3039C6` |
| `slice48-slice29-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p05_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `90ecd840d2e8675e533f972cd0a471b2b3ea0fbf` | 0 | canonical | - | `09D596C1CE70` / `13BF7B3039C6` |
| `slice48-slice30-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p06_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `90ecd840d2e8675e533f972cd0a471b2b3ea0fbf` | 0 | canonical | - | `D434D8860A21` / `13BF7B3039C6` |
| `slice48-slice31-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p07_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `90ecd840d2e8675e533f972cd0a471b2b3ea0fbf` | 0 | canonical | - | `4A977E15579C` / `13BF7B3039C6` |
| `slice48-slice32-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p08_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `90ecd840d2e8675e533f972cd0a471b2b3ea0fbf` | 0 | canonical | - | `308F7D155DF9` / `13BF7B3039C6` |
| `slice48-slice33-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p09_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `90ecd840d2e8675e533f972cd0a471b2b3ea0fbf` | 0 | canonical | - | `9F0AB6B6D0FB` / `13BF7B3039C6` |
| `slice48-slice34-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p10_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `90ecd840d2e8675e533f972cd0a471b2b3ea0fbf` | 0 | canonical | - | `0BC99D6B2BF1` / `13BF7B3039C6` |
| `slice48-slice35-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p11_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `90ecd840d2e8675e533f972cd0a471b2b3ea0fbf` | 0 | canonical | - | `7792E51A1FD5` / `13BF7B3039C6` |
| `slice48-slice36-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p12_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `90ecd840d2e8675e533f972cd0a471b2b3ea0fbf` | 0 | canonical | - | `6CCB5081D43A` / `13BF7B3039C6` |
| `slice48-slice37-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p12_t00::first_accepted KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `90ecd840d2e8675e533f972cd0a471b2b3ea0fbf` | 0 | canonical | - | `A87BBC2E3819` / `13BF7B3039C6` |
| `slice48-slice38-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p13_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `90ecd840d2e8675e533f972cd0a471b2b3ea0fbf` | 0 | canonical | - | `143647CA1985` / `13BF7B3039C6` |
| `slice48-slice39-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p14_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `90ecd840d2e8675e533f972cd0a471b2b3ea0fbf` | 0 | canonical | - | `213B6FAA2C76` / `13BF7B3039C6` |
| `slice48-slice47-representative` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p15_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani` | Pass | Windows x64 host / WSL2 Ubuntu x86_64 | `90ecd840d2e8675e533f972cd0a471b2b3ea0fbf` | 0 | canonical | - | `E33C10494CC7` / `13BF7B3039C6` |
| `mutation-native-baseline` | `mise run test-formal` | Pass | Windows x64 | `90ecd840d2e8675e533f972cd0a471b2b3ea0fbf` | 0 | canonical | - | `E08EB4FD91D3` / `9A271F2A916B` |
| `mutation-native-mutant` | `mise run test-formal` | Fail | Windows x64 | `90ecd840d2e8675e533f972cd0a471b2b3ea0fbf` | 101 | canonical | mutation detected | `1F60426118F3` / `39B8DC3FC8B4` |
| `mutation-native-postrevert` | `mise run test-formal` | Pass | Windows x64 | `90ecd840d2e8675e533f972cd0a471b2b3ea0fbf` | 0 | canonical | - | `CA78AA20FD0D` / `9A271F2A916B` |

### Fixed-point and dirty-worktree measurement

canonical Kani/native lane は measurement surface を commit 済み HEAD `90ecd840d2e8675e533f972cd0a471b2b3ea0fbf` に固定して実行した。verified head `e6392a5ca9733bacfeb322cc281690faa7ab6357` 以降に積まれる commit は evidence/docs-only であり、measurement surface diff は lane head から final PR head まで empty である。final PR head の SHA は本ファイルに埋め込めないため本 PR の headRefOid を正本とし、final PR head で lane を実行したとは主張しない。mutation mutant だけは意図的な dirty-worktree measurementで、baseline/revert/mutant を hash で区別する。lane head から verified head までの commit chain は次のとおりである。

```text
e6392a5c test(verification): slice48 Kani/native/mutation 証拠と docs を確定する
```

verified head 以降の commit chain（この本文を確定する commit を除く）は次のとおりであり、いずれも evidence/docs-only で measurement surface を変更しない。

```text
375c176a test(verification): slice48 PR 本文生成スクリプトと本文を追加する
```

measurement surface diff の exact command と結果は次のとおりである。`empty` は差分なしを意味する。final PR head で同じ command を実行しても empty である。

```text
$ git diff --name-only 90ecd840d2e8675e533f972cd0a471b2b3ea0fbf..HEAD -- crates/synvelis-gateway/src/journal.rs crates/synvelis-gateway/tests/formal_journal/ tools/run-formal-kani.mjs mise.toml mise.ci.toml Cargo.toml Cargo.lock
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
