---
id: "SPEC-036RnDrPvLcy9mKx0wQeUa"
type: "spec"
status: "approved"
title: "render_policy VCS semantic diff compare coverage (synvelis#97)"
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
    - "docs/discovery/render-policy-vcs-diff-gap.md"
    - "docs/specs/vcs-02-semantic-diff-changeset.md"
    - "docs/specs/variant-sets-vcs-diff.md"
  refines: []
  refined-by: []
  derives-from:
    - "docs/discovery/render-policy-vcs-diff-gap.md"
  derived-by:
    - "docs/designs/render-policy-vcs-diff.md"
  verifies: []
  verified-by:
    - "docs/test-specs/render-policy-vcs-diff.md"
  references: []
  defers: []
  deferred-by: []
metadata: {}
---

# render_policy VCS semantic diff compare coverage (synvelis#97)

## Context

synvelis#97（VCS-06 fixture matrix）の実測で、schema v15 の
`Project::render_policy`（synvelis#518 declared render
preference・opaque JSON）は VCS-02 semantic diff のどの adapter
projection にも存在せず、render-policy-only 差分の snapshot 対が
`identity.digest` が異なるのに `changes = 0`・`Equal`/`Complete`
を返すことが確定した（`docs/discovery/render-policy-vcs-diff-gap.md`、
ledger `VCS-DIFF-12` = Blocked）。本 spec はその compare-surface
gap を閉じる分類契約を定義する。variant_sets（synvelis#457）と
異なり entity model を持たない singleton field なので、新しい
`ObjectKind`/`ComparisonDomain` は作らず Project singleton の
compare surface を拡張する。

## Requirements

- `ProjectMetaAdapter` の Project singleton compare view に
  persisted `render_policy` を opaque exact field として追加する。
  新しい `ObjectKind`/`ComparisonDomain`/adapter は作らず
  Project domain/object に留める。
- render policy の意味や key を解釈しない。presence を独立に比較
  し、`Some` 同士は stored `serde_json::Value` の deterministic
  serialized bytes で exact comparison する。`None`（field
  absent）と `Some(Value::Null)` は encoding 上区別する
  （presence-aware encoding）。
- presence/absence も Project singleton `Modified` の field
  evidence として扱い、Added/Removed entity にしない。opaque な
  内部 key ごとの独立 mergeability を示唆しないよう、field
  evidence は原則 `render_policy` 1 leaf とし、nested object の
  内部 path へ再帰しない。
- canonical encoding は deterministic でなければならない:
  object key は再帰的に sort し、同一 `Value` は常に同一 bytes、
  異なる `Value`（`1` と `1.0` を含む）は異なる bytes へ写る。
- `SemanticValueRef` に使う canonical entity view にも同じ
  presence-aware encoding を含め、render-policy-only 差分で
  before/after digest が同一にならないようにする。
- pre-v15 snapshot の `None` は migration artifact ではなく true
  absence として扱う。v14→v15 migration は pass-through であり、
  suppression/`PartialProjection` は不要（variant_sets の D5 と
  同型）。
- `DIFF_POLICY_VERSION` を 4→5 に bump する（render-policy-only
  `Equal`→`Different` は observable compare change で
  `ComparisonKey` collision 規約上必須）。`vcs02_diff.rs` の
  current-version assertion を更新する。
- apply surface は変更しない。実際に emit されるようになった
  render_policy change に対し、既存の singleton field gate が
  `ApplyError::UnsupportedField` で fail-closed することを
  real emitted change で観測する（synthetic fixture ではない）。
  `target_fingerprint`/`payload_for`/singleton gate の拡張は
  行わない。
- merge engine/guard（`render-policy-not-in-vcs02-projection`）は
  本 slice では変更しない。

## Acceptance Criteria

- render-policy-only 差分が deterministic な typed change
  （Project singleton `Modified`・`render_policy` 1 leaf）として
  AB/BA 両方向で観測され、`Equal`/`Complete` に落ちない。
- presence/absence/null/internal opaque exact の合同・非合同が
  read-only oracle で区別される（encoding-level presence 契約と
  persistence boundary の正直な pin を含む）。
- pre-v15 absence vs current absence が `Equal`（schema 差だけで
  fabricate しない）、pre-v15 absence vs current presence が
  typed change かつ `Complete`（`PartialProjection` なし）で
  ある。
- `ComparisonSpec.domains` から Project を外すと
  render-policy-only 差分が `Equal` になる（domain filter 契約）。
- `DIFF_POLICY_VERSION` bump と既存 current-version test の整合
  が取れる。
- real emitted change に対する apply が
  `ApplyError::UnsupportedField` で fail-closed し project 不変。
- VCS-06 matrix/ledger/evidence が実測どおり更新される。
