---
id: "DESIGN-lac127Pq3Rs5Tu7Vw9Xy1"
type: "design"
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

# TIM-03 loop/transport + automation coexistence matrix — Design

## topology

各 positive rowは fresh projectと1つの production composition/runを使う。compositionには、instrument clipを持つ out-of-process `test_instrument` nodeと、constant stereo input clipを持つ out-of-process `test_gain` nodeを独立した2系統として登録する。両nodeはmaster outputでmixされる。test-only endpointやrunner bypassは追加しない。

instrument chainには、host tick `7/8` beat・duration `5` のclickを持つ production clipを置く。project PPQNは480、adapter projection PPQNは960、tempo edit後の committed tempo-map revisionでは93.750 BPMを使う。loopはhost tick `15320..15448` に置き、startへseekしてplayする。93.750 BPMでは 960 tickが64 frameなので、loop位置は整数frameで表現できる。

gain chainには、`test_gain` の automatable parameterを production `ProjectOp` で target/lane/regionとして登録する。regionは interpolation `Step`、normalized `0.25` と `0.75` の2点で、loop startからrequested offsetと次windowのordered offsetに対応するmedia frameへ置く。host入力は `(+0.25,-0.25)` の stereo constant clipである。

## control clockと相関

1 rowにつき activation後、最初の未処理window headを1度だけ使う。まずgain processorに public transport batch `SetLoop`/`Seek`/`Play` と第1 automation positionを同じ `control_apply_transport` へ入れ、次にinstrument processorへ同じtransport batchをautomationなしで入れる。2回のcontrol applicationはrunを挟まないので、同一 `call_start`・同一 control generation・同一 tempo revisionを持つことをtestがassertする。

gain processorへのtransport batchはoracle対象ではない。`test_gain` は `TransportInfo` を消費しないが、parameter planのabsolute media positionはnode transport scheduling clockで解釈されるため、loop start近傍のautomation media positionをshared production clockと揃える必要がある。このalignmentがなければ、gain nodeは0から進行し、loop start約49万frameのeventはmeasurement中に到来しない。alignmentは設計上の時計合わせであり、gain chainがnatural loopを消費した証拠にはしない。

第2 automation applicationは次のobserved window headでgain processorに対して行う。これにより、1 window内single eventと、連続する2 process windowにまたがるsame-parameter ordered eventsを分離して観測する。現行production automation modelが表現できないsame-window multi-eventやsame-instant duplicateは、ずらしたfake positiveにせずUnsupported rowにする。

## transport変換の記録

`control_apply_transport` はdistinct beatごとに1件だけconversion evidenceを残す。offset 0ではautomation positionがloop startと同じbeatなので、evidence roleは `LoopStart` に記録され、`Automation` が重複しない。testはこのdedup規則を隠さず、offset 0のautomation frameをloop-start frameと同一のproduction conversionとして扱う。clampやtest側の別変換は行わない。

## 出力分離

master outputは `(L,R)` で、instrumentはcenter identical stereo、gainはinputに比例するanti-phaseである。inputを `(+0.25,-0.25)` に固定したので、`instrument=(L+R)/2`、`positive gain magnitude=(L-R)/2` で観測後に分離できる。gain chainの恒常DCはclick判定に使わず、instrument分離後の波形にだけclick lawを適用する。分離はroutingを変更しない数学的oracleであり、solo/muteやendpoint bypassではない。

## independent oracle

instrument click lawでは、loop startから `before_ticks` 後に最初のclick、wrap後にloop周期分だけ離れた次clickを期待する。physical output frameにはL1 lookahead latency `2W` を加える。click frame以外でinstrument分離成分が閾値を超えた場合は、constant-input gainの混入またはproduction干渉としてFailにする。

gain PCM lawでは、event frameより前を旧gain、event自身以降を新gainとする。ledgerのreconstructed physical frameがmeasurement block内で `call_start + frame_offset` と一致することを確認し、PCM transitionも同じinclusive-frame lawで検証する。第1 blockは `1.0→0.5`、第2 blockは `0.5→1.5` である。

## fail-closed artifact contract

runner/fixture/staged fixtureの解決、staging、SHA-256照合は既存TIM-03 L1 harnessに委譲する。artifact missingやhash mismatchをtest側で警告へ落とさない。canonical entryは `mise.toml` の `test-tim03-loop-automation-coexistence` で、test-only runnerをbuildしてからartifact-dependent `#[ignore]` testを `--ignored --test-threads=1 --nocapture` で実行する。zero testやfilter mismatchはsummary rowとverification noteでPassにしない。
