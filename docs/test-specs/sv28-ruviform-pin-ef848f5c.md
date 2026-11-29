---
id: "TSPEC-a8douEqcPH4FFX9EXHidCU"
type: "test-spec"
status: "approved"
title: "SV#28 Ruviform pin ef848f5c 検証仕様"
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
  implemented-by: []
  depends-on:
    - "docs/specs/sv28-ruviform-pin-ef848f5c.md"
    - "docs/designs/sv28-ruviform-pin-ef848f5c.md"
  blocks: []
  supersedes: []
  superseded-by: []
  related: []
  refines: []
  refined-by: []
  derives-from:
    - "docs/specs/sv28-ruviform-pin-ef848f5c.md"
    - "docs/designs/sv28-ruviform-pin-ef848f5c.md"
  derived-by: []
  verifies:
    - "docs/specs/sv28-ruviform-pin-ef848f5c.md"
    - "docs/designs/sv28-ruviform-pin-ef848f5c.md"
  verified-by: []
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

## 検証マトリクス

| lane | 判定 |
| --- | --- |
| mock/in-process `tim04_plugin_state` | save/restore の plugin-originated PermissionDenied typed mapping、通常 PluginFailed の非昇格 |
| `mise run test-tim04-real-abi` | VST3/CLAP、unarmed RFFD capability、roundtrip、malformed、permission trigger、disarm recovery |
| `mise run test-tim04-l1` | 同契約を out-of-process/wire propagation で bounded deadline により観測 |
| workspace/UI/native canonical 21 lanes | Task Spec の表どおり。skip/ignored を Pass にしない |

## evidence

- `evidence/sv28/tim04-real-abi/vst3-fault-state-permission-trigger.jsonl` / `evidence/sv28/tim04-real-abi/clap-fault-state-permission-trigger.jsonl`（roundtrip/malformed/disarm/capability を含む per-case JSONL が同一 directory にある）
- `evidence/sv28/tim04-l1/tim04_l1_abi_state.jsonl`
- `evidence/sv28/validation-summary.md`
- `evidence/sv28/canonical-validation-ff871dbe.tsv`
- `evidence/sv28/verify-full-short-path-excerpt.txt`

artifact-dependent lane は dedicated mise task が fixture/runner を build して実行した場合だけ Pass とする。rf#1071/rf#1072 seam は採用しないため `Unknown`/`NotApplicable`/`NotRun` を正直に残す。
