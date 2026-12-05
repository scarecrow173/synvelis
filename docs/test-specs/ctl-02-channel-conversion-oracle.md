---
id: "TSPEC-Uk1pkiQgJfGGWNIGHtvq6q"
type: "test-spec"
status: "approved"
title: "CTL-02 channel conversion oracle 検証仕様"
created: "2026-12-05"
updated: "2026-12-05"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/122"
  changes:
    added: []
    modified: []
    deleted: []
    renamed: []
    moved: []
    generated: []
  implements: []
  implemented-by: []
  depends-on:
    - "docs/specs/ctl-02-channel-conversion-oracle.md"
    - "docs/designs/ctl-02-channel-conversion-oracle.md"
  blocks: []
  supersedes: []
  superseded-by: []
  related:
    - "docs/test-specs/sf-02-e2e-routing-transaction.md"
  refines: []
  refined-by: []
  derives-from:
    - "docs/specs/ctl-02-channel-conversion-oracle.md"
    - "docs/designs/ctl-02-channel-conversion-oracle.md"
  derived-by: []
  verifies:
    - "docs/specs/ctl-02-channel-conversion-oracle.md"
  verified-by: []
  references: []
  defers: []
  deferred-by: []
---

# CTL-02 channel conversion oracle 検証仕様

`crates/synvelis-project/tests/ctl02_channel_conversion_oracle.rs` が担保する契約。すべて headless project/player 層の OS-L1 検証であり、実 GUI、実 plugin ABI、AudioLens、Realtime/Offline、2Window の最終受入は対象外。canonical 実行入口は mise task とする。

## Feature: central persisted oracle

- Rule(CTL02C-R1-r1): mismatch + no map を持つ crafted project は `Project::validate_references` を `Error::Validation` で失敗する。
- Rule(CTL02C-R1-r2): empty map、map length != destination channels、entry >= source channels をそれぞれ独立に reject する。
- Rule(CTL02C-R1-r3): same-layout swap `[1, 0]` と mono→stereo fold `[0, 0]` は shape 上 accept する。duplicate entry は禁止しない。
- Rule(CTL02C-R1-r4): validation message は source/destination channel count と、length/index 違反では問題の length または entry index/value を含む。
- Rule(CTL02C-R1-r5): disabled connection も同じ shape invariant で reject し、不正状態の退避場所にしない。

## Feature: routing transaction matrix

- Rule(CTL02C-R2-r1): mismatch + no map は `RoutingEditError::RequiresUserDecision`。
- Rule(CTL02C-R2-r2): map あり未承認は `RoutingEditError::RequiresUserDecision`。
- Rule(CTL02C-R2-r3): malformed map は `RoutingEditError::UnsupportedChannelMap`。
- Rule(CTL02C-R2-r4): approved valid map は commit/persist される。
- Rule(CTL02C-R2-r5): rejection 前後で project exact bytes、revision、undo/redo history shape が変わらない。
- Rule(CTL02C-R2-r6): 31/32/33 channel 周辺で upper-valid index (`source_channels - 1`) を持つ approved map は transaction で accept される。33ch → 34ch の `vec![32; 34]` を含む。
- Rule(CTL02C-R2-r7): source index が `u16::MAX` を超える shape-valid map は、destination length を小さく保てる fixture で transaction/direct/save/load に同じ accept verdict を持つ。
- Rule(CTL02C-R2-r8): wide mismatch + no map は `RequiresUserDecision`、wide malformed map は `UnsupportedChannelMap` のままで、direct/central/save-load と reject verdict が一致する。
- Rule(CTL02C-R2-r9): 0ch 同士の map なし接続は shape 上 accept、0ch を含む conversion は reject である。generic projection の placeholder format がこの verdict を決めないことを pin する。

## Feature: direct AddConnection

- Rule(CTL02C-R3-r1): mismatch + no map、empty map、wrong length、out-of-range source index を `Error::Validation` で reject する。
- Rule(CTL02C-R3-r2): rejection は project exact bytes、revision、undo/redo history shapeを変えない。

## Feature: direct SetConnectionChannelMap

- Rule(CTL02C-R4-r1): 上記 malformed cases と、既存 connection を mismatch + no map へ変更する case を `Error::Validation` で reject する。
- Rule(CTL02C-R4-r2): rejection は project exact bytes、revision、undo/redo history shapeを変えない。

## Feature: save/load and migration

- Rule(CTL02C-R5-r1): approved valid map は save/load round-trip し、project serde 表現と map entries が一致する。
- Rule(CTL02C-R5-r2): malformed current snapshot を load が reject し、silent repair しない。load 失敗時に以前の controller live state が残る。
- Rule(CTL02C-R5-r3): migration 経路で conversion map を新規生成しない。少なくとも v5 real fixture の既存 default route は `None` のままである。

## Feature: atomicity

- Rule(CTL02C-R6-r1): 成功 op → 失敗 op → undo/redo の順で、失敗 op が undo stackへ何も積んでいないことを behavioral に示す。

## Feature: cross-gate non-regression

- Rule(CTL02C-R7-r1): sf_02 consent matrixは非回帰。
- Rule(CTL02C-R7-r2): ctl_02 persistence testsは非回帰。
- Rule(CTL02C-R7-r3): player sf_xr_01 cross-gateは非回帰。same-layout explicit swap を malformed にしない。
- Rule(CTL02C-R7-r4): synvelis-project package-wide testsは非回帰。

## Canonical Lanes

Windows OS-L1 で次を実行する。

```sh
mise run fmt-check
mise run check synvelis-project
mise run lint synvelis-project
mise run test synvelis-project --test ctl02_channel_conversion_oracle
mise run test synvelis-project --test sf_02
mise run test synvelis-project --test ctl_02
mise run test synvelis-project
mise run test synvelis-player --test sf_xr_01
mise run test-rt
mise run check-headless-deps
```

## Verdict Criteria

- Pass: canonical lane が exit 0 で、要求した観測（typed class、exact bytes、revision、undo/redo、round-trip map）を test が assert した。
- Fail: product/test defect により exit 非0または assertion failure。
- InfrastructureFailure: lane 起動前または workspace 全体の環境依存で収集不能。変更範囲の pass に計上しない。scoped補助証拠は canonical と区別する。
- NotRun/Unsupported: 実行しない理由と後続 gateを明記する。

## pstack Verification

Runtime Verification は上記 executable oracle lanes。Formal Verificationは本 slice で新規 proof artifact/formal model を追加しないため NotRunまたはNotApplicable とし、canonical tests を formal proof と呼ばない。Able to Fail の確認として、shape helper または wide-channel acceptance を壊す代表的 mutant が targeted oracle test で検出されることを記録する。
