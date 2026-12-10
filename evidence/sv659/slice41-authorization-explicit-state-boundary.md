# slice 41 Authorization explicit-state/property oracle の境界

## 目的

slice 41 は Authorization の残り Required/Deferred property について、必要保証、atomic action、有限境界、除外領域を固定し、そのうち GP-P08/GP-P10 の公開合成を deterministic explicit-state oracle で前進させる。PR #947 の recovery/ordering bounded model と同じく、有限モデル成功を製品全体保証へ転用しない。

## 残り property の atomic action と境界

| property | 必要保証 | atomic action | 有限境界 | 除外領域 |
| --- | --- | --- | --- | --- |
| GP-P08 uncovered target denies | Required候補。Exact scope composition は public explicit-state oracle、局所 core は既存 selective Kani | immutable な store/oracle/clock snapshot に対する 1 回の完全な `GrantPolicy::evaluate_effects` または `decide`。action 内に budget/revoke/store mutation は interleave しない | slice 41 oracle は Exact scope mask 2 resource、target は member A/member B/known outside/unresolved の 4 値、read/write/delete 各 position は absent 加えた 5 値、unsupported flag、disclosure presence × allowance、provider-transfer presence × allowance。64,000 row | Dynamic/Snapshot、related graph closure、複数 resource cardinality/dedup、effect 導出、実 executor、並行 revoke/budget、liveness |
| GP-P10 effects recheck actual resources/classes | Required候補。GP-P08 と同じ public explicit-state oracle、局所 ordering は既存 selective Kani | 同上。evaluation の内部順序は target → effects → stage gate の production 順序に固定し、観測は最終 decision/reason と非消費 | 同上。data access は ExternalDisclosure と ProviderTransfer の代表 2 軸 | create/placement 全形態、real prepared effects の unsupported/disclosure/transfer 到達、effect 導出全域、provider implementation、並行性 |
| GP-P11 coverage stable under repeat/dedup | Deferred BE のまま。PT は必要。将来 BE/explicit-state を行う場合は repeat/dedup を独立 oracle とする | 1 回の完全な evaluation。repeat は action 同士の順列で、action 内へ mutation を挟まない | 少なくとも Exact scope の duplicate/overlap と Dynamic `max_members` の 1 resource/2 resource 射影を分ける | `BTreeSet` internals、関連グラフ全域、並行 store mutation、budget/revoke 並行性 |
| GW-P02 parse never panics/closed parse | Deferred BE のまま。PT は必要。serde extraction が unsupported | immutable `serde_json::Value` 1 個に対する 1 回の完全な parse | 将来 oracle は contract key + unknown key の有限表、depth/fanout を明示 cap する | raw JSON bytes、duplicate keys、巨大/深い JSON、serde/Value internals、allocation failure |
| GW-P03 accepted values satisfy allow-list model | Deferred BE。Required PT + independent model を維持 | 1 回の完全な parse と、その accepted value に対する 1 回の独立 acceptance model 照合 | authority keys 13 + implicit literals 5 の既存 2^18 scan、arbitrary keys は別の有限射影 | serde conversion、nested allow-list、args semantics、duplicate keys/depth |
| GW-P08 nested unknown keys rejected | Deferred BE のまま。PT は必要 | immutable `serde_json::Value` 1 個に対する 1 回の完全な parse | tagged nesting depth と unknown-key位置を cap した有限射影 | serde internals、duplicate keys、深さ・サイズ全域、allocation failure |

GW-P01/GP-P04/GP-P05/GP-P06 など wire 上位 scan、entrypoint agreement、budget consumption、dimension ordering は既存 Pass/PT を弱めない。slice 41 はそれらの ledger を書き換えず、GP-P08/GP-P10 の公開合成だけを追加する。Authorization budget/revoke 並行性、liveness、製品全体保証は対象外である。

## slice 41 oracle の production seam

- 対象 production seam は公開 `GrantPolicy::evaluate_effects` であり、test-only の判定写しではない。
- 入力は real `parse_wire` + `bind` で作った `OperationRequest`、fixture registry の `CapabilityDescriptor`、static oracle が返す `ResourceFacts`、in-memory store の bound task/grant である。
- atomic action は immutable snapshot 上の 1 evaluation とする。`RequestApply` を使い、DelegatedApply の正例でも preflight は budget を消費しないことを `ObservedStore::spend_calls == 0` で確認する。
- 独立 oracle は handwritten truth table で、`scoped_effects_denial` や `exact_resource_coverage` を呼ばない。production の evaluation 順序は target preflight → effects → stage gate なので、uncovered target は他の全欠陥に優先して scope denial、effects 内では unsupported が支配し、read/write/delete の uncovered resource は scope denial、disclosure/transfer の許可不足は data-access denial、欠陥がなければ `PermitForStage` と期待する。

## 保証するもの

- Exact scope 2 resource の全 scope mask に対し、read/write/delete position の有限 row で known outside と unresolved が fail-closed に拒否されること。
- effects 内では unsupported effect が scope/data-access 欠陥より支配し、target preflight の scope denial は effects 欠陥全体に優先すること。
- disclosure/transfer の許可・不許可の代表行で最終 decision/reason が独立 truth table と一致すること。
- 全 64,000 row で公開 decision が closed set に留まり、RequestApply evaluation が `try_consume_apply` を呼ばないこと。
- 正例、unsupported、scope denial、data-access denial の各行が少なくとも 1 回へ到達すること。

## 保証しないもの

- Dynamic/Snapshot scope、related graph closure、複数 resource cardinality、重複 resource の dedup、`max_members` 全域。
- create/placement、effects 導出、real prepared effects での unsupported/disclosure/transfer 到達、executor、transport 認証。
- `BTreeSet` internals、iterator completeness、serde/Value internals、allocation failure。
- budget/revoke 並行性、commit fence、Recovery ordering、liveness、製品全体の authorization 保証。

## mutation / negative control

`scoped_effects_denial` が write effects を coverage chain へ連結しない mutation を入れた場合、この oracle は write position が uncovered の行で `PermitForStage` と `target outside grant scope` の不一致を検出しなければならない。mutation は一時的な作業状態に限り、検出後は byte exact に revert する。Kani mutant rerun は必須としない。公開 explicit-state oracle が直接検出することを記録し、選択 Kani regression は非変異 head で実行する。

## 環境制約

oracle は Windows 上の canonical `mise run test synvelis-gateway scoped_effects_public_explicit_state_oracle` / `mise run test-formal` で実行する。Kani regression は WSL2 Ubuntu の正規選択実行とする。timeout、external stop、compiler ICE、OOM は Pass に数えず NotRun と支配要因を記録する。peak memory は計測手段がない限り `unmeasured` とする。
