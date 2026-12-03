---
id: "TSPEC-036RnF7uQzLp3xVc9sWbNk"
type: "test-spec"
status: "approved"
title: "render_policy VCS semantic diff fixture matrix"
created: "2026-12-03"
updated: "2026-12-03"
owners: []
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/97"
  changes:
    added: []
    modified: []
    deleted: []
    renamed: []
    moved: []
    generated: []
  implements: []
  implemented-by: []
  depends-on: []
  blocks: []
  supersedes: []
  superseded-by: []
  related:
    - "docs/specs/render-policy-vcs-diff.md"
  refines: []
  refined-by: []
  derives-from:
    - "docs/designs/render-policy-vcs-diff.md"
  derived-by: []
  verifies:
    - "docs/designs/render-policy-vcs-diff.md"
    - "docs/specs/render-policy-vcs-diff.md"
  verified-by: []
  references: []
  defers: []
  deferred-by: []
metadata: {}
---

# render_policy VCS semantic diff fixture matrix

## Purpose

synvelis#97 が `Blocked` として正直 pin した render_policy
compare-surface gap（`docs/discovery/render-policy-vcs-diff-gap.md`、
ledger `VCS-DIFF-12`）が閉じたことを、headless fixture で恒久的に
保証する。実装を退行させる変更（leaf 除去・encoding の presence
喪失・nested 再帰の復活・policy 戻し）は本 spec の失敗として
検出する。

## Feature

`compare_snapshots` は `Project::render_policy` を Project
singleton の presence-aware opaque exact leaf として Project
domain で比較し、presence・exact value・pre-v15 absence・
domain filter・apply 境界を既存 VCS-02 契約どおりに報告する。

## Rules

- render-policy-only 差分は `Different`/`Complete`・0 unresolved・
  `Modified`×1（`ObjectKind::Project`）で、field evidence は
  `render_policy` 1 leaf のみ。nested object の内部 path への
  再帰はない。
- AB/BA 両方向で typed change は deterministic（repeated
  comparison は bit-identical、両方向で encoding 済み endpoint
  が一致）。`SemanticValueRef` の before/after digest は異なる。
- encoding-level presence 契約: `None`（absent）と
  `Some(Value::Null)` は区別される。合同な presence 状態
  （None/None・Null/Null・同一値同士）は `Equal`。
- opaque exact: nested scalar 1 箇所の差異・`1` vs `1.0` の
  差異は `Different`、同一値は `Equal`。
- persistence boundary: real capture/resolve pipeline では
  `Some(Value::Null)` が `None` に collapse する（storage 挙動
  の pin であり diff 契約ではない）。
- pre-v15 absence vs current absence は `Equal`（schema 差で
  fabricate しない）。pre-v15 absence vs current presence は
  typed change かつ `Complete`（`PartialProjection` なし）。
- `ComparisonSpec.domains` から Project を外すと
  render-policy-only 差分は `Equal`（domain filter 契約）。
- apply surface は real emitted change を
  `ApplyError::UnsupportedField` で fail-closed し project 不変。
- AA（identical bytes）は fast path で `Equal`。
- 比較は read-only oracle — controller の live project・
  revision・history を変更しない。

## Examples

- Given `render_policy` alpha の project、When beta に差し替えた
  snapshot と比較、Then `Different`・`Modified`×1・
  `render_policy` 1 leaf・`Complete`・0 unresolved。
- Given 同じペア、When AB/BA 両方向と反復比較、Then
  bit-identical・encoding endpoint が交叉一致。
- Given manual projection の `None` と `Some(Null)`、When
  比較、Then `Different`。Given `None`/`None`・`Null`/`Null`、
  Then `Equal`。
- Given nested `tail.beats` だけが 2.5→3.0、Then `Different`
  で field は `render_policy` 1 leaf のみ（内部 path なし）。
- Given `{"value":1}` vs `{"value":1.0}`、Then `Different`。
- Given schema v14 envelope を migration ladder で resolve した
  snapshot、When current absence/presence と比較、Then absence
  同士は `Equal`・presence とは typed change で `Complete`。
- Given real emitted change を含む ChangeSet、When
  `apply_selected` を実行、Then `ApplyError::UnsupportedField`・
  live project/revision/history 不変・journal は terminal `Failed`。

## Guarantees

- silent `Equal`/`Complete`（0 changes）への回帰がない。
- presence encoding が潰れない（`None` と `Some(Null)` の
  encoding-level 区別）。
- opaque leaf が内部 key へ分解されない。
- 既存 kind の `ChangeKind`/field class/discriminant は不変。
- `vcs06_render_policy_matrix.rs` の restore-as-copy verbatim
  pin は変更されない。

## Non-goals

- render-policy change の apply transplant（別 Issue）。
- `target_fingerprint`/`payload_for`/singleton gate の拡張。
- merge engine/guard（`render-policy-not-in-vcs02-projection`）
  の整理。
- persistence 層の `Some(Value::Null)` 表現変更（`project.rs`
  serde 契約 — 本 slice scope 外）。
- render policy の意味解釈・key 単位の diff/merge。
- real GUI/plugin/render/provider/consumer lane。

## Risk

保証を落とすと synvelis#97 が記録した「render-policy 差分の
silent `Equal`/drop」が再発し、VCS 履歴・apply の前提である
「差分の完全性」が静かに壊れる。`VCS-DIFF-12` が再び
`Blocked`/誤 `Pass` に戻る。
