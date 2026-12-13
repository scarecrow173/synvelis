---
id: "DESIGN-sv659VerificationRedesign01"
type: "design"
status: "draft"
title: "Issue #659 Journal・Authorization 形式的検証再設計 — slice1-4 ledger/matrix"
created: "2026-11-26"
updated: "2026-11-26"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/659"
  changes:
    added:
      - type: "file"
        path: "docs/designs/issue-659-verification-redesign.md"
      - type: "file"
        path: "docs/test-specs/issue-659-verification-redesign.md"
      - type: "dir"
        path: "evidence/sv659/"
    modified:
      - type: "file"
        path: "docs/specs/formal-verification.md"
    deleted: []
    renamed: []
    moved: []
    generated: []
  implements: []
  implemented-by: []
  depends-on:
    - "POLICIES.md"
    - "docs/specs/formal-verification.md"
    - "evidence/sv601/verification.md"
    - "evidence/rf1014/verification.md"
  blocks: []
  supersedes: []
  superseded-by: []
  related:
    - "https://github.com/scarecrow173/synvelis/issues/601"
    - "https://github.com/scarecrow173/ruviform/issues/1014"
    - "https://github.com/scarecrow173/ruviform/issues/1015"
    - "https://github.com/scarecrow173/synvelis/issues/662"
---

# Issue #659 Journal・Authorization 形式的検証再設計 — slice1-4 ledger/matrix

## 1. 目的と境界

本書は `scarecrow173/synvelis#659` の slice 1 として、Issue #601 で導入された Journal・Authorization 検証を Property 起点で棚卸し、後続 slice が実装する representative proof・runner 分類・mutation 設計の基盤を定め、slice 2 の selective proof 結果、slice 3 の selective proof cost/mutation matrix、slice 4 の K-RJ-04 session proof boundary 再設計と selective proof Pass を同期したものである。上位の規範は `POLICIES.md` §6.1〜§6.6 と `evidence/rf1014/verification.md` であり、本書はそこから派生する製品固有の検証設計である。

slice 1 は設計と inventory に限定し、製品コード、proof harness、Property Test、`tools/run-formal-kani.mjs`、mise lane、CI/workflow を変更しなかった。slice 2 は selective runner interface と `K-RJ-03`/`K-RJ-04` の実走結果だけを同期し、slice 3 は低コスト proof 3 件の cost と 5 件の mutation matrix を同期した。slice 4 は K-RJ-04 に限定し、proptest-only test code を Kani codegen から外す test-only boundary と、illegal-transition error text の有限 static lookup への再設計を行った。bound、assume、unwind、状態数、acceptance gate、mise lane、CI/workflow は変更していない。`docs/specs/formal-verification.md` の最終的な Verification Specification 再構成と証跡/手順分離は `scarecrow173/synvelis#662` が担うため、本書はその構成を先取りせず、Issue #601 当時の spec と slice 1/2/3/4 で確定した設計判断を分けて記録する。

## 2. 入力正本と inventory の作り方

inventory の入力正本は次の通りである。

- `docs/specs/formal-verification.md` — Issue #601 の Property・bound・lane・tool-fit 評価。
- `evidence/sv601/verification.md` と `evidence/sv601/runs.jsonl` — slice 1/2 の verdict、Kani 環境断、mutation 証跡。
- `crates/synvelis-gateway/tests/formal_journal/main.rs` — gateway journal 14 件と Kani 3 件。
- `crates/synvelis-gateway/tests/formal_journal/wire.rs` — WireRequest 9 件。
- `crates/synvelis-gateway/tests/formal_journal/policy.rs` — GrantPolicy 12 件。
- `crates/synvelis-recording/tests/formal_journal.rs` — recording journal/CRC32/session 15 件と Kani 4 件。
- `tools/run-formal-kani.mjs` と `.agents/skills/verify-synvelis/SKILL.md` — 現行 lane の実行形状と verdict 語彙。

全件カバーの根拠は、上記 4 つの Rust test ファイルについて `#[test]` と `#[kani::proof]` に続く関数名を抽出し、件数を gateway journal 14、wire 9、policy 12、recording 15、Kani 7 と数えたことである。合計 50 件の Property/Example Test と 7 件の既存 Kani proof を対象にする。補助の machine-readable 対応表を `evidence/sv659/inventory.json` に置くが、判断を含む正本は本書である。

`evidence/sv601/verification.md` の Kani bound 要約には、現行コードと一致しない古い数値（例: payload 4 byte、CRC 32 byte、seq 1..=4）が残っている。現行 harness は `docs/specs/formal-verification.md` の表と一致し、gateway round-trip は固定 12 byte、nonzero-seq は任意 `u64` の非零 seq、CRC32 は固定 16 byte である。本書の matrix は現行コードと現行 spec を正本とし、sv601 evidence は実行結果・環境断・mutation の証跡として使う。

上記件数は slice 1 の棚卸し時点。現行件数は [inventory](../../evidence/sv659/inventory.json) の `counts` を参照する。K-RJ-02 は 1 契約行に 2 harness、K-GP-03 は 1 契約行に 4 harness を対応付ける。

## 3. 用語と判定軸

- **assurance 種別**: `Example Tested`（具体例）、`Property Tested`（生成検査）、`Bounded Exhaustive`（bound 内の尽きる検査）、`Model Checked`（状態/順序モデル）、`Theorem Proved`（数学的定理）を区別する。実行 verdict ではない。
- **必要保証**: `Required` は Issue #659 の受入に必要な保証、`Deferred` は今回の代表proofでは必須としないが後続で再評価する保証、`PT十分` は Property Test と具体境界で必要保証を満たすものである。
- **risk**: 破損時のユーザー影響・権限昇格可能性・検出困難性から `致命/高/中` に分類する。
- **現行 verdict**: sv601 時点の記録と、slice 1/2 で実施した `mise run test-formal` の結果を区別する。slice 1 では Kani を実走せず 2 pass・5 not_run の sv601 verdict を引き継ぎ、slice 2 では `K-RJ-03`/`K-RJ-04` だけを実走し、slice 3 では `K-GJ-02`/`K-GJ-03`/`K-RJ-03` を再実行した。not_run は証明成功でも失敗でもない。
- **局所証明の転用禁止**: 固定長・固定 kind・小 stream・test double 上で成功した proof を、可変長 payload、Chunk allocation、永続化 recovery、認可製品全体、Project 整合性の証明として扱わない。

## 4. 入力/状態領域プロファイル

matrix で使う領域 ID を先に定義する。

| ID | 入力/状態領域・assume・bound |
| --- | --- |
| D-GJ-RANDOM | gateway `replay` への任意 byte 列 0..=512、proptest 既定 256cases。assume なし。 |
| D-GJ-PAYLOAD | payload 0..=384 byte/record、stream 0..=8 record。cap は `MAX_PAYLOAD` exact/over の少数例で補う。 |
| D-GJ-MUT | encode 済み 1..=4 record stream に対し、record index・byte offset・非零 xor を生成して 1 byte 変異する。 |
| D-GJ-TRUNC/TAIL | encode 済み stream の切断点全域から 1 点、または 0..=48 byte の非 magic 末尾を生成する。 |
| D-GJ-SERDE | `JournalPayload` 全 6 variant。nested refs ≤32 chars、sets ≤4、state ≤256 byte。u128 tagged id は任意 u128。 |
| D-WIRE-JSON | JSON 深さ ≤4、container ≤8 child、文字列 ≤24 chars。通常識別子と forbidden key を混合する。 |
| D-WIRE-NEAR | required 5 field を持つ near-valid request に optional target/args/task/grant/idempotency_key を付ける。 |
| D-POL-SPINE | fresh `InMemoryPolicyStore`/`ManualClock`/`StaticOracle`/fixture `Gateway` を case ごとに構築。budget ≤5、commit 反復 ≤budget+2、64cases。 |
| D-POL-BUDGET | `DelegatedApply` budget 0..=5 または None、直列 commit、store counter を独立観測する。 |
| D-POL-SCOPE/CREATE/EFFECTS/DIMENSION | Exact scope、create defect、effects defect、grant dimension defect を構造化して生成する。ID 列以外の文字列・数値空間は全網羅しない。 |
| D-RJ-RANDOM | recording `replay_journal` への任意 byte 列 0..=512、proptest 既定 256cases。assume なし。 |
| D-RJ-PAYLOAD | 全 3 record kind。Chunk spans 0..=6、record 0..=8。span count cap と payload cap は concrete boundary test で補う。 |
| D-RJ-CRC | proptest は入力 ≤256 byte・分割点 ≤4。Kani は固定 16 byte・split ≤16。 |
| D-SESSION | `SessionState` 4 状態。遷移は 4×4 の有限全域、acceptance gate は 4 状態全域。 |
| K-STREAM44 | Kani stream 長 ≤44。`assume(len ≤ 44)`。K-RJ-01 の replay/crc loop には `unwind(40)`。全 `StopReason` は到達可能だが、recording の最小 valid frame は 45 byte であり、valid record decode 成功・非空 verified records・Chunk symbolic allocation は覆わない。 |
| K-FIXED12/8 | gateway round-trip は固定 12 byte payload、nonzero-seq は固定 8 byte payload。可変長 Vec allocation を避ける。 |
| K-FIXED-KINDS | recording round-trip は Checkpoint/Finalize のみ。Chunk の `Vec<JournalSpan>` を除外する。 |
| K-CRC16 | 固定 16 byte 任意入力、split ≤16、`unwind(24)`。 |
| K-SESSION4 | 4×4 pair と acceptance gate を concrete 展開、`unwind(8)`。bound ではなく有限全域。 |

## 5. ledger/matrix

各列は次の意味を持つ。「現行」は test/proof 名、実行種別、verdict、既存コストをまとめて示す。「領域」は入力/状態領域、assume、Bound、抽象化、除外、未証明領域をまとめて示す。個別セルの省略はなく、共通 profile ID を使う場合も §4 の定義が本書内にある。

### 5.1 gateway journal — Property/Example Test 14 件

| Property ID / test | 旧契約 | 現行検証・verdict・cost | 必要保証・risk・assurance | subject/境界 | 領域・除外・未証明 | 新検証案 |
| --- | --- | --- | --- | --- | --- | --- |
| GJ-P01 `replay_arbitrary_bytes_contract` | 任意入力で panic せず、stop closed、prefix_len≤len、CleanEnd iff 全検証、seq 0連番、prefix再replay CleanEnd | PT 256cases・Pass・秒級〜数十秒級 | Required・致命・PT + 代表BE | 製品 `replay` のみ。file/recovery は境界外 | D-GJ-RANDOM。512byte超・cap・recovery順序は除外/未証明 | K-GJ-01 を代表proofとして完走。PTとmutationは継続 |
| GJ-P02 `encode_frame_layout` | magic/version/reserved/seq/len/payload/crc32 layout | PT 256cases・Pass | PT十分・高・PT | 製品 `encode_frame` pure layout | D-GJ-PAYLOAD。cap exactは別test。全長網羅は未証明 | PT維持。K-GJ-02とcap例証で補完 |
| GJ-P03 `encode_seq0_replays_clean` | seq0 frameはpayload同一でCleanEnd | PT 256cases・Pass；slice3 K-GJ-02 Pass（VT 33.076668s・runner 104.125s） | Required・高・PT+BE(固定長) | encode/replayのみ | D-GJ-PAYLOAD。可変長・複数recordは未証明 | K-GJ-02を代表proofとして維持し、全長へ転用しない |
| GJ-P04 `encode_nonzero_seq_is_gap` | seq≠0の単一frameはSequenceGap・records空・prefix0 | PT 256cases・Pass；slice3 K-GJ-03 Pass（VT 24.030256s・runner 67.862s） | Required候補・高・PT+BE | encode/replayのみ | D-GJ-PAYLOAD。複数record欠番は未証明 | K-GJ-03を低コストproofとして維持 |
| GJ-P05 `encode_stream_roundtrip` | 連番streamが順序・payloadを保ちCleanEnd | PT 256cases・Pass | PT十分・高・PT | encode列+replay | D-GJ-PAYLOAD。9件以上・任意長は未証明 | 単record/seq規律BEの接続条件としてPT維持。全stream単一proofにしない |
| GJ-P06 `single_byte_corruption_never_verifies_past_it` | record k内1byte変異はk以降をintact化できない | PT 256cases・Pass。CRC除去mutationはexit101で期待Fail；slice3 M-GJ-CRC killed（mutant exit 101・49.787s、revert exit 0） | Required・致命・PT（mutation検証済） | 有効stream変異→replay | D-GJ-MUT。複数byte/悪意的再構成/大規模streamは未証明 | PT+mutationをRequired維持。固定小stream変異BEの費用を次slice評価 |
| GJ-P07 `truncation_is_torn_tail_or_boundary_clean` | record途中切断はTornTail、境界切断はCleanEnd、完全frameのみ検証 | PT 256cases・Pass | PT十分・高・PT | prefix切断 | D-GJ-TRUNC。FS喪失モデル合成は未証明 | PT維持。Recovery orderingへ接続条件を引き継ぐ |
| GJ-P08 `trailing_garbage_stops_at_boundary` | 有効stream後の非magic tailはframe境界で停止 | PT 256cases・Pass | PT十分・中・PT | replay末尾分類 | D-GJ-TAIL。magic一致後の複合破損は未証明 | PT維持。K-GJ-01の任意streamBEで補完 |
| GJ-P09 `journal_payload_serde_roundtrip` | 全6variantがserde_json無損失往復 | PT 256cases・Pass | PT十分・高・PT | serde boundaryのみ | D-GJ-SERDE。巨大/深いJSONとserde内部は未証明 | PT維持。Kani対象外判断を維持 |
| GJ-P10 `journal_payload_rejects_unknown_fields` | inner recordの未知fieldを拒否 | PT 256cases・Pass | PT十分・高・PT | serde boundary | D-GJ-SERDE。leaf variantは注入不可。serde内部は未証明 | PT維持。variant追加時にgenerator同期 |
| GJ-P11 `u128_tagged_id_serde_contract` | `<kind>-<32 lowercase hex>`往復、誤tag/malformed hex拒否 | PT 256cases・Pass | PT十分・中・PT | id serde | 任意u128。対象は3種id。他id種は未証明 | PT維持。id種追加時に対象追加 |
| GJ-P12 `encode_frame_over_cap_refused` | payload_len>MAX_PAYLOADでNone | PT 4cases・Pass | Example/PT十分・高・Example+PT | payload長gate | MAX+1..+64。cap超全長は未証明 | 具体境界を維持。BE対象にしない |
| GJ-P13 `encode_frame_at_cap_roundtrips` | payload_len=MAX_PAYLOADちょうどはroundtrip成功 | 固定例1case・Pass | Example十分・高・Example | exact boundary | 固定16MiB。cap超は別test | exact boundaryを維持 |
| GJ-P14 `saved_record_rejects_unknown_field` | SavedRecordの未知fieldを拒否し未注入はparse成功 | 固定例1case・Pass | Example十分・中・Example | `JournalPayload::Saved` serde | 固定record。他variantはGJ-P09/P10 | pin維持 |

### 5.2 gateway WireRequest — Property Test 9 件

| Property ID / test | 旧契約 | 現行検証・verdict・cost | 必要保証・risk・assurance | subject/境界 | 領域・除外・未証明 | 新検証案 |
| --- | --- | --- | --- | --- | --- | --- |
| GW-P01 `documented_forbidden_lists_stay_in_product` | documented forbidden keyは製品constから削られない | Just(())実質1case・Pass。token削除mutationはexit101で期待Fail；slice3 M-WIRE-TOKEN killed（mutant exit 101・10.408s、revert exit 0） | Required・致命・PT（mutation検証済） | wire scan表。serde内部は境界外 | D-WIRE-FORBIDDEN。製品側追加は許容。未記載keyの意味論は未証明 | test-local契約を維持。pure key scan分離後に有限key集合BE化 |
| GW-P02 `parse_never_panics_and_errors_are_closed` | 任意JSONでpanicせずErrは3分類に閉じる | PT 256cases・Pass。slice 43 で public explicit-state oracle Pass（524,397 row: forbidden 2^18 subset×2 base + 非object 12 + 構造射影 97） | Deferred BE・致命・PT必須 | `serde_json::Value`→`WireRequest`解釈 | D-WIRE-JSON。深い/巨大JSON、duplicate key、serde内部は未証明 | key scan・形状検査・serde結合を分離し、pure部分だけBE化 |
| GW-P03 `accepted_values_satisfy_allowlist_model` | 受理入力は独立allow-list modelを満たす | PT 256cases・Pass。slice 43 で public explicit-state oracle Pass（524,397 row・受理 23 row を独立 model 照合） | Required・高・PT+independent model | near-valid requestとtest-local model | D-WIRE-NEAR。逆方向の全JSON一致は未証明 | 独立modelを維持し、pure structural checkerへ分解してBE候補化 |
| GW-P04 `authority_fields_rejected` | top-level authority keyはSelfDeclaredAuthorityでfield echo | PT 256cases・Pass。token削除mutationは期待Fail；slice3 M-WIRE-TOKEN killed（mutant exit 101・10.408s、revert exit 0） | Required候補・致命・PT（mutation検証済） | top-level scan | 13key×任意JSON値。nested位置とwire外transportは未証明 | pure key scan抽出後、有限key×代表値BEを次slice評価 |
| GW-P05 `implicit_target_fields_rejected` | top-level implicit-target keyはImplicitTargetRejectedでfield echo | PT 256cases・Pass | Required候補・高・PT | top-level scan | 5key×任意JSON値。nested位置は未証明 | GW-P04と同じpure scan proofへ統合 |
| GW-P06 `authority_precedes_implicit_target` | 両方存在時はauthority拒否が優先 | PT 256cases・Pass | Required候補・高・PT | scan順序 | authority13×implicit5。serdeエラーとの全優先順位は未証明 | scan順序をpure coreで有限BE候補化 |
| GW-P07 `forbidden_keys_nested_under_args_not_rejected` | args配下の同名keyはtop-level拒否にしない | PT 256cases・Pass。slice 44 で public explicit-state oracle Pass（518 row: 18契約key × args subtree 5位置 + owned nested 12 site + 文字列値 leaf 11位置 + 優先順位/合成）。slice 45 で args schema 意味論を有限射影（bind seam 351 row）。slice 46 で args 深さを両 seam の深い有限射影へ拡張（204 row: wire 148 + bind 56、最深 schema path 7 segment） | PT十分・中・PT | top-level限定契約 | D-WIRE-NEAR+nested注入。slice 44 で位置の完全分割を有限射影。slice 45 で args schema 意味論を有限射影。slice 46 で深さ ≤8 edge/7 segment の有限射影。無制限の深さは未証明 | PT維持。top-level scan BEの境界外条件として記録 |
| GW-P08 `unknown_nested_keys_are_malformed` | capability/schema等の未知nested keyはMalformed | PT 256cases・Pass。slice 43 で public explicit-state oracle Pass（524,397 row・nested unknown-key 13 site 網羅） | Deferred BE・高・PT必須 | nested allow-list scan+serde | slice 43 で target×3 shape・consistency×5 kind を含む 13 site を網羅。args・未知タグの serde 判定・深さ/サイズ全域は未証明 | nested allow-listをpure structural checkerへ分離後にBE再評価 |
| GW-P09 `missing_required_keys_are_malformed` | required key欠落はMalformed | PT 256cases・Pass | PT十分・高・PT | serde shape validation | required keys有限集合。全欠落組合せは未証明 | PT維持。pure parse分離後に有限集合BEを再評価 |

### 5.3 gateway GrantPolicy — Property Test 12 件

| Property ID / test | 旧契約 | 現行検証・verdict・cost | 必要保証・risk・assurance | subject/境界 | 領域・除外・未証明 | 新検証案 |
| --- | --- | --- | --- | --- | --- | --- |
| GP-P01 `unbound_agent_gets_uniform_no_auth` | authority chain失敗は全8stageで一律 `no applicable authorization` | PT 64cases・Pass。full rig/caseで高め | Required・致命・PT→BE候補 | `authorize_agent` chain。store/oracle/clockは注入境界 | D-POL-SPINE+UNBOUND。durable store・並行revoke・全id/string空間は未証明 | pure判定coreとsnapshotを分離し、stage×defect有限行列をBE化 |
| GP-P02 `human_permitted_at_every_stage` | descriptor一致のtrusted humanは全stage/effects/commitでPermit・budget非消費 | PT 64cases・Pass | Required・高・PT→BE候補 | human短絡とdescriptor gate | trusted callerはAdapterSeal前提。caller attestation自体は未証明 | descriptor一致条件付き有限stage proofへ分解 |
| GP-P03 `descriptor_mismatch_denies_first` | descriptor mismatchはhuman短絡より先にdeny | PT 64cases・Pass；slice3 M-POL-DENY-ORDER killed（mutant exit 101・10.267s、revert exit 0） | Required・致命・PT→BE候補 | `evaluate_with`先頭gate | id mismatch/version driftの2形態。registry解決は未証明 | 有限id/version不一致モデルでBE化 |
| GP-P04 `delegated_apply_commit_spend_is_monotone` | DelegatedApply Commitは1permit=1unit・枯渇deny・store spend整合 | PT 64cases・Pass；slice3 M-POL-BUDGET killed（mutant exit 101・10.226s、revert exit 0） | Required・致命・PT→BE/Model候補 | budget状態とcommit評価。storeはatomic test double | D-POL-BUDGET。crash・並行commit・無限budgetは未証明 | 小さいbudget state machineをKani化し、revoke/commit並行性はTLA+判定へ |
| GP-P05 `preflight_and_deny_never_spend` | 非Commit/effects/Denyはbudgetを消費しない | PT 64cases・Pass；slice3 M-POL-BUDGET killed（直接検出は GP-P04。mutant exit 101・10.226s、revert exit 0） | Required・致命・PT | stage×entrypoint消費規則 | D-POL-BUDGET。commit fence原子性・例外中断は未証明 | GP-P04と同じstate machine proofへ統合 |
| GP-P06 `commit_entry_points_agree` | `evaluate_commit`と`decide(Commit)`は同じdecision/spend | PT 64cases・Pass | PT十分・高・PT | 2つの公開entrypoint | identical twin rig。並行store変更は未証明 | 公開API接続条件としてPT維持 |
| GP-P07 `decisions_stay_in_closed_set` | decisionは閉集合、deny reasonは契約13集合 | PT 64cases・Pass | PT十分・高・PT | decision出力 | DENY_REASONS literal pin。新reason審査は運用外 | literal pin維持。reason追加時は契約変更として同期 |
| GP-P08 `unresolved_or_uncovered_target_denies` | unresolved/scope外targetは全stageで`target outside grant scope` | PT 64cases・Pass | Required候補・致命・PT | target coverage+oracle resolution | Exact scope中心。Dynamic/Snapshot/relatedは未証明 | Exact membershipをpure scope algebraへ分離しBE。Dynamic関連はPT/別proof |
| GP-P09 `create_target_defects_deny` | create_within欠如/親未解決/親不許可/kind不許可はcreate拒否 | PT 64cases・Pass。slice 14 で finite representative bounded proof Pass | Required候補・高・PT+代表BE | create axis+owner constraint | 4 defect構造化。有限親/kind射影を証明。placement全形態・実project作成後状態は未証明 | pure `create_axis_denial` を BE 化し、公開 target/effects 接続は conformance を必須維持 |
| GP-P10 `effects_recheck_actual_resources_and_classes` | unsupported/disclosure/transfer/uncovered readは対応reasonでdeny | PT 64cases・Pass | Required候補・致命・PT | `ScopedEffects`照合 | 4 defect。covered/stray source固定軸。effect導出と全DataAccess組合せは未証明 | effect照合をpure coreへ分離し、resource/data-access algebraの代表BE候補 |
| GP-P11 `coverage_stable_under_repeat_and_dedup` | 重複resourceと反復評価でdecisionが変わらない | PT 64cases・Pass。slice 42 で public explicit-state oracle Pass（17,952 row × 3 eval × 8 stage） | Deferred BE・中・PT必須 | scope counter/dedup | reads重複+writes、非commit stage。dynamic max_members は {None,1,2} 代表射影のみ証明、他次元・Snapshot・related traversal は未証明 | 集合へ正規化できれば代数的proof候補。現行はPT+有限oracle |
| GP-P12 `grant_dimension_denies_stay_in_contract` | revoked/expired/superseded/capability/permissions/data_accessは対応reasonでdeny | PT 64cases・Pass | Required・致命・PT→BE候補 | grant dimension gate | 6 defect。clock/epochは決定的注入。連続時刻・並行更新は未証明 | 有限次元×境界前後clockでBE。clock連続域は単調性Propertyへ分離 |

