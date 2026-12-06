---
id: "TSPEC-SV115OSL1CIN4XK8Q"
type: "test-spec"
status: "approved"
title: "sv#115 real-device OS-L1 compile/headless CI test-spec"
created: "2026-12-06"
updated: "2026-12-06"
owners: []
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/115"
  changes:
    added:
      - type: "file"
        path: "docs/test-specs/sv115-real-device-osl1-ci.md"
      - type: "file"
        path: "evidence/sv115/real-device-osl1-ci/verification.md"
    deleted: []
    renamed: []
    moved: []
    generated: []
  implements: []
  implemented-by: []
  depends-on:
    - "docs/specs/sv115-real-device-osl1-ci.md"
  blocks: []
  supersedes: []
  superseded-by: []
  related:
    - "evidence/sv115/real-device-osl1-ci/verification.md"
    - "evidence/sv115/rcd-01-virtual-l1-oracle-case-matrix.md"
    - "evidence/sv115/rcd-01-virtual-l1-oracle-ledger.md"
  refines: []
  refined-by: []
  derives-from:
    - "docs/designs/sv115-real-device-osl1-ci.md"
  derived-by: []
  verifies:
    - "docs/specs/sv115-real-device-osl1-ci.md"
    - "docs/designs/sv115-real-device-osl1-ci.md"
  verified-by: []
  references:
    - ".github/workflows/ci.yml"
    - "mise.toml"
    - "crates/synvelis-recording/tests/real_input.rs"
  defers: []
  deferred-by: []
---

# sv#115 real-device OS-L1 compile/headless CI — test-spec

## 対象 lane

canonical lane は `mise run test-recording-real-device-headless` である。CI では既存 `ci.yml` の `verify`（ubuntu-latest/windows-latest）と `verify-macos` がこの task を実行する。新規 workflow、job、leg は追加しない。

## test matrix

| ID | 対象 | 実行/観測 | Expected | verdict |
| --- | --- | --- | --- | --- |
| OSL1-C1 | compile | canonical task 内の `cargo check -p synvelis-recording --all-targets --locked --features real-device` | exit 0。cpal/OS audio backend を含む compile が通る | exit 0 なら compile Pass |
| OSL1-G1 | headless selection | canonical task 内の `cargo test ... --test real_input -- --list --skip 'real_lane::'` | `: test$` 行が 1 件以上 | 0 件なら lane Fail |
| OSL1-G2 | guard の意味 | list 出力と `tests/real_input.rs` の構造 | count が `real_lane::` 配下の ignored hardware test を含まない | skip 無し list と混同しない |
| OSL1-T1 | headless test | canonical task 内の `cargo test -p synvelis-recording --locked --features real-device --test real_input` | exit 0。`--ignored` / `--include-ignored` 無しで非 ignored test が実行される | exit 0 なら headless test Pass |
| OSL1-W1 | CI wiring | `ci.yml` と branch run の lane evidence table | ubuntu/windows/macos の 3 leg に step があり、outcome が記録される | 未実行・skip を Pass にしない |
| OSL1-L1 | Linux system dependency | ubuntu leg の apt install log | `libasound2-dev` が既存 xkbcommon package と共に install される | 追加 package は必要最小限かを記録する |

## guard の判定根拠

`cargo test -- --list` は ignored test も列挙する。`tests/real_input.rs` では headless test が file 直下にあり、hardware test が `#[cfg(feature = "real-device")] mod real_lane` 配下で `#[ignore]` 付きである。したがって skip 無しの件数は hardware test を含む全件数になり、headless selection の証明にならない。

guard は `--skip 'real_lane::'` を付けて hardware test を list から除外し、残った `: test$` 行だけを数える。現行 source では 5 件を観測するが、5 という数を固定契約にはしない。test が増減しても 0 より大きいことを確認する。guard が失敗した場合は、headless test の削除、cfg 変更、test target 名の変更を疑う。

実行コマンドは `--ignored` と `--include-ignored` を付けない。したがって `real_lane::` の ignored test は実行されない。出力に `ignored` と表示されることは、実行済み hardware evidence を意味しない。

## verdict rule

- compile、guard、headless test のすべてが exit 0 のときだけ、canonical task を Pass とする。
- guard が 0 件なら headless selection NotRun ではなく lane Fail とする。selection を持つべき lane が空になったためである。
- hardware 不在、device permission、物理 USB/eject、実 ADC/DAC 特性はこの lane の判定対象にしない。
- Windows で `fmt-check` が `os error 206` を返した場合は InfrastructureFailure とし、product defect や fmt Pass と混同しない。
- branch CI の結果は branch SHA の証拠である。merge 後 main SHA の Daily CI 証拠とは別に記録する。
- open-stream typed invalidation と positive overflow injection は正式 Unsupported であり、この laneで再判定しない。

## 正規の検証コマンド

本 slice の canonical validation は次である。

1. `mise run lint-actions`
2. `mise run fmt-check`
3. `mise run test-recording-real-device-headless`
4. `mise run check synvelis-recording --features real-device`
5. `mise run lint-recording-real-input`
6. `mise run test synvelis-recording --features real-device`
7. `mise run test-ci-summary`
8. `mise exec -- prek run --files <changed files>`

cargo を直接実行した結果は補助証拠と明記する。`mise run test-recording-real-input` と `mise run test-recording-virtual-endpoint` は本 slice の検証コマンドに含めない。

## pstack Verification 分類

- Runtime Verification: canonical task、3OS branch CI、workflow lint、recording package の check/lint/test。
- Static/Hygiene Verification: `fmt-check`、`test-ci-summary`、prek。
- Formal Verification: 本 slice では実行しない。形式検証モデルや証明器を変更しないため NotRun/NotApplicable。
- GUI-L2/EXT-L3/physical: 本 slice 対象外。既存 evidence の境界を reconcile するだけで、新規 Pass を主張しない。
