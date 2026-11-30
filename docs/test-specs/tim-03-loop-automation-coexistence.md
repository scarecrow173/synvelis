---
id: "TESTSPEC-lac127Zx4Cv6Bn8Mm0Qw"
type: "test-spec"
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

# TIM-03 loop/transport + automation coexistence matrix — Test Spec

## testとmatrix

`crates/synvelis-app/tests/tim03_l1_loop_automation_coexistence.rs` は `vst3_loop_automation_coexistence` と `clap_loop_automation_coexistence` の2 testを持つ。各testはartifact-dependent `#[ignore]` gateを使い、canonical laneでは `--ignored` で実走する。

matrixは `W=100/128/256`、requested offset `0/1/100/last` である。`last` は `W-1` に解釈する。valid rowsはformatあたり11件で、`W=100, offset=100` はtyped invalid/out-of-windowのNotRun rowである。same-plugin simultaneous orderingは各geometryでUnsupported rowにする。

## positive rowの手順

1. fresh project/engine/instanceを構成し、production composition seamで `test_instrument` chainと `test_gain` chainをout-of-process real ABIとしてattachする。
2. project tempoを初期値から93.750 BPMへproduction tempo editで変え、committed revisionを使う。
3. instrument clipにhost tick `7/8` beat・duration `5` のclickを置き、loop `15320..15448` tick、seek loop start、playをpublic commandとして投入する。
4. gain chainに `Step` automation regionをproduction `ProjectOp` で書く。第1 eventはloop start+requested offset、第2 eventは次window内の異なるoffsetとする。
5. activation完了後、gain scheduling alignment batchとinstrument transport batchをrunを挟まず同じwindow headでstageする。第1 eventを1 block、第2 eventを次blockで観測し、さらに2 blockでlatency `2W` をflushする。
6. activation以降のPCMを連結し、measurement tailだけをoracleに使う。

## oracle

### instrument click law

expected click frameは `loop entry + before_ticks×64 + 2W` と、そのloop period後である。`before_ticks=7`、`after_ticks=5`、loop periodは `(7+5)×64=768` frameなので、click間隔も768 frameである。observed click frameと最大非click instrument magnitudeを記録し、click位置が一致し、非click instrument成分が0であることを要求する。

### gain ledger law

各eventについて、ledger `position_frame` がproduction conversion frameと一致し、`reconstructed_physical_frame = call_start + frame_offset` が期待measurement frameと一致することを要求する。`transport_anchor_frames = first_call_start - loop_start_frame` をrow evidenceに残し、media positionとphysical frameの混同を防ぐ。

### gain PCM law

measurement tailの両channel全sampleをindependent lawと比較する。第1 measurement blockは `1.0` からevent offset以降 `0.5`、第2 blockは `0.5` からevent offset以降 `1.5` である。event offset自身は新しいgain側、toleranceは `1e-6` とする。positive magnitudeとmaster分離の両方で、instrument leakageによるfalse positiveを避ける。

### typed invalid/out-of-window

`W=100, offset=100` は `offset == window` なのでtestを実行せず、row `classification=typed-invalid-out-of-window`、`verdict=NotRun`、理由 `requested offset equals window length and denotes the next block head; no clamping was applied` を出力する。0/1/100/lastのvalid cellへ丸めない。

## evidence

各行は `tim03-l1-loop-automation-coexistence/v1` のJSONL rowとしてstdoutへ出し、verification artifactで保存する。少なくともschema/version、case id、format、window/requested/valid offset、chain id、test name、verdict、理由、artifact path/SHA-256、ruviform revision、OS/architecture、commands、tempo revision、boundary/plan snapshot、ledger、click expectation/observation、PCM transition、typed invalid理由、same-plugin非主張、zero-test判定を含める。

## fail-closed

canonical commandは `mise run test-tim03-loop-automation-coexistence` とする。runner missing、fixture missing、hash mismatch、zero test、全ignored/skip、filter mismatchはPassにしない。direct cargo実行は補助証拠であり、canonical Passに昇格しない。
