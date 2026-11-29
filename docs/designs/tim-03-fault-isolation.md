---
id: "DESIGN-QcHZlfhcfHpFtd9s"
type: "design"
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
    - "docs/specs/tim-03-fault-isolation.md"
  implemented-by:
    - "docs/impl/tim-03-fault-isolation.md"
  depends-on:
    - "docs/designs/tim-03-l1-out-of-process-hosting.md"
    - "docs/designs/tim-03-transport-application.md"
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

# TIM-03 fault isolation consumer oracle — Design

## Topology

fault chain と gain chain を別 track strip に置く。fault strip には clip を置かず、
`test_fault` の入力は常に silence である。gain strip にだけ constant stereo clip
（left `+0.25`、right `-0.25`）を置き、`test_gain` の production automation を
normalized `0.375`（plain gain `0.75`）に step する。master meter mix しか観測しないが、
fault chain は topology 上 silence なので、master PCM `±0.1875` は gain chain が独立に
レンダリングした証拠になる。pass-through substitution の raw input `±0.25` や、normalized
値を plain gain と誤用した `±0.09375` とは明確に区別できる。

二つの strip を直列に接続しない。fault child が gain chain の upstream にある設計だと、
crash/hang 後の gain PCM が fault isolation ではなく fault propagation を測るだけになる。
この slice の oracle は、独立 branch が同じ parent engine の中で defined PCM を保つことである。

## Production arming path

`test_fault` と `test_gain` の parameter target は `ProjectOp::AddParameterTarget`、
`AddAutomationLane`、`WriteAutomationRegion` で project に作る。automation は
`Interpolation::Step` とし、frame 640 に一致する beat `2/75`（default tempo 120 BPM、
48 kHz で 1 beat = 24,000 frames）で値を切り替える。`control_apply_transport` の
automation tick が production control surface で両 target を評価し、dispatch ledger が
`Dispatched` stage、call start、frame offset、media position を記録する。

transport は upcoming window head で `Play` されるため、media frame 640 の observer frame は
transport anchor 512 を加えた physical frame 1152 になる。evidence は media frame、
transport anchor、期待 physical frame、ledger の `call_start + frame_offset` を分けて記録し、
host time と node time を混同しない。

## Dedicated isolation and typed observation

両 route とも `OutOfProcessIsolation::Dedicated` を使う。fault spec の `command_timeout` は
500 ms に短縮し、spawn timeout は upstream default 10 s を記録する。Dedicated は instance
ごとの child process を持つため、fault child の死亡は gain child を直接 kill しない。

abort では child exit を host が非同期的に検出し、`HostNotification::InstanceFailed` を
`FailureCause::Transport` として返す。hang では RT submit が slot busy/drop/substitution
になるだけでは typed timeout にならない。upstream contract では、wedged child への次の
host command が `command_timeout` に達して初めて `FailureCause::Timeout` へ converge する。
この command path として state API や endpoint injection を使わず、production control cadence の
`SessionRoutingEngine::control_drain_reports`（plugin-output report drain）を使う。drain は
state quality を検証するものではなく、hang child への defined command timeout を production
surface から観測するだけである。

notification は upstream queue を consume するため、abort/hang では teardown 前に観測する。
teardown が `Destroy` まで進むと slot が free され、未消費 notification は upstream contract
どおり捨てられる。したがって「typed observation は live generation 中に取得」「teardown boundedness
はその後に別途測定」という順序が必要である。

## Composition evidence seam

現行 composition は `PluginHostProcessors` を engine に box した後、test/product observer が
同じ host の typed notification・lifecycle・audio counters に到達する経路を持たなかった。
このため `crates/synvelis-app/src/composition.rs` にだけ read-only seam を追加する。

- `PluginHostFailureObserver`: lifecycle state、audio counters、notification drain、diagnostics
  failure cause を読む。lifecycle command、restart、recovery、UI notification policy は持たない。
- `ObservedRoutingComposition`: production engine、failure observer、同じ host cell に対応する
  production `PluginReportDrain` を一緒に返す。

`engine.rs` や `synvelis-player/src/host.rs` は変更しない。observer は upstream `PluginHost`
が既に公開する evidence を composition root から取り出すだけで、routing behavior を変えない。

## PCM and liveness oracle

activation 後に 8 block pump し、fault automation を含む block を通す。abort/hang の typed
failure を確認した後、独立 gain processor への `control_apply_transport` を再度行い、
bounded に返ることを測る。さらに 6 block pumpし、L1 lookahead 2 block + transition 1 block
を除外した block 3..=5 がすべて `input*0.75` であることを assert する。個別 `engine.run`
の wall-clock は microsecond で記録し、100,000 us/block を proxy budget とする。これは最終的な
RT certification ではなく、hang/crash 後に headless pump がブロックされないことの証拠である。

teardown/destroy は 3,000 ms を budget とする。baseline `none` では failure notification が
出ないことを確認し、positive rows の typed failure が automation の見かけだけの false positive
でないことを固定する。

## Bundled boundary

`OutOfProcessIsolation::Bundled` は upstream contract 上、instance を shared child process に
pool する。fault fan-out が gain branch に影響し得るのは設計どおりであり、dedicated isolation
の失敗とは別分類である。本 slice の mandatory positive matrix は dedicated rows に限定し、
bundled abort row は実走しない。evidence では dedicated pass と混同しない NotRun capability
boundary として記録する。production default を dedicated へ変更もしない。
