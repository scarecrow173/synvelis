---
id: "IMPLIR-lac127As2Df4Gh6Jk8Lz"
type: "impl"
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

# TIM-03 loop/transport + automation coexistence matrix — Implementation IR

## 実装単位

本 sliceの実装は `crates/synvelis-app/tests/tim03_l1_loop_automation_coexistence.rs`、共有helper `crates/synvelis-app/tests/common/tim03_l1.rs`、canonical task `mise.toml`、docs 4件、`evidence/sv127/tim03-loop-automation-coexistence/` で構成する。production source、ruviform source、Cargo manifest/lock、pin、vendor、docs indexは変更しない。

integration testはVST3/CLAPの2 testを持ち、各testが11 positive row、1 typed-invalid NotRun row、3 Unsupported row、format summaryを出力する。positive rowはfresh project/instanceなので、cross-row state漏れをledgerやPCM oracleに混ぜない。

## 既存helperの利用

fixture/runner resolution、artifact staging、SHA-256 evidence、paced block実行、control ledger classification、runner lifecycle closeは既存 `tim03_l1.rs` のcontractを使う。環境変数override、deterministic target-dir resolution、staged fixture hash equality、fail-closed artifact missingの意味は変えない。本 sliceで追加が必要な共有処理はloop/automation matrixに固有のoracleへ閉じ、既存matrixの意味を変えない。

## evidence schema

row schemaは `tim03-l1-loop-automation-coexistence/v1`、summary schemaは `tim03-l1-loop-automation-coexistence-summary/v1` とする。rowにはartifacts、block geometry、case id、claim boundary、clock correlation、environment、format、gain chain、instrument chain、not-run/unsupported分類を含める。idはprivate integerを直接出さず、`ProcessorId::to_tagged` / `ParameterTargetId::to_tagged` のtagged formを使う。

`clock_correlation` はcontrol generation、initial/second call start、tempo revision、transport anchor、measured output frames、run idを記録する。この識別子が示すのは「同一run・同一production transport/control clockで観測された」ことだけであり、same-plugin simultaneous orderingではない。

## production surface

testが使う入力面は次に限定する。

- production composition seamによるout-of-process plugin node登録
- production `ProjectOp` によるclip、parameter target、automation lane、Step region、tempo edit
- `SessionRoutingEngine::control_apply_transport` による `SetLoop`/`Seek`/`Play` とautomation tick
- bridge ledgerとinstall済みplanのread-only observation

使わない入力面はdirect endpoint injection、runner bypass、caller-supplied `TransportInfo`、child argv/envへの値注入、test-only child seeding、solo/mute相当のendpoint bypassである。

## 実装上の判断

gain processorへも同じtransport batchをstageする。これは `test_gain` のtransport消費証拠ではなく、absolute media positionを持つautomation planをshared production scheduling clockに揃えるためである。runを挟まずinstrument processorへも同じbatchをstageし、両reportの `call_start` が一致することをassertする。

`control_apply_transport` は同じbeatを1 conversionへdedupする。offset 0ではautomation positionがloop startと同じなので、`Automation` roleが出ず `LoopStart` roleだけになる。testはproduction conversionのdedupを再実装せず、この同一beat規則をevidenceの前提として扱う。

master mixしか観測できないため、stereo input `(+0.25,-0.25)` に対するanti-phase gainとcenter instrumentを `(L+R)/2`・`(L-R)/2` で分離する。この分離が成立する根拠はrow evidenceに記録し、独立性を示せないstronger claimには使わない。

## canonical task

`mise.toml` の `test-tim03-loop-automation-coexistence` は次を1入口で実行する。

```sh
cargo build --locked -p synvelis-plugin-test-l1-runner && cargo test --locked -p synvelis-app --test tim03_l1_loop_automation_coexistence -- --ignored --test-threads=1 --nocapture
```

このtaskはtest-only runner buildを含むため、artifact-dependent `#[ignore]` gateが実走する。zero test、全skip、filter mismatch、artifact missingはverification noteでPassにしない。

## 既知の制限とresidual workの対応

本 sliceはPR #726 merged済みautomation frame-offset matrixを再実装しない。arbitrary interior command scheduling、same-window multi-event automation、same-instant duplicate automation、precision certification/CapabilityMatrix provenance、production scan/registry、endpoint detach receipt、TIM-04 state quality、GUI/EXT-L3/3OS/AudioLens cross-consumerはNotRun/Unsupportedのまま残す。探索JSONが残件として挙げるstronger orderingや製品API設計は、本 sliceのcross-chain evidenceから昇格しない。

production defectがmatrix実行で露呈した場合は、最小reproducible row JSONLとverification logを残し、scope外のproduction修正を行わずCoordinatorへ報告する。upstream ruviform defectが判明した場合も、lease外のruviform sourceは変更せず、既存Issue確認とPR本文への報告にとどめる。
