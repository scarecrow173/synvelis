---
id: "TSPEC-pcC4L1TransportBinding01"
type: "test-spec"
status: "approved"
title: "PC-C4 L1 transport binding consistency test spec"
created: "2026-12-11"
updated: "2026-12-11"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/101"
  changes:
    added: []
    modified: []
    deleted: []
    renamed: []
    moved: []
    generated: []
  implements: []
  implemented-by:
    - "docs/impl/ir/pc-c4-l1-transport-binding.md"
  depends-on:
    - "docs/test-specs/pc-c4-l1-real-abi-binding.md"
    - "docs/test-specs/tim-03-transport-application.md"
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
  references:
    - "evidence/sv101/pc-c4-l1-transport-binding.jsonl"
  defers: []
  deferred-by: []
---

# PC-C4 L1 transport binding consistency test spec

## Cases

- `pc_c4_l1_vst3_transport_binding`
- `pc_c4_l1_clap_transport_binding`

両者とも test-only runner artifact に依存する real ABI test であり、generic
workspace-wide / MSRV / RT lane の対象外とする。正規実行は runner を先に build する
dedicated opt-in lane `mise run test-pc-c4-l1-transport` であり、この lane は
`#[ignore]` 対象を `--ignored` と `--test-threads=1` で実行する。artifact 不在や
runner 不在は skip ではなく fail-closed であり、missing runner message は
`mise run test-pc-c4-l1-transport` を示す。

Fixture: `crates/synvelis-app/tests/pc_c4_l1_transport_binding.rs`、
`crates/synvelis-app/tests/common/tim03_l1.rs`（TIM-03 L1 shared helpers を再利用）、
mise task `test-pc-c4-l1-transport`。

## Inputs

- 48kHz、256 frames/block、stereo input L=0.25/R=-0.25、9600 frames の第 1 clip。
- tempo map: tick 1 から 125 BPM。loop `[1/60, 1/36)` = media frame `[385, 641)`、
  seek `1/45` = 513、seek2 `1/40` = 577、automation instant `17/720` = 545。
- target capability: param id 0、range [0,2]、default 1、automatable。
- automation normalized 0.375（plain gain 0.75）、manual fast write normalized
  0.25（plain gain 0.5）。fast write の media position は folded loop domain
  （`loop_start` からの剰余）で観測 playhead の前方に stamp する。

## Transport mutation sequence

1. `SetLoop` + `Seek` + `Play` + automation instant（初回 transport mutation）。
2. loop 再生中の manual fast write。
3. `Stop`。
4. loop 内 seek `1/40` + `Play`（loop range の持続を確認）。
5. `ClearLoop`。

## Expectations / fail conditions

Pass 条件:

1. activation `Active`、binding report `bound_targets=1`、unbound 空。
2. publish 時点の `PluginParameterBinding` baseline が stable instance id、
   processor node、authored plugin ref、graph/capability generation、verified
   frame base `48000/1`、generation-pin された source-map node を持つ。
3. 全 mutation phase で `binding(target)` が baseline と record-equal
   （`PartialEq` 全 field 一致）を維持し、`control_generation` が不変。
4. 観測 span が command を正直に反映する: status 遷移、loop range の設定・
   持続・解除、folded position が `[loop_start, loop_end)` 内、occurrence が
   wrap を示し、transport generation が単調増加する。
5. fast write が stamped position で `Dispatched`、automation write が
   `Dispatched`、両 target observation が bound target のみ（wrong-target
   observation 0 件）。
6. PCM oracle で baseline default gain の `input*1.0` block が存在し、
   `input*0.75`（automation plain gain）と `input*0.5`（fast write plain
   gain）の block がそれぞれ存在し、かつ block index 順で全ての
   `input*1.0` block が全ての `input*0.75` block に、全ての `input*0.75`
   block が全ての `input*0.5` block に先行する（gain progression
   `1.0 → 0.75 → 0.5` の stage 順序を独立 oracle で assert）こと、さらに
   normalized 値を plain gain と誤認した `input*0.25` / `input*0.375`
   block が 0 件であること。

Fail 条件: 上記不一致、binding record の drift、control/transport generation の
逆行、wrong-target observation、missing artifact/process start failure、
fake/in-process route、unsupported format を Pass へ混入すること。

NotRun とするもの: plugin 側 transport consumption（`test_gain` は
`TransportInfo` を消費しない。TIM-03 instrument lane が所有）、plugin
restart/re-attach の binding 再発行（upstream detach/reattach 契約不在）、
GraphPlan swap による generation 置換（`pc_c4_l1_real_abi_binding` の generation
evidence が所有）、sample-exact PCM frame offset、offline export parity、
plugin GUI value change（外部 gate）、GUI/Native Dock/EXT-L3、provisioned
endpoint、macOS/Linux runtime。
