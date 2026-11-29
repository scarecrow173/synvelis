---
id: "SPEC-DWMLNpBpuraZG8AYXGINhH"
type: "spec"
status: "approved"
title: "SV#28 Ruviform pin ef848f5c 追従仕様"
created: "2026-11-29"
updated: "2026-11-29"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/28"
  changes:
    added:
      - type: "file"
        path: "docs/discovery/sv28-ruviform-pin-ef848f5c.md"
      - type: "file"
        path: "docs/specs/sv28-ruviform-pin-ef848f5c.md"
      - type: "file"
        path: "docs/designs/sv28-ruviform-pin-ef848f5c.md"
      - type: "file"
        path: "docs/test-specs/sv28-ruviform-pin-ef848f5c.md"
      - type: "file"
        path: "evidence/sv28/"
    modified:
      - type: "file"
        path: "Cargo.lock"
      - type: "file"
        path: "crates/synvelis-player/src/plugin_state.rs"
      - type: "file"
        path: "crates/synvelis-player/tests/tim04_plugin_state.rs"
      - type: "file"
        path: "crates/synvelis-player/tests/tim04_real_abi_state.rs"
      - type: "file"
        path: "crates/synvelis-player/tests/tim04_l1_abi_state.rs"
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
    - "docs/designs/sv28-ruviform-pin-ef848f5c.md"
  depends-on:
    - "docs/discovery/sv28-ruviform-pin-ef848f5c.md"
  blocks: []
  supersedes: []
  superseded-by: []
  related: []
  refines: []
  refined-by: []
  derives-from:
    - "docs/discovery/sv28-ruviform-pin-ef848f5c.md"
  derived-by:
    - "docs/designs/sv28-ruviform-pin-ef848f5c.md"
    - "docs/test-specs/sv28-ruviform-pin-ef848f5c.md"
  verifies: []
  verified-by:
    - "docs/test-specs/sv28-ruviform-pin-ef848f5c.md"
  references:
    - "Cargo.lock"
    - "tools/check-ruviform-rev.mjs"
    - "evidence/sv28/ruviform-ef848f5c-diff-review.md"
    - "evidence/sv28/tim04-permission-state-matrix.md"
  defers: []
  deferred-by: []
---

## 固定条件

- before pin: `511e1a7944c35797942ba065c092b9263067c48a`
- after pin: `ef848f5c12a7b31a86c4c8a7196c22a1517a1f11`（Cargo.lock の 36 ruviform sources が単一 SHA）
- synvelis dispatch base: `5f8e6a271870344f186e9b0de958c035f6a8b3eb`
- final validation integration main: `ff871dbe3a7129b922c98ef0d257709881b69cfc`（merge commit `10ad10a517bd490d07ef8d763b5183102e2cea89` で取込。sv127 TIM-03 fault isolation を含み、TIM-04/player 変更とは非競合）
- candidate range: 41 commits、`crates/` は 47 files / +10,284 / -715
- dispatch時 main は `697f7377de1abdaa9e2586134d52625aaf9b70e5` だが diff は docs/evidence-only のため candidate `ef848f5c` で freeze継続。対象は rf#1009 の `docs/designs/README.md`、`docs/designs/issue-1009-output-render-underrun.md`、`docs/designs/issue-1009-virtual-xrun-injection.md`、`evidence/rf1009/output-render-underrun-investigation.md` のみ。

## 要件

1. `Cargo.toml` へ恒久 rev を書かず、scoped `cargo update` のみで 36 ruviform sources を target 単一 SHA へ更新する。
2. `HostError::PermissionDenied` を capture/restore 共通の adapter 境界で `PluginStateCaptureError::Failed(PluginStateFailureKind::PermissionDenied)` へ明示 map する。`Unsupported`、malformed state の `CaptureFailed`、timeout/crashed attribution、store/host-side denial と混同しない。
3. TIM-04 mock、in-process real ABI、out-of-process L1 で VST3/CLAP 両形式の unarmed capability、permission trigger representative normalized `8.5 / 9.0`、disarm recovery、permission trigger を使わない roundtrip、malformed state の非 PermissionDenied を検証する。
4. rf#1071 offline attestation と rf#1072 agreement token/capability は採用しない。`CaptureMode::Coordinated` request を observed quality へ昇格したと主張しない。
5. docs index は編集しない。

## 非目標

coordinated capture agreement token/capability、offline render `Verified` harness、cross-consumer tuple、AudioLens pin、provisioned endpoint/実 GUI/実 device/市販 plugin acceptance。
