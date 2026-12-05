---
id: "TSPEC-sv28pin543dced7001"
type: "test-spec"
status: "approved"
title: "SV#28 Ruviform pin 543dced7 検証仕様"
created: "2026-12-05"
updated: "2026-12-05"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/28"
  changes:
    added:
      - type: "file"
        path: "docs/discovery/sv28-ruviform-pin-543dced7.md"
      - type: "file"
        path: "docs/specs/sv28-ruviform-pin-543dced7.md"
      - type: "file"
        path: "docs/designs/sv28-ruviform-pin-543dced7.md"
      - type: "file"
        path: "docs/test-specs/sv28-ruviform-pin-543dced7.md"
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
    - "docs/specs/sv28-ruviform-pin-543dced7.md"
    - "docs/designs/sv28-ruviform-pin-543dced7.md"
  blocks: []
  supersedes: []
  superseded-by: []
  related: []
  refines: []
  refined-by: []
  derives-from:
    - "docs/specs/sv28-ruviform-pin-543dced7.md"
    - "docs/designs/sv28-ruviform-pin-543dced7.md"
  derived-by: []
  verifies:
    - "docs/specs/sv28-ruviform-pin-543dced7.md"
    - "docs/designs/sv28-ruviform-pin-543dced7.md"
  verified-by: []
  references:
    - "Cargo.lock"
    - "tools/check-ruviform-rev.mjs"
    - "evidence/sv28/sv28-ruviform-pin-543dced7-diff-review.md"
    - "evidence/sv28/sv28-ruviform-pin-543dced7-pin-lock.md"
    - "evidence/sv28/sv28-ruviform-pin-543dced7-consumer-impact.md"
    - "evidence/sv28/sv28-ruviform-pin-543dced7-validation-summary.md"
    - "evidence/sv28/sv28-ruviform-pin-543dced7-rollback.md"
    - "evidence/sv28/sv28-ruviform-pin-543dced7-canonical-validation.tsv"
    - "evidence/sv28/sv28-ruviform-pin-543dced7-short-path.md"
    - "evidence/sv28/sv28-ruviform-pin-543dced7-tim04-permission-state-matrix.md"
  defers: []
  deferred-by: []
---

## 固定条件

- before pin: `8ed7cd7dd8e5e42eb43fe9bc280ed77f1eabd677`
- after pin: `543dced72218c93df510896a618024fe4eb80748`
- synvelis dispatch base: `3c41380399a3da45545922b1289a42bc4c9c6722`
- final integrated `origin/main`: `63f9cbaf078882c7d705339a3e479de6ddb96657`
- candidate range: 線形 5 commits、`crates/` source diff 0 files、upstream `Cargo.lock` diff 0 files
- post-target drift: freeze 時点ではなし。2026-12-05T16:17Z 再測定では upstream main が `3fcdc3ed2f6cc7a88cb4614ac769dac3044d4c3d` へ進んだ。`543dced7..3fcdc3ed` は docs/evidence 3 commits / 12 files / +2,892 / -151 で `crates/` diff 0、upstream `Cargo.lock` diff 0。fixed target は変更しない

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
| `mise run lint-recording-real-input` | optional real-device feature compile/lint の非回帰。実 device test とみなさない |
| `mise exec -- node tools/check-ruviform-rev.mjs --require-vendor` | vendor REV を必須化した pin guard。canonical lane ではなく補助証拠として記録する |
| `mise exec -- prek run --all-files` | 最終 tree の pre-commit hook 非回帰 |

## evidence

- `evidence/sv28/sv28-ruviform-pin-543dced7-canonical-validation.tsv`
- `evidence/sv28/sv28-ruviform-pin-543dced7-validation-summary.md`
- `evidence/sv28/sv28-ruviform-pin-543dced7-lane-*.txt`
- `evidence/sv28/sv28-ruviform-pin-543dced7-tim04-real-abi/`
- `evidence/sv28/sv28-ruviform-pin-543dced7-tim04-l1/`
- `evidence/sv28/sv28-ruviform-pin-543dced7-tim04-permission-state-matrix.md`
- `evidence/sv28/sv28-ruviform-pin-543dced7-short-path.md`

artifact-dependent TIM-04 lane では、dedicated mise task が fixture/runner を build してテストを実行したこと、実行 test 数と ignored 数を記録する。skip/env missing を Pass にしない。rf#1191 driver/harness evidence は consumer provisioning input の分類にとどめ、endpoint acceptance や device-loss verdict の証拠へ転用しない。ローカル検証と merge 後対象 SHA の統合 CI/consumer-verify gate は区別する。
