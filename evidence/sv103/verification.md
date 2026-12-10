# PC-C6 acceptance ledger verification (Issue #103 / synvelis#103)

OS: Windows 11 Pro 10.0.26300（worktree
`sv103-pc-c6-ledger`）。CPU: Intel Core i9-9900K。
FS: NTFS（C:）。toolchain は `mise.toml` 管理（rustc
`1.99.1`、edition 2024、CI pin `1.99.0`）。canonical =
`mise run` 経由。cargo 直接実行は補助証拠。

Synvelis base SHA: `eac70aca419508c9837fa18a03f4f75223e52749`
（origin/main HEAD）。Ruviform resolved SHA:
`fd1d4d5f4de57092b96ad1cd309b85fe47cbef38`（`Cargo.lock`）。

本 slice は docs/evidence のみ（新規 test fixture 追加なし —
`acceptance-ledger.md`「fixture 補完判定」参照）。検証は
ledger が引用する headless fixture の実測 green を確認する
ために実施した。

## 実行結果

| コマンド | OS | toolchain | exit | 結果 |
| --- | --- | --- | --- | --- |
| `mise run fmt-check` | Windows 11 | mise rust 1.99.1 | 0 | Passed（`cargo fmt --all -- --check`） |
| `mise run check synvelis-project` | Windows 11 | 同上 | 0 | Passed |
| `mise run check synvelis-player` | Windows 11 | 同上 | 0 | Passed |
| `mise run lint synvelis-project` | Windows 11 | 同上 | 0 | Passed（clippy `-D warnings`） |
| `mise run lint synvelis-player` | Windows 11 | 同上 | 0 | Passed（clippy `-D warnings`） |
| `mise run test synvelis-project` | Windows 11 | 同上 | 0 | Passed（全 test binary green — `pc_c6_oracle_rel` 7・`pc_c6_oracle_tr` 8・`pc_c2_relation` 5・`trace_c3` 6・`aut_02` 15・`controller_store` 11・`plugin_state`・`pc_b_rt` 等を含む） |
| `mise run test synvelis-player` | Windows 11 | 同上 | 0 | Passed（全 test binary green — `pc_c6_oracle_pl` 8・`pc_c6_oracle_pl_rt` 1・`pc_c6_oracle_tr_dispatch` 8・`trace_c3_05` 5・`trace_c3_05_rt` 1・`pc_c4_*`・`tim03_*`・`tim04_plugin_state` 9・`pc_b` 8 等を含む） |
| `mise run test synvelis-workspace` | Windows 11 | 同上 | 0 | Passed（補助 — ledger が引用する oracle fixture の実測確認。`pc_c6_oracle_rec` 8・`pc_c6_oracle_ui` 7・`pc_c1`・`aut_01` 15・`aut_03` 19・`aut_04`・`aut_04_rt`・`pc_a`・`uic5` 14・`uic5_04` 10・`rel_c5` 11・`sv47_controls` 25・`sf_05`/`sf_05_s2` 等を含む） |

## 補助証拠

- `cargo fmt`/`clippy`/`test` の直接実行は反復中の補助証拠。
  canonical な記録は上表の `mise run` 行。
- `mise run test synvelis-workspace` は task 指定の正規検証
  コマンド一覧外だが、ledger が `synvelis-workspace/tests/`
  の fixture を Pass-measured の根拠として引用するため、
  引用の正直性のために実行した（変更範囲に比例した検証 —
  POLICIES.md §5）。
- `mise run check`/`lint` の `synvelis-workspace` は本 slice が
  同 crate を変更していないため未実行（`test` のみ証拠引用の
  ため実行）。

## Expected vs Observed（引用 fixture の代表例）

