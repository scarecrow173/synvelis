---
id: "IMPL-afm127kQw1Ln4KrTyVzM4"
type: "impl"
status: "approved"
title: "TIM-03 automation/frame-offset finite matrix"
created: "2026-11-30"
updated: "2026-11-30"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/127"
  changes:
    added: []
    modified: []
    deleted: []
    renamed: []
    moved: []
    generated: []
  implements: []
  implemented-by: []
  depends-on: []
  blocks: []
  supersedes: []
  superseded-by: []
  related: []
  refines: []
  refined-by: []
  derives-from: []
  derived-by: []
  verifies: []
  verified-by: []
  references: []
  defers: []
  deferred-by: []
---

# TIM-03 automation/frame-offset finite matrix — Implementation

## 変更点

- `crates/synvelis-app/tests/tim03_l1_automation_frame_matrix.rs` を追加し、VST3/CLAP real ABI automation/frame-offset finite matrixを実装した。
- `mise.toml` に canonical task `test-tim03-automation-frame-matrix` を追加した。
- `crates/synvelis-app/tests/common/tim03_l1.rs` の既存 artifact/hash/staging/project helperを再利用した。production src、ruviform pin、`Cargo.toml`、`Cargo.lock`、vendor、TIM-04 state/evidenceは変更していない。

## 実装方式

各 valid rowは fresh project/engine/process instanceを使う。automation sourceは production project operationで作り、`control_apply_transport` automation tickだけで評価する。初回 control batchには `Seek(0)`/`Play` を置き、head public transport commandとの共存を確認する。第2 automation applicationは第1 measurement block完了後に行い、現行 seamが表現できる same-parameter ordered eventsを連続する2 windowで固定する。

PCM oracleは fixture lawから `plain_gain = normalized * 2` を独立計算し、L1 latency `2W`をflushした後の出力末尾2 blockだけを measurement tailとして全 stereo sample比較する。activation/lookahead/transport-chase prefixは automation timing oracleではなくtransport/input chaseを含むため除外する。除外規則は JSONLへ記録し、両 transition offsetはmeasurement tail内で比較する。

## Evidence semantics

各 rowは `tim03-l1-automation-frame-matrix/v1` JSON objectとして、format、verdict、artifact path/hash、geometry、requested offset、invalid/unsupported classification、automation source order、plan snapshot、control ledger、PCM oracle、transport coexistence limit、production pathだけを使ったことを記録する。format summaryは `tim03-l1-automation-frame-matrix-summary/v1` で、positive/invalid/unsupported件数、zero testでないこと、head transport coexistence rows、NotRun領域を記録する。

## Limitations

- same-instant duplicateと同一window内の複数 same-parameter automation eventは、1 tickに1 scalar、1 paramに1 owner、plan wholesale replacementという現行 production modelでは表現できないため Unsupportedである。
- positive orderingは連続する2 process windowにおける control application/plan generation/ledger/PCM順序であり、same-window multi-event ordering証拠ではない。
- `test_gain` は `TransportInfo` を消費しない。head transport coexistenceは automation/frame-offset非干渉の証拠に限定し、interior transport orderingやplugin-side transport precisionの証拠にしない。
- docs index（`docs/**/README.md`）は編集・再生成していない。統合時にCoordinatorが整備する。
