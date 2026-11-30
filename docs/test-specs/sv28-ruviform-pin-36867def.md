---
id: "TSPEC-mYy0deJQvVl6kqawyHlEoq"
type: "test-spec"
status: "approved"
title: "SV#28 Ruviform pin 36867def 検証仕様"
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
  implemented-by: []
  depends-on:
    - "docs/specs/sv28-ruviform-pin-36867def.md"
    - "docs/designs/sv28-ruviform-pin-36867def.md"
  blocks: []
  supersedes: []
  superseded-by: []
  related: []
  refines: []
  refined-by: []
  derives-from:
    - "docs/specs/sv28-ruviform-pin-36867def.md"
    - "docs/designs/sv28-ruviform-pin-36867def.md"
  derived-by: []
  verifies:
    - "docs/specs/sv28-ruviform-pin-36867def.md"
    - "docs/designs/sv28-ruviform-pin-36867def.md"
  verified-by: []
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
- candidate range: 16 commits、`crates/` は 21 files / +7,789 / -113

## 検証マトリクス

| lane | 判定 |
| --- | --- |
| mock/in-process `tim04_plugin_state` | save/restore の plugin-originated PermissionDenied typed mapping、通常 PluginFailed の非昇格 |
| `mise run test-tim04-real-abi` | VST3/CLAP、unarmed RFFD capability、roundtrip、malformed、permission trigger、disarm recovery |
| `mise run test-tim04-l1` | 同契約を out-of-process/wire propagation で bounded deadline により観測 |
| workspace/UI/native canonical 21 lanes | Task Spec の表どおり。skip/ignored を Pass にしない |

## evidence

- `evidence/sv28/tim04-real-abi-36867def/`（VST3/CLAP の artifact、capability matrix、fault permission/state per-case JSONL）
- `evidence/sv28/tim04-l1-36867def/`（L1 wire/state matrix JSONL）
- `evidence/sv28/validation-summary-36867def.md`
- `evidence/sv28/canonical-validation-36867def.tsv`

artifact-dependent lane は dedicated mise task が fixture/runner を build して実行した場合だけ Pass とする。rf#1071/rf#1072 seam は採用しないため `Unknown`/`NotApplicable`/`NotRun` を正直に残す。`CaptureMode::Coordinated` は request vocabulary であり、この slice が observed quality `Coordinated` を実測した証拠ではない。
