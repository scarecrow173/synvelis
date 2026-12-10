# synvelis#128 — TIM-04 offline recipe evidence slice 再検証台帳

synvelis PR #961（TIM-04 slice: `PluginStateEvidence` 投影 +
offline recipe per-processor Strict gate）の Judge REJECT
（conductor-fail 2/2）対応後の再検証。blocking defect —
`PluginStateRecipe` への required public `records` field 追加が
既存 `{ policy, evidence, manifest_digest }` struct literal の
構築互換を壊す非 additive 変更であり、`evidence` mirror と
`records` が public 独立 mutation で乖離しうること — を、
two-type 分割（legacy `PluginStateRecipe` は main と同一形状に
復元、新規 `PluginStateEvidenceRecipe` が `records` を唯一の
正本として保持し `summary()` は呼出毎に `of_evidence` で導出、
mirror を構造的に持たない）で解消した。本台帳は Issue の
受入または Close を主張しない。

## 実行条件

- 検証実行 head: `d0f988a7e998b07ff61ab95ea313bd683501783e`
  （全コマンドをこの head の working tree で実行。`exits-recipe-evidence.txt`
  の `run_head` が正本。この head 以降の差分は `evidence/` のみで、
  `crates/` 以下に変更はない）
- merge 内容: `origin/main` `0ff4906d661aba6da670fb163f9ae63886fa183b`
  を merge 済み（#963 `sv954-input-boundary`・#964 ruviform rev
  `b2526842`・#965 `sv659-next-slice` を含む最新 main を取り込み済み）
- Ruviform 解決 SHA: `b252684211675b7bcc1f5cfd0a0611f7858d9165`
  （`Cargo.lock` 解決 rev。`mise run sync-ui-deps` 済み、
  `mise run check-ruviform-rev` で REV match を確認）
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
| `SV128-API-01` 公開 API additive・構築互換 | `PluginStateRecipe` が records 導入前と同一の `{ policy, evidence, manifest_digest }` 3 pub field のみを持ち、既存 consumer の struct literal 構築・field 読み取りを壊さない。per-processor records は別型 `PluginStateEvidenceRecipe` が担う | `spec.rs` の `PluginStateRecipe` は main と同一形状に復元。新規 `PluginStateEvidenceRecipe { policy, records, manifest_digest }` が `records` を唯一の正本として保持し、`summary()` は呼出毎に `PluginStateQualitySummary::of_evidence(&self.records)` で導出（保存 mirror なし → desync は構造的に不可能）。`ExportRequest.plugin_state` / `ExportReceipt.plugin_state` は `Option<PluginStateEvidenceRecipe>`。`legacy_plugin_state_recipe_literal_still_compiles` が旧 literal 構築を検証 | Pass | [test-synvelis-render.log](test-synvelis-render.log) |
| `SV128-EVID-01` current-head evidence | 検証実行 head に束縛された raw log + SHA-256 の evidence が `evidence/sv128/` に存在する | 本台帳・`exits-recipe-evidence.txt`・8 本の raw log を `run_head=d0f988a7` に束縛して追加。前 slice・別 head の記録は転用していない | Pass | 本ファイル |
| `SV128-GATE-01` Strict gate 非回帰 | per-processor coverage・exact eligibility・binding 一致の fail-closed gate が維持される | `tests/tim04_plugin_state.rs` 13 passed / 0 failed（preflight gate 行列 + e2e + constructor 契約 + legacy literal 互換） | Pass | [test-synvelis-render.log](test-synvelis-render.log) |
| `SV128-PROJ-01` project 側非回帰 | `PluginStateEvidence` 投影・`evidences()`・`of_evidence` の project 契約が維持される | `mise run test synvelis-project` 802 passed / 0 failed / 3 ignored | Pass | [test-synvelis-project.log](test-synvelis-project.log) |
| `SV128-RT-01` RT 契約非回帰 | `rt_` filter の RT no-alloc/no-block 契約が維持される | `mise run test-rt` workspace 全 test binary で 201 passed / 0 failed / 14 ignored | Pass | [test-rt.log](test-rt.log) |
| GUI-L2 / EXT-L3 / 実 plugin ABI lane | 実 GUI・実 ABI での確認 | 本 slice は recipe evidence 構造と preflight gate のみ。test-spec で NotRun 指定 | Required / NotRun | なし |

## 実行コマンドと結果

全コマンドを検証実行 head `d0f988a7e998b07ff61ab95ea313bd683501783e`
の working tree で実行した。exit code の正本は
[exits-recipe-evidence.txt](exits-recipe-evidence.txt)（全 8 件 exit=0）。
各 raw log の SHA-256 は次表のとおり（64 hex 完全表記）。

| command | exit | raw log | SHA-256 |
| --- | --- | --- | --- |
| `mise run fmt-check` | 0 | [fmt-check.log](fmt-check.log) | `2ef7c0345c2466f6bb7988ee08587ba70dc72e31f8380277398d64d2b3ae6c5d` |
| `mise run check synvelis-project` | 0 | [check-synvelis-project.log](check-synvelis-project.log) | `614e47af7bf1f13322307ed99c1406a042f524006234a40189244b7f0b71b5c8` |
| `mise run lint synvelis-project` | 0 | [lint-synvelis-project.log](lint-synvelis-project.log) | `e21d253c4d7a68caba5798512e5701ac34c8159fd30637002a6c9ff2327fe0c5` |
| `mise run check synvelis-render` | 0 | [check-synvelis-render.log](check-synvelis-render.log) | `d7dcefe3796faf8f06f2cd1d552a53f0ccef08a2c2cf4c03b63e5689cce96fe5` |
| `mise run lint synvelis-render` | 0 | [lint-synvelis-render.log](lint-synvelis-render.log) | `9628da1b13bdf9a797190df036aaa2ece07d554629ea938b7faa715d21b6df2f` |
| `mise run test synvelis-project` | 0 | [test-synvelis-project.log](test-synvelis-project.log) | `d286f921f9b0a76c690cb23035c9a2c204724c0c11ab76b930b5dd378dc2e93e` |
| `mise run test synvelis-render` | 0 | [test-synvelis-render.log](test-synvelis-render.log) | `5383d5d7f01c7c45fa6c0f98b8542a46b8d019e010ab7ba87a5bdeaf175f0f1c` |
| `mise run test-rt` | 0 | [test-rt.log](test-rt.log) | `31e504886b03f7e775b0fad8d0779b524267e83a4156084291db6c29c2f7d266` |

`test-synvelis-render.log` の `tests/tim04_plugin_state.rs` は
13 passed / 0 failed（crate 全体で 147 passed / 0 failed / 2 ignored、
15 test binaries + doc-tests）。`test-synvelis-project.log` は
802 passed / 0 failed / 3 ignored（72 test binaries + doc-tests）。
`test-rt.log` は `rt_` filter で workspace 全 407 test binaries を
対象に 201 passed / 0 failed / 14 ignored。

## 補足

- `PluginStateEvidenceRecipe` は `records` のみを payload として
  保持し、aggregate summary は `of_evidence` で都度導出するため、
  公開 field 同士の乖離（mirror desync）は型構造上発生しない。
  Strict gate と `summary()` は `records` のみを読む。legacy
  `PluginStateRecipe` は変更なしで、既存 consumer の literal 構築・
  field アクセスは非破壊。詳細は
  `docs/designs/tim04-offline-recipe-evidence.md` を参照。
- 既存 `evidence/sv128/` 配下の `*.jsonl` / `tim04-*.md` は前
  slice・別 head の記録であり、本 slice の Pass 証拠としては
  転用していない。
