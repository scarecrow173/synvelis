---
id: "TESTSPEC-Tim04PluginStateOrderingMigration01"
type: "test-spec"
status: "approved"
title: "TIM-04 plugin state ordering migration test spec"
created: "2026-12-06"
updated: "2026-12-06"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/128"
---

# TIM-04 plugin state ordering migration test spec

## canonical lane

受入の正本は mise lane とする。cargo direct run は補助証拠とし、canonical と混同しない。本 slice で必須の lane は次のとおりである。

- `mise run fmt-check`
- `mise run check synvelis-project`
- `mise run lint synvelis-project`
- `mise run test synvelis-project --test plugin_state`
- `mise run test synvelis-project --test recipe_eligibility`
- `mise run test synvelis-project --test tim04_vcs_history_manifest_correlation`
- `mise run test synvelis-project --test vcs06_restore_matrix`
- `mise run test synvelis-project --test vcs06_plugin_instance_matrix`
- `mise run test synvelis-project`
- `mise run check synvelis-render`
- `mise run lint synvelis-render`
- `mise run test synvelis-render --test tim04_rcp01_state_projection`
- `mise run test synvelis-player --test tim04_plugin_state`
- `mise run test-project-real-fs`
- `mise run test-rt`
- `mise run check-headless-deps`

## oracle / case ID

| case ID | oracle | 主な test file |
| --- | --- | --- |
| TIM04-ORD-SAVE-01 | 新規 save manifest に schema v1 additive ordering key が typed に入り、同一 project/revision で 1,2 と増える | `synvelis-project/tests/plugin_state.rs` |
| TIM04-ORD-SAVE-02 | ordering key が manifest bytes と roundtrip し、untyped JSON/string へ潰れない | 同上 |
| TIM04-ORD-SCHEMA-01 | legacy unordered v1 と ordered v1 を new reader が読み分ける | 同上 |
| TIM04-ORD-SCHEMA-02 | ordering key の 0、文字列、null は restore 前に fail-closed | 同上 |
| TIM04-ORD-SCHEMA-03 | evidence absence は Unknown、evidence-bearing v1 は typed evidence を保持する | 同上 |
| TIM04-ORD-SCHEMA-04 | old schema v1 reader は ordered bytes を unknown field として fail-closed reject し、legacy bytes は読める | 同上 |
| TIM04-ORD-COPY-01 | ordering key を持たない同一 project/revision 複数 candidate は TIM04-CM-O01 ambiguity を維持する | `tim04_vcs_history_manifest_correlation.rs`、`vcs06_restore_matrix.rs` |
| TIM04-ORD-COPY-02 | 一意な ordered candidates では最大 key を選択し、列挙順を変えても bytes/name が同じ | `tim04_vcs_history_manifest_correlation.rs` |
| TIM04-ORD-COPY-03 | duplicate ordering key、legacy/ordered mixed set、malformed key は成功へ読み替えず失敗 | 同上 |
| TIM04-ORD-COPY-04 | 選択 manifest と blob を verbatim copy し、content-derived name 検証を維持する | 同上 |
| TIM04-ORD-COPY-05 | unsupported schema、foreign project、no match、corrupt visible candidate の既存 fail-closed を維持 | 同上、`vcs06_restore_matrix.rs` |
| TIM04-ORD-RENDER-01 | render persisted projection が legacy unordered と ordered valid manifest を読む | `synvelis-render/tests/tim04_rcp01_state_projection.rs` |
| TIM04-ORD-RENDER-02 | unsupported schema、duplicate processor、missing binding、blob validation を弱めない | 同上 |
| TIM04-ORD-RENDER-03 | render は non-exact dependency evidence を exact へ昇格しない | 同上 |
| TIM04-ORD-TRAIT-01 | `PluginStateStore` implementor へ required implementation 変更を強制しない | `synvelis-player/tests/tim04_plugin_state.rs`、既存 fixture compile |
| TIM04-ORD-REG-01 | Strict/Standard admission、blob preflight、quality/evidence semantics が非回帰 | `plugin_state.rs`、`recipe_eligibility.rs` |

## non-vacuity

fixture は struct literal 更新だけで終わらせず、少なくとも 1 件ずつ positive ordered、legacy unordered、mixed、duplicate、malformed を観測する。候補列挙順を逆転した oracle で deterministic selection を確認する。artifact-dependent lane や timeout/inconclusive を Pass に数えない。
