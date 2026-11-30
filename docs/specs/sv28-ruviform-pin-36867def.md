---
id: "SPEC-V8BoDuq2XqKVv1g0xS0atj"
type: "spec"
status: "approved"
title: "SV#28 Ruviform pin 36867def 追従仕様"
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
  implements: []
  implemented-by:
    - "docs/designs/sv28-ruviform-pin-36867def.md"
  depends-on:
    - "docs/discovery/sv28-ruviform-pin-36867def.md"
  blocks: []
  supersedes: []
  superseded-by: []
  related: []
  refines: []
  refined-by: []
  derives-from:
    - "docs/discovery/sv28-ruviform-pin-36867def.md"
  derived-by:
    - "docs/designs/sv28-ruviform-pin-36867def.md"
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
- after pin: `36867defc8db395768ddf397bfe746466dcb8542`（Cargo.lock の 36 ruviform sources が単一 SHA）
- synvelis base: `3cf745e0605e8cd25826f28a04dad51f75cf37b0`
- candidate range: 16 commits、`crates/` は 21 files / +7,789 / -113
- rf#1070 の基礎契約は before pin に既存。本 slice では upstream range 差分と Synvelis 側既存適応の非回帰を区別する

## 要件

1. `Cargo.toml` へ恒久 rev を書かず、scoped `cargo update` のみで 36 ruviform sources を target 単一 SHA へ更新する。無関係な crates.io drift を入れない。
2. 既存の `HostError::PermissionDenied` → `PluginStateCaptureError::Failed(PluginStateFailureKind::PermissionDenied)` mapping を capture/restore 共通の adapter 境界で維持する。`Unsupported`、malformed state の `CaptureFailed`、timeout/crashed attribution、store/host-side denial と混同しない。
3. TIM-04 mock、in-process real ABI、out-of-process L1 で VST3/CLAP 両形式の unarmed capability、permission trigger representative normalized `8.5 / 9.0`、disarm recovery、permission trigger を使わない roundtrip、malformed state の非 PermissionDenied を target SHA で再検証する。
4. rf#1071 offline attestation harness と rf#1072 agreement token/capability は採用しない。通常 attach の `OfflineRenderSupport::Unknown` 維持を確認し、`CaptureMode::Coordinated` request を observed quality へ昇格したと主張しない。
5. docs index は編集しない。

## 非目標

coordinated capture agreement token/capability、offline render `Verified` harness の consumer 採用、cross-consumer tuple、AudioLens pin、sv#128 blockedBy 解除、provisioned endpoint/実 GUI/実 device/市販 plugin acceptance。