### 5.4 recording journal/CRC32/session — Property/Example Test 15 件

| Property ID / test | 旧契約 | 現行検証・verdict・cost | 必要保証・risk・assurance | subject/境界 | 領域・除外・未証明 | 新検証案 |
| --- | --- | --- | --- | --- | --- | --- |
| RJ-P01 `replay_journal_arbitrary_bytes_contract` | 任意入力でpanicせず、prefix/seq/last_seq/CleanEnd/prefix再replay契約 | PT 256cases・Pass | Required・致命・PT+代表BE | 製品`replay_journal`のみ | D-RJ-RANDOM。512byte超・cap・FS統合は未証明 | K-RJ-01を代表proofとして完走。PT継続 |
| RJ-P02 `encode_record_layout` | magic/version/kind∈{1,2,3}/seq/len/payload/crc32 layout | PT 256cases・Pass | PT十分・高・PT | `encode_record` pure layout | D-RJ-PAYLOAD。span count飽和・cap exactは別test | PT維持。K-RJ-02とcap例証で補完 |
| RJ-P03 `encode_record_seq0_replays` | seq0 recordは全3kindで同一payloadに復元 | PT 256cases・Pass | Required・高・PT+BE(固定長kind) | encode/replayのみ | D-RJ-PAYLOAD。Chunk symbolic span count/Vec allocationは除外・未証明 | 固定長2kind BEを代表proof。ChunkはPT+cap境界+必要時harness分割 |
| RJ-P04 `encode_record_nonzero_seq_is_gap` | seq≠0の単一recordはSequenceGap・last_seq None | PT 256cases・Pass；slice3 M-RJ-SEQ killed（mutant exit 101・9.712s、revert exit 0） | Required候補・高・PT | encode/replay | seq任意非零。複数record欠番・録音側Kaniは未証明 | gateway側同型proofの実測を使い、録音側小harness追加を次slice評価 |
| RJ-P05 `appender_stream_roundtrip_and_seq_discipline` | JournalAppenderが連番採番し連結streamが順序・payloadを保つ | PT 256cases・Pass | PT十分・高・PT | Appender+encode/replay | D-RJ-STREAM。9件以上・resume接続は未証明 | 単record/seq規律の接続条件としてPT維持 |
| RJ-P06 `resumed_appender_frames_gap_as_fresh_stream` | resumed(n)はnから採番するがfresh replayではSequenceGap | PT 256cases・Pass；slice3 M-RJ-SEQ killed（mutant exit 101・9.712s、revert exit 0） | PT十分・高・PT（契約pin） | resumed appenderとfresh replay | start任意非零、record1..3。正しいresume手続きは未証明 | 現行契約pinを維持し、Recoveryモデルの前提にする |
| RJ-P07 `single_byte_corruption_never_verifies_past_it` | record k内1byte変異はk以降をintact化できない | PT 256cases・Pass。seq系mutation証跡あり | Required・致命・PT（mutation検証済） | 有効stream変異→replay | D-RJ-MUT。複数byte/媒体相関破損は未証明 | PT+mutation維持。小stream変異proofを費用評価 |
| RJ-P08 `truncation_is_torn_tail_or_boundary_clean` | record途中切断はTornTail、境界切断はCleanEnd | PT 256cases・Pass | PT十分・高・PT | prefix切断 | D-RJ-TRUNC。FS喪失/power-loss順序は未証明 | PT維持。Recovery orderingへ接続 |
| RJ-P09 `trailing_garbage_stops_at_boundary` | 有効stream後の非magic tailはrecord境界で停止 | PT 256cases・Pass | PT十分・中・PT | replay末尾分類 | D-RJ-TAIL。magic一致後の複合破損は未証明 | PT維持。K-RJ-01で補完 |
| RJ-P10 `crc32_incremental_matches_oneshot` | incremental Crc32とone-shot crc32が任意分割で一致 | PT 256cases・Pass；slice3 K-RJ-03 Pass（VT 234.04366s・runner 288.605s） | Required・高・PT+代表BE | crc32/Crc32のみ | D-RJ-CRC。256byte超・多数分割BE・暗号学的耐性は未証明/契約外 | K-RJ-03を代表proofとして完走。既知vectorと併用 |
| RJ-P11 `digest_fold_chain_is_deterministic` | raw foldとIntegrityDigest::foldが一致・hex固定16 lowercase | PT 256cases・Pass | PT十分・中・PT | digest fold/newtype/hex | values≤16。衝突耐性は契約外。全長chain証明は未証明 | PT維持。必要保証は決定性と用途分離であることを明記 |
| RJ-P12 `session_transition_agrees_with_require` | legal/requireが4×4で一致し合法は3 forward edgeのみ | PT 256cases・Pass | Required・高・PT+全域BE | session state machine | D-SESSION。上位操作列/crash/recoveryは未証明 | K-RJ-04をRequired proofとして完走。TLA+対象は上位順序に限定 |
| RJ-P13 `session_acceptance_gates_are_total` | registration iff Open、take verification iff Open/Closed | PT 256cases・Pass | Required・高・PT+全域BE | session state machine | D-SESSION。操作受付の文脈・副作用は未証明 | K-RJ-04に統合。上位workflowは別Property |
| RJ-P14 `chunk_record_over_cap_refused` | payloadがMAX_PAYLOAD超ならencode_recordはNone | 固定例1case・Pass | Example十分・高・Example | Chunk payload長gate | 30000 spans。u16=65535付近全境界は未証明 | 具体例を維持し、span count制約を明記 |
| RJ-P15 `chunk_record_at_cap_boundary` | 21844 spansはin-cap roundtrip、21845はover-cap拒否 | 固定例2case・Pass | Example十分・高・Example | Chunk exact boundary | 58+48n byte計算の2点。中間全nは未証明 | 具体境界を維持。BEへ拡大しない |

### 5.5 既存 Kani proof 7 件

| Property ID / harness | 旧契約 | 現行検証・verdict・cost | 必要保証・risk・assurance | subject/境界 | 領域・除外・未証明 | 新検証案 |
| --- | --- | --- | --- | --- | --- | --- |
| K-GJ-01 `replay_exact_len00_bounded` … `replay_exact_len44_bounded` | ≤44byte任意streamでGJ-P01相当の分類契約を長さ45分割。元の oracle と records 同一性を検査 | slice16 の44byte全契約、初回 replay 単独、走査上限候補、固定prefix候補は CBMC 300秒外部停止で NotRun。部分実走は slice16 evidence を参照 | Required・致命・Bounded Exhaustive(未完了) | 製品gateway replay。proof-only parser/CRC model なし | K-STREAM44。全45 shard の Pass 未取得。44byte超・cap近傍の有効payload・file/recoveryは未証明 | 長さ分割の coverage と実走済み領域を分離し、次は payload長固定と parse/allocation の接続条件を検証する |
| K-GJ-02 `encode_replay_roundtrip_bounded` | 固定12byte payloadのseq0 roundtrip | slice16 Pass・0 failed・VT 36.805035s・runner 82.35s・sync `bfbf6a35e8a5c4165df1f6dcfdbb51bfad818cbf`。historical slice3 は VT 33.076668s | Required・高・Bounded Exhaustive | gateway encode/replay | K-FIXED12。可変長・複数recordは未証明 | 最新の回帰は slice16 ledger。全長保証へ転用しない |
| K-GJ-03 `nonzero_seq_is_gap_bounded` | 固定8byte payload・任意seq≠0がSequenceGap | slice16 Pass・0 failed・VT 24.104198s・runner 69.63s・sync `bfbf6a35e8a5c4165df1f6dcfdbb51bfad818cbf`。historical slice3 は VT 24.030256s | Required候補・高・Bounded Exhaustive | gateway encode/replay | K-FIXED8-NONZERO。複数record欠番は未証明 | 最新の回帰は slice16 ledger。上位resumeへ転用しない |
| K-RJ-01 `replay_exact_len00_bounded` … `replay_exact_len44_bounded` | ≤44byte任意streamでRJ-P01相当の分類契約。長さを45 shardに分割し、各shardはbyte内容を完全に任意とする | slice15で Pass（15 class shardの補助 oracle を含む。詳細は verification.md） | Required・致命・Bounded Exhaustive | 製品recording replay | K-STREAM44。最小valid frame 45byte未満のため valid record decode成功・非空verified records・Chunk allocation・長大stream/cap/FSは未証明 | slice5の monolithic harnessは solver 未完了。slice15は動的slice長を harness 境界の固定長へ移し、short-input parser で decode_payload 未到達を明示した |
| K-RJ-02 `encode_replay_roundtrip_checkpoint_bounded` / `encode_replay_roundtrip_finalize_bounded` | Checkpoint/Finalizeの全field symbolic・seq0 roundtrip | Pass。slice6 proof execution head で Checkpoint VT 154.95334s/runner 201.913s、Finalize VT 211.01071s/runner 258.253s。baseline は CBMC status 15 の NotRun/infrastructure・proof execution sync `e68b3668ed86d05ec5467be6867c2e578861bd15`（PR head は docs/evidence-only descendant） | Required・高・Bounded Exhaustive | 製品recording encode/replay | K-FIXED-KINDS。Chunk/Vec<JournalSpan>/可変長は未証明 | kind 分割 2 shard を代表proofとして維持。ChunkはPT+cap例証で補完し、BEへ拡大しない |
| K-RJ-03 `crc32_split_equivalence_bounded` | 固定16byte・任意split≤16でincremental=one-shot | Pass・0/131 failed (1 unreachable)・slice3 Verification Time 234.04366s・runner wall-clock 288.605s・sync `34e69fb27774f41f6aded1a24320be90ffd7477a`（slice2: 282.0517s/310.115s） | Required・高・Bounded Exhaustive | 製品crc32/Crc32 | K-CRC16。16byte超・多数分割・任意長数学証明は未証明 | pass は K-CRC16 の内側だけの保証として記録。変更時は選択実行で再検証する |
| K-RJ-04 `session_transitions_exhaustive` | 4×4遷移とacceptance gatesを全網羅 | Pass・0/269 failed (4 unreachable)・Verification Time 5.1956944s・runner wall-clock 30.248s・sync `dbddb52f20d8a98e9f5a9d6e1a6571307cfb7659` | Required・高・Bounded Exhaustive(有限全域) | 製品session SM | K-SESSION4。上位操作列/crash/recoveryは未証明 | slice4 で完走。pass は有限全域の内側だけの保証として記録し、上位workflow/recoveryへ転用しない |

## 6. Journal Codec・CRC32・Session Transition の保証設計

### 6.1 必要保証と粒度

保証は 3 層に分ける。第 1 層は pure codec の byte 契約で、任意 byte 列の分類、encode/replay round-trip、sequence gap、破損以降の非検証を対象にする。第 2 層は数値境界で、gateway `MAX_PAYLOAD = 1 << 24`、recording `MAX_PAYLOAD = 1 << 20`、recording Chunk payload `58 + 48*n` byte、exact cap/over-cap を具体例で固定する。第 3 層は session の有限状態機械で、4×4 遷移と acceptance gate は全域証明できるが、上位の recording workflow や crash recovery は別の ordering property である。

代表的重要 Property は次の 5 件とする。選択理由は、いずれも製品の pure contract を直接検査し、現行 PT oracle と独立に bound を説明でき、かつ小さい実行予算で反復可能だからである。

1. `K-RJ-01` recording replay 分類契約 — journal 破損を安全側へ分類する中核。
2. `K-RJ-02` recording encode/replay round-trip — encode したデータが復元できる中核。ただし Chunk を除く境界を明示する。
3. `K-RJ-03` CRC32 分割同値 — incremental/one-shot の実装差を固定長で検査する。
4. `K-RJ-04` session transition exhaustive — 4×4 と gate が有限全域なので最も完全な保証を得られる。
5. `K-GJ-01` gateway replay 分類契約 — gateway journal の同型契約。`K-GJ-02`/`K-GJ-03` は既に pass 済みであり、代表性確認と回帰として維持する。

### 6.2 境界と実行予算

- Kani の budget は proof ごとに wall-clock 5 分、lane 全体 30 分を初期予算とする。これは実行計画であり、成功条件ではない。超過した場合は proof を弱めず、harness 分割・選択実行・並列度低下・環境増強の順で原因を切り分ける。
- `K-STREAM44` は全 `StopReason` の分類経路を含むが、recording の最小 valid frame は Finalize で 16+25+4=45 byte なので、valid record decode 成功と非空 verified records を含まない。したがって 44 byte proof の成功は malformed/truncated stream と空入力の分類保証であり、Chunk allocation 安全性、`MAX_PAYLOAD` 近傍、round-trip の証明ではない。
- 固定長 payload（12/8 byte）と固定 kind（Checkpoint/Finalize）は symbolic allocation を避けるための抽象化である。可変長・複数 record・Chunk は PT と concrete boundary test に残り、未証明領域として管理する。
- gateway cap は 16 MiB、recording cap は 1 MiB であり、値が違う。matrix と証跡で cap を一括りにしない。recording Chunk exact boundaryは 21844 spans が in-cap、21845 spans が over-capである。
- CRC32 は改竄検出のための integrity checksum であり、暗号学的衝突耐性を主張しない。`digest_fold` も決定的な integrity folding であり、SHA-256 等の content identity と混同しない。
- session proof が成功しても、ファイル作成、media sync、checkpoint append、commit 適用の順序は証明されない。これらは §8 の Recovery/ordering inventory で扱う。

slice 2 の selective proof 実走（sync `24d2e2a25291d4e8ec75c7f1ea41bad049421be5`）では、`K-RJ-03` が `VERIFICATION:- SUCCESSFUL`・0/131 failed・Verification Time 282.0517s で Pass した。runner wall-clock は 310.115s で、compile/loading を含むため verification time と区別する。`K-RJ-04` は solver が 300s 予算内に完了せず、10 分を超えた時点で invocation を外部停止した。反例や unwinding assertion は出ていないため、結果は Fail ではなく cause class `solver` の NotRun である。`format!` を含む illegal-transition error path が solver 入力を大きくしている可能性はあるが、完了ログがないため未確定として記録する。

これらの結果は保証範囲を広げない。`K-RJ-03` の Pass は固定 16 byte・split ≤16 の incremental/one-shot 同値だけを示し、任意長、3 以上の分割、暗号学的衝突耐性を示さない。`K-RJ-04` が将来 Pass しても、`SessionState` 4×4 と acceptance gate の有限全域だけを示し、上位 recording workflow や crash recovery を示さない。

slice 3 の selective proof 実走（sync `34e69fb27774f41f6aded1a24320be90ffd7477a`）では、低コストの 3 件がいずれも 300s の verification budget 内で Pass した。K-GJ-02 は Verification Time 33.076668s・runner wall-clock 104.125s、K-GJ-03 は 24.030256s・67.862s、K-RJ-03 は 234.04366s・288.605s である。runner wall-clock は compile/loading を含むため Verification Time と混ぜない。実行順は K-GJ-02、K-GJ-03、K-RJ-03 であり、cache 状態と環境差が残るため、historical baseline との差分から性能因果は断定しない。

これらの Pass の接続条件は限定的である。K-GJ-02 は固定 12 byte・seq0・単 record の GJ-P03 を補強するが、可変長、複数 record、full stream を証明しない。K-GJ-03 は固定 8 byte・単 record の任意非零 seq gap を示すが、複数 record 欠番や上位 resume を証明しない。K-RJ-03 は固定 16 byte・split ≤16 の RJ-P10 を示し、任意長、3 以上分割、暗号学的耐性を証明しない。上位 Journal/Recovery/製品全体契約を導くには、GJ-P05/RJ-P05 の stream roundtrip、resume/recovery ordering、Chunk/cap 境界、FS durability などの接続条件が残る。

slice 4 の selective proof 再設計（sync `dbddb52f20d8a98e9f5a9d6e1a6571307cfb7659`）では、K-RJ-04 が `VERIFICATION:- SUCCESSFUL`・0/269 failed（4 unreachable）・Verification Time 5.1956944s で Pass した。runner wall-clock は 30.248s、shell wall-clock は 32s であり、compile/loading を含むため Verification Time と区別する。selective invocation は `proofs::session_transitions_exhaustive` 1 件だけに解決された。

切り分けでは、まず proptest-only test code を `cfg(not(kani))` で Kani codegen 対象から外した。この boundary だけの GOTO symbol map では proptest の entry が 0 件だったが、proof は solver が 300s を超えても完了せず、runner elapsed 336.099s・exit 15 の NotRun だった。したがって proptest-only test code は compile/codegen 側の無関係境界であり、支配的な solver cost ではなかったと判定する。同じ map には `fmt` 738 entry、`format` 39 entry、`alloc` 1109 entry が残っていた。

次に `require_transition` の externally visible error text を変えず、illegal pair の message を 16 pair の finite static lookup から構成する形へ変更した。再設計後の GOTO symbol map は total 1603 entry、`fmt` 42 entry、`format` 0 entry、`alloc` 618 entry になり、proof は 5.1956944s で完走した。この対応から、支配要因は `format!` 経由の illegal-transition error construction が solver 入力へ入ることだったと記録する。proptest-only test code の除外は solver 支配因ではないが、無関係な test-only code を proof boundary から外す維持可能な整理として残す。memory は未計測であり、OOM killer や VM crash は今回観測していない。

### 6.3 保証制約の引き継ぎ

AC5/AC8 に対応する制約は次の通り matrix に固定する。固定長 proof の成功は固定長の保証、bounded stream の成功はその長さ以下の保証、Chunk を除いた proof は Chunk 非対象、session SM の成功は上位操作列非対象である。これらの制約を外した証拠がない限り、製品全体・任意長・永続化 recovery・RT 精度・Project 整合性の保証へ転用してはならない。

## 7. Authorization の分離案と Property 分類

### 7.1 責務分離

Authorization は次の 4 層に分離して検証対象を決める。現行コードをこの slice で変更する意味ではなく、検証の subject を分ける設計である。

1. **WireRequest 解釈層**: 入力 JSON から `WireRequest` を作る。caller/authority/implicit target を受け取らない、unknown nested key を拒否する、エラー分類を閉じる。副作用なし。
2. **bind/Operation 解釈層**: `WireRequest` と Gateway 文脈から `OperationRequest` を作る。caller は transport/auth context からのみ注入され、wire 入力が target/principal/project を偽装できない。
3. **純粋認可判定層**: immutable snapshot 化した grant/store/oracle/clock 入力、`OperationRequest`、approval policy から decision/effects/budget消費を計算する。ここが最も proof 適性が高い。
4. **外部 store/oracle/clock 層**: revocation、permit spend、resource resolution、時刻を供給する。durable store・並行更新・時刻源は副作用を持つため、単体BEではなく test double との conformance、PT、必要なら ordering model で扱う。

serde 結合部と外部依存を含む認可全体は直接 BE の対象にしない。slice 8 では製品コードを変更せず、局所的な production seam の抽出条件を §7.3 に定める。

### 7.2 Property 一覧と分類

| 分類 | Property | 理由 | 残留リスク |
| --- | --- | --- | --- |
| Required | Wire authority/implicit scan（GW-P01/P04/P05/P06） | 権限昇格入口であり、key集合と優先順位は有限 | args nested の意図的許容と serde 後段は別保証 |
| Required | 存在秘匿の一律拒否（GP-P01） | agent failure を漏らさないことが認可境界の核心 | durable store/並行revokeはtest double外 |
| Required | descriptor gate（GP-P02/P03） | trusted human短絡より先の安全条件 | descriptor registry解決自体は別契約 |
| Required | budget消費規則（GP-P04/P05） | 二重消費/無消費は権限・課金相当の重大欠陥 | crash/並行commitは別モデルが必要 |
| Required | grant次元拒否（GP-P12） | revoked/expired/superseded等の核心gate | 連続clockの全値ではなく境界代表 |
| Required候補 | scope/effects照合（GP-P08/GP-P10） | resource/data-accessの権限拡大防止 | Dynamic/Snapshotとeffect導出は pure core 外 |
| Deferred BE | parse closedness/受理model（GW-P02/P03/P08） | 重要だが serde_json 依存が大きい | pure scan分離後に再評価するまでBEなし |
| Deferred BE | coverage 冪等（GP-P11）、create defect（GP-P09） | §5.3 のとおり PT は必須とし、共有カウンタ・placement の抽出時に BE を再評価する | Dynamic の全域・全 placement は未証明 |
| PT十分 | nested args 非拒否、required 欠落、entrypoint 同値、closed decision set（GW-P07/P09、GP-P06/P07） | 生成検査・独立 literal pin・mutation・レビューで必要保証を満たす | 入力空間の完全網羅ではない |
| PT/統合 | bind/Operation解釈 | Gateway文脈・adapter metadata依存が大きい | wire-only proofではbindを保証しない |
| PT/conformance + Model候補 | 外部store/oracle/clock | durable状態と時間は副作用を持つ | test doubleと実storeの同値性は実装契約レビューに依存 |

Property 単位の正本は [Authorization boundary matrix](../../evidence/sv659/authorization-boundary-matrix.json) とする。GW-P03 は Required の独立受理 model/PT を維持し、Deferred は BE に限る。`Required` の局所 BE は後続 slice で実装・実走し、同等手法へ変更する場合も保証範囲と接続条件を明示する。`PT十分` は形式的証明の永久免除ではなく、残留リスクを管理する判断である。bind と外部依存は既存 ID を増やさず、関連 Property の接続プロファイルに記録する。

### 7.3 slice 8 Authorization boundary

**構造 scan は局所抽出できる。** `WireRequest::parse` が `serde_json::Value` から現在のオブジェクトだけを見せる借用 view を作り、同じ内部 scan を呼ぶ。scan はトップレベルの authority 表、implicit 表の順に現行表の順序で探索し、該当キーをそのまま返す。次に capability、capability.version、schema、schema.version、既知タグの target、既知タグの consistency の順に許可キーを確認する。未知・非文字列・欠落タグと非 object の型判定は従来どおり serde に残す。`args` は再帰走査しない。既存の `deny_extra_keys` / `allowed_target_keys` に別の呼出元があるため、既存呼出元の結果も維持する。

有限 proof はテスト側の契約キーごとの存在、両クラスの優先順位、値非依存を同一 production scan で確かめる（GW-P01/P04/P05/P06）。契約外キーは production 表に追加されうるため、独立 subset pin を完全一致へ変えない。公開 `parse` の分類・field echo・エラー優先順位と受理結果を PT で接続する。raw JSON の重複キー、深さ、allocation、internally tagged enum の変換はこの proof の対象外である。

**意思決定は局所抽出できるが、評価全体を単一 snapshot に置き換えない。** `evaluate_with` は descriptor、human 短絡、agent binding、grant 次元、target、effects、stage の順に評価する。production shell は到達した分岐でのみ `PolicyStore` / `ResourceOracle` / `PolicyClock` を呼び、各呼出時に得た不変の値を局所判定へ渡す。`authorize_agent` の binding 判定は ContextAuthorizer でも使う。時刻は task/permit、grant 次元、消費、消費失敗理由の各時点で採取されるため、一つの `now` に畳まない。epoch も現在の短絡条件でのみ参照する。

