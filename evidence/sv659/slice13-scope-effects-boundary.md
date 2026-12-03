# slice 13 Exact scope/effects bounded proof の境界

## 対象

- GP-P08: 単一 target、Known/Unresolved、Exact 所属有無、8 stage、関連 resource なし。
- GP-P10: unsupported effect、Exact scope 外 read/write/delete、disclosure class、provider transfer、正例。resource は最大 2、transfer は 0/1、stage は RequestApply/Commit。

## production seam

- `exact_resource_membership`: typed iterator 射影の membership core。Kani はこの有限射影だけを検証する。
- `exact_scope_membership`: production `BTreeSet` shell から iterator 射影へ接続する薄い shell。
- `exact_fact_coverage`: Known/Unresolved と membership 済み boolean の fail-closed 合成。
- `scoped_effects_denial`: unsupported → read/write/delete → create → disclosure → provider transfer の順序付き fail-closed 判定。closure は lazy で、最初の欠陥以降を probe しない。

`GrantPolicy::coverage_with_facts` と `GrantPolicy::check_effects` はこれらの seam を production path から呼ぶ。test-only 写しは proof 対象にしていない。

## 保証するもの

- Exact membership の有限代表: 空集合、member のみ、non-member のみ、両 member を持つ集合に対する member/non-member 判定。
- Known/Unresolved × membership boolean の 4 行。Known member のみ coverage 成功。
- scoped effects の有限 truth table: 正例、unsupported 支配、read/write/delete の scope 欠陥、create 欠陥、disclosure 欠陥、provider transfer 欠陥、transfer 0 の非欠陥。resource 数は最大 2。
- 成功側到達: 各 Kani harness で success side の `kani::cover` が satisfied であること。
- 公開接続: `exact_resource_btree_shell_matches_bounded_truth_table` が実 `BTreeSet` shell と Known/Unresolved 合成を deterministic に接続し、`effects_uncovered_write_denies_exact_scope` が公開 `evaluate_effects` の RequestApply/Commit で scope 外 write を拒否すること。
- prepared effects 接続: `prepared_effects_metadata_feeds_public_authorization_path` が公開 `synvelis.operation.prepare` で production が導出した `PreparedEffects` を recording `PrepareAuthorizer` 経由の実 `PreparePolicy` に渡し、独立期待表・retained record・pinned oracle・emission boundary を照合すること。

## 保証しないもの

- `BTreeSet` 内部構造、node 探索、iterator completeness、任意長/任意構成の集合。
- Dynamic/Snapshot scope、related graph closure、create/placement の GP-P09 全域。
- effects 導出全域、実 project executor、transport 認証、Recovery ordering。
- unsupported effect の real prepared-effects 到達。prepare は derivation completeness を先に fail-closed で reject するため、unsupported は authorization boundary の合成 truth table と公開 `evaluate_effects` で検証する。
- disclosure class と provider transfer の real prepared-effects emission。現行の project mutation derivation は `Disclose`/`ExternalAction` effect を生成しない。disclosure は `authorize_emission` の実呼出しを conformance で接続し、provider transfer は合成 truth tableどまりで Unsupported とする。
- exact proof harness の 8 stage 直積。scope/effects core は stage を入力に取らない。stage 到達順と非消費は公開 PT/conformance、既存 stage/budget regression で接続する。

## 環境制約

実 `BTreeSet` を Kani harness 内で構築する試行は Kani 0.68.0 compiler ICE (`TryFromIntError(PosOverflow)`, `BTreeSet::from_sorted_iter` codegen) になり、proof ではなく infrastructure failure だった。このため iterator 射影 proof + deterministic container shell 接続へ分離した。timeout/OOM/ICE は Pass に数えない。
