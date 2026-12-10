# slice 46 args depth bounded projection explicit-state oracle の境界

## 目的

slice 46 は slice 44/45 が名指した残存「任意深さの args」（arbitrary-depth args）を、両方の公開 seam にわたる深い有限射影（bounded projection）として deterministic explicit-state oracle で固定する。slice 44 は `WireRequest::parse` での契約キー位置を `args` 以下の深さ ≤2 object edge（+ 配列位置）まで、slice 45 は `ValueSchema::validate` の合成を約 3 段まで接続した。本 slice は同じ位置分割を深さ 4〜8・schema 7 segment へ押し広げ、args の深さが両 seam の契約を変えないことを有限行で示す。slice 41〜45 と同じ方式（公開 seam・handwritten expectation・境界 doc/matrix/evidence）を踏襲し、有限モデル成功を製品全体保証へ転用しない。

## 必要保証と atomic action

- `wire_args_depth_explicit_state_oracle`（`wire.rs`）の必要保証: 契約キー 18 件（authority 13 + implicit-target 5 の test-local literal）が `args` 以下の深い位置に KEY として置かれても `WireRequest::parse` は受理し（GW-P07）、受理行は独立 `model_allows` に適合する（GW-P03）。同じ文字列が深い位置の「値」として置かれても受理される（契約は top-level KEY のみ対象）。top-level 分類は任意深さの args 内容に優先し、製品管理 nested object の deny と serde 妥当性は args 深さと独立に維持される。
- `args_depth_explicit_state_oracle`（`bind_args.rs`）の必要保証: (a) `ValueSchema::validate` が深い合成 schema（`args.env.items[i].opt.deep[j].{flag,leaf}`、最深 path は `args` 以下 7 segment）と純粋 object 6 edge chain（`args.a.b.c.d.e.f`）で、受理/拒否の `Result<(), GatewayError>` を `SchemaViolation` の `path`/`reason` 文字列まで完全一致させる。深さで変わるべきでない semantics — sorted 順 first-error ordering、配列 index 順、`Optional` の null=absence、`deny_unknown` が宣言外の値へ降りないこと、open object の extra が内容形状に依らず受理されること — を深い位置で再確認する。(b) `Gateway::parse_wire` + `Gateway::bind` が同じ深い args を verbatim echo で bind し、同一の violation path を公開 pipeline 経由で返す。
- atomic action: wire oracle は immutable な `serde_json::Value` 1 個に対する 1 回の完全な `WireRequest::parse`（受理行は `model_allows` を 1 回照合）。bind_args oracle は section A が immutable な `ValueSchema` + `serde_json::Value` 1 個に対する 1 回の `validate`、section B が immutable な wire `Value` 1 個に対する 1 回の `parse_wire` + `bind`（`caller` は test-local trusted adapter 由来）。action 内に I/O・時刻・乱数はない。
- 有限境界: wire oracle は 148 row、bind_args oracle は validate 45 row + bind 11 row、合計 204 row。row 数は test 内の `assert_eq!` で pin し、増減は drift として失敗する。
  - wire oracle の内訳: `args` subtree 深部位置 7 site × 18 key = 126 row（全受理・payload 6 種回転）— 純粋 object chain 4/6/8 edge、object↔array 混在 2 種、`args` root からの 4 段 array、幅 8 sibling + 深い chain。契約 key 文字列の深い値位置 18 row（受理）。優先順位/合成 4 row（top-level 分類が深い args に優先・nested deny の独立発火・serde 妥当性の維持）。`position_sites` BTreeSet で 11 site 完全一致を要求。
  - bind_args validate の内訳: 受理 8 row（full/minimal/opt null/opt absent/items 上限/開放 object の 7 段 extra/leaf multibyte 上限/chain valid）、deep schema 違反 26 row（各深さの exact path — `args.env`・`args.env.items[i]`・`args.env.items[i].opt.deep[j]` 各段の型・範囲・unknown・missing）、first-error ordering 6 row（flag<leaf・items<mode・n<opt・配列 index 順・declared fields が unknown scan に先行・missing required が unknown scan に先行）、pure chain 違反 5 row（`args.a.b.c.d.e.f` 系の exact path）。
  - bind_args bind の内訳: 受理 3 row（deep valid・minimal・opt null — `check_ok_fields` が deep args の verbatim echo を確認）、args 段違反 8 row（deep leaf の deep-input 拒否・leaf 長・mode enum・deep unknown・args 直下 unknown・env missing・args 非 object・args null）。
- 除外領域: 無制限の深さ・形状の args（本 oracle は wire 側で `args` 以下の深さ ≤8・schema 側で 7 segment/6 edge の有限射影のみ）、args が運ぶ値の業務意味、schema 未登録の任意 capability に対する args 解釈、`invoke`/authorization/executor/budget/revoke 並行性、liveness、serde internals、raw JSON bytes、duplicate keys、深い/巨大 JSON、allocation failure、受理 model の逆向き、製品全体保証。slice 43/44/45 の除外はそのまま維持する。

## oracle の production seam

