---
id: "SPEC-126tim02osEndpointMidiInput01"
type: "spec"
status: "proposed"
title: "TIM-02 OS-endpoint live MIDI input lane — virtual-first acceptance case (synvelis#126)"
created: "2026-12-15"
updated: "2026-12-15"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/126"
  changes:
    added: []
    modified: []
    deleted: []
    renamed: []
    moved: []
    generated: []
  implements: []
  implemented-by: []
  depends-on:
    - "docs/specs/tim-02-live-midi-input-app.md"
  related:
    - "docs/specs/tim-02-midi-transport-production.md"
---

# TIM-02 OS-endpoint live MIDI input lane — virtual-first acceptance case (synvelis#126)

## What Should Be Built

Issue #126 の live input 受入ケース「MIDI 入力が再生中のトラックの instrument に届く」の
virtual-first 実走検証。real OS MIDI backend の endpoint pair（仮想 loopback 優先）経由で
script 済みイベント列を送信し、synvelis production composition 経路を通って out-of-process
real ABI `test_instrument` に到達することを、受動 tap の stamp 証拠と PCM oracle で確認する。

## Acceptance Criteria

- production composition root が out-of-process real ABI plugin registry と caller-supplied
  live MIDI input subscription を同時に受けられること（`compose_routing_engine_with_out_of_process_and_live_inputs`）。
- lane は real OS port を自分で enumerate/open するが、composition 自体は backend に依存しない。
- backend 非対応・port 無し・pair 無し・unstamped port は `verdict: NotRun`（fail-closed）。
  artifact 欠損・oracle 違反・配送欠損は `Fail`。
- endpoint 解決の失敗は遅延 NotRun として扱い、composition・project revision publish・
  out-of-process attach・subscription wiring の検証は endpoint 有無に関わらず
  mock-backed subscription で実行する — publish/attach 経路の構造的失敗を
  endpoint 不在の NotRun で隠さない。
- oracle: scripted sequence の ordered subsequence 到達、WinMM ms stamp 契約
  （declared domain・Carried・単調非減少）、PCM onset が stamped note-on frame+L1 lookahead
  に一致、release が stamped note-off 後の envelope 内で完了、no hanging voice。
- WinMM の名前一致は loopback candidate であり仮想 endpoint の証明ではない。
  `MidiPortOrigin::Unknown` の場合 `environment_kind` は `real-os-api-roundtrip-candidate`
  として記録し、`virtual-os-endpoint` は外部 provisioning provenance がある環境でのみ主張する。

## Non-goals

- recording arm/monitor、track input routing UX、GUI、MIDI 2.0/UMP。
- production code への OS backend 直接依存（`ruviform-midi-device` は test-only dev-dep）。
- dynamic re-subscription。
