# slice 14 create target defects bounded proof の境界

## 対象

- GP-P09: 単一 create target、親は Known/Unresolved、親制約は `Any`/`OneOf` の有限射影、kind は許可/不許可の有限射影。
- 欠陥は `create_within` 欠如、親未解決、親不許可、kind 不許可の 4 種と正例。representative stage は公開経路の `RequestApply`/`Commit` 接続で確認する。

## production seam

- `resource_kind_membership`: production `BTreeSet<ResourceKind>` shell が供給する typed iterator 射影の membership core。
- `create_axis_denial`: create axis 有無 → 親解決 → 親許可 → kind 許可 → placement の順に fail-closed する pure core。dimension closure は lazy で、前の欠陥以降を probe しない。
- `CreateAxisDenial`: proof 内部では欠陥順序を区別するが、公開 reason は全 variant で `creation outside grant constraints` に固定し、resource existence や制約詳細を開示しない。
- `GrantPolicy::check_create`: target-based create（args-derived placement）と effect-based create（typed `CreateEffect` placement）の両方から呼ばれる単一 production seam。

test-only の写しは proof 対象にしていない。`exact_resource_membership`/`range_within` など既存 seam はそれぞれの既存証明と公開接続に委ね、この slice では create axis の合成順序を proof する。

## 保証するもの

- `create_within` 欠如が親解決・親許可・kind・placement より先に拒否されること。
- 親解決、親許可、kind 許可の順序と lazy short-circuit。親未解決では親許可以降を評価せず、親不許可では kind 以降を評価しない。
- 有限代表では、4 欠陥がそれぞれ拒否され、全条件を満たす正例が admission に到達すること。
- 親集合は空/対象親のみ/別親のみ/両親の 4 射影、kind 集合は空/Source のみ/Clip のみ/両方の 4 射影で照合すること。
- `resource_kind_btree_shell_matches_bounded_truth_table` が production `BTreeSet` shell と typed iterator 射影を deterministic に接続すること。
- `create_target_public_matrix_fail_closed_without_budget` が公開 `evaluate_commit` で 4 欠陥の opaque reason、oracle probe 有無、apply budget 非消費を照合すること。
- `create_target_positive_consumes_commit_budget` が正例の commit で正常に 1 unit だけ消費すること。
- `create_effect_public_path_matches_target_axis_contract` が target preflight を通った後の typed `CreateEffect` でも同じ production create axis が使われること。
- `create_target_missing_required_placement_denies_without_budget` が placement 必須時に range 欠如を fail-closed で拒否すること。

## 保証しないもの

- `BTreeSet` 内部構造、node 探索、iterator completeness、任意長/任意構成の集合。
- placement 全形態、range 端点・型不一致の全域、args-derived placement と typed placement の全データ接続。現行 fixture capability は placement args を持たず、schema が unknown field を拒否するため malformed args を public bind 経路へ注入できない。この slice では missing range の fail-closed だけを接続する。
- 実 project の作成後状態、executor、Dynamic/Snapshot scope、related graph closure、Recovery ordering、transport 認証。
- 8 stage 全直積の Kani proof。create core は stage を入力に取らない。stage/budget 接続は公開 conformance と既存 selective regression に委ねる。

## 環境制約

Kani proof は WSL2 Ubuntu で実行する。timeout、external stop、compiler ICE、OOM は Pass に数えない。peak memory は未計測であり、本 slice の記録では `unmeasured` とする。
