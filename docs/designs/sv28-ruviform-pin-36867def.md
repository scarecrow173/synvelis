---
id: "DESIGN-GpXR8LH2YZH205mEd5xb0o"
type: "design"
status: "approved"
title: "SV#28 Ruviform pin 36867def 適応設計"
created: "2026-11-30"
updated: "2026-11-30"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/28"
  changes:
    added:
      - type: "file"
        path: "docs/discovery/sv28-ruviform-pin-36867def.md"
      - type: "file"
        path: "docs/specs/sv28-ruviform-pin-36867def.md"
      - type: "file"
        path: "docs/designs/sv28-ruviform-pin-36867def.md"
      - type: "file"
        path: "docs/test-specs/sv28-ruviform-pin-36867def.md"
      - type: "file"
        path: "evidence/sv28/"
    modified:
      - type: "file"
        path: "Cargo.lock"
    deleted: []
    renamed: []
    moved: []
    generated:
      - type: "file"
        path: "ui/vendor/ruviform"
      - type: "file"
        path: "crates/synvelis-app/frontend/dist"
  implements:
    - "docs/specs/sv28-ruviform-pin-36867def.md"
  implemented-by: []
  depends-on:
    - "docs/specs/sv28-ruviform-pin-36867def.md"
  blocks: []
  supersedes: []
  superseded-by: []
  related: []
  refines: []
  refined-by: []
  derives-from:
    - "docs/discovery/sv28-ruviform-pin-36867def.md"
    - "docs/specs/sv28-ruviform-pin-36867def.md"
  derived-by:
    - "docs/test-specs/sv28-ruviform-pin-36867def.md"
  verifies: []
  verified-by:
    - "docs/test-specs/sv28-ruviform-pin-36867def.md"
  references:
    - "Cargo.lock"
    - "tools/check-ruviform-rev.mjs"
    - "evidence/sv28/ruviform-36867def-diff-review.md"
    - "evidence/sv28/pin-lock-evidence-36867def.md"
    - "evidence/sv28/tim04-permission-state-matrix-36867def.md"
  defers: []
  deferred-by: []
---

## 固定条件

- before pin: `ef848f5c12a7b31a86c4c8a7196c22a1517a1f11`
- after pin: `36867defc8db395768ddf397bfe746466dcb8542`
- synvelis base: `3cf745e0605e8cd25826f28a04dad51f75cf37b0`
- candidate range: 16 commits。rf#1070 core/fixture diff は range 外に確定済み

## 設計

`PluginStateHost::map_host_error` は前回 pin slice で導入済みの責務境界であり、`HostError::PermissionDenied` だけを `PluginStateFailureKind::PermissionDenied` へ写像する。target range は `ruviform-plugin-core` と fault fixture を変更しないため、本 slice では同じ責務を再実装せず、wildcard への退行がないことと save/restore 両方の typed propagation を regression test で確認する。

target range の runner/fixture 変更は agreement capture と offline attestation に限定される。production runner は `BeginStateCapture`/`CaptureState` を pass-through できるが、Synvelis の `PluginStateHost` は引き続き `SaveState`/`RestoreState` だけを使う。したがって upstream の fixture-private coordinated `Verified` は Synvelis の `StateCaptureQuality::Coordinated` 実測へ昇格しない。

TIM-04 oracle では RFST v2 (`test_stateful`) と RFFD v1 (`test_fault`) を別 codec として扱う。RFFD v1 は 20 byte（magic/version/f64/checksum）で、CLAP direct state と VST3 distributed component/controller framing を別々に検査する。upstream fixture 実装の写しではなく、consumer が観測する byte shape、version、checksum、payload、roundtrip、error 分類を独立に判定する。

rf#1071 は非採用のまま記録する。通常 attach は attestation input を持たないため `OfflineRenderSupport::Unknown` を維持し、real ABI `Verified` harness を Synvelis 側 evidence として主張しない。rf#1072 は `NotRun/後続` とし、observed quality の `Coordinated` 実測主張は行わない。
