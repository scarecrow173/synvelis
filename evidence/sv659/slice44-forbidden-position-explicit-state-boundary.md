# slice 44 GW-P07 forbidden-key position explicit-state oracle の境界

## 目的

slice 44 は Gateway wire parse の forbidden-key 契約について、位置（position）の完全な有限分割を deterministic explicit-state oracle で固定する。主対象は GW-P07（`forbidden_keys_nested_under_args_not_rejected`）の残存領域「任意深さ」への有限射影と、top-level 限定分類契約の補完側境界（管理対象 nested 位置・文字列値位置・優先順位）である。slice 41/42/43 と同じ方式（公開 seam・独立 truth table・boundary doc/matrix/evidence）を踏襲し、有限モデル成功を製品全体保証へ転用しない。

## GW-P07 と補完境界の必要保証と atomic action

- GW-P07 必要保証: 契約キー（`FORBIDDEN_AUTHORITY_FIELDS` 13 + `FORBIDDEN_IMPLICIT_TARGET_FIELDS` 5、test-local literal）が `args` 配下の同名キー位置にあっても top-level 拒否（`SelfDeclaredAuthority`/`ImplicitTargetRejected`）にならない。slice 43 までの coverage は PT 256 cases と構造射影内の 1 row（`args-forbidden-keys`、2 key・深さ 2）のみで、18 key 全件×位置の有限射影は未証明だった。
- 補完境界の必要保証: 同じ契約キーが (a) 製品管理の nested object（`capability`/`capability.version`/`schema`/`schema.version`/`target` 既知 shape/`consistency` 既知 kind）のキー位置にあるときは authority/implicit 分類ではなく `MalformedRequest`（未知 field）になり、(b) 文字列値位置にあるときは値であってキーではないため受理され、(c) top-level にあるときは nested 位置・args より先に分類される。
- atomic action: immutable な `serde_json::Value` 1 個に対する 1 回の完全な `WireRequest::parse`。受理行はさらに test-local 独立 `model_allows` を 1 回照合する（GW-P03 再利用）。action 内に parse 以外の状態遷移・I/O はない。
- 有限境界: 合計 518 row。
  - `args` subtree 90 row: 18 契約キー × 5 位置（`args.child`/`args.grandchild`/`args.great-grandchild`/`args.array-element`/`args.array-root`）。payload は 6 種の JSON 形状を key index で回転させ、受理が値に依存しないことを示す。全行 `Ok`。
  - owned nested 216 row: 18 契約キー × 12 管理位置（`capability`、`capability.version`、`schema`、`schema.version`、`target.resource`/`resource-set`/`create`、`consistency.latest`/`unconditional`/`read-at`/`expected-revision`/`fixed-snapshot`）。注入は `{key: null}` で、全行 `MalformedRequest`。`Err` variant が `Authority`/`ImplicitTarget` なら行 mismatch で即失敗するため、分類漏洩はこの行集合が直接検査する。
  - 文字列値 198 row: 18 契約キー × 11 代表 leaf 位置。leaf 型の網羅は `request_id`（bounded ref 1..=128）、`project`/`schema.name`/`target.id`（plain `String`）、`task`/`grant`/`idempotency_key`（`Option<String>`）、`capability.id`（`[a-z0-9._-]` charset id — 全契約キーは underscore を含むが charset 適合）、`target.ids[]`（`Vec<String>` 要素）、`consistency.snapshot`（enum payload 文字列）、`args.value`（opaque `Value`）。serde はいかなる leaf でも文字列内容を検査しないため、これらの leaf 型を代表すれば値位置の契約は型一様に決まる。全行 `Ok`。
  - 優先順位・合成 14 row: top-level singleton 分類 2、top-level 分類が args/nested に優先する 3、nested deny が args 不透明性と独立に発火する 2、未知 tag 位置（`target` unknown shape・`consistency` unknown kind・forbidden 文字列を tag 値に置く 2 形態）5、args 不透明性が malformed request を救済しない 1、非文字列 leaf（`ids` object 要素）1、複数深さ同時 args 1。
- 除外領域: 任意深さの args（本 oracle は深さ 5 代表まで）、`Gateway::bind` の args schema 意味論、raw JSON bytes、duplicate keys、深い/巨大な JSON、serde/Value internals、allocation failure、受理 model の逆向き、budget/revoke 並行性、liveness、製品全体保証。slice 43 boundary の除外はそのまま維持する。

