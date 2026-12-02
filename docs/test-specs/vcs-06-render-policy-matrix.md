---
id: "TSPEC-Vcs06RenderPolicyMatrix01"
type: "test-spec"
status: "approved"
title: "VCS-06 render_policy matrix tests"
created: "2026-12-03"
updated: "2026-12-03"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/97"
  derives-from:
    - "docs/specs/vcs-06-render-policy-matrix.md"
    - "docs/designs/vcs-06-render-policy-matrix.md"
  verifies:
    - "docs/specs/vcs-06-render-policy-matrix.md"
    - "docs/designs/vcs-06-render-policy-matrix.md"
---

# VCS-06 render_policy matrix tests

## Purpose

schema v15 `Project::render_policy` について、VCS-06 ledger の Case ID 付き実測行を headless fixture で固定する。本 spec は capability 実装の合格条件ではない。diff の zero-change `Equal` は coverage gap、apply の rejection は capability 未実装の fail-closed 境界、restore の verbatim 保持だけを現行挙動として記録する。

## Feature

`compare_snapshots`、`restore_as_copy`、`apply_selected` の公開 surface を通し、canonical snapshot envelope に persisted される opaque JSON が VCS compare/restore/apply の各地点でどう扱われるかを観測する。

## Rules

- **Rule VCS-DIFF-12 compare-surface gap**: render policy だけが異なる canonical snapshot pair で、before/after digest が異なり、render_policy を除いた project が一致することを確認する。AB/BA の両方向で policy v4 の現行観測が `Equal`/`Complete`・0 changes・0 unresolved であることを pin する。この観測を正しい semantic equality とみなさない。
- **Rule VCS-DIFF-12 AA fast path**: 同一 bytes の snapshot pair が `Equal` であることを別 test で確認する。AA は gap の観測ではなく、既存 fast path の sanity check である。
- **Rule VCS-RESTORE-11 verbatim restore**: `restore_as_copy` が `Published` を返した場合、HEAD → snapshot → envelope readback で `render_policy` が JSON 等価に保持され、project は `project_id` の再採番を除いて source projectionと一致する。source project/revision/history/saved state と receipt の source/Git invariants が変わらないことを確認する。
- **Rule VCS-APPLY-11 fail-closed rejection**: real diff が render-policy change を emit しないことを確認したうえで、公開型で構成した Project singleton `render_policy` field evidence が `ApplyError::UnsupportedField` で拒否されることを確認する。live project、live revision、undo history は不変で、journal は terminal `Failed` になる。
- **Rule read-only oracle**: compare/restore/apply rejection の観測で source snapshot、source project、controller、store、Saved HEAD、undo、RT 状態を変更しない。real GUI/plugin/render/provider/consumer lane は観測せず NotRun とする。

## Examples

- `render_policy_only_difference_is_compare_surface_gap`
- `render_policy_aa_equal_is_fast_path_not_gap`
- `restore_as_copy_preserves_render_policy_verbatim`
- `render_policy_field_evidence_is_fail_closed_unsupported`

## Guarantees

- digest 差のある render-policy-only diff が `Equal`/`Complete` と観測された事実を、coverage gap として追跡できる。
- 将来 VCS-02 implementation が入った場合、現行 pin を typed change expectation へ flip すべき箇所が test 名と ledger で分かる。
- restore-as-copy の verbatim 保持が envelope readback で確認できる。
- apply が silent mutation せず、Project singleton field gate で fail-closed することが分かる。

## Non-goals

- typed render-policy diff、render-policy apply transplant、3-way merge resolution、UI 表示。
- render policy の schema/validation/default/semantic interpretation。
- real render/plugin/RT/GUI/provider/consumer lane。
- `crates/synvelis-project/src/` の implementation 変更。

## Risk

headless test が green でも diff/apply capability は未実装である。ledger verdict を diff=`Blocked`、apply=`Unsupported` に固定し、restore verdict だけを実測に従って判定する。synthetic apply change は現行 diff output ではないため、test module doc で product capability と区別する。
