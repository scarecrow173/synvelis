---
id: "IMPL-036RnJ5yQrPw8nSg6tAdLq"
type: "impl"
status: "completed"
title: "render_policy VCS semantic diff compare coverage implementation record"
created: "2026-12-03"
updated: "2026-12-03"
owners: []
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/97"
  changes:
    added:
      - type: "file"
        path: "crates/synvelis-project/tests/vcs02_render_policy_diff.rs"
      - type: "file"
        path: "docs/specs/render-policy-vcs-diff.md"
      - type: "file"
        path: "docs/designs/render-policy-vcs-diff.md"
      - type: "file"
        path: "docs/plans/render-policy-vcs-diff.md"
      - type: "file"
        path: "docs/test-specs/render-policy-vcs-diff.md"
      - type: "file"
        path: "docs/tasks/render-policy-vcs-diff.md"
      - type: "file"
        path: "docs/impl/ir/render-policy-vcs-diff.md"
      - type: "file"
        path: "docs/impl/exp/render-policy-vcs-diff.md"
      - type: "file"
        path: "evidence/sv97/render-policy-vcs-diff-verification.md"
      - type: "file"
        path: "evidence/sv97/render-policy-vcs-diff-verification.jsonl"
    modified:
      - type: "file"
        path: "crates/synvelis-project/src/diff/adapters.rs"
      - type: "file"
        path: "crates/synvelis-project/src/diff/types.rs"
      - type: "file"
        path: "crates/synvelis-project/tests/vcs02_diff.rs"
      - type: "file"
        path: "crates/synvelis-project/tests/vcs06_render_policy_matrix.rs"
      - type: "file"
        path: "evidence/reports/vcs-06-fixture-matrix-ledger.md"
    deleted: []
    renamed: []
    moved: []
    generated: []
  implements:
    - "docs/plans/render-policy-vcs-diff.md"
  implemented-by: []
  depends-on:
    - "docs/designs/render-policy-vcs-diff.md"
  blocks: []
  supersedes: []
  superseded-by: []
  related:
    - "docs/test-specs/render-policy-vcs-diff.md"
  refines: []
  refined-by: []
  derives-from: []
  derived-by: []
  verifies: []
  verified-by: []
  references:
    - "evidence/sv97/render-policy-vcs-diff-verification.md"
    - "evidence/sv97/render-policy-vcs-diff-verification.jsonl"
  defers: []
  deferred-by: []
---

# render_policy VCS semantic diff compare coverage implementation record

## 実装

### `crates/synvelis-project/src/diff/adapters.rs`

- `write_canonical_json(value, out)`: opaque JSON の deterministic
  canonical serializer。object key は再帰的に sort、array は順序
  保持、number は serde_json の serialized form、string/bool/null
  は JSON 表記。
- `render_policy_leaf(policy)`: presence-aware encoding。
  `None` → `"absent"`、`Some(v)` → `"present:" + canonical(v)` の
  string leaf。`None` と `Some(Value::Null)`（`"present:null"`）
  を区別し、string leaf なので `json_diff` が nested object の
  内部 path へ再帰しない。
- `ProjectMetaAdapter` の Project singleton compare view に
  `"render_policy": render_policy_leaf(p.render_policy.as_ref())`
  を追加。view は `SemanticValueRef` digest の入力でもあるため、
  render-policy-only 差分で before/after digest は必ず異なる。

### `crates/synvelis-project/src/diff/types.rs`

- `DIFF_POLICY_VERSION` を 4→5 へ bump（doc comment に
  synvelis#97 render_policy compare coverage を明記）。

### `crates/synvelis-project/tests/vcs02_render_policy_diff.rs`（新規）

6 test:

- `render_policy_only_difference_is_deterministic_typed_change_ab_ba`
  — render-policy-only 差分が AB/BA・反復で deterministic typed
  `Modified`×1・`render_policy` 1 leaf・`Different`/`Complete`、
  before/after `SemanticValueRef` digest が異なる。
- `render_policy_absence_null_and_congruence_are_distinguished`
  — manual projection（round-trip なし）で `None` vs
  `Some(Null)` が `Different`、None/None・Null/Null が `Equal`
  の encoding-level presence 契約。
- `render_policy_some_null_collapses_at_persistence_boundary`
  — real capture pipeline では `Some(Null)` が `None` へ
  collapse し projection-level comparison が `Equal` になる
  storage 挙動の正直な pin（diff 契約ではない）。
- `render_policy_nested_value_is_one_opaque_exact_leaf` —
  nested scalar 差異・`1` vs `1.0` が `Different` で 1 leaf のみ。
- `pre_v15_absence_is_true_absence_not_migration_projection` —
  schema v14 envelope を `InMemoryStore` + `resolve_saved_head`
  の実 migration ladder で resolve し、absence 同士は `Equal`、
  absence vs presence は typed change かつ `Complete`。
- `render_policy_respects_project_domain_exclusion` — Project
  domain を外すと `Equal`（domain filter 契約）。

### `crates/synvelis-project/tests/vcs06_render_policy_matrix.rs`

- `render_policy_only_difference_is_compare_surface_gap` →
  `render_policy_only_difference_is_typed_change` へ flip
  （`DIFF_POLICY_VERSION` 5 pin・AB/BA typed change・deterministic
  repeated・read-only oracle）。
- `render_policy_aa_equal_is_fast_path_not_gap` →
  `render_policy_aa_equal_is_fast_path`（fast path pin 維持）。
- `render_policy_field_evidence_is_fail_closed_unsupported` —
  synthetic fixture（`synthetic_render_policy_changeset` 等の公開型
  手組み helper）を削除し、real emitted change をそのまま
  `apply_selected` へ渡して `ApplyError::UnsupportedField`・
  project 不変・journal terminal `Failed` を観測。
- `restore_as_copy_preserves_render_policy_verbatim` は untouched。

### `crates/synvelis-project/tests/vcs02_diff.rs`

- `plugin_instance_only_difference_is_different_at_policy_v3` 内の
  current-version literal を 4→5（test 名は v3 導入履歴の anchor
  として維持 — variant-sets D8 と同じ規約）。

## 検証

`evidence/sv97/render-policy-vcs-diff-verification.md`（正本）と
`.jsonl`（lane record）を参照。
