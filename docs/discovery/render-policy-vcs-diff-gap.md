---
id: "DISC-RenderPolicyVcsDiffGap"
type: "discovery"
status: "resolved"
lifecycle: "current"
title: "render_policy VCS semantic diff gap — schema v15 persisted opaque JSON invisible to compare_snapshots"
created: "2026-12-03"
updated: "2026-12-03"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/97"
    - "https://github.com/scarecrow173/synvelis/issues/518"
---

# render_policy VCS semantic diff gap — schema v15 persisted opaque JSON invisible to compare_snapshots

## Summary

`Project::render_policy` は schema v15 で永続化された authored state だが、現行の VCS-02 semantic diff policy v4 はこの値を compare surface に含めない。render policy だけが異なる canonical snapshot pair では、`SnapshotIdentity.digest` が異なるにもかかわらず、`compare_snapshots` は typed change も unresolved issue も出さずに `Equal`/`Complete` を返す。この観測は正しい semantic equality ではなく、coverage gap である。

本 discovery の結論は二つに分かれる。restore-as-copy は opaque JSON を verbatim に保持し、apply は `render_policy` field evidence を持つ Project singleton change を `ApplyError::UnsupportedField` で拒否する。一方で diff は render policy を観測できないため、VCS-02 implementation owner による compare surface 拡張と policy version bump が必要である。

## Exploration Goal

schema v15 の `render_policy` について、VCS-06 fixture matrix へ追加する前に次の三点を現行実装のまま確定する。

- persisted snapshot digest が変わる差分を semantic diff がどう報告するか。
- `restore_as_copy` が opaque JSON を fork copy へ保持するか。
- apply surface が render-policy change を受けた場合に silent mutation せず fail-closed か。

## Observed Behavior

### VCS-DIFF-12 — compare surface gap

`render_policy_alpha` と `render_policy_beta` はどちらも `Some<serde_json::Value>` で、nested object、array、number、string、boolean を含む。before/after projection から `render_policy` を除いた project が一致することを fixture で確認したうえで比較すると、snapshot digest は異なるが、policy v4 の `compare_snapshots` は AB/BA の両方向で次を返す。

- `changes = 0`
- `unresolved = 0`
- `overall = Equal`
- `completeness = Complete`

AA comparison は同じ bytes に対する既存 fast path であり、同じく `Equal` を返す。AB/BA の観測は AA とは意味が異なる。AB/BA は内容差があるのに compare surface が値を見ない coverage gap であり、AA は同一内容のため等しい。

### VCS-RESTORE-11 — verbatim copy

`restore_as_copy` は `HEAD` 読み戻しから得た snapshot envelope で `render_policy` を JSON 等価に保持し、project 本体も `project_id` 以外 source snapshot projection と一致する。実測では `RestoreOutcome::Published`、source project/revision/history/saved state 不変、receipt の source/Git invariants true を確認した。この行は実測どおり Pass とする。

### VCS-APPLY-11 — fail-closed rejection

現行 diff は render-policy change を emit しない。そこで fixture は公開型だけで Project singleton の `render_policy` field evidence を持つ synthetic change を構成し、apply surface へ入力した。観測では `ApplyError::UnsupportedField { kind: Project, field: "render_policy" }` で拒否され、live project、live revision、undo history は変わらず、journal は terminal `Failed` になる。

この結果は render-policy apply capability が実装されたことを意味しない。観測できたのは、Project singleton field gate が `name` 以外を拒否する現行境界だけである。capability verdict は `Unsupported` とする。

## Cause Boundary

原因境界は `ProjectMetaAdapter` の projection である。現行 adapter は project singleton を `name`、`ppqn`、`tempo_map` の JSON view に写像し、`render_policy` を含めない。`compare_snapshots` は snapshot digest が異なる場合に curated domain adapter を実行するが、どの adapter も `render_policy` を読まないため、差分は change にも unresolved issue にもならない。

snapshot digest は serialized `SnapshotEnvelope` 全体の SHA-256 である。したがって `render_policy` の差分は digest を変える。`before.identity.digest != after.identity.digest` なので AA fast path ではなく adapter が実行されても、投影が値を持たないまま `Equal` へ到達する。

apply 側にも対応する投影境界がある。`target_fingerprint` と apply entity extraction の Project singleton view は `name`、`ppqn`、`tempo_map` だけを持ち、`render_policy` を含めない。ただし plan の singleton field gate が `name` 以外を先に拒否するため、synthetic evidence は mutation 前に fail-closed となる。

## Downstream Compensation

`merge/engine.rs` はこの gap を downstream で補っている。Project domain が merge scope に含まれる場合、base と ours/theirs の `render_policy` を直接比較し、差分があれば `render-policy-not-in-vcs02-projection` の `PartialProjection` として `UnsupportedProjection` に fail-closed する。

この guard は merge を silent success から守るが、VCS-02 diff 本体の coverage を修復するものではない。diff の `Equal`/`Complete` を merge が後から補う構造なので、正規の修復場所は compare projection を所有する VCS-02 implementation である。

## Required Follow-up Implementation

後続の VCS-02 implementation owner は、`render_policy` を opaque exact comparison として compare surface に追加する設計を行う必要がある。少なくとも次の決定が要る。

- Project adapter の view に `render_policy` を含めるか、独立した adapter/object kind に分けるか。
- opaque JSON の equality 判定を serde JSON 等価とするか canonical byte equality とするか。
- `render_policy` の presence/absence を `Added`/`Removed` 相当として扱うか、Project singleton `Modified` の field evidence に限定するか。
- observable change になるため `DIFF_POLICY_VERSION` を bump する。
- apply entity extraction/fingerprint が Project singleton を whole entity として扱う範囲を再設計し、`render_policy` transplant capability と fail-closed 境界を分ける。
- merge guard は diff coverage 実装後も必要かを判断し、重複補正を残すか authoritative comparison へ寄せるか。

これらは本 slice の編集範囲外である。本 slice は test/evidence-only で、`crates/synvelis-project/src/` を変更しない。

## Evidence Pointers

- fixture: `crates/synvelis-project/tests/vcs06_render_policy_matrix.rs`
- ledger: `evidence/reports/vcs-06-fixture-matrix-ledger.md`
- verification evidence: `evidence/sv97/vcs-06-render-policy-matrix-verification.md`
- machine-readable rows: `evidence/sv97/vcs-06-render-policy-matrix-verification.jsonl`

## Resolution

調査対象の現行挙動は fixture で固定できた。diff row は `Blocked`、restore row は `Pass`、apply row は `Unsupported` と記録する。Issue #97 をこの slice で close せず、render-policy compare/apply implementation は後続 owner に残す。
