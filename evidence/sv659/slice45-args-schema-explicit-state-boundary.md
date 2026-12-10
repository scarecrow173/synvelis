# slice 45 args schema semantics explicit-state oracle の境界

## 目的

slice 45 は slice 44 GW-P07 row が名指した残存「`Gateway::bind` での args schema semantics」を、deterministic explicit-state oracle で固定する。対象は 2 つの公開 seam:(a) `ValueSchema::validate(path, &Value)` の全 variant 意味論（型・範囲・列挙・tagged id・配列・object・optional・time-range・合成と first-error ordering）、(b) `Gateway::bind` pipeline における args schema 段の位置と schema 選択規則（requested ref 駆動の validate、declared との互換判定、pipeline 順序）。slice 41〜44 と同じ方式（公開 seam・handwritten expectation・境界 doc/matrix/evidence）を踏襲し、有限モデル成功を製品全体保証へ転用しない。

## 必要保証と atomic action

- oracle 1（`args_schema_validate_explicit_state_oracle`）の必要保証: `ValueSchema::validate` が 11 variant 全てで、受理/拒否の `Result<(), GatewayError>` を path・reason 文字列まで含めて完全一致させる。拒否は閉じた error 集合（`SchemaViolation{path,reason}`・`WrongResourceKind`・`WrongTimeDomain`・`InvalidId`・`UnknownResourceKind`）に限定し、それ以外の variant は行 mismatch で即失敗する。各 variant は受理側・拒否側の両方へ到達することを BTreeSet で要求する。
- oracle 2（`bind_args_schema_explicit_state_oracle`）の必要保証: `Gateway::parse_wire` + `Gateway::bind` の 1 回の完全な実行で、(a) schema 選択（capability 解決・availability・schema resolve・名前/major/minor 互換・未知/非対応/非互換の各失敗）が args validate に先行し、(b) pipeline 順序（project → target → consistency → args validate → task/grant/idempotency 参照構築）で各前段が args 段の失敗より先に勝ち、args 段が参照構築より先に勝つこと、(c) args の presence/shape（null・非 object・object・key 欠落）が wire 境界でどう `args` 段へ届くか、(d) fixture schema 4 件と test-local variant matrix の semantics が公開 seam 経由で同じく成立すること、を確認する。`Err` code は bind 到達可能な閉じた集合に限定し `"unlisted"` を禁止する。
- atomic action: oracle 1 は immutable な `ValueSchema` + `serde_json::Value` 1 個に対する 1 回の `validate`。oracle 2 は immutable な wire `Value` 1 個に対する `parse_wire` + `bind` 1 回（`caller` は test-local trusted adapter 由来）。action 内に I/O・時刻・乱数はない。
- 有限境界: oracle 1 は 221 row、oracle 2 は 130 row、合計 351 row。row 数は test 内の `assert_eq!` で pin し、増減は drift として失敗する。
  - oracle 1 の内訳: Bool 9・Integer bounded 16 / unbounded 5 / min-only 3・Number 12・String bounded 12 / unbounded 3（char 数で長さ判定）・Id source 14 / project 2 / clip 1（tagged id の kind tag 解釈）・Enum 10 / empty 2・Array bounded 12 / unbounded 5 / of-object 6（`max_len` が item 検査に先行する ordering を含む）・Object closed 20 / open 5 / empty-closed 3 / empty-open 2（`deny_unknown`・required・fields の sorted 順 first-error）・Optional int 7 / object 5 / optional-optional 4（null = absence、非 null は inner へ委譲）・TimeRange source-native 27 / project-musical 3 / media 3（domain tag 一致必須・未知 tag・余剰 member 無視）・composition 30（object-in-object・array-of-object・3 段 nesting・optional field・multi-violation ordering）。
  - oracle 2 の内訳: schema selection 12（add-note 1.0/1.1 の requested 駆動・v1.1-only field・2.0/1.2 の Incompatible/Unsupported・capability version exact・output/transport name の Incompatible・unknown schema/capability）・fixture Ok 5・pipeline ordering 21（未知 capability・version 不一致・disabled・schema 失敗・project WrongKind/InvalidId・target shape/kind・consistency kind・args presence・args が task/grant/idempotency より先）・args presence/shape 11・fixture semantics（add-note 17・transport 10・create-source 4・source-notes 3・render-export 3）・test-local variant matrix 40（全 `ValueSchema` variant が bind 経路で到達）・disabled control 1・dedicated Ok field assertion 3。
