---
id: "TSPEC-sv28pin8ed7cd7d001"
type: "test-spec"
status: "approved"
title: "SV#28 Ruviform pin 8ed7cd7d 検証仕様"
created: "2026-12-05"
updated: "2026-12-05"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/28"
  changes:
    added:
      - type: "file"
        path: "docs/discovery/sv28-ruviform-pin-8ed7cd7d.md"
      - type: "file"
        path: "docs/specs/sv28-ruviform-pin-8ed7cd7d.md"
      - type: "file"
        path: "docs/designs/sv28-ruviform-pin-8ed7cd7d.md"
      - type: "file"
        path: "docs/test-specs/sv28-ruviform-pin-8ed7cd7d.md"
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
    - "docs/specs/sv28-ruviform-pin-8ed7cd7d.md"
    - "docs/designs/sv28-ruviform-pin-8ed7cd7d.md"
  blocks: []
  supersedes: []
  superseded-by: []
  related: []
  refines: []
  refined-by: []
  derives-from:
    - "docs/specs/sv28-ruviform-pin-8ed7cd7d.md"
    - "docs/designs/sv28-ruviform-pin-8ed7cd7d.md"
  derived-by: []
  verifies:
    - "docs/specs/sv28-ruviform-pin-8ed7cd7d.md"
    - "docs/designs/sv28-ruviform-pin-8ed7cd7d.md"
  verified-by: []
  references:
    - "Cargo.lock"
    - "tools/check-ruviform-rev.mjs"
    - "evidence/sv28/sv28-ruviform-pin-8ed7cd7d-diff-review.md"
    - "evidence/sv28/sv28-ruviform-pin-8ed7cd7d-pin-lock.md"
    - "evidence/sv28/sv28-ruviform-pin-8ed7cd7d-consumer-impact.md"
    - "evidence/sv28/sv28-ruviform-pin-8ed7cd7d-validation-summary.md"
    - "evidence/sv28/sv28-ruviform-pin-8ed7cd7d-rollback.md"
    - "evidence/sv28/sv28-ruviform-pin-8ed7cd7d-canonical-validation.tsv"
    - "evidence/sv28/sv28-ruviform-pin-8ed7cd7d-tim04-permission-state-matrix.md"
  defers: []
  deferred-by: []
---

## 固定条件

- before pin: `29ee79587b4c80327e7a6532722a7a519a976c52`
- after pin: `8ed7cd7dd8e5e42eb43fe9bc280ed77f1eabd677`
- synvelis base: `031cbc46cecb26fe9927901fd656f7ddf4eccbcb`
- candidate range: 線形 29 commits、`crates/` は 10 files / +3,555 / -124
- post-target drift: upstream main は後続 `46d2d1a646c73548bc8d131032f49d00cabd91b7` へ進んだが、`crates/` source diff は 0 files。Coordinator 確認により fixed target `8ed7cd7d` のまま検証する

## 検証マトリクス

| lane | 判定 |
| --- | --- |
| `mise run sync-ui-deps` / `mise run build-ui` / `mise run check-ruviform-rev` | vendor・frontend dist manifest・Cargo.lock resolved SHA が target 単一 SHA に揃うこと |
| `mise run verify-full` | workspace-wide fmt/check/lint/test の非回帰。Windows 長パスの環境失敗と pin 起因の失敗を分ける |
| `mise run test-rt` / `mise run check-headless-deps` | RT no-alloc/no-block contract と headless dependency boundary の非回帰 |
| `mise run test-tim04-real-abi` / `mise run test-tim04-l1` | fixture cdylib、runner、host を同一 locked graph から build し、state/capture/fixture contract を実走する。protocol mismatch・fixture build failure・scan surface 変化がないことを確認する |
| `mise run test-tim03-l1` / `mise run test-pc-c4-l1` | L1 process oracle、real ABI binding、typed reject、RT contract の既存非回帰 |
| `mise run check-ui` / `mise run test-ui` | vendor sync 後の frontend typecheck/vendor 照合と SolidJS/headless UI 非回帰 |
| `mise run check-app-native` / `mise run lint-app-native` / `mise run build-app-native` | native feature の型チェック・lint・binary build 非回帰 |
| `mise run check-app-gpui` / `mise run lint-app-gpui` / `mise run test-app-gpui` | gpui-test feature の型チェック・lint・GPUI-simulated scenario 非回帰。実 GUI/pixel evidence とみなさない |
| `mise run lint-recording-real-input` | `wasapi_input.rs` 変更の consumer compile 影響を直接示す optional real-device feature compile/lint。実 device test とみなさない |

## evidence

- `evidence/sv28/sv28-ruviform-pin-8ed7cd7d-diff-review.md`
- `evidence/sv28/sv28-ruviform-pin-8ed7cd7d-pin-lock.md`
- `evidence/sv28/sv28-ruviform-pin-8ed7cd7d-consumer-impact.md`
- `evidence/sv28/sv28-ruviform-pin-8ed7cd7d-validation-summary.md`
- `evidence/sv28/sv28-ruviform-pin-8ed7cd7d-rollback.md`
- `evidence/sv28/sv28-ruviform-pin-8ed7cd7d-canonical-validation.tsv`
- `evidence/sv28/sv28-ruviform-pin-8ed7cd7d-tim04-permission-state-matrix.md`
- TIM-04 JSONL を出力できる場合は `evidence/sv28/sv28-ruviform-pin-8ed7cd7d-tim04-real-abi/` と `evidence/sv28/sv28-ruviform-pin-8ed7cd7d-tim04-l1/`

artifact-dependent lane は dedicated mise task が fixture/runner を build して実行した場合だけ Pass とする。upstream virtual driver/harness evidence、rf#1186 Unsupported 再分類、ruviform-audio-test oracle、fault trace/provenance は Synvelis の製品受入や endpoint acceptance の証拠へ転用しない。ローカル検証と merge 後対象 SHA の統合 CI/consumer-verify gate は区別する。
