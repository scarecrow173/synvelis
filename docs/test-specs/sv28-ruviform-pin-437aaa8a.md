---
id: "TSPEC-sv28pin437aaa8a001"
type: "test-spec"
status: "approved"
title: "SV#28 Ruviform pin 437aaa8a 検証仕様"
created: "2026-12-06"
updated: "2026-12-06"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/28"
  changes:
    added:
      - type: "file"
        path: "docs/discovery/sv28-ruviform-pin-437aaa8a.md"
      - type: "file"
        path: "docs/specs/sv28-ruviform-pin-437aaa8a.md"
      - type: "file"
        path: "docs/designs/sv28-ruviform-pin-437aaa8a.md"
      - type: "file"
        path: "docs/test-specs/sv28-ruviform-pin-437aaa8a.md"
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
    - "docs/specs/sv28-ruviform-pin-437aaa8a.md"
    - "docs/designs/sv28-ruviform-pin-437aaa8a.md"
  blocks: []
  supersedes: []
  superseded-by: []
  related: []
  refines: []
  refined-by: []
  derives-from:
    - "docs/specs/sv28-ruviform-pin-437aaa8a.md"
    - "docs/designs/sv28-ruviform-pin-437aaa8a.md"
  derived-by: []
  verifies:
    - "docs/specs/sv28-ruviform-pin-437aaa8a.md"
    - "docs/designs/sv28-ruviform-pin-437aaa8a.md"
  verified-by: []
  references:
    - "Cargo.lock"
    - "tools/check-ruviform-rev.mjs"
    - "evidence/sv28/sv28-ruviform-pin-437aaa8a-diff-review.md"
    - "evidence/sv28/sv28-ruviform-pin-437aaa8a-pin-lock.md"
    - "evidence/sv28/sv28-ruviform-pin-437aaa8a-consumer-impact.md"
    - "evidence/sv28/sv28-ruviform-pin-437aaa8a-validation-summary.md"
    - "evidence/sv28/sv28-ruviform-pin-437aaa8a-rollback.md"
    - "evidence/sv28/sv28-ruviform-pin-437aaa8a-canonical-validation.tsv"
    - "evidence/sv28/sv28-ruviform-pin-437aaa8a-short-path.md"
    - "evidence/sv28/sv28-ruviform-pin-437aaa8a-tim04-permission-state-matrix.md"
  defers: []
  deferred-by: []
---

## 固定条件

- before pin: `543dced72218c93df510896a618024fe4eb80748`（dispatch 時の Cargo.lock 実測、36 sources 単一 SHA）
- after pin / fixed target: `437aaa8ab81a23c92915573dcd56c50fbb817899`（2026-12-05T20:07Z の `git ls-remote` で upstream main と一致。freeze 時点の post-target drift なし）
- synvelis dispatch base: `76656f134f83e358da5c645fb9c4bac856392c62`（実作業前に fetch し、HEAD と一致）
- final integrated `origin/main`: `6dd97f39bf36e8229d048383cd259389568aa763`（canonical lane 実施前に fast-forward 取込み。 upstream diff は TIM-04 save-path wiring PR #883/#886 で、Cargo.lock diff 0）
- candidate range: `543dced7..437aaa8a` は線形 5 commits / 27 files / +6,226 / -190、merge commit 0
- `crates/` source diff: 7 files / +2,670 / -39。rf#1200 implementation `5d894eaf8d42f059deb4c5604a25608629770a1c` が本体
- upstream `Cargo.lock` diff: 0 files。Cargo.toml / feature diff: 0 files。vendor 対象 `ui/core` / `ui/components` / `ui/binding` / `ui/viz` / `ui/guitest` diff: 各 0 files
- `5d894eaf..437aaa8a`: upstream docs index 3 files / +6 のみ

## 検証マトリクス

| lane | 判定 |
| --- | --- |
| `mise run sync-ui-deps` / `mise run build-ui` / `mise run check-ruviform-rev` | vendor・frontend dist manifest・Cargo.lock resolved SHA が target 単一 SHA に揃うこと |
| `mise run verify-full` | workspace-wide fmt/check/lint/test の非回帰。Windows 長パスの環境失敗と pin 起因の失敗を分ける |
| `mise run test-rt` / `mise run check-headless-deps` | RT no-alloc/no-block contract と headless dependency boundary の非回帰 |
| `mise run test-tim04-real-abi` / `mise run test-tim04-l1` | fixture cdylib、runner、host を同一 locked graph から build し、state/capture/fixture contract を実走する。protocol mismatch・fixture build failure・scan surface 変化がないことを確認する |
| `mise run test-tim03-l1` / `mise run test-pc-c4-l1` | L1 process oracle、real ABI binding、typed reject、RT contract、既存 receipt/ordering expectation の非回帰 |
| `mise run check-ui` / `mise run test-ui` | vendor sync 後の frontend typecheck/vendor 照合と SolidJS/headless UI 非回帰 |
| `mise run check-app-native` / `mise run lint-app-native` / `mise run build-app-native` | native feature の型チェック・lint・binary build 非回帰 |
| `mise run check-app-gpui` / `mise run lint-app-gpui` / `mise run test-app-gpui` | gpui-test feature の型チェック・lint・GPUI-simulated scenario 非回帰。実 GUI/pixel evidence とみなさない |
| `mise run lint-recording-real-input` | optional real-device feature compile/lint の非回帰。実 device test とみなさない |
| `mise exec -- node tools/check-ruviform-rev.mjs --require-vendor` | vendor REV を必須化した pin guard。canonical lane ではなく補助証拠として記録する |
| `mise exec -- prek run --all-files` | 最終 tree の pre-commit hook 非回帰 |

## evidence

- `evidence/sv28/sv28-ruviform-pin-437aaa8a-canonical-validation.tsv`
- `evidence/sv28/sv28-ruviform-pin-437aaa8a-validation-summary.md`
- `evidence/sv28/sv28-ruviform-pin-437aaa8a-lane-*.txt`
- `evidence/sv28/sv28-ruviform-pin-437aaa8a-tim04-real-abi/`
- `evidence/sv28/sv28-ruviform-pin-437aaa8a-tim04-l1/`
- `evidence/sv28/sv28-ruviform-pin-437aaa8a-tim04-permission-state-matrix.md`
- `evidence/sv28/sv28-ruviform-pin-437aaa8a-short-path.md`

artifact-dependent TIM-04 lane では、dedicated mise task が fixture/runner を build してテストを実行したこと、実行 test 数と ignored 数を記録する。skip/env missing を Pass にしない。rf#1200 upstream covering evidence は API/behavior の理解には参照するが、Synvelis consumer Pass の代用にしない。ローカル検証と merge 後対象 SHA の統合 CI/consumer-verify gate は区別する。
