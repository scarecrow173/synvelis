---
id: "SPEC-SV115OSL1CIP9KQ4X"
type: "spec"
status: "approved"
title: "sv#115 real-device OS-L1 compile/headless CI wiring"
created: "2026-12-06"
updated: "2026-12-06"
owners: []
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/115"
  changes:
    added:
      - type: "file"
        path: "docs/specs/sv115-real-device-osl1-ci.md"
      - type: "file"
        path: "docs/designs/sv115-real-device-osl1-ci.md"
      - type: "file"
        path: "docs/test-specs/sv115-real-device-osl1-ci.md"
      - type: "file"
        path: "evidence/sv115/real-device-osl1-ci/verification.md"
    modified:
      - type: "file"
        path: ".github/workflows/ci.yml"
      - type: "file"
        path: "mise.toml"
      - type: "file"
        path: "evidence/sv115/rcd-01-virtual-l1-oracle-case-matrix.md"
      - type: "file"
        path: "evidence/sv115/rcd-01-virtual-l1-oracle-ledger.md"
    deleted: []
    renamed: []
    moved: []
    generated: []
  implements: []
  implemented-by:
    - "docs/designs/sv115-real-device-osl1-ci.md"
  depends-on:
    - "POLICIES.md"
    - "docs/specs/issue-115-virtual-endpoint.md"
    - "docs/specs/sv115-post-rf1191-provisioned-rerun.md"
  blocks: []
  supersedes: []
  superseded-by: []
  related:
    - "evidence/sv115/rcd-01-virtual-l1-oracle-case-matrix.md"
    - "evidence/sv115/rcd-01-virtual-l1-oracle-ledger.md"
    - "evidence/sv115/real-device-osl1-ci/verification.md"
  refines: []
  refined-by: []
  derives-from: []
  derived-by:
    - "docs/designs/sv115-real-device-osl1-ci.md"
  verifies: []
  verified-by:
    - "docs/test-specs/sv115-real-device-osl1-ci.md"
  references:
    - ".github/workflows/ci.yml"
    - "mise.toml"
    - "crates/synvelis-recording/tests/real_input.rs"
    - "https://github.com/scarecrow173/ruviform/issues/1191"
    - "https://github.com/scarecrow173/ruviform/issues/1186"
  defers: []
  deferred-by: []
---

# sv#115 real-device OS-L1 compile/headless CI wiring — 仕様

## 目的

`synvelis-recording` の `real-device` feature について、OS-L1 で必要な compile と headless test を既存 CI lane へ接続する。対象は `crates/synvelis-recording/tests/real_input.rs` の headless 部であり、`real_lane::` 配下の ignored hardware test は実行しない。

本仕様が閉じるのは OS-L1 の配線と証拠分類である。Windows virtual endpoint EXT-L3、GUI Option B、physical device、fault injection の追加検証、merge 後 main SHA の Daily CI 受入は別の責務として残す。

## 要求

| ID | 要求 | 要求状態 |
| --- | --- | --- |
| OSL1-1 | canonical task `mise run test-recording-real-device-headless` が、`real-device` feature 付き compile、headless test selection の非空 guard、非 ignored test 実行を 1 つの入口へ束ねる | Required |
| OSL1-2 | guard が `real_lane::` 配下の ignored hardware test をカウントせず、headless selection が空なら fail する | Required |
| OSL1-3 | test 実行に `--ignored` または `--include-ignored` を渡さず、hardware 不在、device permission、物理 USB/eject、実 ADC/DAC 特性を判定対象にしない | Required |
| OSL1-4 | 新規 workflow/job/leg を増やさず、既存 `ci.yml` の `verify`（ubuntu/windows matrix）と `verify-macos` で canonical task を実行する | Required |
| OSL1-5 | ubuntu leg で cpal/ALSA compile に必要な最小 system dependency として `libasound2-dev` を既存 Linux dependency install へ追加する | Required |
| OSL1-6 | 各 leg の lane evidence table に新規 step outcome を記録し、未実行・skip・失敗を成功にしない | Required |
| OSL1-7 | branch CI は対象 branch SHA で証拠を取り、main の最終検証は merge 後の Daily CI が担う。ローカル Pass を 3OS CI Pass や統合受入に転用しない | Required |
| OSL1-8 | PR #884 / run `47554629382` の EXT-L3 baseline Pass、rf#1191/rf#1186 の Unsupported 境界、physical lane、OS-L1 compile/headless lane を evidence 上で混同しない | Required |

## 非要求

- `tests/real_input.rs`、`tests/virtual_endpoint.rs`、production source、Cargo manifest、`Cargo.lock`、ruviform pin の変更。
- opt-in hardware lane `mise run test-recording-real-input` の CI 化。
- virtual endpoint provisioning、`virtual-endpoint-consumer-acceptance.yml` の手動 run、GUI Option B。
- Ruviform fault-case harness の eject、`Invoke-FaultCases.ps1`、positive overflow injection の実行。
- open-stream typed invalidation や positive overflow injection の Pass 化。
- 新規 lint job/leg の追加。`lint-recording-real-input` は opt-in lane として維持する。
- docs index の更新。

## verdict vocabulary

- `Pass`: 明示した lane・OS・SHAで実測成功した。
- `Fail`: 明示した laneで実測失敗した。
- `NotRun`: lane が存在するが、その対象では実測していない。
- `Unsupported`: 現行 architecture/contract 上、その capability を検証できない。
- `InfrastructureFailure`: 検証対象へ到達する前に runner、path、tooling などの環境側で失敗した。

job green、compile 成功だけ、guard 成功だけを lane 全体の Pass にしない。branch CI の Pass はその branch SHA の証拠であり、merge 後 main SHA の Daily CI Pass ではない。
