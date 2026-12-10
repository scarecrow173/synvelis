# synvelis#128 — TIM-04 offline recipe evidence slice 再検証台帳

synvelis PR #961（TIM-04 slice: `PluginStateEvidence` 投影 +
offline recipe per-processor Strict gate）の Judge REJECT
（conductor-fail 1/2）対応後の再検証。blocking defect 2件 —
`PluginStateRecipe` 公開 API の source-incompatible 化と
current-head evidence 欠落 — を、`evidence` field の additive
復元と本 head での正規検証実行で解消した。本台帳は Issue の
受入または Close を主張しない。

## 実行条件

- 検証実行 head: `ba35c29824224170090a3dad6d014bcc4cf355e9`
  （全コマンドをこの head の working tree で実行。`exits-recipe-evidence.txt`
  の `run_head` が正本。この head 以降の差分は `evidence/` のみで、
  `crates/` 以下に変更はない）
- merge 内容: `origin/main` `45961d8e5dba18f262f686eef051a7567fd62285`
  を `95cee99a` で merge 済み（最新 main を取り込み済み）
- Ruviform 解決 SHA: `202b560c4395dcee9e1cd8047fb43996074480e8`
  （`Cargo.lock` 解決 rev）
- OS/arch: `Microsoft Windows 11 Pro 10.0.26300` / `x64`
- 工具: Rust `1.99.1`（`58cf8f9c3`、rustup 管理）、mise 管理
  toolchain、default features
- Assurance level: Example Tested。headless/mock lane のみ。
  実 plugin ABI・GUI-L2・EXT-L3 は本 slice の対象外
  （`docs/test-specs/tim04-offline-recipe-evidence.md` の
  Verification lanes に従い NotRun）

## Case verdict

| Case | 期待 | 観測 | verdict | log |
| --- | --- | --- | --- | --- |
| `SV128-API-01` 公開 API additive | `PluginStateRecipe` が records 導入前の `evidence: PluginStateQualitySummary` field を維持しつつ `records: Vec<PluginStateEvidence>` を追加で持ち、既存 consumer の field 読み取りを壊さない | `spec.rs` が `{ policy, evidence, records, manifest_digest }` を公開。両 constructor が `evidence` を `PluginStateQualitySummary::of_evidence(&records)` で充填し、`summary()` は records から再集計（records authoritative）。`recipe_from_save_receipt_carries_structured_evidence` が `evidence == summary()` を assert | Pass | [test-synvelis-render.log](test-synvelis-render.log) |
| `SV128-EVID-01` current-head evidence | 検証実行 head に束縛された raw log + SHA-256 の evidence が `evidence/sv128/` に存在する | 本台帳・`exits-recipe-evidence.txt`・8 本の raw log を `run_head=ba35c298` に束縛して追加。前 slice・別 head の記録は転用していない | Pass | 本ファイル |
| `SV128-GATE-01` Strict gate 非回帰 | per-processor coverage・exact eligibility・binding 一致の fail-closed gate が維持される | `tests/tim04_plugin_state.rs` 12 passed / 0 failed（preflight gate 行列 + e2e + constructor 契約） | Pass | [test-synvelis-render.log](test-synvelis-render.log) |
| `SV128-PROJ-01` project 側非回帰 | `PluginStateEvidence` 投影・`evidences()`・`of_evidence` の project 契約が維持される | `mise run test synvelis-project` 802 passed / 0 failed / 3 ignored | Pass | [test-synvelis-project.log](test-synvelis-project.log) |
| `SV128-RT-01` RT 契約非回帰 | `rt_` filter の RT no-alloc/no-block 契約が維持される | `mise run test-rt` workspace 全 test binary で 201 passed / 0 failed / 14 ignored | Pass | [test-rt.log](test-rt.log) |
| GUI-L2 / EXT-L3 / 実 plugin ABI lane | 実 GUI・実 ABI での確認 | 本 slice は recipe evidence 構造と preflight gate のみ。test-spec で NotRun 指定 | Required / NotRun | なし |

## 実行コマンドと結果

全コマンドを検証実行 head `ba35c29824224170090a3dad6d014bcc4cf355e9`
の working tree で実行した。exit code の正本は
[exits-recipe-evidence.txt](exits-recipe-evidence.txt)（全 8 件 exit=0）。
各 raw log の SHA-256 は次表のとおり（64 hex 完全表記）。

| command | exit | raw log | SHA-256 |
| --- | --- | --- | --- |
| `mise run fmt-check` | 0 | [fmt-check.log](fmt-check.log) | `e047054ca91f0b1d77ea02ad2c4402729d93d24eea98adcbab9831feb60f09dc` |
| `mise run check synvelis-project` | 0 | [check-synvelis-project.log](check-synvelis-project.log) | `f29c59b3e71114ceaf460de9b23e4e1a639dccb2d971c5bd7f3d00d1a3d41d50` |
| `mise run lint synvelis-project` | 0 | [lint-synvelis-project.log](lint-synvelis-project.log) | `9086fffbe20758f104a1645a8bc66e8755c8159717efa5acce0bd703fb300666` |
| `mise run check synvelis-render` | 0 | [check-synvelis-render.log](check-synvelis-render.log) | `cda6e46e9e03bd90c3b4fbe301927b1a1ee1b0a2a60eda826f7afc53b5009086` |
| `mise run lint synvelis-render` | 0 | [lint-synvelis-render.log](lint-synvelis-render.log) | `4d970a92e907c8db65625aedec4ac6713e068b179b42ee1717d200c617f4fdd0` |
| `mise run test synvelis-project` | 0 | [test-synvelis-project.log](test-synvelis-project.log) | `b228237a630da930bf8b32191752f34ec4ea3ec5bcdc40a5c650d5dfa4a56d24` |
| `mise run test synvelis-render` | 0 | [test-synvelis-render.log](test-synvelis-render.log) | `6a5e8620e4b4a22b23a44a7eca7eab0fb221b5b4bf2c14aadacad6c349d462ae` |
| `mise run test-rt` | 0 | [test-rt.log](test-rt.log) | `42133c62194d5343dfbf7508a4f075270efe339f37a47d2405f7c68ef900f13a` |

`test-synvelis-render.log` の `tests/tim04_plugin_state.rs` は
12 passed / 0 failed（crate 全体で 146 passed / 0 failed / 2 ignored、
15 test binaries + doc-tests）。`test-synvelis-project.log` は
802 passed / 0 failed / 3 ignored（72 test binaries + doc-tests）。
`test-rt.log` は `rt_` filter で workspace 全 406 test binaries を
対象に 201 passed / 0 failed / 14 ignored。

## 補足

- `PluginStateRecipe` の `evidence` field は records 導出集計の互換
  ミラーであり、records が authoritative。手組み recipe で両者が
  乖離しうるが、Strict gate と `summary()` は records のみを読む
  ため fail-closed 性は損なわれない。詳細は
  `docs/designs/tim04-offline-recipe-evidence.md` を参照。
- 既存 `evidence/sv128/` 配下の `*.jsonl` / `tim04-*.md` は前
  slice・別 head の記録であり、本 slice の Pass 証拠としては
  転用していない。
