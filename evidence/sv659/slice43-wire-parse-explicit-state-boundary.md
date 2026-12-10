# slice 43 GW-P02/GW-P03/GW-P08 serde parse explicit-state oracle の境界

## 目的

slice 43 は Gateway wire parse の残り Required/Deferred property のうち GW-P02（`parse_never_panics_and_errors_are_closed`）、GW-P03（`accepted_values_satisfy_allowlist_model`）、GW-P08（`unknown_nested_keys_are_malformed`）について、必要保証、atomic action、有限境界、除外領域を固定し、deterministic explicit-state oracle で前進させる。slice 41/42 と同じ方式（公開 seam・独立 truth table・boundary doc/matrix/evidence）を踏襲し、有限モデル成功を製品全体保証へ転用しない。

## GW-P02/GW-P03/GW-P08 の必要保証と atomic action

- GW-P02 必要保証: 任意の `serde_json::Value` に対する `WireRequest::parse` が panic せず、`Err` は閉じた 3 分類（`MalformedRequest` / `SelfDeclaredAuthority` / `ImplicitTargetRejected`）に留まる。
- GW-P03 必要保証: parse が受理した Value は test-local 独立 allow-list model（`model_allows`）を満たす。受理を仮定せず、成功時のみ含意を検査し、有効な各形状の正例も通す。
- GW-P08 必要保証: 製品が管理する nested object（`capability`、`capability.version`、`schema`、`schema.version`、`target` の既知 shape、`consistency` の既知 kind、トップレベル）の未知キーは `MalformedRequest` になる。serde の `deny_unknown_fields` は internally tagged enum では不活性（serde#2123）のため、明示 scan が唯一の強制点である。
- atomic action: immutable な `serde_json::Value` 1 個に対する 1 回の完全な `WireRequest::parse`。GW-P03 は受理行に対してさらに独立 `model_allows` を 1 回照合する。action 内に parse 以外の状態遷移・I/O はない。
- 有限境界: 合計 524,397 row。
  - 非 object トップレベル形状 12 row（null/bool/number/string/array）。
  - forbidden-key 2^18 subset × 2 base = 524,288 row。bit `i` が `AUTHORITY_FIELDS[i]`（i<13）または `IMPLICIT_TARGET_FIELDS[i-13]` を選び、値は常に `Value::Null`（scan は `contains_key` のみ）。2 base は適合 request と required `project` 欠落の serde 不通過 base で、scan 分類が serde 検証に先行することを全行で証明する。
  - 構造射影 97 row: required key 除去、leaf 型違反、optional field の presence/null/異型、consistency 5 kind・target 3 shape の variant 網羅、serde#2123 wrong-position key（既知 tag + 他 variant 専用 key）、未知キー注入 13 位置、forbidden key のみの最小 object 6 row。
- GW-P08 到達位置は 13 site: `top-level`、`capability`、`capability.version`、`schema`、`schema.version`、`target.resource`、`target.resource-set`、`target.create`、`consistency.latest`、`consistency.unconditional`、`consistency.read-at`、`consistency.expected-revision`、`consistency.fixed-snapshot`。
- 除外領域: raw JSON bytes、duplicate keys、深い/巨大な JSON、serde/Value internals、allocation failure、args semantics（presence 以外）、serde 変換の双方向等価、Dynamic/Snapshot、related traversal、creates/placement、effect 導出、budget/revoke 並行性、liveness、製品全体保証。slice 41 boundary の除外はそのまま維持する。

## oracle の production seam

- 対象 production seam は公開 `WireRequest::parse(&serde_json::Value)`。test-local の判定写しではない。
- handwritten expectation は `Expected::{Ok, Malformed, Authority(field), ImplicitTarget(field)}`。`Malformed` は `reason` 本文を見ず `MalformedRequest` variant のみを要求する（serde 診断文は契約ではない）。
- GW-P02 は実行時の閉じた 3 分類で検査する: `Err` が 3 variant 以外なら即座に失敗。scan 分類の field echo も `AUTHORITY_FIELDS`/`IMPLICIT_TARGET_FIELDS` の表順先頭一致で照合する。
- GW-P03 は受理行（23 row）ごとに test-local `model_allows` を実行する。`model_allows` は production parser・許可配列から期待値を生成しない独立 model である。
- GW-P08 は未知キー注入行が `MalformedRequest` を返すことと、13 site すべてが到達したことを `BTreeSet` で照合する。複数未知キー・非 null 値の注入も `capability` site で確認する。
- reachability は outcome class（accept/malformed/authority/implicit）と 13 site の完全一致を要求し、structural row 数 97 を固定する。

