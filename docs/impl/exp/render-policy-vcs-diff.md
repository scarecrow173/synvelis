---
id: "EXP-RenderPolicyVcsDiff01"
type: "impl"
status: "approved"
title: "render_policy VCS semantic diff compare coverage experiment record"
created: "2026-12-03"
updated: "2026-12-03"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/97"
    - "docs/designs/render-policy-vcs-diff.md"
---

# render_policy VCS semantic diff compare coverage experiment record

## 観測した判断

- leaf 追加後、旧 gap pin（`render_policy_only_difference_is_compare_surface_gap`）は実測で失敗した: render-policy-only 差分は policy v5 で `Different`/`Complete`・`Modified`×1・`render_policy` 1 leaf となった。AB/BA 両方向・反復比較は bit-identical で、encoding 済み endpoint は交叉で一致した。
- `Some(Value::Null)` を最初 `capture_project` 経由の fixture で `None` と区別できると仮定して test を書いたが、実測 `Equal` だった。原因を serde の挙動まで追跡し、`Option<Value>` は `"render_policy":null` に serialize され re-parse で `None` へ collapse することを最小 repro（独立 crate）で確認した。`capture_project`/`resolve_saved` は必ず canonical bytes を re-parse するため、real pipeline の projection に `Some(Value::Null)` は到達しえない。
- この発見を踏まえ、presence 契約を 2 層に分離した: encoding-level（round-trip なしの manual projection で `None` vs `Some(Null)` は `Different` — diff engine の保証）と persistence boundary（real pipeline では collapse して `Equal` — storage 挙動の pin であり diff 契約ではない）。`project.rs` の serde 契約変更は editable scope 外なので、修正ではなく正直な記録を選択した。
- pre-v15 の absence は、schema v14 envelope を `InMemoryStore` + `resolve_saved_head` の実 migration ladder に通して検証した。absence 同士は `Equal`、absence vs presence は typed change かつ `Complete` で、`PartialProjection` は発火しない（pass-through migration の true absence — 設計 D4 どおり）。
- real emitted change を `apply_selected` に渡すと、既存 singleton field gate が mutation 前に `ApplyError::UnsupportedField { kind: Project, field: "render_policy" }` で拒否し、journal は terminal `Failed`、live project/revision/history は不変だった。prior slice のように公開型で synthetic change を手組みする必要はもはやない。

## 失敗・修正

- 初版の presence test（`capture_project` 経由・revision だけ変えた pair）で `None` vs `Some(Null)` が `Equal` になり失敗。digest fast path ではなく serde round-trip collapse が原因と特定し、manual projection 方式（`vcs02_diff.rs` の `snap_manual` 技法）に切り替えて encoding-level 契約を直接検証する構成に修正した。
- `Some(Null)` collapse を「diff が区別できない bug」と誤認しかけたが、persisted bytes（field present-as-null vs absent）は実際には異なり digest fast path を通過しないこと、projection semantic equality は storage が同一視する内容に対しては `Equal` が正しいことを確認し、diff gap ではなく storage 表現の性質と結論づけた。

## 残件

render-policy apply capability、merge guard（`render-policy-not-in-vcs02-projection`）の整理、persistence 層の `Some(Value::Null)` 表現変更（schema/storage 仕様の問題）、VCS-W04 contract test、real GUI/plugin/render/provider/consumer lane、OS matrix、MSRV、`*-full` は本 slice では未実施/未実装。最終検証表は `evidence/sv97/render-policy-vcs-diff-verification.md` を参照する。docs index は統合時に整備する。