局所判定には、descriptor の ID/version と caller 種別、task/permit/grant の照合、grant の期限・epoch・集合関係、stage と approval policy に基づく消費要求を含める。`Arc<String>` は参照の同一性ではなく値で照合する。`String` の reason は既存の公開出力を生成する境界に残す。`BTreeSet` の有限射影は型・比較・部分集合の意味を保ち、結論を真偽値として harness に与えない。小さな ID と集合を production helper に渡すか、同じ production 演算で照合事実を求める。後者の場合の proof は照合後の判定に限り、射影と元の比較は別に検証する。Exact scope と effects の代表 BE は候補のままとし、Dynamic/Snapshot・関連グラフ・placement・effect 導出まで保証したとはしない。

capability membership では、slice 10 の実走で direct `BTreeSet` fixture が solver/resource budget に収まらなかったため、production shell は `BTreeSet` iterator を typed membership core `capability_ref_membership` へ渡す。Kani は同一 ID の要求版・異版を持つ有限 iterator 射影の全 4 subset を実 `CapabilityRef` 値等価で検証し、実 container shell は deterministic test で接続する。この射影は `BTreeSet` 構築・node 探索・iterator 完走を証明しない。走査は線形になるが、grant capability 集合は小さく、意味は exact equality のままとする。container 内部の保証を主張しない。

Commit の pure seam は「消費要求なし」または「対象 grant に対して原子的な消費を要求」を決めるところまでである。別の seam で store 内の現レコードに対する再検証とカウンタ遷移を判定し、呼び出しただけで消費成功とはみなさない。production shell は `try_consume_apply` の観測結果を decision に反映し、失敗時の fresh read と理由の順序を保つ。`None` budget の飽和加算、store の fail-closed、durable 記録との順序、project commit/revoke fence は別境界である。`Arc<dyn …>` を除いた harness の Pass でこれらを代用しない。

後続実装は (1) scan と `Value` 接続、(2) 判定 helper と短絡・理由の接続、(3) 消費要求と store 内遷移・公開 API の接続、(4) bind と実依存の conformance、の単位で検証する。各 Required proof は production と同じ helper を通し、同じ入力の成功側も到達可能と示す。次に独立 oracle の mutation、revert、post-revert を採取する。抽出すると評価順序や比較を維持できない箇所は PT/conformance または ordering model の対象に残し、Required BE の代替 Pass にはしない。proof と探索 spike を別に記録し、timeout は Pass にせず、peak memory を取得しなければ未計測と記録する。

### 7.4 slice 9 Authorization wire scan

`WireRequest::parse` は object の `contains_key` を `scan_top_level_keys` に渡す。helper は分類と一致キーを `TopLevelScanRejection` で返し、公開エラーの組み立て、nested allow-list、serde 変換は `parse` に残す。結合テストの harness が製品実装を呼べるよう、helper と分類型のみ `#[doc(hidden)]` で公開する。

`wire::proofs::top_level_authorization_scan_bounded` は独立リテラル 13 + 5 キーの全 `2^18` 部分集合で、無該当・authority のみ・implicit のみ・両クラス競合の分類と、該当クラスで先頭のキーを検査する。helper の型に JSON 値がなく、実 `Map` 接続の値非依存は公開 `parse` の PT で確認する。任意文字列集合との同値性、raw JSON、深さ、allocation、serde の internally tagged enum 変換、nested allow-list、`args` の意味論は proof 対象外である。

