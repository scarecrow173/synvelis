---
id: "TSPEC-126tim02osEndpointMidiInput01"
type: "test-spec"
status: "proposed"
title: "TIM-02 OS-endpoint live MIDI input lane — smoke + fail-closed L3 verifier"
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
    - "docs/specs/tim-02-os-endpoint-midi-input.md"
    - "docs/designs/tim-02-os-endpoint-midi-input.md"
  verifies:
    - "docs/specs/tim-02-os-endpoint-midi-input.md"
    - "docs/designs/tim-02-os-endpoint-midi-input.md"
---

# TIM-02 OS-endpoint live MIDI input lane — smoke + fail-closed L3 verifier

## Purpose

`crates/synvelis-app/tests/tim02_os_endpoint_midi_input.rs` が 2 つの検証を担う。

1. non-ignored smoke `out_of_process_live_input_seam_in_process_contract`:
   新 composition seam `compose_routing_engine_with_out_of_process_and_live_inputs`
   が in-process 経路でも既存 live-input 契約（pre-attach registration、anchor
   publish、non-RT pump、ordered delivery）を保つことを mock backend で検証。
   CI で常時実行される regression net。
2. `#[ignore]` L3 lane `os_endpoint_live_input_reaches_real_abi_instrument`:
   real OS MIDI endpoint pair → production composition → out-of-process real ABI
   VST3 `test_instrument` → PCM oracle。`mise run test-tim02-os-endpoint` で実行。

## Rules

- Rule: lane は backend 非対応・port 無し・pair 無し・unstamped port で `verdict: NotRun`
  を出力して早期 return する。endpoint 非 provisioned を Pass と報告しない。
  endpoint 解決の失敗は遅延 NotRun として扱い、composition・project revision
  publish・out-of-process attach・subscription wiring の検証は endpoint 有無に
  関わらず mock-backed subscription で実行する — publish/attach 経路の構造的
  失敗を endpoint 不在の NotRun で隠さない。
- Rule: artifact 欠損・open 失敗・sequence 未到達・oracle 違反は `Fail`（panic）。
- Rule: 名前一致は loopback candidate であり仮想 endpoint の証明ではない。
  `MidiPortOrigin::Unknown` では `environment_kind=real-os-api-roundtrip-candidate` と記録する。
- Rule: pump は `ui_pump`（non-RT）のみ。engine run loop は backend を read しない
  （smoke が RT 非干渉を assertion する）。
- Rule: oracle の frame 導出は observed stamp から行い、wall-clock timing に依存しない。

## Non-coverage

この lane は recording arm/monitor、GUI、MIDI 2.0、dynamic re-subscription の
Pass を意味しない。
