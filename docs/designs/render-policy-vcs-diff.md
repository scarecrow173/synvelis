---
id: "DESIGN-036RnE4sKxTm8vBq2wZyHd"
type: "design"
status: "approved"
title: "render_policy VCS semantic diff 設計 — presence-aware opaque exact leaf"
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
  implements:
    - "docs/specs/render-policy-vcs-diff.md"
  implemented-by:
    - "docs/impl/ir/render-policy-vcs-diff.md"
  depends-on: []
  blocks: []
  supersedes: []
  superseded-by: []
  related:
    - "docs/discovery/render-policy-vcs-diff-gap.md"
    - "docs/designs/variant-sets-vcs-diff.md"
  refines: []
  refined-by: []
  derives-from:
    - "docs/specs/render-policy-vcs-diff.md"
    - "docs/discovery/render-policy-vcs-diff-gap.md"
  derived-by:
    - "docs/plans/render-policy-vcs-diff.md"
  verifies: []
  verified-by: []
  references: []
  defers: []
  deferred-by: []
metadata: {}
---

# render_policy VCS semantic diff 設計 — presence-aware opaque exact leaf

## Context

`docs/discovery/render-policy-vcs-diff-gap.md`（synvelis#97 で
merge）が確定した gap: `Project::render_policy`（schema v15・
persisted authored state・opaque JSON）は VCS-02 semantic diff の
compare surface に存在せず、render-policy-only 差分が
`Equal`/`Complete`・0 changes を返していた。本 design は
discovery の Required Follow-up Implementation 全てに結論を出し、
`variant-sets-vcs-diff`（synvelis#457）の doc chain を template
として分類を確定する。

## Decisions

### D1: 新 kind/domain を作らず Project singleton の opaque leaf

`render_policy` は entity model を持たない project singleton の
scalar-ish field（opaque JSON blob）である。`VariantSet` とは
構造が異なり、独立した stable ID・Added/Removed ライフサイクル・
owner 関係を持たないため、新 `ObjectKind`/`ComparisonDomain`/
adapter は設けず、既存 `ProjectMetaAdapter` の Project singleton
compare view に 1 field として追加する。presence/absence の
遷移も entity Added/Removed ではなく singleton `Modified` の
field evidence である（spec 要件どおり）。

### D2: presence-aware canonical encoding — `"absent"` / `"present:{canonical}"`

単純な `"render_policy": p.render_policy` を view に足す案は
2 つの理由で不成立:

1. `None` と `Some(Value::Null)` がともに JSON `null` になり
   presence が潰れる。
2. nested object は `json_diff` が内部 path（`render_policy.render.
   tail.beats` 等）へ再帰し、opaque な内部 key ごとの独立した
   field evidence を暗示する — 内部構造は解釈しない契約に反する。

そこで `render_policy_leaf` が値を **1 つの string leaf** に
encoding する:

- `None` → `"absent"`
- `Some(v)` → `"present:" + canonical(v)`

`canonical` は `write_canonical_json` — object key を再帰的に
sort し、array は順序保持、number は serde_json の serialized
form（`1` と `1.0` は区別）、string/bool/null は JSON 表記の
deterministic serializer。view 上は string なので `json_diff`
は leaf どうしの不一致を `render_policy` 1 field としてしか
報告できず、内部再帰は構造的に起きない。field evidence の
before/after には encoding 済み string が載り、AB/BA で同じ
endpoint は同じ encoding になる（deterministic）。

### D3: `Some(Value::Null)` と persistence boundary の正直な扱い

encoding は `None`（`"absent"`）と `Some(Value::Null)`
（`"present:null"`）を区別する — これが diff engine の保証
する presence 契約。ただし実測で確認した **persistence
boundary の性質**として、`Option<Value>` の serde 挙動により
`Some(Value::Null)` は `"render_policy":null` として serialize
され、re-parse 時に `None` へ collapse する
（`capture_project`/`resolve_saved` は必ず canonical bytes を
re-parse する）。したがって現行 schema では real snapshot
pipeline の projection に `Some(Value::Null)` は到達しえず、
end-to-end では null-present bytes と absent bytes は同一
projection（= `Equal`）に収束する。これは diff の gap ではなく
storage 表現の性質であり、`project.rs` の serde 契約の変更は
本 slice の editable scope 外。test は 2 層に分けて正直に pin
する:

- encoding-level presence 契約: round-trip を通さない manual
  projection（`vcs02_diff.rs` 確立の `snap_manual` 技法）で
  `None` vs `Some(Null)` が `Different`。