| fixture | expected | observed | result |
| --- | --- | --- | --- |
| `pc_c6_oracle_rec.rs` 8 tests | record_start fixed context・CAS/stale 点列保持・1 Undo・rebase・LoopWrap・mode gating・scope drift が宣言モデルと field 一致 | 全 assert 一致（8/8 pass） | Pass |
| `pc_c6_oracle_rel.rs` 7 tests | REL01〜07 が宣言 edge 集合の独立 BFS 導出と一致 | 全 assert 一致（7/7 pass） | Pass |
| `pc_c6_oracle_tr.rs` 8 tests | TR01〜08 の stage/stale/provenance/silence/bounded が宣言と一致 | 全 assert 一致（8/8 pass） | Pass |
| `pc_c6_oracle_tr_dispatch.rs` 8 tests | 実 ledger 経路の TR01/02/03/04/05/06/07/08 が oracle 導出と field 一致 | 全 assert 一致（8/8 pass） | Pass |
| `pc_c6_oracle_pl.rs` 8 tests + `pc_c6_oracle_pl_rt.rs` | PL01〜08 の pin/typed reject/QueueFull/atomic/min-frame-offset/zero-misdelivery/boundary が宣言と一致・warm hot path alloc=0 | 全 assert 一致（9/9 pass） | Pass |
| `pc_c6_oracle_ui.rs` 7 tests | UI01〜07 の relation view/nav/stale/2window/lifecycle/boundary marker が宣言と一致 | 全 assert 一致（7/7 pass） | Pass |

## 未検証（NotRun/Unsupported）

- `mise run test-rt`（workspace RT no-alloc/no-block）: 本 slice
  は docs/evidence のみで RT hot path を変更していないため
  scoped 検証の対象外。既存 `*_rt.rs` は `mise run test` で
  green を確認済み。
- `*-full`・`*-msrv`・Feature Matrix・3OS 横断・Golden/長時間
  回帰: 日常検証の対象外（Daily/Manual Full CI の責務）。
  ユーザー指定により MSRV 系タスクは実行しない。
- `check`/`lint` の `synvelis-workspace`: 同上（変更なし）。
- 実機 audio device・実 plugin（VST3/CLAP/AU）・実 OS GUI・
  両 consumer: `external-gates.md` 参照 — 全て NotRun/
  external owner。
- 絶対性能閾値（REL07 大規模 graph・X5 recorded points perf・
  PL/TR の RT latency）: baseline 未確定のため NotRun
  （sanity 上限/alloc-free のみ計測済み）。
- merge 後対象 SHA の CI covering run: NotRun pending
  （merge 後の CI 証拠は Coordinator が確認）。

---

# 2026-12-10 audit refresh verification（2026-12-11 再実行・SHA 再束縛）

OS: Windows 11 Pro 10.0.26300（worktree
`sv103-pc-c6-audit`）。CPU: Intel Core i9-9900K。FS: NTFS
（G:）。toolchain は `mise.toml` 管理（rustc `1.99.1`、
edition 2024、CI pin `1.99.0`）。canonical = `mise run`
経由。

Synvelis 検証 SHA: `7dd66fe39fcdbeb24e5417e7bbef6155233b1012`
（2026-12-11 に `git merge origin/main` で origin/main
`3fc0181fb5f09472a05ed790d7f2575622145781` を取込んだ merge
`3d390b6a` に test-only 修正 `7dd66fe3` を載せた tree。
後続の evidence commit は docs のみで検証対象コードに差分
なし）。Ruviform resolved SHA:
`b252684211675b7bcc1f5cfd0a0611f7858d9165`（`Cargo.lock`）。
`ui/vendor/ruviform` は fresh worktree の stale 状態を
`mise run sync-ui-deps` で lock rev へ再同期し、
`check-ruviform-rev` Pass を確認（synvelis#230 の正規復旧）。

2026-12-10 記録では `0ff4906d` を「origin/main HEAD」と記述
したが、同 SHA は当時の merge-base であり main HEAD は
`3fc0181f`、記録した lane 結果も oracle 修復前 base のもの
ではなく修復込み tree のものであった（Judge REJECT 指摘）。
2026-12-11 に merge 後 tree で全 lane を再実行し、結果を上記
検証 SHA に束縛した。本 slice は `evidence/sv103/` の
docs/evidence 更新に加え、`test-tim04-l1` stale oracle の
test-only 修復（`bcbfca16`）と evidence JSON の実操作記録
修正（`7dd66fe3`、test-only）を含む。production code 変更
なし。2026-11-14 ledger が引用する headless fixture の現行
tree での再実測と、real-ABI L1 lane の再実行結果を記録する。

