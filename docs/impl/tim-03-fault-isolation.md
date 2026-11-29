---
id: "IMPL-bbsa24rZ7Rzqda8t"
type: "impl"
status: "approved"
title: "TIM-03 fault isolation consumer oracle"
created: "2026-11-29"
updated: "2026-11-29"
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
  implements:
    - "docs/designs/tim-03-fault-isolation.md"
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

# TIM-03 fault isolation consumer oracle — Implementation

## 変更点

- `crates/synvelis-app/tests/common/tim03_l1.rs`: `TEST_FAULT` と `fault_param()` を追加した。
  `Fault` は parameter id 0、plain range `[0.0, 9.0]`、default 0.0、automatable + stepped である。
- `crates/synvelis-app/tests/tim03_l1_fault_isolation.rs`: VST3/CLAP × `none`/`abort`/`hang` の
  6 dedicated rows を追加した。fault/gain parallel strips、production automation arming、typed
  failure observation、post-fault control liveness、independent PCM、RT proxy wall-clock、teardown
  boundedness、artifact hash evidence を一つの JSON row として出力する。
- `crates/synvelis-app/src/composition.rs`: `PluginHostFailureObserver` と
  `ObservedRoutingComposition` を追加した。同じ production host の notification/lifecycle/counters
  と production `PluginReportDrain` を read-only evidence seam として返す。restart/recovery/UI
  notification policy は追加していない。
- `mise.toml`: canonical task `test-tim03-fault-isolation` を追加した。runner build 後に
  `cargo test --locked -p synvelis-app --test tim03_l1_fault_isolation -- --ignored
  --test-threads=1 --nocapture` を実行する。

## 実装上の判断

fault 武装は `AddParameterTarget` → `AddAutomationLane` → `WriteAutomationRegion` で作った
project automation を `control_apply_transport` の automation tick で評価する。endpoint API、
runner argv/env、caller-supplied `TransportInfo`、test-only seeding は使っていない。

`abort` は child exit の asynchronous notification を teardown 前に待つ。`hang` は RT audio
submit の drop/substitution だけでは typed timeout にならないため、production control cadence の
`control_drain_reports` を 1 回実行し、`DrainOutputReports` command timeout で upstream hostを
`FailureCause::Timeout` へ converge させる。これは TIM-04 state API ではなく、state quality を
検証しない。notification は `Destroy` で slot が free されると失われるため、typed observationを
teardown 前に行う。

PCM oracle は master mix だけを見るが、fault strip に clip/input material がないため、観測される
`±0.1875` は gain strip の独立 output である。L1 lookahead 2 block + transition 1 block を除外し、
post-fault probe の block 3..=5 がすべて `input*0.75` であることを assert する。raw pass-through
`±0.25` や normalized/plain 混同による `±0.09375` は wrong output として検出できる。

## Evidence semantics

各行は `tim03-l1-fault-isolation/v1` JSON として出力される。runner/fixture/staged path・SHA-256、
ruviform resolved revision、OS/arch、production arming path、plain/normalized 値、media frame/
transport anchor/physical frame、typed failure、counters、RT proxy wall-clock、teardown、negative
evidence を含む。RT proxy の wall-clock は最終 RT certification ではない。

bundled fan-out row は実走していない。`Bundled` は shared-child pooling の capability boundaryで、
dedicated isolation pass に昇格しない。本 slice の Pass claim は dedicated VST3/CLAP rows に限る。

## Limitations / 後続候補

- bundled abort fan-out の実測 row、任意 interior scheduling、precision certification、
  TIM-04 state quality、GUI/EXT-L3、macOS/Linux runtime、AudioLens cross-consumer、restart/recovery UX
  は本 slice の Pass に含めない。
- docs index は編集・再生成していない。Coordinator が統合時に整備する。