- 除外領域: 任意深さ・任意形状の args（本 oracle は schema 定義済みの有限射影と fixture/test-local 代表形状のみ）、args が運ぶ値の業務意味、`invoke`/authorization/executor、budget/revoke 並行性、liveness、serde internals、製品全体保証。slice 43/44 の除外はそのまま維持する。

## oracle の production seam

- 対象 production seam は公開 `ValueSchema::validate`（`synvelis_gateway::schema`）と公開 `Gateway::parse_wire`/`Gateway::bind`（`synvelis_gateway::Gateway`）。test-local の判定写しではない。
- handwritten expectation は `Result<(), GatewayError>` の完全一致（`SchemaViolation` は `path`/`reason` 文字列まで）と `BindExpected::{Ok, Err(GatewayError)}`。bind の `Err` は `ErrorEnvelope.code` のみ照合し、disclosure payload は対象外。
- Ok 行では args の verbatim echo、requested schema/capability ref の echo（declared ではない）、project/request_id/caller/task/grant/idempotency の pass-through を確認する。
- schema/capability 登録は fixture 4 capability に加え test-local 2 件（variant matrix・disabled）を公開 `schemas_mut`/`register_capability` seam で登録する。製品 const の写しにしない。
- 到達性は `variants`/`stages`/`cases`/`codes` の BTreeSet 完全一致で照合し、`"unlisted"` code を禁止する。`accepts`/`errors`/`violations`/`typed_errors` の非零も要求する。

## 保証するもの

- 221 row の各行で `ValueSchema::validate` が panic せず、結果が handwritten `Result<(), GatewayError>` と完全一致すること（variant・path・reason・typed error の閉じた集合）。
- 全 11 `ValueSchema` variant が受理側・拒否側の両方へ到達し、composition（object/array/optional/time-range の合成と first-error ordering）でも同じ契約が成立すること。
- 130 row の各行で `bind` が panic せず、schema 選択・pipeline 順序・args presence/shape・fixture/test-local semantics が handwritten expectation と一致すること。
- requested schema ref（1.0 vs 1.1）で validate 対象が切り替わること — v1.1-only field が 1.0 では `unknown field`、1.1 では受理されることで証明。
- args 段が task/grant/idempotency 参照構築より先に勝ち、target/consistency/project/refs の各前段が args 段より先に勝つこと（`stages` BTreeSet の完全一致が ordering の証明）。
- Ok 行で args verbatim・requested ref echo・trusted caller/ref pass-through が成立すること。

## 保証しないもの

- 任意深さ・任意形状の args、schema 未登録の任意 capability に対する args 解釈、args の業務意味。
- `invoke` 以降の authorization・executor・idempotency ledger・journal・snapshot・context engine。
- raw JSON bytes、duplicate keys、深い/巨大 JSON、serde/Value internals、allocation failure。
- 受理 model の逆向き、budget/revoke 並行性、liveness、製品全体の parse/bind/authorization 保証。

## mutation / negative control

3 つの一時的 mutant を production source に入れ、同 oracle が各々を検出することを要求し、検出後は byte exact に revert する。Kani mutant rerun は必須としない。選択 Kani regression は非変異 head で実行する。

- `M-SV45-GW-ARGS-MAXLEN-DROPPED`: `ValueSchema::validate` の `Array` 分岐から `max_len` 事前検査を除去する変異。`array-bounded` の `[1,2,3,4]` 行が `Ok` を返し、bind 側も `notes over max elements` 行で検出（exit 101）。
- `M-SV45-GW-ARGS-DENY-UNKNOWN-OFF`: `Object` 分岐の `deny_unknown` 検査を `if false` にする変異。`array-of-object` の `args[0].zz` 行と bind 側 `off_velocity`（requested 1.0 での unknown field）行で検出（exit 101）。
- `M-SV45-GW-BIND-ARGS-VALIDATE-SKIP`: `Gateway::bind` から `schema.validate("args", &wire.args)?` を除去する変異。bind oracle の args 段行が `Ok` を返して検出（exit 101）。validate oracle は `validate` を直接呼ぶため影響を受けず、両 oracle の守備範囲の分離を示す。

## 環境制約

oracle は Windows 上の canonical `mise run test synvelis-gateway bind_args` / `mise run test-formal` で実行する。Kani regression は WSL2 Ubuntu の正規選択実行とする。timeout、external stop、compiler ICE、OOM は Pass に数えず NotRun と支配要因を記録する。peak memory は計測手段がない限り `unmeasured` とする。