## 実行結果

| コマンド | OS | toolchain | exit | 結果 |
| --- | --- | --- | --- | --- |
| `mise run fmt-check` | Windows 11 | mise rust 1.99.1 | 0 | Passed（`cargo fmt --all -- --check`） |
| `mise run check-ruviform-rev` | Windows 11 | 同上 | 0 | Passed（REV match、`sync-ui-deps` 後） |
| `mise run test synvelis-project` | Windows 11 | 同上 | 0 | Passed（全 test binary green — `pc_c6_oracle_rel` 7・`pc_c6_oracle_tr` 8・`pc_c2_relation`・`trace_c3`・`tim03_*`・`tim04_plugin_state` 12 等。73 test result blocks・801 tests 全 ok・failed 0） |
| `mise run test synvelis-player` | Windows 11 | 同上 | 0 | Passed（`pc_c6_oracle_pl` 8・`pc_c6_oracle_pl_rt`・`pc_c6_oracle_tr_dispatch` 8・`trace_c3_05(_rt)`・`tim03_*`・`tim04_plugin_state`・`tim04_l1/real_abi_state` は artifact-dependent で設計どおり ignored。64 test result blocks・415 tests 全 ok・failed 0） |
| `mise run test synvelis-workspace` | Windows 11 | 同上 | 0 | Passed（`pc_c6_oracle_rec` 8・`pc_c6_oracle_ui` 7・`pc_c1`・`aut_01〜04`・`pc_a`・`uic5` 14・`uic5_04` 10・`rel_c5`・`sv47_controls`・`sf_05*` 等。47 test result blocks・552 tests 全 ok・failed 0） |
| `mise run test-tim04-real-abi` | Windows 11 | 同上 | 0 | Passed（8/8 — 実 VST3/CLAP test_stateful/test_fault cdylib を production `PluginHost`/`PluginStateHost`/`PluginStateSession`/`DirectoryPluginStateStore` で実走。ruviform rev `b2526842` で再確認） |
| `mise run test-pc-c4-l1` | Windows 11 | 同上 | 0 | Passed（`pc_c4_l1_real_abi_binding` 2/2・`pc_c4_l1_typed_rejects` 2/2・`pc_c4_l1_rt_contract` 2/2 — 実 VST3/CLAP cdylib × production composition/L1 path。typed rejects は VST3/CLAP 各 17/17 Pass。rt_contract は 24 measured blocks alloc=0・bounded queue/nonblocking verdict Pass） |
| `mise run test-tim04-l1` | Windows 11 | 同上 | 0 | Passed（5/5 — `l1_permission_fault_matrix_real_rfst` 含む。stale oracle は `bcbfca16` で test-only 修復済み、evidence JSON の実操作記録は `7dd66fe3` で修正。検出経緯は `acceptance-ledger.md` refresh 節） |
| `mise run test-tim04-offline-export-l1` | Windows 11 | 同上 | 0 | Passed（2/2 — VST3/CLAP test_stateful full export PCM bit-exact） |
| `mise run check synvelis-player` | Windows 11 | 同上 | 0 | Passed（`cargo check --locked --all-targets`） |
| `mise run lint synvelis-player` | Windows 11 | 同上 | 0 | Passed（`cargo clippy --locked --all-targets -p synvelis-player -- -D warnings`） |
| `mise run test-rt` | Windows 11 | 同上 | 0 | Passed（workspace `rt_` filter — 407 test result blocks 全 ok・failed 0） |

## 補助証拠

- `cargo fmt`/`clippy`/`test` の直接実行は反復中の補助証拠。
  canonical な記録は上表の `mise run` 行。
