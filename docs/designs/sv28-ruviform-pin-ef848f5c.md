---
id: "DESIGN-SUG9rPAOFoDfmakB0eUSzg"
type: "design"
status: "approved"
title: "SV#28 Ruviform pin ef848f5c 適応設計"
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
  implements:
    - "docs/specs/sv28-ruviform-pin-ef848f5c.md"
  implemented-by: []
  depends-on:
    - "docs/specs/sv28-ruviform-pin-ef848f5c.md"
  blocks: []
  supersedes: []
  superseded-by: []
  related: []
  refines: []
  refined-by: []
  derives-from:
    - "docs/discovery/sv28-ruviform-pin-ef848f5c.md"
    - "docs/specs/sv28-ruviform-pin-ef848f5c.md"
  derived-by:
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

## 設計

`PluginStateHost::map_host_error` を責務境界とし、`HostError::PermissionDenied` だけを `PluginStateFailureKind::PermissionDenied` へ写像する。既存の lifecycle/terminal failure attribution は変更しないため、permission denial は terminal failure へ再分類されず、通常の `PluginFailed` や malformed state は従来どおり `CaptureFailed` 側に残る。

TIM-04 oracle では RFST v2 (`test_stateful`) と RFFD v1 (`test_fault`) を別 codec として扱う。RFFD v1 は 20 byte（magic/version/f64/checksum）で、CLAP direct state と VST3 distributed component/controller framing を別々に検査する。upstream fixture 実装の写しではなく、consumer が観測する byte shape、version、checksum、payload、roundtrip、error 分類を独立に判定する。

rf#1071/rf#1072 は非採用のまま記録する。offline attestation は `Unknown` 維持、state capture agreement は `NotRun/後続`、observed quality の `Coordinated` 実測主張は行わない。