## oracle が検出した model 側の修正

初回実行で `"target": null` 行が `model_allows == false` かつ parse `Ok` となり GW-P03 違反として検出された。原因は test-local model が `target` の明示 JSON null を「存在する非 object」と扱っていたことで、serde の `Option<WireTarget>` は null を absent と同じ `None` に写す。これは製品不具合ではなく独立 model の潜在的精度不足であり、model を `Option` の absent 意味論に合わせて修正した（`obj.get("target").filter(|v| !v.is_null())`）。production `src/` の変更はない。この修正は oracle の Able-to-Fail が mutation 以外でも機能した実例である。

## 保証するもの

- 524,397 row の各行で `WireRequest::parse` が panic せず、結果が handwritten expectation と一致すること（GW-P02 閉じた分類・GW-P08 nested 拒否・variant/leaf 網羅）。
- forbidden-key 2^18 subset の全組合せで、権限 class が implicit-target class に先行し、各 class 内では製品表順の先頭 field が echo されること。serde 不通過 base 上でも scan 分類が serde より先に返ること。
- 受理 23 row がすべて `model_allows` を満たすこと（GW-P03）。optional field の absent/null/異型、consistency/target の全既知 variant 正例を含む。
- `capability`/`schema`/両 version は serde `deny_unknown_fields` が通常 struct に効くため scan なしでも Malformed になるが、`target`/`consistency` は internally tagged enum で serde#2123 により scan が唯一の強制点であり、wrong-position key 行がその穴を直接検査する。

## 保証しないもの

- raw JSON byte 列、duplicate keys、深さ・サイズ全域、serde/Value internals、allocation failure。
- `args` の schema 意味論（presence と forbidden key 非 scan のみ確認）。
- 受理 model の逆向き（model が許すが parse が拒否する行は違反ではない。model は必要条件の上位集合であり得る）。
- Dynamic/Snapshot、related traversal、creates/placement、effect 導出、budget/revoke 並行性、liveness、製品全体の parse/authorization 保証。

## mutation / negative control

3 つの一時的 mutant を `crates/synvelis-gateway/src/wire.rs` に入れ、同 oracle が各々を検出することを要求し、検出後は byte exact に revert する。Kani mutant rerun は必須としない。選択 Kani regression は非変異 head で実行する。

- `M-SV43-GW-TOP-SCAN-BYPASS`: `scan_top_level_keys` の `contains_key` 判定を常に false にする。forbidden-key 行が `SelfDeclaredAuthority`/`ImplicitTargetRejected` でなく `MalformedRequest` を返し、GW-P02 分類・scan 先行性を検出する。
- `M-SV43-GW-NESTED-SCAN-BYPASS`: `parse` 内の 4 系統 `deny_extra_keys` 呼出を除去する。internally tagged enum の未知キー・wrong-position key が serde に黙って受理され、GW-P03 model 違反または GW-P08 期待不一致として検出する。
- `M-SV43-GW-DENY-UNKNOWN-REMOVAL`: `WireRequest` の `#[serde(deny_unknown_fields)]` を除去する。トップレベル未知キーが受理され、`model_allows` の top-level allow-list 違反として GW-P03 を検出する。

## 環境制約

oracle は Windows 上の canonical `mise run test synvelis-gateway wire_parse_public_explicit_state_oracle` / `mise run test-formal` で実行する。Kani regression は WSL2 Ubuntu の正規選択実行とする。timeout、external stop、compiler ICE、OOM は Pass に数えず NotRun と支配要因を記録する。peak memory は計測手段がない限り `unmeasured` とする。