- `mise run test-rt`・`check`/`lint` の `synvelis-workspace`:
  変更は `evidence/sv103/` docs と `synvelis-player` の
  `#[ignore]`d artifact-dependent test file のみで
  production code 非変更だが、Judge REJECT 修正に伴う
  再検証として `test-rt`・`check`/`lint synvelis-player`
  を実行した（上表）。`check`/`lint` の
  `synvelis-workspace` は未実行（変更なし — `test` のみ
  証拠引用のため実行）。
- real-ABI L1 lane（`test-pc-c4-l1`/`test-tim04-l1`/
  `test-tim04-real-abi`/`test-tim04-offline-export-l1`）は
  本 slice で検証 SHA `7dd66fe3`・ruviform rev `b2526842`
  で全て再実行した（上表）。`test-tim04-l1` は stale oracle
  修復済み tree で 5/5 Pass。`tim03_l1_*` transport/tempo/
  loop lane（`evidence/sv127/`）は本 slice では再実行して
  いない（NotRun — 記録済み証拠を参照統合）。

## Expected vs Observed（refresh で再実測した fixture の代表例）

| fixture | expected | observed | result |
| --- | --- | --- | --- |
| `pc_c6_oracle_rec.rs` 8 tests | record_start fixed context・CAS/stale 点列保持・1 Undo・rebase・LoopWrap・mode gating・scope drift が宣言モデルと field 一致 | 全 assert 一致（8/8 pass） | Pass |
| `pc_c6_oracle_rel.rs` 7 tests | REL01〜07 が宣言 edge 集合の独立 BFS 導出と一致 | 全 assert 一致（7/7 pass） | Pass |
| `pc_c6_oracle_tr.rs` 8 tests | TR01〜08 の stage/stale/provenance/silence/bounded が宣言と一致 | 全 assert 一致（8/8 pass） | Pass |
| `pc_c6_oracle_tr_dispatch.rs` 8 tests | 実 ledger 経路の TR01〜08 が oracle 導出と field 一致 | 全 assert 一致（8/8 pass） | Pass |
| `pc_c6_oracle_pl.rs` 8 tests + `pc_c6_oracle_pl_rt.rs` | PL01〜08 の pin/typed reject/QueueFull/atomic/min-frame-offset/zero-misdelivery/boundary が宣言と一致・warm hot path alloc=0 | 全 assert 一致（9/9 pass） | Pass |
| `pc_c6_oracle_ui.rs` 7 tests | UI01〜07 の relation view/nav/stale/2window/lifecycle/boundary marker が宣言と一致 | 全 assert 一致（7/7 pass） | Pass |
| `tim04_real_abi_state.rs` 8 tests（`test-tim04-real-abi`） | 実 ABI test plugin の state quality/fault/corrupt blob/capability matrix が typed verdict で観測される | 8/8 pass（現行 ruviform rev `b2526842`） | Pass |
| `tim04_l1_abi_state.rs` 5 tests（`test-tim04-l1`） | permission fault matrix の denied read が publish 前に fail-closed し success にならない | 5/5 pass（検証 SHA `7dd66fe3` の修復済み tree で再実行。ManifestRead denial case の evidence JSON は publish 未到達を `publish_attempted:false`・`denied_phase` で記録） | Pass |

## 未検証（NotRun/Unsupported）— refresh 分

- `tim03_l1_*` transport/tempo/loop/frame-offset lane
  （`evidence/sv127/`）の検証 SHA `7dd66fe3` での再実行:
  NotRun（記録済み証拠を参照統合 — 上記「補助証拠」参照）。
- 実機 audio device・実 plugin GUI/native dock・実 OS GUI・
  両 consumer: `external-gates.md` 2026-12-10 節参照 —
  NotRun/external owner（変更なし）。
- 絶対性能閾値: baseline 未確定のため NotRun（変更なし）。
- merge 後対象 SHA の CI covering run: NotRun pending
  （merge 後の CI 証拠は Coordinator が確認）。
