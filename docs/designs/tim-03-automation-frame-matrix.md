---
id: "DESIGN-afm127Qw3Ln8KrTyVzM1"
type: "design"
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

# TIM-03 automation/frame-offset finite matrix — Design

## 設計

### 対象と境界

本 matrix は production composition seam、production routing/control surface、production project automation path、out-of-process L1 runner、ruviform `test_gain` 実バイナリだけを通す。direct endpoint injection、runner bypass、caller-supplied `TransportInfo`、test-only child seeding、child argv/env による値注入は使わない。fixture は VST3/CLAP の `test_gain` に限定し、`test_instrument`/`test_stateful`/`test_fault` には拡大しない。

### 有限行列

block geometry は `W ∈ {100,128,256}`、requested in-window offset は `0/1/100/last` とする。`last` は常に `W-1` を意味する。offset=100 が in-window なのは `W>100` の場合だけであり、`W=100, offset=100` は次 block head を指す typed invalid/out-of-window negative として NotRun に分類する。valid cell へ clamp しない。

各 valid cell は fresh project/engine/process instance で実行する。最初の測定 window には requested offset に 1 件だけの automation event を置く。次 window には別 offset に第 2 event を置き、第 1 event 適用後にだけ control application する。これにより、1 window 内の single-event offset 証拠と、public seam が表現できる same-parameter ordered events / 異なる frame offset の複数 event / ledger order を同じ row で分離して観測する。第 2 offset は第 1 offset が 0 のとき 1、それ以外では 0 とし、必ず異なる frame offset にする。

### frame indexing law

`frame_offset` は process call start からの zero-based offset であり、event はその offset frame 自身から新しい gain を適用する。再構成 physical frame は `call_start + frame_offset` とする。media position は seek 0 からの project timeline positionであり、physical frame と混同しない。ledger oracle は `position/call_start/frame_offset/reconstructed physical frame` を照合し、PCM oracle は同じ inclusive-frame law を独立に適用する。

### production automation 入力

automation source は `ProjectOp::AddParameterTarget`、`ProjectOp::AddAutomationLane`、`ProjectOp::WriteAutomationRegion` で構築する。point は `Interpolation::Step`、value は host normalized `0.25` と `0.75`、初期 tempo 120 BPM の exact rational `BeatPoint` で media frameへ変換する。`control_apply_transport` の automation tick が production `EvalPlan` を通して `TimedParamEvent` を作り、routing control が `ParamDispatch` plan として install する。test は install 済み plan の read-only snapshotと bridge control ledgerの両方を記録する。

### 独立 PCM oracle

ruviform locked fixture の公開 law は `plain_gain = normalized * 2`、default `1.0`、sample-accurate application である。event より前は current gain、event offset 以降は new gainを使う。normalized `0.25` は plain `0.5`、normalized `0.75` は plain `1.5` と独立計算する。観測 PCM や runner 側期待値から逆算しない。

L1 latency は `2 × activated max_frames` であり、この seam では activated max_frames が `W` なので `2W` である。各 row では event 適用後に 2 block分の flush を走らせ、出力末尾 2 blockを2つの測定物理 blockに対応させる。両 measurement blockの全 stereo sampleを `input(±0.25) × expected_gain` と tolerance `1e-6` で比較する。activation/lookahead/transport-chase prefix は automation timing oracle の対象外として除外するが、2つの transition offset自体は必ず比較対象 tail 内にある。

### ordering/source sequence の表現限界

現行 production automation model は 1 tick に target ごと 1 scalar を評価し、1 plugin parameter は 1 target にだけ所有され、各 dispatch は live plan を丸ごと置き換える。そのため same-instant duplicate や同一 process window内の複数 same-parameter automation event は public seamで表現できない。これらを別時刻へずらした fake positiveにはせず、geometryごとに `Unsupported` row として記録する。positive ordering は「連続する 2 process window における control application 順、plan generation順、ledger order、PCM transition順」に限定する。

### transport coexistence

各 positive row の初回 control application は public command `Seek(0)` と `Play` を automation tick と同じ batch に置く。これは head public transport commandとの共存証拠であり、natural loop wrap evidenceではない。`test_gain` は `TransportInfo` を消費しないため、interior transport ordering や plugin-side transport precision の証拠へ昇格しない。判定するのは automation/frame-offset の非干渉だけである。

### fail-closed artifact contract

runner/fixture/staged fixture は既存 TIM-03 L1 harness の resolution/hash/staging contractを使う。artifact missing、runner/fixture/staged hash mismatch、zero test、全 ignored/skip は Passにしない。canonical entry は runnerを buildしてから artifact-dependent `#[ignore]` testを `--ignored --test-threads=1` で実行する dedicated mise taskとする。
