---
id: "SPEC-lac127aB8cD2eF4gH6jK8mN"
type: "spec"
status: "approved"
title: "TIM-03 loop/transport + automation coexistence matrix"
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

# TIM-03 loop/transport + automation coexistence matrix — Spec

## 目的

Issue #127 TIM-03 のうち、1 つの production composition/run に独立した `test_instrument` chainと `test_gain` chainを置き、natural loop/transportと frame-offset automationが同一 production transport/control clockの下で共存し、互いの独立 oracleを破らないことを real VST3/CLAP ABIで固定する。本 slice は Issue #127 の partial implementationであり、same-plugin simultaneous ordering、arbitrary interior command scheduling、same-window multi-event automation、precision certification、TIM-04 state、GUI-L2/EXT-L3、3OS、AudioLensを受け入れたことにしない。

## cross-chain coexistence の意味

証明対象は cross-chain coexistence/non-interferenceである。instrument chainでは production transport commandと committed tempo-map revisionによる natural loop/transport orderingを independent click lawで判定し、gain chainでは production automation lane/regionと `control_apply_transport` tickによる frame-offset orderingを independent PCM lawで判定する。両者を同一 run・同一 control generation・同一観測window系列に相関させるが、片方の lawをもう片方の証拠として使わない。

same-plugin simultaneous ordering は主張しない。現行 fixture/topologyでは、`test_instrument` 1 instanceの musical click/voice出力と、同一 instance内で独立分離できる automatable gainの orderingを観測できない。したがって、その stronger claimは Unsupported とする。cross-chain Passを same-plugin Passへ昇格しない。

## 対象

1. formatは VST3とCLAP。fixtureは ruviform#630 の `test_instrument` と `test_gain` の実バイナリで、out-of-process L1 runner経由とする。
2. window長は `W ∈ {100,128,256}`。requested in-window offsetは `0/1/100/last` で、`last = W-1` とする。
3. valid rowsは W=100で `0/1/99`、W=128/256で `0/1/100/(W-1)`。formatあたり11件である。
4. `W=100, offset=100` は `offset == window` であり、次 block headを指す typed invalid/out-of-window negative rowとして NotRunに分類する。valid cellへclampしない。
5. positive rowは fresh project/engine/process instanceで実行し、activation/lookahead latencyを除外した measurement tailだけを PCM oracleに使う。

## production入力と禁止事項

入力には production composition seam、production project/automation path、public transport command、`control_apply_transport` だけを使う。direct endpoint injection、runner bypass、caller-supplied `TransportInfo`、test-only child seeding、child argv/envによる値注入、solo/muteを模した endpoint bypassは使わない。

instrument chainには `SetLoop`/`Seek`/`Play` を public production commandとして投入する。gain chainにも同一window headで同じ transport batchを stageするが、これは `test_gain` の transport消費を検証するためではなく、absolute media positionを持つ automation planを shared production clockに揃える scheduling alignmentである。`test_gain` は transportを消費しないため、この transport batch自体は gain chainの oracle evidenceにしない。

## independent oracle

instrument oracleは、project PPQN 480、adapter projection PPQN 960、tempo 93.750 BPMの下で、host tick `7/8` beatと `5/8` beatに置かれた clickが loop startから `before_ticks`/`after_ticks` に応じた frame数だけ後に現れる lawである。loop wrap後は loop periodだけ離れた次 clickを期待し、L1 lookahead latency `2W` を加算した physical output frameで判定する。click位置と非click instrument成分を独立に計算し、runnerや観測PCMから expectationを逆算しない。

gain oracleは locked ruviform fixtureの公開 law `plain_gain = normalized * 2` である。normalized `0.25` は plain `0.5`、normalized `0.75` は plain `1.5`、event自身の frame以降に新しい gainを適用する。control ledgerでは `position_frame`、`call_start`、`frame_offset`、`call_start + frame_offset`、transport anchorを照合する。PCMでは measurement tailの全 stereo sampleを `input × expected_gain` と tolerance `1e-6` で比較する。

master outputには instrumentとgainが混ざる。本 matrixでは stereo inputを `(+0.25,-0.25)` とし、center identical stereoの instrumentと anti-phase gainを `instrument=(L+R)/2`、positive gain magnitude `(L-R)/2` で分離する。これは観測後の数学的分離であり、production routingを bypassしない。分離根拠が成立しない rowは Passにしない。

## verdict分類

- Pass: instrument click law、gain ledger law、gain PCM law、artifact/hash evidence、run相関 evidenceがすべて成立する。
- Fail: production pathまたはfixture lawに反する観測があり、環境/artifact原因ではない。
- Unsupported: 現行 fixture/topologyまたは production automation modelが stronger claimを表現できない。
- NotRun: typed invalid/out-of-window row、または依存する検証を実行できなかった。
- InfrastructureFailure: artifact、toolchain、OS環境の失敗で product verdictを構成できない。

## fail-closed規則

runner/fixture/staged fixture pathとSHA-256、ruviform resolved revision、OS/architecture、control ledger、boundary/plan snapshot、click positions、PCM比較結果、not-run/unsupported理由を machine-readable evidenceへ残す。artifact missing、runner/fixture/staged hash mismatch、stale staged artifact、zero test、全 ignored/skip、filter mismatchは Passにしない。direct cargo実行は診断用補助証拠であり、canonical verdictは `mise run test-tim03-loop-automation-coexistence` で取る。

## 非スコープ

PR #726 merged済み automation frame-offset matrixの再実装、production src、ruviform source/pin/vendor/Cargo.toml/Cargo.lockの変更、arbitrary interior command scheduling、same-window multi-event automation、same-instant duplicate automation、precision certification/CapabilityMatrix provenance、production scan/registry、endpoint detach receipt、TIM-04/test_stateful state quality、GUI scenario L2、native dock/GUI、macOS/Linux runtime、3OS CI、AudioLens cross-consumer acceptance、docs index再生成。