- 対象 production seam は公開 `WireRequest::parse`（`synvelis_gateway::wire`）、公開 `ValueSchema::validate`（`synvelis_gateway::schema`）、公開 `Gateway::parse_wire`/`Gateway::bind`（`synvelis_gateway::Gateway`）。test-local の判定写しではない。
- handwritten expectation は wire 側が `Expected::{Ok, Malformed, Authority, ImplicitTarget}` の variant + field echo、validate 側が `Result<(), GatewayError>` の完全一致（`SchemaViolation` は `path`/`reason` 文字列まで）、bind 側が `BindExpected::{Ok, Err(GatewayError)}` の `ErrorEnvelope.code` 照合。Ok 行では args の verbatim echo・requested schema/capability ref echo・trusted caller/ref pass-through を確認する。
- deep schema と capability は test-local 定義を公開 `schemas_mut`/`register_capability` seam で登録する。製品 const の写しにしない。`synvelis.test.args-deep` capability は fixture と同じ `test_descriptor`/`wire_json` 経路で登録する。
- 到達性は `position_sites`/`rows`/`composition_rows`/`accepts`/`violations`/`errors` の BTreeSet・カウンタで照合し、row 数を `assert_eq!` で pin する。

## 保証するもの

- wire oracle 148 row の各行で `WireRequest::parse` が panic せず、深い `args` 位置の契約キーを authority/implicit 分類にせず受理し、受理行が `model_allows` に適合すること。契約 key 文字列は深い値位置でも受理されること。top-level 分類・nested deny・serde 妥当性が args 深さと独立に維持されること。
- validate oracle 45 row の各行で `ValueSchema::validate` が panic せず、深い合成で `Result<(), GatewayError>` が handwritten expectation と完全一致すること — 特に `args.env.items[0].opt.deep[0].leaf` 系の 7 segment path 文字列と、各階層の sorted 順 first-error ordering。
- bind oracle 11 row の各行で `bind` が panic せず、深い args の verbatim echo・同一 violation path の公開 pipeline 到達が成立すること。
- schema が宣言しない位置（open object の extra、leaf 位置の深い object 値）は validate が立ち入らず、契約上の受理/拒否が深さに依らず成立すること。

## 保証しないもの

- 無制限の深さ・形状の args、深さ >8（wire）・>7 segment（schema）の入力、args の業務意味、schema 未登録 capability の args 解釈。
- `invoke` 以降の authorization・executor・idempotency ledger・journal・snapshot・context engine。`fingerprint` の args 直列化を含む invoke 側の深さ耐性は本 slice の対象外。
- raw JSON bytes、duplicate keys、深い/巨大 JSON、serde/Value internals、allocation failure。
- 受理 model の逆向き、budget/revoke 並行性、liveness、製品全体の parse/bind/authorization 保証。

## mutation / negative control

3 つの一時的 mutant を production source（`crates/synvelis-gateway/src/schema.rs`）に入れ、同 oracle が各々を検出することを要求し、検出後は byte exact に revert する。Kani mutant rerun は必須としない。選択 Kani regression は非変異 head で実行する。wire 側 oracle の mutation 補完は slice 44 の `M-SV44-GW-ARGS-RECURSIVE-SCAN`（args 再帰 scan の検出）が同一 code path を既に証明しており、args 不透明性は深さに依らない構造的契約のため本 slice では schema 側 3 mutant に限定する。

- `M-SV46-GW-ARGS-ELEM-INDEX-DROPPED`: `ValueSchema::validate` の `Array` 分岐で要素 path を `format!("{path}[{i}]")` から `format!("{path}")` へ変異（index を落とす）。deep oracle の `element-non-object` 行（input `{"env":{"items":[5],"mode":"a"}}`）で、expected `args.env.items[0]` の `expected an object` に対し index を欠いた `args.env.items` を観測して検出（exit 101）。
- `M-SV46-GW-ARGS-OPTIONAL-NULL-DELEGATES`: `Optional` 分岐の `if !value.is_null()` 判定を除去し、null でも inner へ委譲する変異。deep oracle の `deep-valid-full` 行（`args.env.items[2].opt` が null）で、expected `Ok(())` に対し `args.env.items[2].opt` の `expected an object` を観測して検出（exit 101）。
- `M-SV46-GW-ARGS-FIELD-ORDER-REVERSED`: `Object` 分岐の field 反復を `fields.iter().rev()` へ変異（sorted 順 first-error を逆転）。deep oracle の `deep-flag-missing` 行（`opt.deep[0]` が `{}` で flag/leaf 双方 missing）で、expected `args.env.items[0].opt.deep[0].flag` の missing-required に対し `args.env.items[0].opt.deep[0].leaf` を観測して検出（exit 101）。

## 環境制約

oracle は Windows 上の canonical `mise run test synvelis-gateway args_depth` / `mise run test-formal` で実行する。Kani regression は WSL2 Ubuntu の正規選択実行とする。timeout、external stop、compiler ICE、OOM は Pass に数えず NotRun と支配要因を記録する。peak memory は計測手段がない限り `unmeasured` とする。
