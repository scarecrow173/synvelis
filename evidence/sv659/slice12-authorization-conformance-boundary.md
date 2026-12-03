# slice 12 Authorization bind / external dependency conformance 境界

## 対象

- 公開 `Gateway::parse_wire` → `Gateway::bind`。trusted `FixtureAdapter` identity と fixture capability/schema registry を使い、caller metadata、descriptor 由来 domain、target shape/kind、domain 別 consistency、schema validation、task/grant の lookup-key 型付けを照合する。
- `GrantPolicy` の外部依存 shell。instrumented `PolicyStore` / `ResourceOracle` / `PolicyClock` が task/permit/grant/epoch/spend/fresh re-read と exact resource facts、clock observation を scripted trace として記録する。
- `InMemoryPolicyStore` / `FilePolicyStore` の同一順次 script と file reopen。
- 小さい project fixture の `ProjectOracle`、`ManualClock`、`SystemClock` の公開 conformance。

## 独立 oracle

wire、trace、store state、oracle facts は production table や implementation detail を転記しない handwritten literal とする。`ProjectOracle` は独立に populate した `StaticOracle` を twin として併用する。`try_consume_apply` の呼出し有無と `consumed_applies` の差分は別々に観測する。

## 境界外

FS crash、append/fsync fault、並行 revoke/commit、project fence、durable ordering、Recovery model、scope/effects exact bounded proof、Dynamic/Snapshot scope 全域、transport 認証、実 executor、serde/raw JSON 全域、時計源の単調性。selective Kani regression は既存 proof の再実行であり、この境界へ新しい proof を追加しない。

## mutation

`M-SV659-FILE-CONSUME-SKIP`: `FilePolicyStore::try_consume_apply` が memory transition に成功した後、durable `Consume` append をスキップする。期待する検出は store equivalence の live grant consume trace/state 不一致または file reopen 後の `consumed_applies` 欠落である。完全 revert、diff zero、post-revert Pass を残す。