- persistence boundary: `capture_project` 経由では
  `Some(Null)` が `None` に collapse し projection-level
  comparison は `Equal` — storage 挙動の pin であって diff
  契約ではないことを test コメントに明記。

### D4: pre-v15 absence は true absence（suppression なし）

`render_policy` は `#[serde(default)]` + v14→v15 **pass-through**
migration — migration は値を mint せず、pre-v15 側の `None` は
「まだ authored されていない」true absence（variant_sets D5・
`plugin_instances` の migration-minted artifact との非対称と
同型）。suppression/`PartialProjection` は不要。pre-v15 vs
current の absence 同士は `Equal`、absence vs presence は
`Complete` のまま typed `Modified` — 実際の migration ladder
（`InMemoryStore` + `resolve_saved_head`、schema v14 envelope）
で検証する。

### D5: `DIFF_POLICY_VERSION` 4→5

render-policy-only `Equal`→`Different` は observable compare
change。v2（monitoring）・v3（plugin instance）・v4
（variants）と同じ `ComparisonKey` collision 規約で bump 必須。
`vcs02_diff.rs` の pin は literal 4→5 更新のみ（test 名
`..._at_policy_v3` は v3 導入履歴の anchor として維持）。

### D6: canonical entity view（`SemanticValueRef` digest）への包含

adapter は before/after の canonical entity view から
`SemanticValueRef` digest を計算する。同じ presence-aware
encoding を含む view 全体が digest 入力なので、
render-policy-only 差分で before/after digest は必ず異なる —
digest 衝突による silent equality は起きない（
`vcs02_render_policy_diff.rs` が `before.digest != after.digest`
を pin）。

### D7: apply surface — 変更なし・real emitted change で fail-closed 観測

`target_fingerprint`/`payload_for`/singleton field gate は拡張
しない（editable scope 外かつ非目標）。policy v5 で実際に
emit されるようになった render_policy change をそのまま
`apply_selected` に渡し、既存 gate が `ApplyError::
UnsupportedField { kind: Project, field: "render_policy" }` で
mutation 前に拒否し journal が terminal `Failed` に到達する
ことを観測する。prior slice の synthetic fixture（公開型で
change を手組みするもの）は削除し、real emitted change に
置き換える — これは VCS-APPLY-11 の正直な更新であって apply
capability の実装ではない。ledger の VCS-APPLY-11 は
`Unsupported` のまま。

### D8: merge engine/guard — 本 slice では触らない

merge engine の downstream guard `render-policy-not-in-vcs02-
projection`（PartialProjection fail-closed）は merge engine
側の保守的防御。compare coverage が閉じた今、guard が発火する
条件は変わるが、guard の整理は merge engine の責務であり
editable scope 外。非目標として docs/PR に明記する。

## File map

- `crates/synvelis-project/src/diff/adapters.rs` —
  `write_canonical_json`・`render_policy_leaf`・Project singleton
  view への leaf 追加
- `crates/synvelis-project/src/diff/types.rs` —
  `DIFF_POLICY_VERSION` = 5
- `crates/synvelis-project/tests/vcs02_render_policy_diff.rs` —
  新規 6 test（AB/BA deterministic・presence/null encoding・
  opaque exact leaf・pre-v15 migration ladder・domain exclusion・
  persistence boundary pin）
- `crates/synvelis-project/tests/vcs06_render_policy_matrix.rs` —
  gap pin を typed-change pin へ flip・apply test を real
  emitted change へ更新
- `crates/synvelis-project/tests/vcs02_diff.rs` — policy pin
  literal のみ
- `evidence/reports/vcs-06-fixture-matrix-ledger.md` —
  VCS-DIFF-12 flip・VCS-APPLY-11 更新・env 更新
- `evidence/sv97/render-policy-vcs-diff-verification.{md,jsonl}` —
  本 slice の verification evidence

## Risks / rollback

- 既存 kind・domain・field class・adapter 挙動は不変（Project
  singleton view への 1 field 追加のみ）。rollback は本 slice の
  revert で完結。
- `render_policy` を含まない project 対では leaf は両側
  `"absent"` で一致し、既存の equality 判定に影響しない —
  full package test で非回帰を確認済み。
- canonical encoding は serde_json の number 表記に依存する
  （`1` vs `1.0` の区別は serialized form 由来）。表記仕様が
  変われば encoding bytes も変わるが、比較は常に同一バージョン
  内で行われるため跨version 混在の問題はない。