復元後の最終 code head で局所 Required BE は Pass。Kani Verification Time は 79.09208 秒で、300 秒の予算内だった。runner 124.449 秒とシェル 127 秒は起動・コンパイルを含む。ベースラインと最終実走の時間差は設計変更による高速化を示さない。走査順を逆転した変異を Kani と公開 PT が検出し、復元後に両方が Pass した。詳細は [slice 9 の証跡](../../evidence/sv659/verification.md#slice-9-authorization-wire-scan) を参照する。GrantPolicy、Recovery、K-RJ-01/K-GJ-01 の分解、runner の原因分類と peak memory 計測は本 slice に含めない。

### 7.5 slice 10 GrantPolicy の局所判定

単位 (2) の GP-P01/P02/P03/P12 を、descriptor gate、binding chain、grant 次元の三つの境界に分ける。`evaluate_with` は従来の順序で境界を呼び、公開 decision/reason を生成する。binding の store lookup と grant 次元の epoch lookup は短絡時に実行しない。`authorize_agent` の既存呼出元は同じ binding 判定を使い、消費時と消費失敗時の再読取は変更しない。

有限入力は [境界定義](../../evidence/sv659/slice10-grant-policy-boundary.md)、独立 oracle と公開入口への接続は [検証仕様](../test-specs/issue-659-verification-redesign.md#slice-10-grantpolicy-の検証)、再実行結果は [実走証跡](../../evidence/sv659/verification.md#slice-10-grantpolicy-の局所判定) に記録する。stage/effects の差は局所判定ではなく公開入口で検査する。局所判定の結果は scope/effects の exact BE、budget の store 遷移、bind/serde、外部依存との conformance、永続化、並行更新、Recovery、認可全体には適用しない。

GP-P12 の単一 harness は型付き集合を事前に構築しても予算内に完走しなかった。後続実装では、型付き集合を比較する三つの述語と、最初の拒否理由を選ぶ順序判定を分ける。`grant_dimension_denial` は各述語を遅延評価として順序判定に渡すため、先行する条件で拒否した場合は後続の集合比較を行わない。epoch の取得と消費失敗時の再読取も従来どおりである。局所 proof と公開入口の接続 PT は、合成全体の形式証明を代替しない。上位の GP-P12 は Required / NotRun のままとする。

### 7.6 slice 11 GrantPolicy の budget 消費

単位 (3) は、commit 判定が消費を要求する条件と、store 内の現レコードに対する再検証・counter 遷移を別の境界に分ける。`stage_gate_action` は stage・approval・preflight の枯渇 snapshot から、`PermitForStage`、`Deny`、`ApprovalRequired`、または対象 grant への `ConsumeApplyUnit` のいずれかを返す。`DelegatedApply` の `Commit` だけが消費要求であり、`RequestApply` は消費せず、非 commit/effects 側 stage も消費しない。

store 側の `apply_consumption_transition` は、write lock 内で再読取した現レコードの revoked・期限・epoch ceiling・budget を再検査し、成功時だけ `consumed_applies` の次値を返す。`InMemoryPolicyStore::try_consume_apply` は返された次値を同じ write lock 内で commit するため、「消費 API を呼んだ」ことと「counter が遷移した」ことを混同しない。`None` budget はこの bounded proof 内では飽和せず次へ進む入力として扱い、全 `u64` の飽和加算責務・durable 記録順序・crash/並行 commit・Recovery には拡大しない。

有限入力、独立 oracle、公開入口への接続は [検証仕様](../test-specs/issue-659-verification-redesign.md#slice-11-grantpolicy-の-budget-消費) に記録する。実行結果・mutation/revert は [実走証跡](../../evidence/sv659/verification.md#slice-11-grantpolicy-の-budget-消費) に記録する。

### 7.7 slice 12 Authorization bind / external dependency conformance

単位 (4) は新規 Kani proof を追加しない。`Arc<dyn ...>`、store lock、filesystem、wall clock を pure core へ写すと公開契約ではなくなるため、本単位は公開入口の conformance と既存 selective proof regression で検証する。対象は二つの connection profile であり、Property ID は増やさない。

- `bind_operation`: 公開 `parse_wire` → `Gateway::bind` を通し、adapter が attest した principal/origin/adapter が wire の lookup key や payload と混同されないこと、domain が registered descriptor 由来であること、target shape/kind、domain 別 consistency、schema validation、task/grant の型付けを独立した handwritten expectation table と照合する。bind は task/grant を lookup key として型付けするだけで、存在や権限を解決しない。
- `external_dependencies`: `GrantPolicy` を instrumented store/oracle/clock spy で観測し、短絡時に未到達依存を呼ばないこと、proactive permit → grant → lazy epoch → exact resource oracle → atomic spend の順序、commit 成功時の fresh re-read なし、spend 失敗時の fresh grant/epoch 再読取、preflight 非消費を scripted trace で照合する。oracle は個別 resource facts のみを観測し、全体 snapshot の事前取得は production seam にも test double にも存在しないことを trace で確認する。
- store equivalence: `InMemoryPolicyStore` と `FilePolicyStore` に同一の小さい順次 script（miss/hit、issue/revoke task/permit/grant、epoch advance、consume success、revoked/expired/superseded/budget-exhausted failure）を与え、observable trace/state を比較する。`FilePolicyStore` は close/reopen 後も同じ observable state を返す。
- oracle/clock: 小さい project fixture の `ProjectOracle` facts を handwritten expectation と独立 twin `StaticOracle` に照合する。`ManualClock` は deterministic scripted instants、`SystemClock` は smoke/type integration のみで、外部時計源の単調性は主張しない。

有限入力と接続条件は [検証仕様](../test-specs/issue-659-verification-redesign.md#slice-12-authorization-bind--external-dependency-conformance)、実行結果は [実走証跡](../../evidence/sv659/verification.md#slice-12-authorization-bind--external-dependency-conformance) に記録する。本 slice の Pass は認可全体、scope/effects exact bounded proof、serde/raw JSON、transport 認証、実 executor、FS crash、append/fsync fault、並行 revoke/commit、project fence、durable ordering、Recovery model、時計源の単調性には拡大しない。

### 7.8 slice 13 Exact scope/effects representative bounded proof

slice 13 は GP-P08/GP-P10 のうち Exact scope と effect scope 判定の局所 core を production seam へ分離する。対象は単一 target の Known/Unresolved × Exact membership、および unsupported/read/write/delete/create/disclosure/provider transfer の有限 truth table である。入力境界は GP-P08 が 8 stage・単一 resource・関連なし、GP-P10 が四欠陥＋正例・resource 最大2・transfer 0/1・RequestApply/Commit に固定する。

production では `exact_resource_membership` が typed iterator 射影、`exact_fact_coverage` が Known flag × membership boolean、`scoped_effects_denial` が unsupported → read/write/delete → create → disclosure → provider transfer の fail-closed 順序を持つ。`GrantPolicy::coverage_with_facts` と `check_effects` はこの seam を呼び、Exact shell だけを差し替える。Dynamic/Snapshot、related graph closure、create/placement の GP-P09、effects 導出全域はこの slice の proof 対象外である。

### 7.9 slice 14 create target representative bounded proof

slice 14 は GP-P09 の create axis を production seam へ分離する。対象は単一 create target、親 Known/Unresolved、親制約 `Any`/`OneOf` の有限射影、kind 許可/不許可の有限射影、`create_within` 欠如・親未解決・親不許可・kind 不許可・正例である。入力境界は既定どおり placement 全形態と実 project 作成後状態を除外する。

production では `create_axis_denial` が create axis 有無 → 親解決 → 親許可 → kind 許可 → placement の fail-closed 順序を持ち、`resource_kind_membership` が kind の typed iterator 射影を担う。`GrantPolicy::check_create` は target-based create と effect-based create の両方から同じ seam を呼ぶ。`CreateAxisDenial` は proof 内部の順序検査用で、公開 reason は全欠陥で `creation outside grant constraints` に固定し、non-disclosure 契約を弱めない。

Kani proof は no-placement 射影の有限 truth table、欠陥 precedence、lazy short-circuit、成功側到達を対象とする。placement 必須時の range 欠如は公開 conformance で fail-closed を接続するが、range 端点・型不一致・args-derived/typed placement の全データ接続は未証明に残す。現行 fixture capability は placement args を持たず schema が unknown field を拒否するため、malformed args を public bind 経路へ注入する conformance は Unsupported とする。

実 `BTreeSet` 構築を直接 solver に入れる設計は採用しない。Kani 0.68.0 では `BTreeSet::from_sorted_iter` または enum 直接 codegen が infrastructure ICE になることを確認したため、typed finite projection proof と deterministic container shell connection に分離する。`BTreeSet` internals/iterator completeness を証明済みとは記録しない。prepared effects の接続は recording `PrepareAuthorizer` が production `PrepareEngine` の渡す実 `PreparedEffects` と facts oracle を記録し、実 `PreparePolicy` へ委譲する公開経路 conformance で行う。


### 7.10 slice 41 Authorization explicit-state/property oracle

slice 41 は GP-P08/GP-P10 の公開合成を、局所 pure core の Kani proof とは別の deterministic finite explicit-state oracle で接続する。atomic action は immutable な store/oracle/clock snapshot に対する 1 回の完全な `GrantPolicy::evaluate_effects` とし、action 内に budget/revoke/store mutation は interleave しない。観測は最終 decision/reason、closed decision set、RequestApply の非消費である。

有限状態は Exact scope mask 2 resource、target resource の member A/member B/known outside/unresolved 4 値、read/write/delete 各 position の absent/member A/member B/known outside/unresolved、unsupported flag、ExternalDisclosure presence × grant allowance、ProviderTransfer presence × grant allowance とする。合計 64,000 row を handwritten truth table と照合する。oracle は `scoped_effects_denial` や `exact_resource_coverage` を呼ばず、production の target → effects → stage gate 順序に従い target preflight 優先、effects 内の unsupported 支配、scope fail-closed、data-access 許可不足、正例到達を独立に計算する。

残り Deferred property の atomic action も固定する。GP-P11 は 1 回の完全な evaluation と repeat action の順列、GW-P02/GW-P03/GW-P08 は immutable `serde_json::Value` 1 個に対する 1 回の完全な parse である。これらの有限射影は [slice 41 boundary](../../evidence/sv659/slice41-authorization-explicit-state-boundary.md) に記録し、serde internals、raw JSON duplicate keys、deep/huge JSON、Dynamic/Snapshot、related graph、effect 導出、budget/revoke 並行性、liveness、製品全体保証は除外する。

### 7.11 slice 42 GP-P11 repeat/dedup explicit-state oracle

slice 42 は GP-P11（`coverage_stable_under_repeat_and_dedup`）を、slice 41 と同じ公開 seam（`GrantPolicy::evaluate_effects`）の deterministic finite explicit-state oracle で接続する。atomic action は immutable な store/oracle/clock snapshot に対する 1 回の完全な evaluation であり、action 内に budget/revoke/store mutation は interleave しない。repeat は action 同士の順列で、action 内へ mutation を挟まない。

有限状態は scope 11 行（Exact mask 8 + Dynamic `max_members` ∈ {None, 1, 2}、いずれも kinds={Source}・include_future=true の代表射影）× target 17 行（`ResourceSet` id 列 16 + None-target runtime control 1）× effect 96 行（read 6 × write 4 × delete 4）とする。`ResourceSet` target は fixture capability に存在しないため、公開 `schemas_mut`/`register_capability` seam で test-only capability `synvelis.test.bulk-note` を登録し、real `parse_wire` + `bind` で重複を保持した `OperationTarget::ResourceSet.resources` を作る。各 row は dedup 済み入力・重複入力の 1 回目・2 回目の 3 evaluation を 8 stage で行い、合計 17,952 row × 3 × 8 = 430,848 evaluations を handwritten expectation と照合する。oracle は production の coverage helper を呼ばず、dedup 済み touched 集合上で static coverage と Dynamic `max_members` cap を独立に評価する。Dynamic counter は 1 evaluation 内で target と effects に共有されるため、target+effects 合算で cap を超える row が counter 合成を証明する。

row ごとに repeat stability（重複入力の 2 回評価の一致）、dedup invariance（重複入力と dedup 済み入力の target 側・effects 側の一致）、handwritten expectation との decision 一致を確認し、Commit stage の permit は evaluation あたり正確に 1 budget unit、他 stage は 0 消費を `ObservedStore::spend_calls` で観測する。mutation negative control は `ScopeCounters::counted` の dedup guard を外す変異で、`max_members: Some(1)` の重複 member row が偽の `Deny` を返すことを oracle が検出することを要求し、検出後は byte exact revert する。

この Pass を Dynamic `max_members` 以外の次元（owners/range/include_future/move_args）、Snapshot、related graph traversal、複数 resource cardinality の全域、creates/placement、effect 導出、real prepared effects、serde/Value internals、budget/revoke 並行性、liveness、製品全体保証へ転用しない。`check_resources` 内の `visited` set は性能上の詳細であり、decision に効く dedup は `ScopeCounters::counted` である。詳細は [slice 42 boundary](../../evidence/sv659/slice42-coverage-dedup-explicit-state-boundary.md) を参照する。

### 7.12 slice 43 GW-P02/GW-P03/GW-P08 serde parse explicit-state oracle

slice 43 は GW-P02/GW-P03/GW-P08 の serde parse residual を、公開 seam `WireRequest::parse(&serde_json::Value)` の deterministic finite explicit-state oracle で接続する。atomic action は immutable な `serde_json::Value` 1 個に対する 1 回の完全な parse であり、GW-P03 は受理行に test-local 独立 `model_allows` を 1 回照合する。action 内に parse 以外の状態遷移・I/O はない。

有限状態は非 object トップレベル 12 row、forbidden-key 2^18 subset × 2 base（適合 request と required `project` 欠落の serde 不通過 base）= 524,288 row、構造射影 97 row（required 除去・leaf 型・optional presence・consistency 5 kind・target 3 shape・serde#2123 wrong-position key・未知キー注入 13 site・最小 forbidden object 6）の合計 524,397 row である。handwritten expectation は `Ok`/`Malformed`/`Authority(field)`/`ImplicitTarget(field)` の閉じた 4 分類で、`Err` が契約 3 variant 以外なら即座に失敗する。未知キー注入は `top-level`/`capability`/`capability.version`/`schema`/`schema.version`/`target`×3 shape/`consistency`×5 kind の 13 site を全て `MalformedRequest` と確認する。

oracle は `model_allows` の `target` null 取り扱いの潜在的精度不足を初回実行で検出し、serde の `Option` absent 意味論に合わせて test-local model のみを修正した（production 変更なし）。`capability`/`schema`/両 version は serde `deny_unknown_fields` が通常 struct に効くため scan なしでも Malformed になるが、`target`/`consistency` は internally tagged enum で serde#2123 により明示 scan が唯一の強制点であり、wrong-position key 行がその穴を直接検査する。mutation negative control は top-level scan bypass・nested scan bypass・`deny_unknown_fields` 除去の 3 mutant で、いずれも oracle が検出し byte exact revert 後に再 Pass する。

この Pass を raw JSON bytes、duplicate keys、深い/巨大 JSON、serde/Value internals、allocation failure、args semantics（presence 以外）、serde 変換の双方向等価、受理 model の逆向き含意、budget/revoke 並行性、liveness、製品全体の parse/authorization 保証へ転用しない。詳細は [slice 43 boundary](../../evidence/sv659/slice43-wire-parse-explicit-state-boundary.md) を参照する。

### 7.13 slice 44 GW-P07 forbidden-key position explicit-state oracle

slice 44 は GW-P07（`forbidden_keys_nested_under_args_not_rejected`）と top-level 限定分類契約の補完境界を、公開 seam `WireRequest::parse(&serde_json::Value)` の deterministic finite explicit-state oracle で接続する。atomic action は slice 43 と同じく immutable な `serde_json::Value` 1 個に対する 1 回の完全な parse であり、GW-P03 は受理行に test-local 独立 `model_allows` を 1 回照合する。action 内に parse 以外の状態遷移・I/O はない。

有限状態は契約キー全 18 件（authority 13 + implicit target 5 の test-local literal）の位置分割である。`args` subtree 5 代表位置（`args.child`/`args.grandchild`/`args.great-grandchild`/`args.array-element`/`args.array-root`）× 18 = 90 row は全て受理を期待し、payload を 6 種の JSON 形状で回転させて値非依存を示す。製品管理の owned nested object 12 site（`capability`/`capability.version`/`schema`/`schema.version`/`target` 既知 shape/`consistency` 既知 kind）× 18 = 216 row は全て `MalformedRequest` を期待し、`Err` variant が `Authority`/`ImplicitTarget` なら行 mismatch で即失敗するため nested 分類漏洩を直接検査する。文字列値 leaf 11 代表位置 × 18 = 198 row は契約がキー位置のみを対象とすることを示して受理を期待する。優先順位・合成 14 row は top-level singleton 分類、top-level 分類が args/nested に優先する順序、nested deny が args 不透明性と独立に発火すること、未知 tag 位置、args 不透明性が malformed request を救済しないこと、非文字列 leaf、複数深さ同時 args を確認する。合計 518 row であり、`position_sites` BTreeSet で 34 site の完全一致到達を要求する。

matrix が名指す再帰 scan を mutation 候補として採用し、nested authority 分類漏洩・args 再帰 scan・nested scan bypass の 3 mutant を実行していずれも oracle が検出し、byte exact revert 後に再 Pass する。

この Pass を任意深さ・任意形状の args、`Gateway::bind` の args schema 解釈、raw JSON bytes、duplicate keys、深い/巨大 JSON、serde/Value internals、allocation failure、受理 model の逆向き含意、budget/revoke 並行性、liveness、製品全体の parse/authorization 保証へ転用しない。詳細は [slice 44 boundary](../../evidence/sv659/slice44-forbidden-position-explicit-state-boundary.md) を参照する。

### 7.14 slice 45 args schema semantics explicit-state oracle

slice 45 は slice 44 GW-P07 row が名指した残存「`Gateway::bind` での args schema semantics」を、2 つの公開 seam の deterministic finite explicit-state oracle で接続する。`bind_args::args_schema_validate_explicit_state_oracle` は `ValueSchema::validate(path, &Value)` を、`bind_args::bind_args_schema_explicit_state_oracle` は `Gateway::parse_wire` + `Gateway::bind` を atomic action とし、action 内に I/O・時刻・乱数はない。

oracle 1 は全 10 `ValueSchema` variant の代表 bounds と bounded composition（object/array/optional/time-range の合成と first-error ordering）で 221 row を構成し、各行は `Result<(), GatewayError>` を `SchemaViolation` の `path`/`reason` 文字列と typed error まで完全一致で照合する。`Array` の `max_len` が item 検査に先行する ordering、`String` の char 数長さ、`Optional` の null=absence、`TimeRange` の domain tag 必須と余剰 member 無視、`Object` の sorted 順 first-error を含み、全 variant の受理側・拒否側到達を BTreeSet で要求する。

oracle 2 は 130 row で、schema selection（requested version 駆動の validate と Incompatible/Unsupported/Unknown の各失敗）、pipeline ordering（capability→availability→schema resolve→compat→project→target→consistency→args validate→task/grant/idempotency の各前段が args 段に先行し、args 段が参照構築に先行）、args presence/shape、fixture semantics（add-note/transport/create-source/source-notes/render-export）、test-local variant matrix（全 variant が bind 経路で到達）、disabled control、dedicated Ok field assertion で構成する。`Err` code は閉じた集合に `BTreeSet` 完全一致で pin し `"unlisted"` を禁止し、Ok 行では args verbatim・requested ref echo・trusted caller/ref pass-through を確認する。row 数は両 oracle とも `assert_eq!` で pin する。

matrix の max_len 除去・deny_unknown 無効化・bind の validate skip の 3 mutant を実行していずれも oracle が検出し、byte exact revert 後に再 Pass する。選択 Kani として bind pipeline の局所 pure decision 2 件（`SchemaRef::is_compatible_with` の bounded symbolic domain、`Consistency::allowed_in` の 5×5 全行列）を `bind_args::proofs` に追加し、非変異 head で Pass を記録する。

この Pass を任意深さ・任意形状の args、args の業務意味、`invoke`/authorization/executor、budget/revoke 並行性、liveness、製品全体の parse/bind/authorization 保証へ転用しない。詳細は [slice 45 boundary](../../evidence/sv659/slice45-args-schema-explicit-state-boundary.md) を参照する。

### 7.15 slice 46 args depth bounded projection explicit-state oracle

slice 46 は slice 44/45 が名指した残存「任意深さの args」を、両方の公開 seam にわたる深い有限射影として deterministic explicit-state oracle で固定する。`wire::wire_args_depth_explicit_state_oracle` は `WireRequest::parse(&serde_json::Value)` を、`bind_args::args_depth_explicit_state_oracle` は `ValueSchema::validate`（section A）と `Gateway::parse_wire` + `Gateway::bind`（section B）を atomic action とし、action 内に I/O・時刻・乱数はない。

wire oracle は 148 row で、18 契約 key を `args` 以下の深部 7 site（純粋 object chain 4/6/8 edge・object↔array 混在 2 種・`args` root からの 4 段 array・幅 8 sibling + 深い chain）に KEY として置いた 126 row（全受理・payload 6 種回転）、契約 key 文字列の深い値位置 18 row（契約は top-level KEY のみ対象として受理）、優先順位/合成 4 row（top-level 分類が深い args に優先・nested deny の独立発火・serde 妥当性の維持）で構成し、`position_sites` BTreeSet で 11 site の完全一致到達を要求する。

bind_args oracle は validate 45 row + bind 11 row。validate は深い合成 schema `args.env.items[i].opt.deep[j].{flag,leaf}`（最深 path は `args` 以下 7 segment）と純粋 object 6 edge chain `args.a.b.c.d.e.f` で、受理 8・deep schema 違反 26・first-error ordering 6・pure chain 違反 5 を `SchemaViolation` の `path`/`reason` 文字列まで完全一致で照合し、深さで変わるべきでない semantics（sorted 順 first-error・配列 index 順・`Optional` の null=absence・`deny_unknown` の宣言外非降下・open object extra の受理）を深い位置で再確認する。bind は同じ深い args を test-local `synvelis.test.args-deep` capability 経由で公開 pipeline に通し、受理 3 行で verbatim echo・args 段違反 8 行で同一 violation path の公開到達を確認する。row 数は全 oracle で `assert_eq!` pin。

matrix の schema.rs 3 mutant（`Array` 要素 path の index 除去・`Optional` の null 委譲・`Object` field 反復逆転）を実行していずれも depth oracle が検出し、byte exact revert 後に再 Pass する。wire 側の mutation 補完は slice 44 `M-SV44-GW-ARGS-RECURSIVE-SCAN` が同一 code path を深さ非依存で既に証明するため本 slice では schema 側に限定する。選択 Kani regression として `bind_args::proofs`（2 harness）と `wire::proofs`（1 harness）を非変異 head で実行し Pass を記録する。

この Pass を無制限の深さ・形状の args（wire 側は深さ ≤8 edge・schema 側は 7 segment/6 edge の有限射影のみ）、args の業務意味、`invoke`/authorization/executor、budget/revoke 並行性、liveness、製品全体の parse/bind/authorization 保証へ転用しない。詳細は [slice 46 boundary](../../evidence/sv659/slice46-args-depth-explicit-state-boundary.md) を参照する。

## 8. Recovery・操作順序の inventory と必要性判定

### 8.1 状態 inventory

Recovery の ordering を判定するには、少なくとも次の状態を区別する必要がある。ここでは製品コードを変更せず、観測済み契約から状態名だけを固定する。

- media bytes と media sync 完了フラグ。
- journal byte stream、intact prefix、last checkpoint position、appender `next_seq`。
- checkpoint record の append 完了、journal sync 完了、directory sync 完了。
- commit 適用中/適用済み、`applied_commits` entry、`commit-manifest.json`、`commit.json`。
- session state（Created/Open/Closed/Finalized）と take registration/verification acceptance。
- recovery scan が選ぶ durable frontier と、frontier 以降の torn tail/invalid tail。

### 8.2 crash point inventory

| crash point | 直前/直後の区別 | 期待する回復契約 |
| --- | --- | --- |
| CP1 media write後・media sync前 | bytesが安定していない可能性 | そのmediaに依存するcheckpointはdurable扱いしない |
| CP2 media sync後・checkpoint append前 | mediaはあるがjournal記録なし | checkpointを発明せず、frontierは進めない |
| CP3 checkpoint append中/append後・journal sync前 | torn tailまたは未耐久record | replayがintact prefixまでに限定される |
| CP4 journal sync後・dir sync前 | recordはあるがnamespaceが不安定 | platform可能範囲でdir syncし、不能環境は証拠へ記録 |
| CP5 commit副作用後・manifest更新前 | 副作用とidempotency記録がずれる | 再起動後に二重適用しない、または未適用として安全に再開できる |
| CP6 manifest後・commit.json/applied_commits更新前 | 観測可能な完了表示と再実行記録がずれる | commit完了の表示と再実行防止が矛盾しない |
| CP7 session close/finalize中 | state遷移と永続化の順序 | illegal transitionやfinalize済み操作の受付をしない |

### 8.3 ordering property inventory

1. checkpoint は依存する media sync 完了後にのみ durable frontier へ入る。
2. durable frontier は単調にのみ進み、corruption/torn tail を跨がない。
3. replay が報告する intact prefix 以外の record を committed state の根拠にしない。
4. commit idempotency key について、副作用適用と再実行防止記録の間に中途半端な観測があっても二重適用しない。
5. close/finalize/session acceptance は `SessionState` の合法遷移と矛盾しない。
6. resume 後の appender seq は既存 prefix と衝突せず、衝突し得る場合は fresh stream として明示的に gap になる。

### 8.4 必要性判定

TLA+ または同等の state/ordering model は **必要** と判定する。理由は、上記 property が単一 pure function の入出力ではなく、媒体・journal・manifest・session の複数状態と crash point の interleaving に関係し、Kani/proptest の局所 proof では crash 前後の順序を表現できないためである。ただし slice 1/2 では model を導入しない。後続 slice はまず CP1〜CP7 を最小限の atomic action へ写像し、どの副作用を atomic と仮定するか、fdatasync/fsync/dir sync をどこまで抽象するかをレビューしてから TLC/Apalache等の実用予算を決める。仮定を固定できない場合は model 化を行わず、不足情報として記録する。

### 8.5 slice 40 explicit-state model の atomic action と仮定

slice 40 では TLA+ の代わりに `tools/check-recovery-ordering-model.mjs` の explicit-state checker を採用する。対象は media 2 chunk・commit 2 attempt・run あたり高々 1 crash に制限した有限モデルであり、action interleaving と crash 時の喪失分岐を重複排除付き全探索で検査する。この規模では外部署 tool を導入せず、安全性 invariant を明示的な状態空間で列挙できるため、TLA+/TLC と同等の ordering model として扱う。liveness、timer、fairness は検査しない。media 2 chunk は frontier 単調性と tail 除外を同時に観測できる最小規模、commit 2 attempt は retry/idempotency を観測できる最小規模、1 crash は CP1〜CP7 の部分永続化を recovery 前後へ分ける最小規模である。複数 crash/recovery cycle、3件以上の反復、並行 writer はこの bounded assurance の外に残し、小さい model の Pass から無制限の帰納的保証を主張しない。

atomic action の写像は次のとおりである。`media write` と chunk record append は分離し、CP1 の「media write 後・media sync 前」を保持する。`media sync`、checkpoint record append、`journal sync` は独立 action で、CP2/CP3 をまたぐ crash を探索する。`journal sync` は同期済み prefix が crash 後も残ることを意味し、未同期 suffix は残る場合と失われる場合の両方へ分岐する。checkpoint の directory sync は製品実装でも frontier 確定の条件ではなく evidence であるため、モデルでは stream ファイルの directory entry が安定していることを仮定し、CP4 は namespace 喪失モデルへ拡大しない。commit 側は manifest 公開、project 適用、marker 公開、directory sync、project save を分離し、CP5/CP6 の中途観測を探索する。project 適用は entity 登録と `applied_commits` 更新を同じ atomic mutation として扱い、project save は live state の耐久性だけを決める。未 save の mutation と registry entry は crash で一体として消えるため、再起動後の再適用は同じ lineage に対する二重適用ではない。`publish_atomic` は atomic rename までを 1 action とし、directory sync 前の公開物は crash 後に残る場合と消える場合の両方を列挙する。session close/finalize は `Created → Open → Closed → Finalized` の遷移検査へ写像し、CP7 の違法遷移を invariant で拒否する。

検査する invariant は §8.3 の 1〜6 に対応する。ROP-1 は checkpoint が依存 media sync 後にのみ journal へ入ること、ROP-2 は durable frontier が後退しないこと、ROP-3 は finalized ref が replay の verified checkpoint を越えないこと、ROP-4 は commit retry が registry 済み identity を再適用せず、成功応答と registry/marker が矛盾しないこと、ROP-5 は session 遷移の合法性、ROP-6 は resume 後 seq の非衝突である。負の control として、media sync 前 checkpoint、resume seq 衝突、recovery scan が durable prefix を落とす操作、違法 session finalize、registry 無視 retry、registry entry を伴わない commit 適用をそれぞれ注入し、checker が対応する invariant で停止することを lane の合格条件に含める。

製品実装対応は次の関数境界で固定する。chunk 取り込みは `StreamWriter` が media append を先に、journal Chunk record append を後に行う。`StreamWriter::checkpoint` は media `sync_data`、Checkpoint record append、journal `sync_data`、capability 時の parent dir sync の順で、journal sync 成功後に `DurableFrontier` を更新する。`StreamWriter::finalize` と `recovery::recover_stream_finalize` は durable frontier に対する `verify_stream` の検証後にだけ finalized ref を `publish_atomic` で公開し、Finalize record は診断用の後続 record として扱う。commit 側では `prepare_manifest` が `commit-manifest.json` を原子公開し capability 時に dir sync してから、`commit_session` が `CommitRecording` を単一 project mutation として適用し、最後に `commit.json` marker を公開する。`apply_commit` は entity 登録、session Finalized 化、`applied_commits` 挿入を同じ mutation 内で行うため、モデルが registry entry を project mutation の一部として扱うことに対応する。`JournalAppender::resumed` は recovery scan の `last_seq + 1` から採番し、空でない既存 journal への直接 `StreamWriter::create` は拒否される。

このモデルの保証境界は狭い。byte 列の CRC、torn record、payload cap、sequence gap の decode は codec Property Test/Kani proof に委ね、record・chunk を原子単位として扱う。複数 stream、RT 入力、並行 writer、OS ごとの fsync 意味論差、directory entry 未確定の新規作成、manifest content hash の衝突、gateway commit journal、Authorization budget/revoke 並行性は対象外である。commit model で成功が意味するのは live project mutation と directory-sync 済み marker の publication であり、project の save 完了ではない。project 全体の通常の dirty state と同じく、未 save mutation は crash で失われる。ただし registry entry も同じ mutation に含まれるため、副作用だけが残って再実行防止だけが消える状態はモデル上も製品契約上も成立しない。negative control `M-ROM-COMMIT-APPLY-WITHOUT-REGISTRY` は、その原子性が壊れた場合に ROP-4 で検出できることを示す。

正規再実行は `mise run test-formal-recovery-model`、machine-readable evidence 付きは `mise run test-formal-recovery-model -- --out evidence/sv659/slice40-recovery-ordering-model.json` とする。lane は canonical model 2 件の Pass と全 negative control の検出を要求し、いずれかが欠ければ exit 1 で失敗する。

## 9. 失敗分類・選択実行・再実行設計

### 9.1 分類軸

`POLICIES.md` に従い、assurance kind・target・synchronization state・failure cause・execution verdict を独立に記録する。timeout/OOM/environment absence/exit 0/CI green は証明成功ではない。失敗原因の初期分類は次の通りである。

| cause class | 判定材料 | 再実行設計 |
| --- | --- | --- |
| `environment_absent` | native `cargo kani` 不在、WSL distro 不在、cargo/kani probe失敗 | 環境 provision。proof結果ではなく `not_run/environment_blocked` |
| `path_mapping` | repo path が `/mnt/<drive>` へ写像できない、wslpath失敗 | 自動mount対象ドライブで再実行。target dirはWSL native固定 |
| `compile` | Rust/Kani version差、dependency/harness compile error | compile logを保存し、proof実行前失敗として分類。harness変更は別承認 |
| `symex` | unwinding assertion、loop unwinding不足、function contract/actor model不整合 | bound/unwindと実装責務を確認。proof weakenは禁止 |
| `solver` | solver timeout/unknown/反例なしの未完了 | 時間を伸ばすかharness分割。timeoutはpassにしない |
| `memory` | oom-kill、CBMC RSS、WSL VM crash、exit後unclean boot | `KANI_JOBS=2`→`1`、sibling負荷停止、選択実行、WSL memory増量を順に試す |
| `parallelism` | `-j`上げ時のみ再現、単発なら進行 | 並列度だけを変えて再現性を測る。boundは変えない |
| `infrastructure` | WSL `E_UNEXPECTED`、VM hard crash、CI runner kill | ツール/VM crashとしてproof failと区別。raw log必須 |
| `product_oracle_failure` | `VERIFICATION:- FAILED`、反例、oracle差分 | 製品欠陥または抽象化誤りとして解析する。environmentと混同しない |

slice 2 の runner は `pass`/`fail`/`not_run(environment_blocked)` の語彙を保ちながら、package/harness/jobs/environment/elapsed/exit code/harness件数を1行JSONへ追加した。cargo が非零で終わると証明失敗と環境/基盤失敗が `fail` に潰れる制限は残る。したがって slice 2 の cause class は raw output と実行観測から evidence 側で記録し、full cause classifier は実装しない。

### 9.2 選択実行と反復手順

1. 選択実行 interface は `KANI_PACKAGE` と `KANI_HARNESS` として実装済みである。`K-RJ-04`・`K-RJ-03` は `KANI_PACKAGE=synvelis-recording KANI_JOBS=1` で実行し、実測コマンドと raw output を `evidence/sv659/formal-proof-runs.jsonl` に記録した。`K-RJ-01` は slice 5 で selective baseline と boundary 再設計後の最終候補を実行し、その verdict を同 ledger に記録する。`K-RJ-02` は slice 6 で kind 分割した 2 shard の selective proof を実行し、その verdict を同 ledger に記録する。`K-GJ-01` は slice 7 で selective baseline/final を実行し、いずれも NotRun/cause class solver として記録した。`K-RJ-01` は slice 15 で exact-length matrix へ分解して Pass したが、`K-GJ-01` は未完了である。
2. 既定 `-j4` で memory class が疑われたら、proof boundを変えずに `KANI_JOBS=2`、次に `KANI_JOBS=1` で再実行する。
3. 同一 harness を同一環境で 2 回実行し、wall-clock/peak memory/終了形を比較する。1回だけ成功しても不安定なら pass とせず、再現条件を書く。
4. WSL VM crash が出たら同じVMで連続再試行せず、Windows event/WSL journal/sibling CBMC有無を記録してから再起動またはクリーン環境で再実行する。
5. 全件 lane の成功は代表 proof 群の合否集約であり、未対象領域の保証ではない。harnessごとの verdict を evidence に残す。

slice 3 では次の 3 件を `KANI_JOBS=1` で再実行した。いずれも canonical な `mise run test-formal-kani` 入口である。

- `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=encode_replay_roundtrip_bounded KANI_JOBS=1 mise run test-formal-kani`
- `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=nonzero_seq_is_gap_bounded KANI_JOBS=1 mise run test-formal-kani`
- `KANI_PACKAGE=synvelis-recording KANI_HARNESS=crc32_split_equivalence_bounded KANI_JOBS=1 mise run test-formal-kani`

mutation は 1 件ずつ適用し、変異 diff、canonical `mise run test-formal` の exit code、検出 test、revert 後の緑を `evidence/sv659/mutation-runs.jsonl` に記録する。mutation killed は oracle の検出能力証拠であり、Property 自体の assurance kind を引き上げない。

### 9.3 slice 7 — K-GJ-01 replay classification の cost/cause 観測

slice 7 では `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=replay_contract_bounded KANI_JOBS=1 mise run test-formal-kani` を shell 側 timeout wrapper 付きで実行した。baseline は runner elapsed 358.582s・shell 360s・wrapper exit 124・cargo-kani exit 143・`harnesses_matched=1` で、`VERIFICATION:- SUCCESSFUL`、反例、unwinding assertion failure はなかった。cause class は `solver` であり、product oracle failure ではない。

coverage-preserving な input-domain partition を検討し、長さ帯と先頭 frame の CRC 到達/一致で元の ≤44 byte 領域を分ける shard 草案を作った。しかし最も簡単な `len00_19` 域でさえ、元実装、`unwind(40)`、fixed-offset parse/start-attempt cap/short-input frontier、4-bit small CRC、proptest-only code の `cfg(not(kani))` 除外を組み合わせた対照で 180〜240s の shell budget を超えて外部停止した。zero-length valid frame を排除できない gateway では input-domain partition だけでは solver 完走に十分でないと判断し、proof を通さない再設計を最終コードへ残さなかった。したがって最終 head の製品 `journal.rs` と `replay_contract_bounded` harness は baseline と同じである。

この観測は支配因を一意に確定するものではない。CBMC は symbolic branch を単純に全除去するわけではないため、`len00_19` が止まっても CRC だけが原因とは言えない。次の分解は replay loop、dynamic `Vec<JournalRecord>` allocation/copy、prefix 再 replay、parse loop の責務を coverage-preserving に分離し、zero-length valid frame と非空 verified records を coverage から落とさない設計を要する。

## 10. Ruviform への還元判定

Ruviform へ還元すべきものは、製品固有 Property ではなく、複数製品で再利用できる runner/evidence 基盤だけである。具体的には、harnessごとの verdict/cause/resource 使用量を機械可読に残す実行器、Kani/WSL環境検出、選択実行・再実行計画、assurance metadata schema が候補になる。一方、Journal frame、WireRequest、GrantPolicy、SessionState、Recording recovery は Synvelis の製品契約なので Ruviform に移さない。Ruviform 側の proof や runner pass を Synvelis 製品契約の pass へ転用もしない。

`rf#1015` は verification evidence/model 周辺の既存課題として参照するが、slice 1/2 だけでは要求差分と重複範囲を確定できない。したがって新規起票は行わない。後続 slice で runner 分類実装の必要差分が確定した時点で `rf#1015` と重複しないか確認し、必要なら「製品非依存の検証runner evidence schema」として起票し、Synvelis側 Issue #659 と相互リンクする。確定できないまま重複起票しない方が安全である。

## 11. 次 slice への引き継ぎ

- `K-GJ-01` の coverage-preserving な次分解（slice7 は NotRun/cause class solver）、harnessごとの peak memory 計測と full cause classifier。`K-RJ-01` は slice 15 で Pass した。
- Wire scan は slice 9 の局所 helper と公開 `parse` の接続を §7.4 に記録する。次の Authorization slice は、存在秘匿・descriptor・budget・grant 次元・scope/effects の局所判定と公開 API の接続を個別に検証する。
- Recovery ordering model は slice 40 で bounded explicit-state model として実走済みである。複数 crash/recovery cycle、media 3 chunk 以上、commit 3 attempt 以上、並行 writer、liveness は残件であり、bounded Pass から無制限の保証へ拡大しない。
- mutation は slice3 で CRC除去、seq検査除去、wire forbidden token削除、deny先攻順序、budget消費条件の 5 件を実施し、いずれも killed として記録した。検出能力の詳細は mutation ledger と cost matrix を正本とする。
- slice 2 は selective interface、`K-RJ-03` の bounded pass、`K-RJ-04` の solver NotRun までを確定した。slice 3 は低コスト proof 3 件の再実行と 5 件の mutation matrix を確定した。slice 4 は K-RJ-04 の boundary 再設計と bounded pass を確定した。slice 5 は K-RJ-01 の baseline を solver 未完了として分類し、oracle を弱めず製品内部構造を再設計したが、最終 selective proof も solver 未完了だった。K-GJ-01 の分解、full cause classifier、peak memory 計測、全件 cost comparison、Sync Commit 整備は未完了であり、slice 9 の結果で代替しない。Recovery ordering は slice 40 で bounded explicit-state model を実走したが、その保証は同条の境界内に限る。K-RJ-01 は slice 15 で解決した。

## slice 15 K-RJ-01 recording replay decomposition

slice 15 は RJ-P01/K-RJ-01 の solver 未完走に限定し、coverage-preserving な proof 分解を行う。K-GJ-01、Recovery ordering、gateway proof、新規検証ツール導入は対象外である。

### 分解設計

- 旧 `replay_journal_contract_bounded` は `len <= 44` の動的 slice 長と全分類分岐、CRC、prefix 再 replay を 1 proof に集中させていた。slice 5 の再設計後も solver が 300 秒 budget 内に完了しなかった。
- slice 15 では入力長を `replay_exact_len00_bounded` … `replay_exact_len44_bounded` の 45 shard に分割する。各 shard は固定長 slice を const generic な harness 境界で渡し、byte 内容を完全に任意とする。したがって長さ 0..=44 の union は旧入力領域を重複なく覆い、class 条件や CRC 結果で入力を落とさない。
- 補助 shard は exact-length matrix の代替ではなく、期待 `StopReason` を pin する oracle である。空入力、header 未到達、bad magic/version、cap 超過、incomplete boundary、wide payload、complete frame、zero-length payload frame、最大 payload frame を分ける。zero-length payload frame では独立に CRC を再計算し、CRC 不一致 → seq 非零 → payload shape 不正の分類順を検査する。
- 製品側では 45 byte 未満では valid record が存在しない wire invariant を `parse_short_frame_prefix` に分離し、short input で `decode_payload` と Chunk allocation へ到達しないことを明示する。wire format、stop 優先順位、prefix/record 返却、CRC32 の意味は変えない。45 byte 以上は従来どおり general replay を使う。

### 証明するもの / 残すもの

証明するのは ≤44 byte 任意入力について、panic なし、closed `StopReason`、`prefix_len <= len`、`CleanEnd` iff 全 byte 検証、verified seq 連番、`last_seq` 整合、verified prefix の再 replay が `CleanEnd` であることである。この領域では valid record が存在しないため、verified records は常に空であり、prefix 再 replay は空 prefix の性質になる。zero-length payload frame は valid record ではなく、CRC/seq 分類を通っても payload shape 不正で `BadLength` となることを証明する。cap 超過 length は class shard で `BadLength` を証明する。

残すのは 44 byte 超、valid record decode 成功後の非空 verified records に対する prefix 再 replay、Chunk allocation、複数 record stream、`MAX_PAYLOAD` に近い大 frame、FS recovery である。valid decode 成功は既存 K-RJ-02 の Checkpoint/Finalize round-trip proof が固定長 kind・seq0・単一 record に限って補うが、Chunk と複数 record へ転用しない。

## slice 16 K-GJ-01 gateway replay decomposition

この slice は長さ分割の coverage を保つが、全45 shard の Pass は取得していない。K-GJ-01 は Required / NotRun とし、#659 を close しない。局所結果と cost は [slice16 evidence](../../evidence/sv659/verification.md#slice-16-gateway-replay-decomposition) と [matrix](../../evidence/sv659/slice16-cost-mutation-matrix.json) に記録する。

### 所有する不変条件と分解

production `replay` が所有する進行条件は、受理 frame ごとに `HEADER_LEN + payload_len + 4 >= 20` byte を消費することである。走査は最大 `len / 20` 件の受理と1回の終端分類なので、同じ検査本体を有限の start-attempt loop に置く。CRC・seq・stop の優先順位、checked frame-end 計算、payload/record allocation と copy は維持する。一般の入力長に適用し、44 byte 専用処理や proof-only parser は設けない。

入力長は `replay_exact_len00_bounded` … `replay_exact_len44_bounded` に分割する。各 shard は全 byte を任意にし、旧 oracle と records 再 replay 同一性を検査する。45件の定義上の union は元の `len <= 44` を覆うが、未実走・未完走の行を Pass にしない。

class oracle は別の責務を持つ。malformed header、cap超過 length、torn payload の期待 stop と、payload00/payload24/最小 frame 2件の checksum→seq→受理の分類を独立 CRC で pin する。固定 header/length は literal から構築し、残りの seq/payload/checksum/trailing byte は class ごとに任意とする。既に equality assume で固定していた field を構築時に確定する変更なので、その class の入力集合を減らさない。これらは全任意 byte matrix の代替ではない。

### 未完走の扱いと次の境界

全契約 fixed44、初回 replay 単独、進行上限候補、固定長 prefix 分岐候補はいずれも CBMC の300秒予算で外部停止した。fixed44 全 prefix の一括展開は最終コードに残さない。class/最小 frame の導出済み prefix 値は assert 後に固定長再検証する。prefix 再 replay だけを唯一の支配因とはできず、CRC・parse・allocation のどれか単独を原因と断定する証拠もない。terse output は CBMC 内の Symex/Solver 段階を分離しない。RSS は1秒採取の tree sum で正確な peak ではない。終了は監視側が要求したもので、反例・unwind failure・OOM と区別する。

次の分割は、exact input length ごとに malformed header、cap/torn length、complete first frame を分け、complete 域の先頭 payload length を 0..=24 に固定する。CRC/seq を valid に assume して負例を落としてはならない。44 byte 内の2件目は最大片 payload 4 byteなので、必要ならそこも固定長分割する。全域生成の前に len44/payload00・payload24 の代表 cost と union を確認する。production の borrowed parse/CRC と allocation の seam が必要なら、その下位契約と caller 接続も検証する。局所 parse proof だけを上位 K-GJ-01 の Pass としない。

短い入力域の成功は valid record や非空 prefix を保証しない。gateway の最小 valid frame は20 byteであり、44 byte内でも allocation、非空 payload、2件の record を落とせない。44 byte超、cap近傍の有効 payload、file/FS/recovery、Authorization と製品全体は保証外である。全域 Sync Commit は未更新とし、Authorization/Recovery 等の他の blocking row も独立した残件として維持する。

## slice 17 K-GJ-01 先頭フレーム分割

長さ 0..=19 の既存 shard に、次の `20 <= n <= 44` の分割を加える。ここで `n` は stream の長さ、`P` は先頭ヘッダーの little-endian u32 payload length である。

| 領域 | 条件 | 実装と oracle |
| --- | --- | --- |
| 不正ヘッダー | magic/version/reserved のいずれかが不正 | 最初の違反に対応する stop、空 records、prefix 0、空 prefix の再 replay |
| 不完全な先頭フレームまたは cap 超過 | ヘッダー正常、`P > n - 20` | cap 超過は BadLength、残量不足は TornTail。空 records と空 prefix |
| 完全な先頭フレーム | ヘッダー正常、`P <= n - 20`。P ごとに 25 shard | 全 seq・CRC・payload・末尾に対する公開 replay と prefix 再 replay |

ヘッダー正常な入力は比較 `P > n - 20` の真偽で分かれ、後者の `P` は必ず 0..=24 である。固定ヘッダーと固定 `P` は等値条件を生成時に適用したもので、分割内部の任意 byte を削らない。prefix の候補 0 と先頭フレーム末尾では固定長で再 replay する。それより長い prefix に対しては第2フレーム分の長さを assert し、実際の prefix で再 replay する。第2フレームに許される payload は `4 - P` byte までである。

比較のため、残りスライスから借用 payload と後続スライスを返す `decode_frame` を試した。この版でも任意 len20 と完全 frame の試行が外側予算を超え、既存の2フレーム class も完走しなかった。比較結果を保存し、最終の分割は slice 16 の production `replay` に適用する。実測と残るコスト要因は [slice17 evidence](../../evidence/sv659/verification.md#slice-17-gateway-replay-decomposition) を参照する。

拒否 shard は先頭で停止し、oracle が検査する record slot は最大2件なので `unwind(4)` を使う。unwinding assertion が成立することも Pass の条件である。完全フレーム shard の CRC 入力は最大38 byteで、payload 同一性は `max(P, saturating_sub(4, P))` から得た上限を assert した上で全 byte を比較する。最初の CRC 入力は `14 + P` byte、2件目を受理し得る場合はその CRC 入力が最大18 byteなので、payload 長のグループごとに unwind 上限を20、27、34、40に設定する。len43 の `P=23` は、可変末尾長を持つ shard との比較のため、入力長・フレーム末尾を固定して別に実行する。

固定 len43/P23 の同一 harness は、借用版で外側300秒停止、復元後の本番コードで VT 74.26 秒の Pass を観測した。この結果は43 byte の単一フレームがちょうど収まる領域に対応する。固定 len43 全 byte 任意および P23 の可変末尾 shard は、それぞれ別の判定を必要とする。

可変末尾の完全フレーム shard が予算を超える場合は、入力長を固定し、先頭フレームの後に残る 0〜15、16〜19、20 byte 以上を個別に扱う。20 byte 以上では第2ヘッダーの不正、フレーム不足、完全フレームの全 payload 長を覆う。CRC 不一致と seq gap の経路は各入力領域に含める。

処理境界でさらに分ける場合は、実装から導いた frame span と CRC 対象 byte の一致を検査する。受理済みの境界で入力を切り詰めた後も、受理済み frame の CRC 入力、格納 CRC、seq、payload が一致すれば、純粋な同一 CRC 処理の結果も一致する。公開 replay については、受理した span の順序と所有化した records の順序・全 payload byte が対応し、切詰め後に CleanEnd を返す接続条件を別途検査する。各局所 proof の成功だけで、これらの接続条件を Pass にしない。

## slice 18 K-GJ-01 末尾長分割

正常な先頭ヘッダーを持ち、先頭フレームが収まる領域を `(P,T)` で固定する。 `0 <= P <= 24`、`0 <= T <= 24-P` であり、入力長は `n = 20+P+T` で一意に定まる。各 harness で `[u8; n]` を生成し、partition の等値条件に対応する wire field だけを設定する。

| 残量 `T` | 先頭フレーム受理後の分類 |
| --- | --- |
| 0〜15 | 0 は CleanEnd、1〜15 は TornTail |
| 16〜19 | ヘッダー拒否を優先する。正常ヘッダーでは cap 超過が BadLength、残りは CRC field まで収まらず TornTail |
| 20〜24 | 第2ヘッダー不正、第2ヘッダー正常かつ `Q > T-20`、第2ヘッダー正常かつ各 `Q = 0..=T-20` に分ける。cap 超過は長さ不足の領域に含まれる |

第1フレームの CRC と seq は各行で任意に保つ。第2フレームが収まる場合も CRC と seq は任意であり、第1フレームの拒否が先行する。第2フレーム受理後は最大4 byte 残る。3件目のヘッダーは収まらない。

完全な先頭フレームの `(P,T)` は325組ある。うち `T >= 20` の15組は、第2ヘッダー不正1件、フレーム不足1件、各 `Q` の `T-19` 件へ分け、計375 shard とする。この375件と既存の短い入力20件および先頭拒否2件を合わせた397件で元の領域を排他的に覆う。case ごとの実走状態は [matrix](../../evidence/sv659/slice18-matrix.tsv) に記録する。

## slice 19 K-GJ-01 完全フレームの結果による分割

固定長でも CRC と seq の結果が任意だと、replay は拒否・所有化・継続に分岐し、oracle は prefix を空・先頭末尾・第2末尾から選ぶ。44 byte の未選択親から、CRC 対象が38 byte の `P24/T00` と、第2 CRC・最大2 record の所有化・第2末尾での prefix 再 replay に到達し得る `P01/T23/Q03` を選ぶ。期待 prefix を子ごとに固定し、CRC または seq で拒否される子は受理後の経路と別に実行する。実行時間の寄与は実測で評価する。

各完全フレームについて、独立 CRC を `C`、格納値を `S`、wire seq を `s`、期待 seq を `e` とする。`S != C`、`S = C ∧ s != e`、`S = C ∧ s = e` は排他的かつ全域を覆う。CRC 不一致は任意の非零32 bit値 `d` を用いて `S = C xor d` と構成する。固定した `C` に対し `d = C xor S` が一意に逆算できる。CRC 一致領域では `S = C` を書き込み、seq 不一致では全ての `s != e` を残し、一致では `e` を書き込む。payload は任意である。

先頭と第2で期待 seq はそれぞれ0と1。各一致値、不一致値 `s = e + 1`、`d = 1` を選べるため、任意の payload に対し各枝は構成可能である。第2フレームの条件は第1の一致領域の下だけで適用する。一致した第1フレームを前置できるので第2の各枝にも到達可能である。カバレッジは slice 18 の残り395行と [slice19 の置換8行](../../evidence/sv659/slice19-matrix.tsv) の非交和で403件となる。元の2件の filter は比較用として選択できる。カバレッジ集計では置換先8行だけを数える。

## slice 20 K-GJ-01 outcome 分割の一般化

slice 19 の2組の outcome proof は、同じ入力構成と判定を個別 module へ複製していた。slice 20 では、完全フレームの CRC・seq・受理の三条件を作る `constrain_complete_frame`、固定末尾を持つ単一フレーム parent 用の `check_short_tail`、完全第2フレームを持つ parent 用の `check_second_complete_*` を共有する。macro は harness 名の生成と `(P,T,Q)` の compile-time 形状検査だけを担い、判定ロジックを複製しない。

適用対象は、短い残りを持つ `trailing::p20::t04` と、完全第2フレームの後に1 byte 残る `trailing::p00::t21::q00` である。第2フレームの記号化は `SECOND_END` までの厳密な範囲に限定し、後続の byte を frame の CRC 領域へ混ぜない。既存の `P24/T00` と `P01/T23/Q03` も同じ helper へ移し、slice 19 の oracle と harness 名を変えない。production seam、wire 検査順、CRC、seq、payload copy、prefix 再 replay、unwinding assertion の扱いは変更しない。

coverage は slice 19 と同じ三分解に依存する。独立 CRC を `C`、格納値を `S`、wire seq を `s`、期待 seq を `e` とすると、`S != C`、`S = C ∧ s != e`、`S = C ∧ s = e` は排他的かつ全域を覆う。CRC 不一致は非零32 bit値 `d` による `S = C xor d` で構成し、`d = C xor S` の一意な逆算がある。seq 不一致は `s != e` を仮定し、受理は `e` を書き込む。第2フレームの三分解は先頭受理領域だけに適用するため、先頭拒否の入力を失わない。

この一般化がそのまま使えるのは、固定 `(P,T,Q)` から受理後の終端分類が一意に定まる parent である。`T = 0..=15` の parent では残りはヘッダー未満、`T = 20..=24` かつ `Q <= T-20` の parent では第2フレーム後の残りは0〜4 byteなので、受理枝の停止理由と prefix を固定長から導ける。`T = 16..=19` の header-only parent、第2ヘッダー拒否、第2フレーム不足では、 terminal classification が第2ヘッダーや宣言長の追加条件に依存する。これらに短い末尾用の helper を適用すると条件を落とすため、別の outcome helper として分ける。matrix と実走結果は [slice20 evidence](../../evidence/sv659/slice20-report.md) に記録する。

## slice 21 K-GJ-01 header-only terminal 分割

`T = 16..=19` の parent では、先頭フレーム受理後に第2ヘッダー全体を読めるが、payload 長0でも CRC field までの20 byteが残量に収まらない。したがって第2フレームの CRC と seq には到達せず、terminal classification は magic、version、reserved、宣言長、残量不足だけで決まる。slice 21 では代表として最小形状の `trailing::p00::t16` と、非空 payload・最大側の残量を持つ `trailing::p04::t19` を対象にする。

分割は完全フレームの三結果と header-only terminal の五種別を組み合わせた7件である。先頭フレームは `S != C`、`S = C ∧ s != e`、`S = C ∧ s = e` に分ける。先頭拒否では後続 byte を読まないので第2ヘッダーは任意のままとする。先頭受理時だけ、第2ヘッダーを bad magic、bad version、bad reserved、cap 超過の declared length、cap 内の長さによる truncated payload-or-crc に分ける。この5分類は wire 検査順の決定木であり、bad magic では後続 field を任意に残し、bad version では magic のみ正常、bad reserved では magic/version のみ正常とする。宣言長は `> MAX_PAYLOAD` と `<= MAX_PAYLOAD` に排他的に分かれ、`T <= 19` では後者が常に `TornTail` である。

分類条件は oracle を弱めない。bad version 以降で前段 field に正常値を書き込むのは、その terminal class の必要条件を明示するだけであり、seq、宣言長、後続 byte、payload、先頭 CRC 構成は任意に残す。`T = 16..=19` では第2 CRC/seq へ到達しないため、これらを分解対象に含めないことが全域性の欠落ではない。matrix は親2行を外した407行へ子14行を加えた421行で accounting し、実走結果は [slice21 evidence](../../evidence/sv659/slice21-report.md) に記録する。production seam、wire 検査順、CRC、seq、payload copy、prefix 再 replay、unwinding assertion は変更しない。

## slice 22 K-GJ-01 header-only terminal 分割の parent 一般化

slice 21 の header-only terminal 分割は代表 parent へ適用したものであり、個別 parent の形状検査は macro 内に残っていた。slice 22 では、この条件を `valid_header_without_crc_shape` へ集約し、`16 <= T <= 19` と `P + T <= 24` を compile-time 制約として明示する。後者は先頭20 byteを含む入力が `n = 20 + P + T <= 44` の固定長領域に収まることと同値である。`T = 16..=19` では第2フレームの CRC field が収まらず、terminal は第2ヘッダーの検査順と宣言長だけで決まる。payload copy、宣言長、cap 判定、wire 検査順を production 側へ移したり、terminal を固定値へ限定したりはしない。

対象は、slice 21 後も coverage 上 Required / NotRun のままだった `trailing::p01::t17`（n=38）と `trailing::p02::t18`（n=40）である。両方とも既存 helper が同じ7分類を落とさず生成でき、child filter の重複はない。完走可能性を評価するため、n=44 へ達する最大形状ではなく、非零 payload と中間の残量を持つ2件を選ぶ。payload 長や cap 条件を別途固定しなければ terminal を一意に決められない parent には、この helper を適用しない。

各 parent の分割は slice 21 と同じく、先頭フレームの CRC 不一致、seq 不一致、受理と、受理後の bad magic、bad version、bad reserved、cap 超過 declared length、cap 内 truncated payload-or-crc である。先頭拒否の2件では第2ヘッダーを読まないため後続 byte は任意のままとし、先頭受理時だけ terminal 条件を課す。bad version 以降で前段 field に正常値を書き込むのは class の必要条件を明示するだけで、seq、宣言長、後続 byte、payload、先頭 CRC 構成は任意に残す。

coverage accounting は、slice 21 の421行から親2行を外した419行へ子14行を加えた433行である。親行と diagnostic run は二重計上しない。実走 verdict、cost、mutation/revert、未完走時の原因分類は [slice22 evidence](../../evidence/sv659/slice22-report.md) に記録する。production seam、wire 検査順、CRC、seq、payload copy、prefix 再 replay、unwinding assertion は変更しない。全域 Sync Commit は更新しない。

## slice 23 K-GJ-01 short-tail 分割の parent 一般化

slice 20 の short-tail helper は `T < 16` の parent を先頭フレームの三結果へ分解できる。slice 23 では、この helper を変更せず、同じ形状を持つ未分解 parent へ適用する。対象は `trailing::p00::t00`（n=20）、`trailing::p05::t07`（n=32）、`trailing::p09::t15`（n=44）である。`T=0` の最小入力、中間の `T=7`、`T=16` の直前かつ最大入力長の `T=15` を選び、末尾長と入力長の両方で下端・中間・境界を代表する。3件とも slice 18 matrix では Required / NotRun であり、既存 child filter と重複しない。

`T < 16` では先頭フレーム受理後の残り byte はヘッダー未満なので、第2ヘッダーの解釈へ進まない。受理枝の停止理由は `T=0` なら `CleanEnd`、`1 <= T <= 15` なら `TornTail` であり、先頭拒否では残り byte を読まない。したがって完全な先頭フレームの `S != C`、`S = C ∧ s != 0`、`S = C ∧ s = 0` は親内で排他的かつ網羅的である。ここで `C` は独立 CRC、`S` は格納 checksum、`s` は wire seq である。CRC 不一致は非零差分 `d` による `S = C xor d` で構成し、payload と残り byte は任意に残す。

coverage accounting は、slice 22 の433行から親3行を外した430行へ子9行を加えた439行である。親行と diagnostic run は二重計上しない。実走 verdict、cost、mutation/revert、未完走時の原因分類は [slice23 evidence](../../evidence/sv659/slice23-report.md) に記録する。production seam、wire 検査順、CRC、seq、payload copy、prefix 再 replay、unwinding assertion は変更しない。全域 Sync Commit は更新しない。

## slice 24 K-GJ-01 short-tail 分割の追加 parent 一般化

slice 20 の short-tail helper は `T < 16` の parent を先頭フレームの三結果へ分解できる。slice 24 では、この helper を変更せず、slice 23 後も coverage 上 Required / NotRun のままだった `trailing::p01::t00`（n=21）、`trailing::p06::t08`（n=34）、`trailing::p10::t14`（n=44）へ適用する。`P01/T00` は既に分解した最小形状の次にある下端、`P06/T08` は非零 payload と short tail が中程度に混在する中間、`P10/T14` は `P+T=24` の最大入力境界かつ `T=15` の上限直前を代表する。3件とも既存 child filter と重複しない。

`T < 16` では先頭フレーム受理後の残り byte はヘッダー未満なので、第2ヘッダーの解釈へ進まない。受理枝の停止理由は `T=0` なら `CleanEnd`、`1 <= T <= 15` なら `TornTail` であり、先頭拒否では残り byte を読まない。したがって完全な先頭フレームの `S != C`、`S = C ∧ s != 0`、`S = C ∧ s = 0` は親内で排他的かつ網羅的である。ここで `C` は独立 CRC、`S` は格納 checksum、`s` は wire seq である。CRC 不一致は非零差分 `d` による `S = C xor d` で構成し、payload と残り byte は任意に残す。

coverage accounting は、slice 23 の439行から親3行を外した436行へ子9行を加えた445行である。親行と diagnostic run は二重計上しない。実走 verdict、cost、mutation/revert、未完走時の原因分類は [slice24 evidence](../../evidence/sv659/slice24-report.md) に記録する。production seam、wire 検査順、CRC、seq、payload copy、prefix 再 replay、unwinding assertion は変更しない。全域 Sync Commit は更新しない。

## slice 25 K-GJ-01 short-tail 分割の追加 parent 一般化

slice 20 の short-tail helper は `T < 16` の parent を先頭フレームの三結果へ分解できる。slice 25 では、この helper を変更せず、slice 24 後も coverage 上 Required / NotRun のままだった `trailing::p02::t00`（n=22）、`trailing::p07::t08`（n=35）、`trailing::p08::t15`（n=43）へ適用する。`P02/T00` は既に分解した `T=0` の最小形状の次にある下端、`P07/T08` は非零 payload と short tail が中程度に混在する中間、`P08/T15` は header-only 領域 `T=16` の直前にある short-tail 上限境界を代表する。3件とも既存 child filter と重複しない。

`T < 16` では先頭フレーム受理後の残り byte はヘッダー未満なので、第2ヘッダーの解釈へ進まない。受理枝の停止理由は `T=0` なら `CleanEnd`、`1 <= T <= 15` なら `TornTail` であり、先頭拒否では残り byte を読まない。したがって完全な先頭フレームの `S != C`、`S = C ∧ s != 0`、`S = C ∧ s = 0` は親内で排他的かつ網羅的である。ここで `C` は独立 CRC、`S` は格納 checksum、`s` は wire seq である。CRC 不一致は非零差分 `d` による `S = C xor d` で構成し、payload と残り byte は任意に残す。

coverage accounting は、slice 24 の445行から親3行を外した442行へ子9行を加えた451行である。親行と diagnostic run は二重計上しない。実走 verdict、cost、mutation/revert、未完走時の原因分類は [slice25 evidence](../../evidence/sv659/slice25-report.md) に記録する。production seam、wire 検査順、CRC、seq、payload copy、prefix 再 replay、unwinding assertion は変更しない。全域 Sync Commit は更新しない。

## slice 26 K-GJ-01 class oracle timeout decomposition

slice 25 では既存 class lane が `two_minimum_frames` と `payload24` の Pass 後、`payload00` の CBMC process が外側300秒で停止した。単独診断では `payload00` parent が VT 94.825 秒で Pass したため、timeout は反例ではなく、直列 lane と数百分の marginal solver cost が絡む Resource Limit として扱う。cost を入力幅、CRC、sequence 分岐、Vec/prefix model、unwind 単位で分解し、payload00 に限らず同じ分岐構造を持つ payload24 と two minimum frames へ同じ分解規則を適用する。

完全な単一 frame の親は、格納 checksum `S`、独立 CRC `C`、wire seq `s` について `S != C`、`S = C ∧ s != 0`、`S = C ∧ s = 0` の3領域に分ける。この三分解は排他的かつ網羅的である。`S != C` は任意の非零32 bit 値 `d` で `S = C xor d` と構成し、`d = C xor S` の一意な逆算があるため入力を落とさない。seq 不一致と受理では `S = C` を書き込み、CRC 不一致領域との重なりを除く。payload byte は任意のままである。

two minimum frames では seq は親と同じく 0,1 に固定し、第1 CRC 不一致、第1 CRC 一致かつ第2 CRC 不一致、両方一致の3領域に分ける。3領域は CRC 判定の決定木に沿って排他的かつ網羅的である。末尾4 byte は任意に残し、受理枝の `TornTail`、prefix 40、2 records を変えない。

`constrain_complete_frame` と checksum 差分の構成を `frame_outcome` へ集約し、trailing outcome と class oracle で共有する。これは判定ロジックの重複を除去する配置変更であり、production seam、wire 検査順、oracle、unwinding assertion を変えない。親 harness は削除し、子行だけを verdict に使う。coverage audit、cost の実測分解、mutation/revert、Sync Commit の扱いは [slice26 evidence](../../evidence/sv659/slice26-report.md) に記録する。全域 K-GJ-01 は Required / NotRun のままである。

## slice 27 K-GJ-01 short-tail 分割の追加 parent 一般化

slice 20 の short-tail helper は `T < 16` の parent を先頭フレームの三結果へ分解できる。slice 27 では、この helper を変更せず、slice 25 後も coverage 上 Required / NotRun のままだった `trailing::p03::t00`（n=23）、`trailing::p08::t08`（n=36）、`trailing::p07::t15`（n=42）へ適用する。`P03/T00` は既に分解した `T=0` の下端に続く最短形状、`P08/T08` は非零 payload と short tail が中程度に混在する中間形状、`P07/T15` は header-only 領域 `T=16` の直前にある short-tail 上限境界を代表する。3件とも既存 child filter と重複しない。

`T < 16` では先頭フレーム受理後の残り byte はヘッダー未満なので、第2ヘッダーの解釈へ進まない。受理枝の停止理由は `T=0` なら `CleanEnd`、`1 <= T <= 15` なら `TornTail` であり、先頭拒否では残り byte を読まない。したがって完全な先頭フレームの `S != C`、`S = C ∧ s != 0`、`S = C ∧ s = 0` は親内で排他的かつ網羅的である。ここで `C` は独立 CRC、`S` は格納 checksum、`s` は wire seq である。CRC 不一致は非零差分 `d` による `S = C xor d` で構成し、payload と残り byte は任意に残す。

coverage accounting は、slice 25 の451行から親3行を外した448行へ子9行を加えた457行である。親行と diagnostic run は二重計上しない。実走 verdict、cost、mutation/revert、未完走時の原因分類は [slice27 evidence](../../evidence/sv659/slice27-report.md) に記録する。production seam、wire 検査順、CRC、seq、payload copy、prefix 再 replay、unwinding assertion は変更しない。全域 Sync Commit は更新しない。

## slice 28 K-GJ-01 short-tail 分割の追加 parent 一般化

slice 20 の short-tail helper は `T < 16` の parent を先頭フレームの三結果へ分解できる。slice 28 では、この helper を変更せず、slice 27 後も coverage 上 Required / NotRun のままだった `trailing::p04::t00`（n=24）、`trailing::p09::t08`（n=37）、`trailing::p06::t15`（n=41）へ適用する。`P04/T00` は既に分解した `T=0` の下端に続く最短形状、`P09/T08` は非零 payload と short tail が中程度に混在する中間形状、`P06/T15` は header-only 領域 `T=16` の直前にある short-tail 上限境界を代表する。3件とも既存 child filter と重複しない。

`T < 16` では先頭フレーム受理後の残り byte はヘッダー未満なので、第2ヘッダーの解釈へ進まない。受理枝の停止理由は `T=0` なら `CleanEnd`、`1 <= T <= 15` なら `TornTail` であり、先頭拒否では残り byte を読まない。したがって完全な先頭フレームの `S != C`、`S = C ∧ s != 0`、`S = C ∧ s = 0` は親内で排他的かつ網羅的である。ここで `C` は独立 CRC、`S` は格納 checksum、`s` は wire seq である。CRC 不一致は非零差分 `d` による `S = C xor d` で構成し、payload と残り byte は任意に残す。

coverage accounting は、slice 27 の457行から親3行を外した454行へ子9行を加えた463行である。親行と diagnostic run は二重計上しない。実走 verdict、cost、mutation/revert、未完走時の原因分類は [slice28 evidence](../../evidence/sv659/slice28-report.md) に記録する。production seam、wire 検査順、CRC、seq、payload copy、prefix 再 replay、unwinding assertion は変更しない。全域 Sync Commit は更新しない。

## slice 29 K-GJ-01 short-tail 分割の追加 parent 一般化

slice 20 の short-tail helper は `T < 16` の parent を先頭フレームの三結果へ分解できる。slice 29 では、この helper を変更せず、slice 28 後も coverage 上 Required / NotRun のままだった `trailing::p05::t00`（n=25）、`trailing::p10::t08`（n=38）、`trailing::p05::t15`（n=40）へ適用する。`P05/T00` は `T=0` 下端で既分解の `P04/T00` に続く最短形状、`P10/T08` は `T=8` 中間帯で既分解の `P09/T08` に続く中間形状、`P05/T15` は header-only 領域 `T=16` の直前にある short-tail 上限境界を代表する。3件とも trailing parent は存在するが、変更前の outcomes macro 一覧にはなく、既存 child filter と重複しないことを target audit に記録する。

`T < 16` では先頭フレーム受理後の残り byte はヘッダー未満なので、第2ヘッダーの解釈へ進まない。受理枝の停止理由は `T=0` なら `CleanEnd`、`1 <= T <= 15` なら `TornTail` であり、先頭拒否では残り byte を読まない。したがって完全な先頭フレームの `S != C`、`S = C ∧ s != 0`、`S = C ∧ s = 0` は親内で排他的かつ網羅的である。ここで `C` は独立 CRC、`S` は格納 checksum、`s` は wire seq である。CRC 不一致は非零差分 `d` による `S = C xor d` で構成し、payload と残り byte は任意に残す。

coverage accounting は、slice 28 の463行から親3行を外した460行へ子9行を加えた469行である。親行と diagnostic run は二重計上しない。実走 verdict、cost、mutation/revert、未完走時の原因分類は [slice29 evidence](../../evidence/sv659/slice29-report.md) に記録する。production seam、wire 検査順、CRC、seq、payload copy、prefix 再 replay、unwinding assertion は変更しない。全域 Sync Commit は更新しない。

## slice 30 K-GJ-01 short-tail 分割の追加 parent 一般化

slice 20 の short-tail helper は `T < 16` の parent を先頭フレームの三結果へ分解できる。slice 30 では、この helper を変更せず、slice 29 後も coverage 上 Required / NotRun のままだった `trailing::p06::t00`（n=26）、`trailing::p11::t08`（n=39）、`trailing::p04::t15`（n=39）へ適用する。`P06/T00` は `T=0` 下端で既分解の `P05/T00` に続く最短形状、`P11/T08` は `T=8` 中間帯で既分解の `P10/T08` に続く中間形状、`P04/T15` は header-only 領域 `T=16` の直前にある short-tail 上限境界を代表する。3件とも trailing parent は存在するが、変更前の outcomes macro 一覧にはなく、既存 child filter と重複しないことを target audit に記録する。

`T < 16` では先頭フレーム受理後の残り byte はヘッダー未満なので、第2ヘッダーの解釈へ進まない。受理枝の停止理由は `T=0` なら `CleanEnd`、`1 <= T <= 15` なら `TornTail` であり、先頭拒否では残り byte を読まない。したがって完全な先頭フレームの `S != C`、`S = C ∧ s != 0`、`S = C ∧ s = 0` は親内で排他的かつ網羅的である。ここで `C` は独立 CRC、`S` は格納 checksum、`s` は wire seq である。CRC 不一致は非零差分 `d` による `S = C xor d` で構成し、payload と残り byte は任意に残す。

coverage accounting は、slice 29 の469行から親3行を外した466行へ子9行を加えた475行である。親行と diagnostic run は二重計上しない。実走 verdict、cost、mutation/revert、未完走時の原因分類は [slice30 evidence](../../evidence/sv659/slice30-report.md) に記録する。production seam、wire 検査順、CRC、seq、payload copy、prefix 再 replay、unwinding assertion は変更しない。全域 Sync Commit は更新しない。

## slice 31 K-GJ-01 short-tail 分割の追加 parent 一般化

slice 20 の short-tail helper は `T < 16` の parent を先頭フレームの三結果へ分解できる。slice 31 では、この helper を変更せず、slice 30 後も coverage 上 Required / NotRun のままだった `trailing::p07::t00`（n=27）、`trailing::p12::t08`（n=40）、`trailing::p03::t15`（n=38）へ適用する。`P07/T00` は `T=0` 下端で既分解の `P06/T00` に続く最短形状、`P12/T08` は `T=8` 中間帯で既分解の `P11/T08` に続く中間形状、`P03/T15` は header-only 領域 `T=16` の直前にある short-tail 上限境界を代表する。3件とも trailing parent は存在するが、変更前の outcomes macro 一覧にはなく、既存 child filter と重複しないことを target audit に記録する。

`T < 16` では先頭フレーム受理後の残り byte はヘッダー未満なので、第2ヘッダーの解釈へ進まない。受理枝の停止理由は `T=0` なら `CleanEnd`、`1 <= T <= 15` なら `TornTail` であり、先頭拒否では残り byte を読まない。したがって完全な先頭フレームの `S != C`、`S = C ∧ s != 0`、`S = C ∧ s = 0` は親内で排他的かつ網羅的である。ここで `C` は独立 CRC、`S` は格納 checksum、`s` は wire seq である。CRC 不一致は非零差分 `d` による `S = C xor d` で構成し、payload と残り byte は任意に残す。

coverage accounting は、slice 30 の475行から親3行を外した472行へ子9行を加えた481行である。親行と diagnostic run は二重計上しない。実走 verdict、cost、mutation/revert、未完走時の原因分類は [slice31 evidence](../../evidence/sv659/slice31-report.md) に記録する。production seam、wire 検査順、CRC、seq、payload copy、prefix 再 replay、unwinding assertion は変更しない。全域 Sync Commit は更新しない。

## slice 32 K-GJ-01 short-tail 分割の追加 parent 一般化

slice 20 の short-tail helper は `T < 16` の parent を先頭フレームの三結果へ分解できる。slice 32 では、この helper を変更せず、slice 31 後も coverage 上 Required / NotRun のままだった `trailing::p08::t00`（n=28）、`trailing::p13::t08`（n=41）、`trailing::p02::t15`（n=37）へ適用する。`P08/T00` は `T=0` 下端で既分解の `P07/T00` に続く最短形状、`P13/T08` は `T=8` 中間帯で既分解の `P12/T08` に続く中間形状、`P02/T15` は header-only 領域 `T=16` の直前にある short-tail 上限境界を代表する。3件とも trailing parent は存在するが、変更前の outcomes macro 一覧にはなく、既存 child filter と重複しないことを target audit に記録する。

`T < 16` では先頭フレーム受理後の残り byte はヘッダー未満なので、第2ヘッダーの解釈へ進まない。受理枝の停止理由は `T=0` なら `CleanEnd`、`1 <= T <= 15` なら `TornTail` であり、先頭拒否では残り byte を読まない。したがって完全な先頭フレームの `S != C`、`S = C ∧ s != 0`、`S = C ∧ s = 0` は親内で排他的かつ網羅的である。ここで `C` は独立 CRC、`S` は格納 checksum、`s` は wire seq である。CRC 不一致は非零差分 `d` による `S = C xor d` で構成し、payload と残り byte は任意に残す。

coverage accounting は、slice 31 の481行から親3行を外した478行へ子9行を加えた487行である。親行と diagnostic run は二重計上しない。実走 verdict、cost、mutation/revert、未完走時の原因分類は [slice32 evidence](../../evidence/sv659/slice32-report.md) に記録する。production seam、wire 検査順、CRC、seq、payload copy、prefix 再 replay、unwinding assertion は変更しない。全域 Sync Commit は更新しない。

## slice 33 K-GJ-01 short-tail 分割の追加 parent 一般化

slice 20 の short-tail helper は `T < 16` の parent を先頭フレームの三結果へ分解できる。slice 33 では、この helper を変更せず、slice 32 後も coverage 上 Required / NotRun のままだった `trailing::p09::t00`（n=29）、`trailing::p14::t08`（n=42）、`trailing::p01::t15`（n=36）へ適用する。`P09/T00` は `T=0` 下端で既分解の `P08/T00` に続く最短形状、`P14/T08` は `T=8` 中間帯で既分解の `P13/T08` に続く中間形状、`P01/T15` は header-only 領域 `T=16` の直前にある short-tail 上限境界を代表する。3件とも trailing parent は存在するが、変更前の outcomes macro 一覧にはなく、既存 child filter と重複しないことを target audit に記録する。

`T < 16` では先頭フレーム受理後の残り byte はヘッダー未満なので、第2ヘッダーの解釈へ進まない。受理枝の停止理由は `T=0` なら `CleanEnd`、`1 <= T <= 15` なら `TornTail` であり、先頭拒否では残り byte を読まない。したがって完全な先頭フレームの `S != C`、`S = C ∧ s != 0`、`S = C ∧ s = 0` は親内で排他的かつ網羅的である。ここで `C` は独立 CRC、`S` は格納 checksum、`s` は wire seq である。CRC 不一致は非零差分 `d` による `S = C xor d` で構成し、payload と残り byte は任意に残す。

coverage accounting は、slice 32 の487行から親3行を外した484行へ子9行を加えた493行である。実走した子9件はすべて Pass であり、merge accounting は165 Pass / 328 Required・NotRun / 0 Failである。親行と diagnostic run は二重計上しない。実走 verdict、cost、mutation/revert、未完走時の原因分類は [slice33 evidence](../../evidence/sv659/slice33-report.md) に記録する。production seam、wire 検査順、CRC、seq、payload copy、prefix 再 replay、unwinding assertion は変更しない。全域 Sync Commit は更新しない。

## slice 34 K-GJ-01 short-tail 分割の追加 parent 一般化

slice 20 の short-tail helper は `T < 16` の parent を先頭フレームの三結果へ分解できる。slice 34 では、この helper を変更せず、slice 33 後も coverage 上 Required / NotRun のままだった `trailing::p10::t00`（n=30）、`trailing::p15::t08`（n=43）、`trailing::p00::t15`（n=35）へ適用する。`P10/T00` は `T=0` 下端で既分解の `P09/T00` に続く最短形状、`P15/T08` は `T=8` 中間帯で既分解の `P14/T08` に続く中間形状、`P00/T15` は T=15 系列（P00〜P09）の最後の未分解 parent である。3件とも trailing parent は存在するが、変更前の outcomes macro 一覧にはなく、既存 child filter と重複しないことを target audit に記録する。

`T < 16` では先頭フレーム受理後の残り byte はヘッダー未満なので、第2ヘッダーの解釈へ進まない。受理枝の停止理由は `T=0` なら `CleanEnd`、`1 <= T <= 15` なら `TornTail` であり、先頭拒否では残り byte を読まない。したがって完全な先頭フレームの `S != C`、`S = C ∧ s != 0`、`S = C ∧ s = 0` は親内で排他的かつ網羅的である。ここで `C` は独立 CRC、`S` は格納 checksum、`s` は wire seq である。CRC 不一致は非零差分 `d` による `S = C xor d` で構成し、payload と残り byte は任意に残す。

coverage accounting は、slice 33 の493行から親3行を外した490行へ子9行を加えた499行である。実走した子9件はすべて Pass であり、merge accounting は174 Pass / 325 Required・NotRun / 0 Fail である。親行と diagnostic run は二重計上しない。実走 verdict、cost、mutation/revert、未完走時の原因分類は [slice34 evidence](../../evidence/sv659/slice34-report.md) に記録する。production seam、wire 検査順、CRC、seq、payload copy、prefix 再 replay、unwinding assertion は変更しない。全域 Sync Commit は更新しない。

`trailing::p00::t15` の3 child はすべて Pass した。これにより T=15 系列（P00〜P09）は完了したが、この系列完了は K-GJ-01 全域の Pass ではない。series 完了は matrix の `series_note`、coverage audit、proof ledger の `series_completion`、slice34 report に記録する。全件 Pass 時点の short-tail Required/NotRun は242件で、T別内訳は T00=12、T01=22、T02=23、T03=22、T04=20、T05=20、T06=19、T07=17、T08=7、T09=16、T10=15、T11=14、T12=13、T13=12、T14=10、T15=0 である。

T=15 系列完了後の選定規則拡張案は、T=0 を P11→P22 へ継続し、T=8 を P16 まで進めた後に P05→P00 の下側残余を降順で閉じることである。解放された第3枠は T=14 上限境界系列へ移し、既分解の `trailing::p10::t14` から `trailing::p09::t14`（n=43、slice18-matrix.tsv line 277）へ降順に継続する。slice34 ではこの拡張を実行せず、次 slice の選定根拠として記録するにとどめる。

## slice 35 K-GJ-01 short-tail 分割の追加 parent 一般化

slice 20 の short-tail helper は `T < 16` の parent を先頭フレームの三結果へ分解できる。slice 35 では、この helper を変更せず、slice 34 後も coverage 上 Required / NotRun のままだった `trailing::p11::t00`（n=31）、`trailing::p16::t08`（n=44）、`trailing::p09::t14`（n=43）へ適用する。`P11/T00` は `T=0` 下端で既分解の `P10/T00` に続く昇順候補、`P16/T08` は `T=8` 中間帯の上端 residual、`P09/T14` は T=15 系列完了で解放された第3枠を移した `T=14` 上限境界の降順候補である。3件とも trailing parent は存在するが、変更前の outcomes macro 一覧にはなく、既存 child filter と重複しないことを target audit に記録する。

`T < 16` では先頭フレーム受理後の残り byte はヘッダー未満なので、第2ヘッダーの解釈へ進まない。受理枝の停止理由は `T=0` なら `CleanEnd`、`1 <= T <= 15` なら `TornTail` であり、先頭拒否では残り byte を読まない。したがって完全な先頭フレームの `S != C`、`S = C ∧ s != 0`、`S = C ∧ s = 0` は親内で排他的かつ網羅的である。ここで `C` は独立 CRC、`S` は格納 checksum、`s` は wire seq である。CRC 不一致は非零差分 `d` による `S = C xor d` で構成し、payload と残り byte は任意に残す。

coverage accounting は、slice 34 の499行から親3行を外した496行へ子9行を加えた505行である。全件 Pass 時の merge accounting は183 Pass / 322 Required・NotRun / 0 Fail で、親行と diagnostic run は二重計上しない。未完走がある場合は actual verdict どおりに集計し、Pass や achieved coverage に数えない。実走 verdict、cost、mutation/revert、未完走時の原因分類は [slice35 evidence](../../evidence/sv659/slice35-report.md) に記録する。production seam、wire 検査順、CRC、seq、payload copy、prefix 再 replay、unwinding assertion は変更しない。全域 Sync Commit は更新しない。

T=15 系列（P00〜P09）は slice34 で完結済みであり、slice35 で新たに完了させる系列ではない。`trailing::p16::t08` が Pass 側へ移っても T=8 には P00〜P05 が残り、`trailing::p09::t14` が Pass 側へ移っても T=14 には P00〜P08 が残るため、slice35 ではどちらの系列も完了宣言しない。全件 Pass 時点の short-tail Required/NotRun は239件で、T別内訳は T00=11、T01=22、T02=23、T03=22、T04=20、T05=20、T06=19、T07=17、T08=6、T09=16、T10=15、T11=14、T12=13、T13=12、T14=9、T15=0 である。

次の選定規則拡張案は、T=0 を P11→P22 へ昇順継続し、T=8 は P16 を閉めた後に P05→P00 の下側 residual を降順で閉じ、解放された第3枠は T=14 上限境界系列へ移して P09→P00 へ降順継続する形である。T=14 完了後に同じ boundary-descending rule を T=13 以降へ拡張するか、cost 上の blocker が出た時点で即時利用可能な header_without_crc / second_complete parent へ振り替えるかは、slice35 の実測を見て Coordinator が freeze する。slice35 では header_without_crc、second_complete、second_bad_header、second_incomplete の parent を対象にしない。

## slice 36 K-GJ-01 short-tail 分割の追加 parent 一般化

slice 20 の short-tail helper は `T < 16` の parent を先頭フレームの三結果へ分解できる。slice 36 では、この helper を変更せず、slice 35 後も coverage 上 Required / NotRun のままだった `trailing::p12::t00`（n=32）、`trailing::p05::t08`（n=33）、`trailing::p08::t14`（n=42）へ適用する。`P12/T00` は `T=0` 下端で既分解の `P11/T00` に続く昇順候補、`P05/T08` は `T=8` で `P06〜P16` が分解済みとなった後の下側 residual を降順に閉じる候補、`P08/T14` は `T=14` 上限境界で既分解の `P10/T14`・`P09/T14` に続く降順候補である。3件とも trailing parent は存在するが、変更前の outcomes macro 一覧にはなく、既存 child filter と重複しないことを target audit に記録する。

`T < 16` では先頭フレーム受理後の残り byte はヘッダー未満なので、第2ヘッダーの解釈へ進まない。受理枝の停止理由は `T=0` なら `CleanEnd`、`1 <= T <= 15` なら `TornTail` であり、先頭拒否では残り byte を読まない。したがって完全な先頭フレームの `S != C`、`S = C ∧ s != 0`、`S = C ∧ s = 0` は親内で排他的かつ網羅的である。ここで `C` は独立 CRC、`S` は格納 checksum、`s` は wire seq である。CRC 不一致は非零差分 `d` による `S = C xor d` で構成し、payload と残り byte は任意に残す。

coverage accounting は、slice 35 の505行から親3行を外した502行へ子9行を加えた511行である。全件 Pass 時の merge accounting は192 Pass / 319 Required・NotRun / 0 Fail で、親行と diagnostic run は二重計上しない。未完走がある場合は actual verdict どおりに集計し、Pass や achieved coverage に数えない。実走では `trailing::outcomes::p12_t00::first_accepted` が external CBMC timeout により NotRun、残り8 child が Pass だったため、merge accounting は511行・191 Pass / 320 Required・NotRun / 0 Fail である。timeout は反例や製品欠陥ではなく、当該 requirement は Required / NotRun のまま残す。実走 verdict、cost、mutation/revert、未完走時の原因分類は [slice36 evidence](../../evidence/sv659/slice36-report.md) に記録する。production seam、wire 検査順、CRC、seq、payload copy、prefix 再 replay、unwinding assertion は変更しない。全域 Sync Commit は更新しない。

T=15 系列（P00〜P09）は slice34 で完結済みであり、slice36 で新たに完了させる系列ではない。slice35 までの分解で T=0 は `P00〜P11`、T=8 は `P06〜P16`、T=14 は `P09〜P10` が Pass 側へ移っている。`trailing::p12::t00` が Pass 側へ移っても T=0 には `P13〜P22` が残り、`trailing::p05::t08` が Pass 側へ移っても T=8 には `P00〜P04` が残り、`trailing::p08::t14` が Pass 側へ移っても T=14 には `P00〜P07` が残るため、slice36 ではどの系列も完了宣言しない。全件 Pass 時点の short-tail Required/NotRun は236件で、T別内訳は T00=10、T01=22、T02=23、T03=22、T04=20、T05=20、T06=19、T07=17、T08=5、T09=16、T10=15、T11=14、T12=13、T13=12、T14=8、T15=0 である。

次の選定規則拡張案は、T=0 lane を `P12→P22` へ昇順継続し、T=8 lane は `P16` までの上端 residual を閉じた後に既分解 block `P06〜P16` へ接続する向きで `P05→P00` の下側 residual を降順で閉じ、T=14 lane は `P10/P09` に続き `P08→P00` へ降順継続する形である。T=14 完了後に同じ boundary-descending rule を T=13 以降へ拡張するか、cost 上の blocker が出た時点で即時利用可能な header_without_crc / second_complete parent へ振り替えるかは、slice36 の実測を見て Coordinator が freeze する。slice36 では header_without_crc、second_complete、second_bad_header、second_incomplete の parent を対象にしない。

## slice 37 K-GJ-01 accepted-outcome solver-cost boundary

slice37 は `trailing::outcomes::p12_t00::first_accepted` だけを独立対象にする。slice36 の timeout が production seam や proof oracle の恒久変更を必要とするかを切り分け、coverage を落とさず Pass へ移すことが目的であり、新しい parent 分解へは進まない。CRC/seq constraint、production record allocation/copy、direct payload equality、prefix re-replay、record-by-record comparison のうち一つを支配因と断定できた場合だけ、公開契約を保存する範囲で proof boundary または `journal.rs` seam/boundary を整理する。

実走では default CaDiCaL の solo rerun が Verification Time 141.20044 秒で Pass し、slice36 timeout は再現しなかった。Pass control `p11_t00` は 251.43196 秒で、GOTO pretty-name map は p11/p12 とも 7,208 entries で、`crc32`、`reference_crc`、`Vec`、`alloc`、`copy` 等の出現数に差がなかった。差分は固定長 array monomorphization の `Kj20`/`Kj1f` に対応するため、成分別支配因は未確定のまま記録する。oracle を落とす staged variant は、solo rerun が高cost/NotRun でなかった conditional branch に従って採用しない。

direct `--solver kissat` probe は auxiliary として2回 Pass し、79.10472/86.829025 秒だった。proof weakening ではないため対象 child 限定の `#[kani::solver(kissat)]` を採用したが、最初の canonical selective Kani の Verification Time は 255.68484 秒だったが、最終 regression では 73.90389 秒で再 Pass した。したがって solver attribute は Pass を得た運用上の cost boundary 対策であって、支配因の確定や安定した高速化の証明ではない。入力領域、assume、oracle、production seam、wire 検査順、unwind は変更しない。

coverage accounting は既存 child 1件の Pass であり、511行・192 Pass / 319 Required・NotRun / 0 Fail を期待する。actual verdict、mutation/revert、回帰、cost 詳細、未確定の支配因は [slice37 evidence](../../evidence/sv659/slice37-report.md) に記録する。T=0・T=8・T=14 の系列完了宣言はせず、K-GJ-01 全域の Sync Commit も更新しない。

## slice 38 K-GJ-01 short-tail 分割の追加 parent 一般化

slice 20 の short-tail helper は `T < 16` の parent を先頭フレームの三結果へ分解できる。slice 38 では、この helper を変更せず、slice 37 後も coverage 上 Required / NotRun のままだった `trailing::p13::t00`（n=33）、`trailing::p04::t08`（n=32）、`trailing::p07::t14`（n=41）へ適用する。`P13/T00` は `T=0` 下端で既分解の `P12/T00` に続く昇順候補、`P04/T08` は `T=8` の下側 residual を降順に閉じる候補、`P07/T14` は `T=14` 上限境界で既分解の `P08/T14` に続く降順候補である。3件とも trailing parent は存在するが、変更前の outcomes macro 一覧にはなく、既存 child filter と重複しないことを target audit に記録する。

実装差分は既存 `short_tail_outcomes!` macro invocation 3件の追加に閉じる。accepted expectation は `P13/T00` が `CleanEnd`・prefix=33・records=1、`P04/T08` が `TornTail`・prefix=24・records=1、`P07/T14` が `TornTail`・prefix=27・records=1 である。payload equality、verified prefix replay、record bounds、record count、seq0、StopReason、prefix length を落とさない。helper、oracle、wire format、wire 検査順、production seam、`unwind=48` は変更しない。cost spike だけを理由に parent 数を減らさず、新規 child へ予防的な kissat も付けない。

coverage accounting は、corrected baseline の511行から親3行を外した508行へ子9行を加えた517行である。slice37 audit の `remaining_short_tail_required_notrun=235`・`T00=9` は、319 Required-or-NotRun、non-short-tail 83、T=0 未分解 parent 10件と整合しない historical artifact なので、slice38 baseline は short_tail 236・T00=10 に訂正する。実走 verdict は 9 Pass / 0 Fail / 0 NotRun-or-Missing で、merge accounting は517行・201 Pass / 316 Required・NotRun / 0 Fail である。親行、diagnostic run、solo rerun、control、solver probe、mutation run は二重計上しない。実走 verdict、cost、mutation/revert、未完走時の原因分類は [slice38 evidence](../../evidence/sv659/slice38-report.md) に記録する。production seam、wire 検査順、CRC、seq、payload copy、prefix 再 replay、unwinding assertion は変更しない。全域 Sync Commit は更新しない。

T=15 系列（P00〜P09）は slice34 で完結済みであり、slice38 で新たに完了させる系列ではない。`trailing::p13::t00` が Pass 側へ移っても T=0 には `P14〜P22` が残り、`trailing::p04::t08` が Pass 側へ移っても T=8 には `P00〜P03` が残り、`trailing::p07::t14` が Pass 側へ移っても T=14 には `P00〜P06` が残るため、slice38 ではどの系列も完了宣言しない。actual verdict 時点の short-tail Required/NotRun は233件で、T別内訳は T00=9、T01=22、T02=23、T03=22、T04=20、T05=20、T06=19、T07=17、T08=4、T09=16、T10=15、T11=14、T12=13、T13=12、T14=7、T15=0 である。

## slice 39 K-GJ-01 short-tail 分割の追加 parent 一般化

slice 20 の short-tail helper は `T < 16` の parent を先頭フレームの三結果へ分解できる。slice 39 では、この helper を変更せず、slice 38 後も coverage 上 Required / NotRun のままだった `trailing::p14::t00`（n=34）、`trailing::p03::t08`（n=31）、`trailing::p06::t14`（n=40）へ適用する。`P14/T00` は `T=0` 下端で既分解の `P13/T00` に続く昇順候補、`P03/T08` は `T=8` の下側 residual を降順に閉じる候補、`P06/T14` は `T=14` 上限境界で既分解の `P07/T14` に続く降順候補である。3件とも trailing parent は存在するが、変更前の outcomes macro 一覧にはなく、既存 child filter と重複しないことを target audit に記録する。

実装差分は既存 `short_tail_outcomes!` macro invocation 3件の追加に閉じる。accepted expectation は `P14/T00` が `CleanEnd`・prefix=34・records=1、`P03/T08` が `TornTail`・prefix=23・records=1、`P06/T14` が `TornTail`・prefix=26・records=1 である。payload equality、verified prefix replay、record bounds、record count、seq0、StopReason、prefix length を落とさない。helper、oracle、wire format、wire 検査順、production seam、`unwind=48` は変更しない。cost risk は `P14/T00` が high、`P03/T08` と `P06/T14` が medium とする。cost spike だけを理由に parent 数を減らさず、slice39 では kissat 等の solver 変更、target-local solver attribute、solver 導入を行わない。

coverage accounting は、baseline の517行から親3行を外した514行へ子9行を加えた523行である。実走 verdict は 9 Pass / 0 Fail / 0 NotRun-or-Missing で、merge accounting は523行・210 Pass / 313 Required・NotRun / 0 Fail である。親行、diagnostic run、solo rerun、control、solver probe、mutation run は二重計上しない。実走 verdict、lane ledger、cost、mutation/revert、未完走時の原因分類は [slice39 evidence](../../evidence/sv659/slice39-report.md) に記録する。production seam、wire 検査順、CRC、seq、payload copy、prefix 再 replay、unwinding assertion は変更しない。全域 Sync Commit は更新しない。

T=15 系列（P00〜P09）は slice34 で完結済みであり、slice39 で新たに完了させる系列ではない。`trailing::p14::t00` が Pass 側へ移っても T=0 には残余 parent があり、`trailing::p03::t08` が Pass 側へ移っても T=8 には残余 parent があり、`trailing::p06::t14` が Pass 側へ移っても T=14 には残余 parent があるため、slice39 ではどの系列も完了宣言しない。actual verdict 時点の short-tail Required/NotRun は230件で、T別内訳は T00=8、T01=22、T02=23、T03=22、T04=20、T05=20、T06=19、T07=17、T08=3、T09=16、T10=15、T11=14、T12=13、T13=12、T14=6、T15=0 である。

## slice 47 K-GJ-01 short-tail 分割の追加 parent 一般化

slice 20 の short-tail helper は `T < 16` の parent を先頭フレームの三結果へ分解できる。slice 47 では、この helper を変更せず、slice 39 後も coverage 上 Required / NotRun のままだった `trailing::p15::t00`（n=35）、`trailing::p02::t08`（n=30）、`trailing::p05::t14`（n=39）へ適用する。`P15/T00` は `T=0` 下端で既分解の `P14/T00` に続く昇順候補、`P02/T08` は `T=8` の下側 residual を降順に閉じる候補、`P05/T14` は `T=14` 上限境界で既分解の `P06/T14` に続く降順候補である。3件とも trailing parent は存在するが、変更前の outcomes macro 一覧にはなく、既存 child filter と重複しないことを target audit に記録する。

実装差分は既存 `short_tail_outcomes!` macro invocation 3件の追加に閉じる。accepted expectation は `P15/T00` が `CleanEnd`・prefix=35・records=1、`P02/T08` が `TornTail`・prefix=22・records=1、`P05/T14` が `TornTail`・prefix=25・records=1 である。payload equality、verified prefix replay、record bounds、record count、seq0、StopReason、prefix length を落とさない。helper、oracle、wire format、wire 検査順、production seam、`unwind=48` は変更しない。cost risk は `P15/T00` が high、`P02/T08` と `P05/T14` が medium とする。cost spike だけを理由に parent 数を減らさず、slice47 では kissat 等の solver 変更、target-local solver attribute、solver 導入を行わない。

coverage accounting は、baseline の523行から親3行を外した520行へ子9行を加えた529行である。実走 verdict は 9 Pass / 0 Fail / 0 NotRun-or-Missing で、merge accounting は529行・219 Pass / 310 Required・NotRun / 0 Fail である。親行、diagnostic run、solo rerun、control、solver probe、mutation run は二重計上しない。実走 verdict、lane ledger、cost、mutation/revert、未完走時の原因分類は [slice47 evidence](../../evidence/sv659/slice47-report.md) に記録する。production seam、wire 検査順、CRC、seq、payload copy、prefix 再 replay、unwinding assertion は変更しない。全域 Sync Commit は更新しない。

T=15 系列（P00〜P09）は slice34 で完結済みであり、slice47 で新たに完了させる系列ではない。`trailing::p15::t00` が Pass 側へ移っても T=0 には残余 parent があり、`trailing::p02::t08` が Pass 側へ移っても T=8 には残余 parent があり、`trailing::p05::t14` が Pass 側へ移っても T=14 には残余 parent があるため、slice47 ではどの系列も完了宣言しない。actual verdict 時点の short-tail Required/NotRun は227件で、T別内訳は T00=7、T01=22、T02=23、T03=22、T04=20、T05=20、T06=19、T07=17、T08=2、T09=16、T10=15、T11=14、T12=13、T13=12、T14=5、T15=0 である。

## slice 48 K-GJ-01 short-tail T=8 系列の完結

slice 20 の short-tail helper は `T < 16` の parent を先頭フレームの三結果へ分解できる。slice 48 では、この helper を変更せず、slice 47 後も coverage 上 Required / NotRun のままだった T=8 系列の残り2 parent `trailing::p01::t08`（n=29）、`trailing::p00::t08`（n=28）へ適用する。T=8 系列（P00〜P16）は P02〜P16 が分解済みであり、両 parent が Pass 側へ移れば系列完了となる。選定規則の「T=8 下側 residual を降順で閉じる」に従い P01→P00 の順である。2件とも trailing parent は存在するが、変更前の outcomes macro 一覧にはなく、既存 child filter と重複しないことを target audit に記録する。

実装差分は既存 `short_tail_outcomes!` macro invocation 2件の追加に閉じる。accepted expectation は `P01/T08` が `TornTail`・prefix=21・records=1、`P00/T08` が `TornTail`・prefix=20・records=1 である。payload equality、verified prefix replay、record bounds、record count、seq0、StopReason、prefix length を落とさない。helper、oracle、wire format、wire 検査順、production seam、`unwind=48` は変更しない。cost risk は両件とも medium とする。cost spike だけを理由に parent 数を減らさず、slice48 でも kissat 等の solver 変更、target-local solver attribute、solver 導入を行わない。

coverage accounting は、baseline の529行から親2行を外した527行へ子6行を加えた533行である。実走 verdict は 6 Pass / 0 Fail / 0 NotRun-or-Missing で、merge accounting は533行・225 Pass / 308 Required・NotRun / 0 Fail である。親行、diagnostic run、solo rerun、control、solver probe、mutation run は二重計上しない。実走 verdict、lane ledger、cost、mutation/revert、未完走時の原因分類は [slice48 evidence](../../evidence/sv659/slice48-report.md) に記録する。production seam、wire 検査順、CRC、seq、payload copy、prefix 再 replay、unwinding assertion は変更しない。全域 Sync Commit は更新しない。

T=15 系列（P00〜P09）は slice34、T=8 系列（P00〜P16）は slice48 で完結済みである。T=8 系列（P00〜P16）は本 slice で完結。T=0、T=14 など他系列には残余 parent があるため、slice48 では K-GJ-01 全域の完了を宣言しない。actual verdict 時点の short-tail Required/NotRun は225件で、T別内訳は T00=7、T01=22、T02=23、T03=22、T04=20、T05=20、T06=19、T07=17、T08=0、T09=16、T10=15、T11=14、T12=13、T13=12、T14=5、T15=0 である。

## slice 49 K-GJ-01 short-tail T=14 系列の完結

slice 20 の short-tail helper は `T < 16` の parent を先頭フレームの三結果へ分解できる。slice 49 では、この helper を変更せず、slice 47 後も coverage 上 Required / NotRun のままだった T=14 系列の残り5 parent `trailing::p04::t14`（n=38）、`trailing::p03::t14`（n=37）、`trailing::p02::t14`（n=36）、`trailing::p01::t14`（n=35）、`trailing::p00::t14`（n=34）へ適用する。T=14 系列（P00〜P10）は P05〜P10 が分解済みであり、5件すべてが Pass 側へ移れば系列完了となる。選定規則の「T=14 上限境界からの降順残りを閉じる」に従い P04→P00 の順である。5件とも trailing parent は存在するが、変更前の outcomes macro 一覧にはなく、既存 child filter と重複しないことを target audit に記録する。

実装差分は既存 `short_tail_outcomes!` macro invocation 5件の追加に閉じる。accepted expectation は `P04/T14` が `TornTail`・prefix=24・records=1、`P03/T14` が prefix=23、`P02/T14` が prefix=22、`P01/T14` が prefix=21、`P00/T14` が prefix=20 である。payload equality、verified prefix replay、record bounds、record count、seq0、StopReason、prefix length を落とさない。helper、oracle、wire format、wire 検査順、production seam、`unwind=48` は変更しない。cost risk は5件とも medium とする。cost spike だけを理由に parent 数を減らさず、slice49 でも kissat 等の solver 変更、target-local solver attribute、solver 導入を行わない。

coverage accounting は、merge 後の baseline 533行（slice48 merged coverage）から親5行を外した528行へ子15行を加えた543行である。実走 verdict は 15 Pass / 0 Fail / 0 NotRun-or-Missing で、merge accounting は543行・240 Pass / 303 Required・NotRun / 0 Fail である。親行、diagnostic run、solo rerun、control、solver probe、mutation run は二重計上しない。実走 verdict、lane ledger、cost、mutation/revert、未完走時の原因分類は [slice49 evidence](../../evidence/sv659/slice49-report.md) に記録する。production seam、wire 検査順、CRC、seq、payload copy、prefix 再 replay、unwinding assertion は変更しない。全域 Sync Commit は更新しない。

T=15 系列（P00〜P09）は slice34、T=8 系列（P00〜P16）は slice48（PR #979、merge 済み）で完結済みである。T=14 系列（P00〜P10）は本 slice で完結。T=0、T=1〜T=13 など他系列には残余 parent があるため、slice49 では K-GJ-01 全域の完了を宣言しない。actual verdict 時点の short-tail Required/NotRun は220件で、T別内訳は T00=7、T01=22、T02=23、T03=22、T04=20、T05=20、T06=19、T07=17、T08=0、T09=16、T10=15、T11=14、T12=13、T13=12、T14=0、T15=0 である。

## slice 50 K-GJ-01 short-tail T=0 系列の完結

slice 20 の short-tail helper は `T < 16` の parent を先頭フレームの三結果へ分解できる。slice 50 では、この helper を変更せず、slice 49 merge 後も coverage 上 Required / NotRun のままだった T=0 系列の残り7 parent `trailing::p22::t00`（n=42）、`trailing::p21::t00`（n=41）、`trailing::p20::t00`（n=40）、`trailing::p19::t00`（n=39）、`trailing::p18::t00`（n=38）、`trailing::p17::t00`（n=37）、`trailing::p16::t00`（n=36）へ適用する。T=0 系列（P00〜P24）は P00〜P15 と P24 が分解済み、P23 が直接 Pass であり、7件すべてが Pass 側へ移れば系列完了となる。選定規則の「T=0 上限境界からの降順残りを閉じる」に従い P22→P16 の順である。7件とも trailing parent は存在するが、変更前の outcomes macro 一覧にはなく、既存 child filter と重複しないことを target audit に記録する。

実装差分は既存 `short_tail_outcomes!` macro invocation 7件の追加に閉じる。accepted expectation は `P22/T00` が `CleanEnd`・prefix=42・records=1、`P21/T00` が prefix=41、`P20/T00` が prefix=40、`P19/T00` が prefix=39、`P18/T00` が prefix=38、`P17/T00` が prefix=37、`P16/T00` が prefix=36 である。payload equality、verified prefix replay、record bounds、record count、seq0、StopReason、prefix length を落とさない。helper、oracle、wire format、wire 検査順、production seam、`unwind=48` は変更しない。cost risk は7件とも medium とする。cost spike だけを理由に parent 数を減らさず、slice50 でも kissat 等の solver 変更、target-local solver attribute、solver 導入を行わない。

coverage accounting は、merge 後の baseline 543行（slice49 merged coverage、PR #980 取込済み）から親7行を外した536行へ子21行を加えた557行である。実走 verdict は 21 Pass / 0 Fail / 0 NotRun-or-Missing で、merge accounting は557行・261 Pass / 296 Required・NotRun / 0 Fail である。親行、diagnostic run、solo rerun、control、solver probe、mutation run は二重計上しない。実走 verdict、lane ledger、cost、mutation/revert、未完走時の原因分類は [slice50 evidence](../../evidence/sv659/slice50-report.md) に記録する。production seam、wire 検査順、CRC、seq、payload copy、prefix 再 replay、unwinding assertion は変更しない。全域 Sync Commit は更新しない。

T=15 系列（P00〜P09）は slice34、T=8 系列（P00〜P16）は slice48（PR #979、merge 済み）、T=14 系列（P00〜P10）は slice49（PR #980、merge 済み）で完結済みである。T=0 系列（P00〜P24、P23 は直接 Pass）は本 slice で完結。T=1〜T=13、T=16〜T=24 など他系列には残余 parent があるため、slice50 では K-GJ-01 全域の完了を宣言しない。actual verdict 時点の short-tail Required/NotRun は213件で、T別内訳は T00=0、T01=22、T02=23、T03=22、T04=20、T05=20、T06=19、T07=17、T08=0、T09=16、T10=15、T11=14、T12=13、T13=12、T14=0、T15=0 である。

## slice 51 K-GJ-01 header-only T=19 系列の完結

slice 21/22 の header-without-crc helper は `16 <= T <= 19` かつ `P + T <= 24` の parent を先頭フレーム3結果と第2ヘッダー終端5結果へ分解できる。slice 51 では、この helper を変更せず、slice 50 merge 後も coverage 上 Required / NotRun のままだった T=19 系列の残り4 parent `trailing::p00::t19`（n=39）、`trailing::p01::t19`（n=40）、`trailing::p02::t19`（n=41）、`trailing::p03::t19`（n=42）へ適用する。T=19 系列（P00〜P05）は P04 が slice21 で分解済み、P05 が slice18 で直接 Pass であり、4件すべてが Pass 側へ移れば header-only 領域で最初の完結系列となる。4件とも trailing parent は存在するが、変更前の outcomes macro 一覧にはなく、既存 child filter と重複しないことを target audit に記録する。

実装差分は既存 `header_without_crc_outcomes!` macro invocation 4件の追加に閉じる。accepted expectation は `P00/T19` が prefix=20・records=1、`P01/T19` が prefix=21、`P02/T19` が prefix=22、`P03/T19` が prefix=23 で、stop は終端別に BadMagic・BadVersion・BadReserved・BadLength・TornTail である。payload equality、verified prefix replay、record bounds、record count、seq0、StopReason、prefix length を落とさない。helper、oracle、wire format、wire 検査順、production seam、`unwind=48` は変更しない。cost risk は4件とも medium とする。cost spike だけを理由に parent 数を減らさず、slice51 でも kissat 等の solver 変更、target-local solver attribute、solver 導入を行わない。

coverage accounting は、merge 後の baseline 557行（slice50 merged coverage、PR #981 取込済み）から親4行を外した553行へ子28行を加えた581行である。実走 verdict は 28 Pass / 0 Fail / 0 NotRun-or-Missing で、merge accounting は581行・289 Pass / 292 Required・NotRun / 0 Fail である。親行、diagnostic run、solo rerun、control、solver probe、mutation run は二重計上しない。実走 verdict、lane ledger、cost、mutation/revert、未完走時の原因分類は [slice51 evidence](../../evidence/sv659/slice51-report.md) に記録する。production seam、wire 検査順、CRC、seq、payload copy、prefix 再 replay、unwinding assertion は変更しない。全域 Sync Commit は更新しない。

T=15 系列（P00〜P09）は slice34、T=8 系列（P00〜P16）は slice48（PR #979、merge 済み）、T=14 系列（P00〜P10）は slice49（PR #980、merge 済み）、T=0 系列（P00〜P24、P23 は直接 Pass）は slice50（PR #981、merge 済み）で完結済みである。T=19 系列（P00〜P05、P04 は slice21 分解済み、P05 は slice18 直接 Pass）は本 slice で完結。T=1〜T=13、T=16〜T=18、T=20〜T=24 など他系列には残余 parent があるため、slice51 では K-GJ-01 全域の完了を宣言しない。actual verdict 時点の short-tail Required/NotRun は213件で、T別内訳は T00=0、T01=22、T02=23、T03=22、T04=20、T05=20、T06=19、T07=17、T08=0、T09=16、T10=15、T11=14、T12=13、T13=12、T14=0、T15=0 である。header-only（T16〜T19 fixed-length parent）の Required/NotRun は20件で、T16=7、T17=7、T18=6、T19=0 である。

## slice 52 K-GJ-01 short-tail T=13 系列の完結

slice 27/28 の short-tail helper は `T < 16` の parent を先頭フレーム3結果（bad checksum・seq gap・accepted）へ分解できる。slice 52 では、この helper を変更せず、slice 51 merge 後も coverage 上 Required / NotRun のままだった T=13 系列の12 parent `trailing::p11::t13`（n=44）から `trailing::p00::t13`（n=33）まで全件へ適用する。T=13 系列は分解・直接 Pass 済みの parent がなく、12件すべてが Pass 側へ移れば short-tail 領域で6番目の完結系列となる。12件とも trailing parent は存在するが、変更前の outcomes macro 一覧にはなく、既存 child filter と重複しないことを target audit に記録する。

実装差分は既存 `short_tail_outcomes!` macro invocation 12件の追加に閉じる。accepted expectation は prefix=FIRST_END=20+P（p00_t13 が20、p11_t13 が31）・records=1・stop=TornTail である。payload equality、verified prefix replay、record bounds、record count、seq0、StopReason、prefix length を落とさない。helper、oracle、wire format、wire 検査順、production seam、`unwind=48` は変更しない。cost risk は12件とも medium とする。cost spike だけを理由に parent 数を減らさず、slice52 でも kissat 等の solver 変更、target-local solver attribute、solver 導入を行わない。

coverage accounting は、merge 後の baseline 581行（slice51 merged coverage、PR #984 取込済み）から親12行を外した569行へ子36行を加えた605行である。実走 verdict は 36 Pass / 0 Fail / 0 NotRun-or-Missing で、merge accounting は605行・325 Pass / 280 Required・NotRun / 0 Fail である。親行、diagnostic run、pipeline smoke run、solo rerun、control、solver probe、mutation run は二重計上しない。実走 verdict、lane ledger、cost、mutation/revert、未完走時の原因分類は [slice52 evidence](../../evidence/sv659/slice52-report.md) に記録する。production seam、wire 検査順、CRC、seq、payload copy、prefix 再 replay、unwinding assertion は変更しない。全域 Sync Commit は更新しない。

T=15 系列（P00〜P09）は slice34、T=8 系列（P00〜P16）は slice48（PR #979、merge 済み）、T=14 系列（P00〜P10）は slice49（PR #980、merge 済み）、T=0 系列（P00〜P24、P23 は直接 Pass）は slice50（PR #981、merge 済み）、T=19 header-only 系列（P00〜P05、P04 は slice21 分解済み、P05 は slice18 直接 Pass）は slice51（PR #984、merge 済み）で完結済みである。T=13 系列（P00〜P11）は本 slice で完結。T=1〜T=12、T=16〜T=18、T=20〜T=24 など他系列には残余 parent があるため、slice52 では K-GJ-01 全域の完了を宣言しない。actual verdict 時点の short-tail Required/NotRun は201件で、T別内訳は T00=0、T01=22、T02=23、T03=22、T04=20、T05=20、T06=19、T07=17、T08=0、T09=16、T10=15、T11=14、T12=13、T13=0、T14=0、T15=0 である。header-only（T16〜T19 fixed-length parent）の Required/NotRun は20件で、T16=7、T17=7、T18=6、T19=0 である。

## slice 53 K-GJ-01 short-tail T=12 系列の完結

slice 27/28 の short-tail helper は `T < 16` の parent を先頭フレーム3結果（bad checksum・seq gap・accepted）へ分解できる。slice 53 では、この helper を変更せず、slice 52 merge 後も coverage 上 Required / NotRun のままだった T=12 系列の13 parent `trailing::p12::t12`（n=44）から `trailing::p00::t12`（n=32）まで全件へ適用する。T=12 系列は分解・直接 Pass 済みの parent がなく、13件すべてが Pass 側へ移れば short-tail 領域で7番目の完結系列となる。13件とも trailing parent は存在するが、変更前の outcomes macro 一覧にはなく、既存 child filter と重複しないことを target audit に記録する。

実装差分は既存 `short_tail_outcomes!` macro invocation 13件の追加に閉じる。accepted expectation は prefix=FIRST_END=20+P（p00_t12 が20、p12_t12 が32）・records=1・stop=TornTail である。payload equality、verified prefix replay、record bounds、record count、seq0、StopReason、prefix length を落とさない。helper、oracle、wire format、wire 検査順、production seam、`unwind=48` は変更しない。cost risk は13件とも medium とする。cost spike だけを理由に parent 数を減らさず、slice53 でも kissat 等の solver 変更、target-local solver attribute、solver 導入を行わない。

coverage accounting は、merge 後の baseline 605行（slice52 merged coverage、PR #985 取込済み）から親13行を外した592行へ子39行を加えた631行である。実走 verdict は 39 Pass / 0 Fail / 0 NotRun-or-Missing で、merge accounting は631行・364 Pass / 267 Required・NotRun / 0 Fail である。親行、diagnostic run、pipeline smoke run、solo rerun、control、solver probe、mutation run は二重計上しない。実走 verdict、lane ledger、cost、mutation/revert、未完走時の原因分類は [slice53 evidence](../../evidence/sv659/slice53-report.md) に記録する。production seam、wire 検査順、CRC、seq、payload copy、prefix 再 replay、unwinding assertion は変更しない。全域 Sync Commit は更新しない。

T=15 系列（P00〜P09）は slice34、T=8 系列（P00〜P16）は slice48（PR #979、merge 済み）、T=14 系列（P00〜P10）は slice49（PR #980、merge 済み）、T=0 系列（P00〜P24、P23 は直接 Pass）は slice50（PR #981、merge 済み）、T=19 header-only 系列（P00〜P05、P04 は slice21 分解済み、P05 は slice18 直接 Pass）は slice51（PR #984、merge 済み）、T=13 系列（P00〜P11）は slice52（PR #985、merge 済み）で完結済みである。T=12 系列（P00〜P12）は本 slice で完結。T=1〜T=11、T=16〜T=18、T=20〜T=24 など他系列には残余 parent があるため、slice53 では K-GJ-01 全域の完了を宣言しない。actual verdict 時点の short-tail Required/NotRun は188件で、T別内訳は T00=0、T01=22、T02=23、T03=22、T04=20、T05=20、T06=19、T07=17、T08=0、T09=16、T10=15、T11=14、T12=0、T13=0、T14=0、T15=0 である。header-only（T16〜T19 fixed-length parent）の Required/NotRun は20件で、T16=7、T17=7、T18=6、T19=0 である。

## slice 54 K-GJ-01 short-tail T=11 系列の完結

slice 27/28 の short-tail helper は `T < 16` の parent を先頭フレーム3結果（bad checksum・seq gap・accepted）へ分解できる。slice 54 では、この helper を変更せず、slice 53 merge 後も coverage 上 Required / NotRun のままだった T=11 系列の14 parent `trailing::p13::t11`（n=44）から `trailing::p00::t11`（n=31）まで全件へ適用する。T=11 系列は分解・直接 Pass 済みの parent がなく、14件すべてが Pass 側へ移れば short-tail 領域で8番目の完結系列となる。14件とも trailing parent は存在するが、変更前の outcomes macro 一覧にはなく、既存 child filter と重複しないことを target audit に記録する。

実装差分は既存 `short_tail_outcomes!` macro invocation 14件の追加に閉じる。accepted expectation は prefix=FIRST_END=20+P（p00_t11 が20、p13_t11 が33）・records=1・stop=TornTail である。payload equality、verified prefix replay、record bounds、record count、seq0、StopReason、prefix length を落とさない。helper、oracle、wire format、wire 検査順、production seam、`unwind=48` は変更しない。cost risk は14件とも medium とする。cost spike だけを理由に parent 数を減らさず、slice54 でも kissat 等の solver 変更、target-local solver attribute、solver 導入を行わない。

coverage accounting は、baseline 631行（slice53 coverage audit の merged coverage、PR #987 時点）から親14行を外した617行へ子42行を加えた659行である。実走 verdict は 42 Pass / 0 Fail / 0 NotRun-or-Missing で、merge accounting は659行・406 Pass / 253 Required・NotRun / 0 Fail である。親行、diagnostic run、pipeline smoke run、solo rerun、control、solver probe、mutation run は二重計上しない。実走 verdict、lane ledger、cost、mutation/revert、未完走時の原因分類は [slice54 evidence](../../evidence/sv659/slice54-report.md) に記録する。production seam、wire 検査順、CRC、seq、payload copy、prefix 再 replay、unwinding assertion は変更しない。全域 Sync Commit は更新しない。

T=15 系列（P00〜P09）は slice34、T=8 系列（P00〜P16）は slice48（PR #979、merge 済み）、T=14 系列（P00〜P10）は slice49（PR #980、merge 済み）、T=0 系列（P00〜P24、P23 は直接 Pass）は slice50（PR #981、merge 済み）、T=19 header-only 系列（P00〜P05、P04 は slice21 分解済み、P05 は slice18 直接 Pass）は slice51（PR #984、merge 済み）、T=13 系列（P00〜P11）は slice52（PR #985、merge 済み）、T=12 系列（P00〜P12）は slice53（PR #987、merge 済み）で完結済みである。T=11 系列（P00〜P13）は本 slice で完結。T=1〜T=10、T=16〜T=18、T=20〜T=24 など他系列には残余 parent があるため、slice54 では K-GJ-01 全域の完了を宣言しない。actual verdict 時点の short-tail Required/NotRun は174件で、T別内訳は T00=0、T01=22、T02=23、T03=22、T04=20、T05=20、T06=19、T07=17、T08=0、T09=16、T10=15、T11=0、T12=0、T13=0、T14=0、T15=0 である。header-only（T16〜T19 fixed-length parent）の Required/NotRun は20件で、T16=7、T17=7、T18=6、T19=0 である。
## slice 55 K-GJ-01 short-tail T=10 系列の完結

slice 27/28 の short-tail helper は `T < 16` の parent を先頭フレーム3結果（bad checksum・seq gap・accepted）へ分解できる。slice 55 では、この helper を変更せず、slice 54 merge 後も coverage 上 Required / NotRun のままだった T=10 系列の15 parent `trailing::p14::t10`（n=44）から `trailing::p00::t10`（n=30）まで全件へ適用する。T=10 系列は分解・直接 Pass 済みの parent がなく、15件すべてが Pass 側へ移れば short-tail 領域で9番目の完結系列となる。15件とも trailing parent は存在するが、変更前の outcomes macro 一覧にはなく、既存 child filter と重複しないことを target audit に記録する。

実装差分は既存 `short_tail_outcomes!` macro invocation 15件の追加に閉じる。accepted expectation は prefix=FIRST_END=20+P（p00_t10 が20、p14_t10 が34）・records=1・stop=TornTail である。payload equality、verified prefix replay、record bounds、record count、seq0、StopReason、prefix length を落とさない。helper、oracle、wire format、wire 検査順、production seam、`unwind=48` は変更しない。cost risk は15件とも medium とする。cost spike だけを理由に parent 数を減らさず、slice55 でも kissat 等の solver 変更、target-local solver attribute、solver 導入を行わない。

coverage accounting は、baseline 659行（slice54 coverage audit の merged coverage、PR #988 時点）から親15行を外した644行へ子45行を加えた689行である。実走 verdict は 45 Pass / 0 Fail / 0 NotRun-or-Missing で、merge accounting は689行・451 Pass / 238 Required・NotRun / 0 Fail である。親行、diagnostic run、pipeline smoke run、solo rerun、control、solver probe、mutation run は二重計上しない。実走 verdict、lane ledger、cost、mutation/revert、未完走時の原因分類は [slice55 evidence](../../evidence/sv659/slice55-report.md) に記録する。production seam、wire 検査順、CRC、seq、payload copy、prefix 再 replay、unwinding assertion は変更しない。全域 Sync Commit は更新しない。

T=15 系列（P00〜P09）は slice34、T=8 系列（P00〜P16）は slice48（PR #979、merge 済み）、T=14 系列（P00〜P10）は slice49（PR #980、merge 済み）、T=0 系列（P00〜P24、P23 は直接 Pass）は slice50（PR #981、merge 済み）、T=19 header-only 系列（P00〜P05、P04 は slice21 分解済み、P05 は slice18 直接 Pass）は slice51（PR #984、merge 済み）、T=13 系列（P00〜P11）は slice52（PR #985、merge 済み）、T=12 系列（P00〜P12）は slice53（PR #987、merge 済み）、T=11 系列（P00〜P13）は slice54（PR #988、merge 済み）で完結済みである。T=10 系列（P00〜P14）は本 slice で完結。T=1〜T=9、T=16〜T=18、T=20〜T=24 など他系列には残余 parent があるため、slice55 では K-GJ-01 全域の完了を宣言しない。actual verdict 時点の short-tail Required/NotRun は159件で、T別内訳は T00=0、T01=22、T02=23、T03=22、T04=20、T05=20、T06=19、T07=17、T08=0、T09=16、T10=0、T11=0、T12=0、T13=0、T14=0、T15=0 である。header-only（T16〜T19 fixed-length parent）の Required/NotRun は20件で、T16=7、T17=7、T18=6、T19=0 である。
## slice 56 K-GJ-01 short-tail T=9 系列の完結

slice 27/28 の short-tail helper は `T < 16` の parent を先頭フレーム3結果（bad checksum・seq gap・accepted）へ分解できる。slice 56 では、この helper を変更せず、slice 55 merge 後も coverage 上 Required / NotRun のままだった T=9 系列の16 parent `trailing::p15::t09`（n=44）から `trailing::p00::t09`（n=29）まで全件へ適用する。T=9 系列は分解・直接 Pass 済みの parent がなく、16件すべてが Pass 側へ移れば short-tail 領域で10番目の完結系列となる。16件とも trailing parent は存在するが、変更前の outcomes macro 一覧にはなく、既存 child filter と重複しないことを target audit に記録する。

実装差分は既存 `short_tail_outcomes!` macro invocation 16件の追加に閉じる。accepted expectation は prefix=FIRST_END=20+P（p00_t09 が20、p15_t09 が35）・records=1・stop=TornTail である。payload equality、verified prefix replay、record bounds、record count、seq0、StopReason、prefix length を落とさない。helper、oracle、wire format、wire 検査順、production seam、`unwind=48` は変更しない。cost risk は16件とも medium とする。cost spike だけを理由に parent 数を減らさず、slice56 でも kissat 等の solver 変更、target-local solver attribute、solver 導入を行わない。

coverage accounting は、baseline 689行（slice55 coverage audit の merged coverage、PR #989 時点）から親16行を外した673行へ子48行を加えた721行である。実走 verdict は 48 Pass / 0 Fail / 0 NotRun-or-Missing で、merge accounting は721行・499 Pass / 222 Required・NotRun / 0 Fail である。親行、diagnostic run、pipeline smoke run、solo rerun、control、solver probe、mutation run は二重計上しない。実走 verdict、lane ledger、cost、mutation/revert、未完走時の原因分類は [slice56 evidence](../../evidence/sv659/slice56-report.md) に記録する。production seam、wire 検査順、CRC、seq、payload copy、prefix 再 replay、unwinding assertion は変更しない。全域 Sync Commit は更新しない。

T=15 系列（P00〜P09）は slice34、T=8 系列（P00〜P16）は slice48（PR #979、merge 済み）、T=14 系列（P00〜P10）は slice49（PR #980、merge 済み）、T=0 系列（P00〜P24、P23 は直接 Pass）は slice50（PR #981、merge 済み）、T=19 header-only 系列（P00〜P05、P04 は slice21 分解済み、P05 は slice18 直接 Pass）は slice51（PR #984、merge 済み）、T=13 系列（P00〜P11）は slice52（PR #985、merge 済み）、T=12 系列（P00〜P12）は slice53（PR #987、merge 済み）、T=11 系列（P00〜P13）は slice54（PR #988、merge 済み）、T=10 系列（P00〜P14）は slice55（PR #989、merge 済み）で完結済みである。T=9 系列（P00〜P15）は本 slice で完結。T=1〜T=7、T=16〜T=18、T=20〜T=24 など他系列には残余 parent があるため、slice56 では K-GJ-01 全域の完了を宣言しない。actual verdict 時点の short-tail Required/NotRun は143件で、T別内訳は T00=0、T01=22、T02=23、T03=22、T04=20、T05=20、T06=19、T07=17、T08=0、T09=0、T10=0、T11=0、T12=0、T13=0、T14=0、T15=0 である。header-only（T16〜T19 fixed-length parent）の Required/NotRun は20件で、T16=7、T17=7、T18=6、T19=0 である。
## slice 57 K-GJ-01 short-tail T=7 系列の完結

slice 27/28 の short-tail helper は `T < 16` の parent を先頭フレーム3結果（bad checksum・seq gap・accepted）へ分解できる。slice 57 では、この helper を変更せず、slice 56 merge 後も coverage 上 Required / NotRun のままだった T=7 系列の残り17 parent `trailing::p17::t07`（n=44）から `trailing::p00::t07`（n=27）まで全件へ適用する。T=7 系列（P00〜P17）のうち P05（n=32）は slice23 で分解済みであり、本 slice の17件が Pass 側へ移れば short-tail 領域で11番目の完結系列となる。17件とも trailing parent は存在するが、変更前の outcomes macro 一覧にはなく、既存 child filter と重複しないことを target audit に記録する。

実装差分は既存 `short_tail_outcomes!` macro invocation 17件の追加に閉じる。accepted expectation は prefix=FIRST_END=20+P（p00_t07 が20、p17_t07 が37）・records=1・stop=TornTail である。payload equality、verified prefix replay、record bounds、record count、seq0、StopReason、prefix length を落とさない。helper、oracle、wire format、wire 検査順、production seam、`unwind=48` は変更しない。cost risk は17件とも medium とする。cost spike だけを理由に parent 数を減らさず、slice57 でも kissat 等の solver 変更、target-local solver attribute、solver 導入を行わない。

coverage accounting は、baseline 721行（slice56 coverage audit の merged coverage、PR #990 時点）から親17行を外した704行へ子51行を加えた755行である。実走 verdict は 51 Pass / 0 Fail / 0 NotRun-or-Missing で、merge accounting は755行・550 Pass / 205 Required・NotRun / 0 Fail である。親行、diagnostic run、pipeline smoke run、solo rerun、control、solver probe、mutation run は二重計上しない。実走 verdict、lane ledger、cost、mutation/revert、未完走時の原因分類は [slice57 evidence](../../evidence/sv659/slice57-report.md) に記録する。production seam、wire 検査順、CRC、seq、payload copy、prefix 再 replay、unwinding assertion は変更しない。全域 Sync Commit は更新しない。

T=15 系列（P00〜P09）は slice34、T=8 系列（P00〜P16）は slice48（PR #979、merge 済み）、T=14 系列（P00〜P10）は slice49（PR #980、merge 済み）、T=0 系列（P00〜P24、P23 は直接 Pass）は slice50（PR #981、merge 済み）、T=19 header-only 系列（P00〜P05、P04 は slice21 分解済み、P05 は slice18 直接 Pass）は slice51（PR #984、merge 済み）、T=13 系列（P00〜P11）は slice52（PR #985、merge 済み）、T=12 系列（P00〜P12）は slice53（PR #987、merge 済み）、T=11 系列（P00〜P13）は slice54（PR #988、merge 済み）、T=10 系列（P00〜P14）は slice55（PR #989、merge 済み）、T=9 系列（P00〜P15）は slice56（PR #990、merge 済み）で完結済みである。T=7 系列（P00〜P17、P05 は slice23 分解済み）は本 slice で完結。T=1〜T=6、T=16〜T=18、T=20〜T=24 など他系列には残余 parent があるため、slice57 では K-GJ-01 全域の完了を宣言しない。actual verdict 時点の short-tail Required/NotRun は126件で、T別内訳は T00=0、T01=22、T02=23、T03=22、T04=20、T05=20、T06=19、T07=0、T08=0、T09=0、T10=0、T11=0、T12=0、T13=0、T14=0、T15=0 である。header-only（T16〜T19 fixed-length parent）の Required/NotRun は20件で、T16=7、T17=7、T18=6、T19=0 である。
## slice 58 K-GJ-01 short-tail T=6 系列の完結

slice 27/28 の short-tail helper は `T < 16` の parent を先頭フレーム3結果（bad checksum・seq gap・accepted）へ分解できる。slice 58 では、この helper を変更せず、slice 57 merge 後も coverage 上 Required / NotRun のままだった T=6 系列の残り19 parent `trailing::p18::t06`（n=44）から `trailing::p00::t06`（n=26）まで全件へ適用する。T=6 系列（P00〜P18）は事前分解済みの parent を持たず19件全てが対象であり、本 slice の19件が Pass 側へ移れば short-tail 領域で12番目の完結系列となる。19件とも trailing parent は存在するが、変更前の outcomes macro 一覧にはなく、既存 child filter と重複しないことを target audit に記録する。

実装差分は既存 `short_tail_outcomes!` macro invocation 19件の追加に閉じる。accepted expectation は prefix=FIRST_END=20+P（p00_t06 が20、p18_t06 が38）・records=1・stop=TornTail である。payload equality、verified prefix replay、record bounds、record count、seq0、StopReason、prefix length を落とさない。helper、oracle、wire format、wire 検査順、production seam、`unwind=48` は変更しない。cost risk は19件とも medium とする。cost spike だけを理由に parent 数を減らさず、slice58 でも kissat 等の solver 変更、target-local solver attribute、solver 導入を行わない。

coverage accounting は、baseline 755行（slice57 coverage audit の merged coverage、PR #991 時点）から親19行を外した736行へ子57行を加えた793行である。実走 verdict は 57 Pass / 0 Fail / 0 NotRun-or-Missing で、merge accounting は793行・607 Pass / 186 Required・NotRun / 0 Fail である。親行、diagnostic run、pipeline smoke run、solo rerun、control、solver probe、mutation run は二重計上しない。実走 verdict、lane ledger、cost、mutation/revert、未完走時の原因分類は [slice58 evidence](../../evidence/sv659/slice58-report.md) に記録する。production seam、wire 検査順、CRC、seq、payload copy、prefix 再 replay、unwinding assertion は変更しない。全域 Sync Commit は更新しない。

T=15 系列（P00〜P09）は slice34、T=8 系列（P00〜P16）は slice48（PR #979、merge 済み）、T=14 系列（P00〜P10）は slice49（PR #980、merge 済み）、T=0 系列（P00〜P24、P23 は直接 Pass）は slice50（PR #981、merge 済み）、T=19 header-only 系列（P00〜P05、P04 は slice21 分解済み、P05 は slice18 直接 Pass）は slice51（PR #984、merge 済み）、T=13 系列（P00〜P11）は slice52（PR #985、merge 済み）、T=12 系列（P00〜P12）は slice53（PR #987、merge 済み）、T=11 系列（P00〜P13）は slice54（PR #988、merge 済み）、T=10 系列（P00〜P14）は slice55（PR #989、merge 済み）、T=9 系列（P00〜P15）は slice56（PR #990、merge 済み）、T=7 系列（P00〜P17、P05 は slice23 分解済み）は slice57（PR #991、merge 済み）で完結済みである。T=6 系列（P00〜P18）は本 slice で完結。T=1〜T=5、T=16〜T=18、T=20〜T=24 など他系列には残余 parent があるため、slice58 では K-GJ-01 全域の完了を宣言しない。actual verdict 時点の short-tail Required/NotRun は107件で、T別内訳は T00=0、T01=22、T02=23、T03=22、T04=20、T05=20、T06=0、T07=0、T08=0、T09=0、T10=0、T11=0、T12=0、T13=0、T14=0、T15=0 である。header-only（T16〜T19 fixed-length parent）の Required/NotRun は20件で、T16=7、T17=7、T18=6、T19=0 である。

## slice 59 K-GJ-01 short-tail T=5 系列の完結

slice 27/28 の short-tail helper は `T < 16` の parent を先頭フレーム3結果（bad checksum・seq gap・accepted）へ分解できる。slice 59 では、この helper を変更せず、slice 58 merge 後も coverage 上 Required / NotRun のままだった T=5 系列の残り20 parent `trailing::p19::t05`（n=44）から `trailing::p00::t05`（n=25）まで全件へ適用する。T=5 系列（P00〜P19）は事前分解済みの parent を持たず20件全てが対象であり、本 slice の20件が Pass 側へ移れば short-tail 領域で13番目の完結系列となる。20件とも trailing parent は存在するが、変更前の outcomes macro 一覧にはなく、既存 child filter と重複しないことを target audit に記録する。

実装差分は既存 `short_tail_outcomes!` macro invocation 20件の追加に閉じる。accepted expectation は prefix=FIRST_END=20+P（p00_t05 が20、p19_t05 が39）・records=1・stop=TornTail である。payload equality、verified prefix replay、record bounds、record count、seq0、StopReason、prefix length を落とさない。helper、oracle、wire format、wire 検査順、production seam、`unwind=48` は変更しない。cost risk は20件とも medium とする。cost spike だけを理由に parent 数を減らさず、slice59 でも kissat 等の solver 変更、target-local solver attribute、solver 導入を行わない。

coverage accounting は、baseline 793行（slice58 coverage audit の merged coverage、PR #1010 時点）から親20行を外した773行へ子60行を加えた833行である。実走 verdict は 60 Pass / 0 Fail / 0 NotRun-or-Missing で、merge accounting は833行・667 Pass / 166 Required・NotRun / 0 Fail である。親行、diagnostic run、pipeline smoke run、solo rerun、control、solver probe、mutation run は二重計上しない。実走 verdict、lane ledger、cost、mutation/revert、未完走時の原因分類は [slice59 evidence](../../evidence/sv659/slice59-report.md) に記録する。production seam、wire 検査順、CRC、seq、payload copy、prefix 再 replay、unwinding assertion は変更しない。全域 Sync Commit は更新しない。

T=15 系列（P00〜P09）は slice34、T=8 系列（P00〜P16）は slice48（PR #979、merge 済み）、T=14 系列（P00〜P10）は slice49（PR #980、merge 済み）、T=0 系列（P00〜P24、P23 は直接 Pass）は slice50（PR #981、merge 済み）、T=19 header-only 系列（P00〜P05、P04 は slice21 分解済み、P05 は slice18 直接 Pass）は slice51（PR #984、merge 済み）、T=13 系列（P00〜P11）は slice52（PR #985、merge 済み）、T=12 系列（P00〜P12）は slice53（PR #987、merge 済み）、T=11 系列（P00〜P13）は slice54（PR #988、merge 済み）、T=10 系列（P00〜P14）は slice55（PR #989、merge 済み）、T=9 系列（P00〜P15）は slice56（PR #990、merge 済み）、T=7 系列（P00〜P17、P05 は slice23 分解済み）は slice57（PR #991、merge 済み）、T=6 系列（P00〜P18）は slice58（PR #1010、merge 済み）で完結済みである。T=5 系列（P00〜P19）は本 slice で完結。T=1〜T=4、T=16〜T=18、T=20〜T=24 など他系列には残余 parent があるため、slice59 では K-GJ-01 全域の完了を宣言しない。actual verdict 時点の short-tail Required/NotRun は87件で、T別内訳は T00=0、T01=22、T02=23、T03=22、T04=20、T05=0、T06=0、T07=0、T08=0、T09=0、T10=0、T11=0、T12=0、T13=0、T14=0、T15=0 である。header-only（T16〜T19 fixed-length parent）の Required/NotRun は20件で、T16=7、T17=7、T18=6、T19=0 である。