## oracle の production seam

- 対象 production seam は公開 `WireRequest::parse(&serde_json::Value)`。test-local の判定写しではない。
- handwritten expectation は slice 43 と同じ `Expected::{Ok, Malformed, Authority(field), ImplicitTarget(field)}`。`Malformed` は `reason` 本文を見ず `MalformedRequest` variant のみを要求する。
- GW-P02 は実行時の閉じた 3 分類で検査する: `Err` が 3 variant 以外なら即座に失敗。
- GW-P03 は受理行（289 row = args subtree 90 + 文字列値 leaf 198 + 優先順位 `args-multi-depth` 1）ごとに test-local `model_allows` を実行する。
- 位置到達は `position_sites` BTreeSet で照合し、34 site の完全一致を要求する。
- 契約キー注入には slice 43 と同じ test-local literal（`AUTHORITY_FIELDS`/`IMPLICIT_TARGET_FIELDS`）を使い、製品 const の写しにしない。製品表から key を削除しても oracle の注入集合は縮まない。

## 保証するもの

- 518 row の各行で `WireRequest::parse` が panic せず、結果が handwritten expectation と一致すること（GW-P02 閉じた分類）。
- 18 契約キー全件が `args` subtree の 5 代表位置で受理され、値 payload の形状に依存しないこと（GW-P07 の有限射影）。
- 18 契約キー全件が 12 管理 nested 位置で `MalformedRequest` になり、authority/implicit 分類を得ないこと — top-level 限定契約の補完側境界。
- 18 契約キー全件が 11 代表文字列 leaf で値として受理されること — 契約はキー位置のみを対象とする。
- top-level 分類が nested deny・serde より先に発火し、nested deny が args 不透明性と独立に発火し、未知 tag・非文字列 leaf が `MalformedRequest` に落ちること。

## 保証しないもの

- 任意深さ・任意形状の args（深さ 5 代表まで）、`Gateway::bind` の args schema 解釈、args が運ぶ値の業務意味。
- raw JSON bytes、duplicate keys、深さ・サイズ全域、serde/Value internals、allocation failure。
- 受理 model の逆向き（model が許すが parse が拒否する行は違反ではない）。
- 文字列 leaf の型一様性を超える個別フィールド規則（`request_id` 長 bound 等は slice 43 の構造射影が担当）。
- Dynamic/Snapshot、related traversal、creates/placement、effect 導出、budget/revoke 並行性、liveness、製品全体の parse/authorization 保証。

## mutation / negative control

3 つの一時的 mutant を `crates/synvelis-gateway/src/wire.rs` に入れ、同 oracle が各々を検出することを要求し、検出後は byte exact に revert する。Kani mutant rerun は必須としない。選択 Kani regression は非変異 head で実行する。

- `M-SV44-GW-NESTED-AUTHORITY-LEAK`: `deny_extra_keys` が object のキーを `scan_top_level_keys` にも掛け、nested の契約キーを `SelfDeclaredAuthority`/`ImplicitTargetRejected` に分類する変異。nested 216 row が `Malformed` 期待に対し分類を返し、`nested/capability/principal` 行で検出。
- `M-SV44-GW-ARGS-RECURSIVE-SCAN`: `parse` が `args` subtree を再帰的に forbidden-key scan する変異（matrix が名指す再帰 scan 候補）。args 90 row が `Ok` 期待に対し分類を返し、`args/principal` 行で検出。
- `M-SV44-GW-NESTED-SCAN-BYPASS`: `parse` 内の 4 系統 `deny_extra_keys` 呼出を除去する変異（slice 43 M2 と同型）。`target`/`consistency` の internally tagged enum が未知キーを黙って受理し、`consistency.latest` に `{"kind":"latest","principal":null}` を置いた行が `Ok` となり `model_allows` の nested allow-list 違反として GW-P03 を検出。

## 環境制約

oracle は Windows 上の canonical `mise run test synvelis-gateway wire_forbidden_position_explicit_state_oracle` / `mise run test-formal` で実行する。Kani regression は WSL2 Ubuntu の正規選択実行とする。timeout、external stop、compiler ICE、OOM は Pass に数えず NotRun と支配要因を記録する。peak memory は計測手段がない限り `unmeasured` とする。
