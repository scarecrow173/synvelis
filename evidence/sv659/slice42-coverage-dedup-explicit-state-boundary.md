# slice 42 GP-P11 repeat/dedup explicit-state oracle の境界

## 目的

slice 42 は Authorization の残り Required/Deferred property のうち GP-P11（`coverage_stable_under_repeat_and_dedup`）について、必要保証、atomic action、有限境界、除外領域を固定し、deterministic explicit-state oracle で前進させる。slice 41 の GP-P08/GP-P10 oracle と同じ公開 seam（`GrantPolicy::evaluate_effects`）を使い、有限モデル成功を製品全体保証へ転用しない。

## GP-P11 の必要保証と atomic action

- 必要保証: 同一 request の重複評価（repeat）で decision が変わらず、重複を含む入力と canonical dedup 済み入力が同一 decision を返すこと。decision は reason を含む closed set に留まる。
- atomic action: immutable な store/oracle/clock snapshot に対する 1 回の完全な `GrantPolicy::evaluate_effects`。action 内に budget/revoke/store mutation は interleave しない。repeat は action 同士の順列であり、action 内へ mutation を挟まない。
- 有限境界: scope 11 行（Exact mask 8 + Dynamic `max_members` ∈ {None, 1, 2}）× target 17 行（`ResourceSet` id 列 16 + None-target runtime control 1）× effect 96 行（read 6 × write 4 × delete 4）= 17,952 row。各 row で dedup 済み・重複 1 回目・重複 2 回目の 3 evaluation、8 stage → 430,848 evaluations。
- 除外領域: serde internals、raw-JSON duplicate keys、deep/huge JSON、Dynamic の `max_members` 以外の次元（owners/range/include_future/move_args）、Snapshot scope、related-resource traversal、creates/placement、effect 導出、budget/revoke 並行性、liveness、製品全体保証。`check_resources` 内の `visited` set は性能上の詳細であり、decision に効く dedup は `ScopeCounters::counted` である。

## oracle の production seam

- 対象 production seam は公開 `GrantPolicy::evaluate_effects`。test-only の判定写しではない。
- 入力は real `parse_wire` + `bind` で作った `OperationRequest`。fixture capability に `ResourceSet` target が無いため、公開 `schemas_mut`/`register_capability` 管理 seam で test-only capability `synvelis.test.bulk-note` v1.0 を登録する（`ProjectMutation`、`TargetContract::ResourceSet{kind: Source}`、effects Read+Write、permission MutateProject、data_access MetadataRead、Sync/Available、handler None）。
- `ResourceSet` の wire `ids` は `Vec` として bind され、重複は `OperationTarget::ResourceSet.resources` に残る（≤1024 ids、non-empty）。
- oracle facts は static `ResourceFacts` oracle: member_a=src9、member_b=src10、member_d=src13 は known Source（Exact mask の covered 候補）、kind_mismatch=src11 は known だが oracle-kind Clip、unresolved=src12 は unresolved。
- 独立 oracle は handwritten truth table。production の `coverage`/`exact_resource_coverage`/`scoped_effects_denial`/`ScopeCounters` を呼ばない。dedup 済み touched 集合（BTreeSet）上で static coverage と Dynamic `max_members` cap を評価し、`PermitForStage` または `Deny{"target outside grant scope"}` を期待する。
- Dynamic counter は 1 evaluation 内で target と effects に共有されるため、target 単独では cap 以下でも target+effects 合算で cap 超過する row が counter の合成を証明する。

## 保証するもの

- 17,952 row × 8 stage で、重複入力の 2 回評価が一致すること（repeat stability）。
- 重複入力と dedup 済み入力が target 側・effects 側の両方で同一 decision を返すこと（dedup invariance）。
- 全 row の decision が handwritten expectation と一致すること（Exact mask の uncovered、Dynamic の uncovered/over_cap、正例 `PermitForStage`）。
- Commit stage の permit は evaluation あたり正確に 1 budget unit を消費し、他 stage は 0（`ObservedStore::spend_calls` で観測）。
- permit、static-coverage denial、`max_members` cap 超過の各 row が到達すること。

## 保証しないもの

- Dynamic の `max_members` 以外の次元、Snapshot scope、related graph closure、複数 resource cardinality の全域。
- creates/placement、effect 導出、real prepared effects、executor、transport 認証。
- `BTreeSet` internals、serde/Value internals、allocation failure。
- budget/revoke 並行性、commit fence、Recovery ordering、liveness、製品全体の authorization 保証。

## mutation / negative control

`ScopeCounters::counted` の dedup guard を外し、Dynamic `coverage()` が遭遇ごとに `dynamic_members` を加算する mutant を入れた場合、この oracle は `max_members: Some(1)` で重複 member を含む row が `Deny{"target outside grant scope"}` を返し、期待 `PermitForStage` との不一致を検出しなければならない。mutation は一時的な作業状態に限り、検出後は byte exact に revert する。Kani mutant rerun は必須としない。選択 Kani regression は非変異 head で実行する。

## 環境制約

oracle は Windows 上の canonical `mise run test synvelis-gateway coverage_repeat_dedup_public_explicit_state_oracle` / `mise run test-formal` で実行する。Kani regression は WSL2 Ubuntu の正規選択実行とする。timeout、external stop、compiler ICE、OOM は Pass に数えず NotRun と支配要因を記録する。peak memory は計測手段がない限り `unmeasured` とする。
