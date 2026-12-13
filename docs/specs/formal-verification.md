---
id: "SPEC-sv601frmlvrf0slice1"
type: "spec"
status: "proposed"
title: "Verification Specification — Journal/Authorization/Recovery の Property・保証・検証設計"
created: "2026-11-23"
updated: "2026-12-11"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/601"
  changes:
    added:
      - type: "dir"
        path: "crates/synvelis-gateway/tests/formal_journal/"
      - type: "file"
        path: "crates/synvelis-recording/tests/formal_journal.rs"
      - type: "file"
        path: "tools/run-formal-kani.mjs"
      - type: "doc"
        path: "docs/specs/formal-verification.md"
      - type: "dir"
        path: "evidence/sv601/"
    modified:
      - type: "file"
        path: "Cargo.toml"
      - type: "file"
        path: "crates/synvelis-gateway/Cargo.toml"
      - type: "file"
        path: "crates/synvelis-recording/Cargo.toml"
      - type: "file"
        path: "mise.toml"
      - type: "file"
        path: ".agents/skills/verify-synvelis/SKILL.md"
      - type: "file"
        path: "Cargo.lock"
    deleted: []
    renamed: []
    moved: []
    generated: []
  implements: []
  implemented-by: []
  depends-on: []
  blocks: []
  supersedes: []
  superseded-by: []
  related:
    - ".agents/skills/verify-synvelis/SKILL.md"
    - "https://github.com/scarecrow173/synvelis/issues/659"
    - "https://github.com/scarecrow173/synvelis/issues/662"
    - "docs/designs/issue-659-verification-redesign.md"
    - "docs/test-specs/issue-659-verification-redesign.md"
  refines: []
  refined-by: []
  derives-from:
    - "https://github.com/scarecrow173/synvelis/issues/601"
    - "https://github.com/scarecrow173/ruviform/issues/806"
  derived-by: []
---

# Verification Specification — Journal/Authorization/Recovery の検証仕様

本書は Synvelis 固有の Verification Specification（検証仕様書）である。
`POLICIES.md` §6 が保証種別・要求状態・verdict・失敗原因・同期状態の
独立軸、粒度・境界・手法選定規則、健全性・禁止事項の正本であり、本書は
それらの原則を複製せず参照する。本書が記述するのは、対象・Property・
必要な保証強度・具体的な粒度/境界/仮定/Bound・選択した手法と理由・
補完検証・残留リスク・実行予算/実行契機・未証明領域である。実行手順と
過去の実行結果は `.agents/skills/verify-synvelis/`（Runbook）と
`evidence/` が正本であり、本書はそれらへの参照を置く。

対象は Gateway Commit Journal、Recording Staging Journal、CRC32 /
integrity digest、Session Transition、Authorization Boundary、Recovery
ordering の 6 系統である。製品の機能契約は各 crate の実装と既存製品
仕様を正本とし、本書は検証側の契約（何を・どの粒度・どの保証で・どこ
まで証明するか）を固定する。`scarecrow173/synvelis#659` の再設計は
進行中であり、本書はその最終形ではなく現行の検証対象・Property・
未証明領域を正直に記述する。OS-L1/GUI-L2/EXT-L3 の受入は
`POLICIES.md` §2/§7 の別保証面であり、本書の対象外である。

## 1. Purpose and Scope

### 目的

Journal codec・CRC32・session 遷移・authorization boundary・
recovery ordering について、製品契約に対応する Property を識別し、
各 Property に必要な保証強度・要求状態・検証粒度・境界・仮定・Bound・
手法とその理由・補完検証・残留リスク・実行予算を定める。局所 proof・
抽象モデル・Property Test の成功を、未証明の上位契約や実装全体の
Proof Pass へ読み替えないことを構造で強制する。

### 責務分離

| 場所 | 責務 |
| --- | --- |
| `POLICIES.md` §6 | 共通原則・保証種別・判定語彙・禁止事項の正本。本書は参照のみ |
| 本書 | Synvelis 固有の検証対象・Property・保証・粒度・境界・手法・予算・未証明領域 |
| `.agents/skills/verify-synvelis/` | 環境構築・実行・選択実行・変更影響評価・再検証・mutation 記録の操作手順（Runbook） |
| `crates/*/src`・`tests`・`tools/` | proof・Property Test・モデルの実装 |
| `mise.toml` | 正規の実行入口（`test-formal` / `test-formal-kani` / `test-formal-recovery-model`） |
| `evidence/` | 対象 SHA・ツール版・実行条件・verdict・計測・mutation・Sync Commit・過去の判断根拠 |

### 適用範囲と対象外

- 適用: §2 の 6 検証対象に属する pure codec・有限状態機械・認可判定・
  crash ordering の契約。
- 対象外: OS/GUI/実機 ABI の受入（POLICIES.md §2/§7）、RT 性能、
  Project 整合性、製品機能追加、保証強度や契約の再決定、全 proof の
  一括再実行、CI 必須化の判断。

## 2. Verification Targets

| 対象 | 製品契約の正本 | 選定理由 | 主なリスク |
| --- | --- | --- | --- |
| Gateway Commit Journal | `crates/synvelis-gateway/src/journal.rs`（`replay`/`encode_frame`）、`commit.rs`（`JournalPayload` serde）、`id.rs`（u128 tagged-id） | commit journal の破損分類・seq 規律・冪等 payload の wire 契約。破損 stream を誤って committed state の根拠にしないことが核心 | 破損/切断 stream の誤分類、seq 欠番の見逃し、cap 境界の不整合 |
| Recording Staging Journal | `crates/synvelis-recording/src/journal.rs`（`replay_journal`/`encode_record`/`JournalAppender`） | staging journal の同型分類契約・採番規律・Chunk/cap 境界 | gateway と同型の破損分類リスク + Chunk の可変長 payload |
| CRC32 / integrity digest | `crates/synvelis-recording/src/crc32.rs`（`crc32`/`Crc32`/`digest_fold`/`IntegrityDigest`） | 逐次/一括 CRC の同値と決定的 fold は integrity 判定の根拠 | 実装差による digest 不一致、fold 連鎖の非決定性 |
| Session Transition | `crates/synvelis-recording/src/session.rs`（`SessionState`/`legal_transition`/`require_transition`/acceptance gates） | 録音 session の合法遷移は有限 4×4 で全域証明可能な最も完全な保証対象 | 違法遷移・acceptance gate の取りこぼし |
| Authorization Boundary | `crates/synvelis-gateway/src/wire.rs`（`WireRequest::parse`）、`policy.rs`（`GrantPolicy`）、`gateway.rs`（bind）、`schema.rs`（`ValueSchema`） | wire→bind→decision→外部依存の認可境界。権限昇格・存在秘匿・budget 消費の核心 | forbidden key 見逃し、deny 優先順位の逆転、budget の二重/無消費、scope/effects の拡大解釈 |
| Recovery ordering | `crates/synvelis-recording` の checkpoint/recovery/commit publication（`StreamWriter`、`recovery::recover_stream_finalize`、`JournalAppender::resumed`、`prepare_manifest`/`commit_session`/`apply_commit`） | crash point を跨ぐ副作用順序。codec の局所 proof では表現できない ordering property がある | media sync 前の checkpoint 誤 durable 化、frontier 後退、commit 二重適用、resume seq 衝突 |

各対象の契約詳細・旧契約との対応は §3 の catalog と
`docs/designs/issue-659-verification-redesign.md` §5 matrix を正本とする。

## 3. Property Catalog

Property ID は `docs/designs/issue-659-verification-redesign.md` §5/§7 と
`evidence/sv659/inventory.json` の命名規則に従う。`PT` は
`mise run test-formal` の proptest/Example lane、`BE` は Kani
bounded proof、`oracle` は deterministic finite explicit-state
oracle（test 実装の全行走査）、`model` は explicit-state
model checker を示す。verdict は各 Property の最新の正直な状態で
あり、部分保証を全域保証へ読み替えない。

### 3.1 Gateway Commit Journal

製品契約: `replay(&[u8])` は任意入力で panic せず、`stop` は閉じた
`StopReason` 集合、`prefix_len ≤ len`、`CleanEnd` iff 全 byte 検証、
検証 record の seq は 0 から連番、検証済み prefix 単体は必ず
`CleanEnd`。`encode_frame` は記述 layout（LE magic `0x4A4A`/version/
reserved=0/seq/payload_len/payload/crc32）を emit し、
`payload_len ≤ MAX_PAYLOAD`(16 MiB) で `Some`、超過で `None`。
`JournalPayload` serde は全 6 variant の無損失往復と
`deny_unknown_fields`、u128 tagged-id は `"<kind>-<32 lowercase hex>"`
文字列契約を持つ。corruption 耐性として、record k 内部の 1 byte 変異は
k 以降を intact 化できない（replay は k の直前で必ず停止）。

| Property | 契約（要約） | 必要保証 | 要求状態 | 現行 verdict | 証跡 |
| --- | --- | --- | --- | --- | --- |
| GJ-P01 `replay_arbitrary_bytes_contract` | 任意 byte 列で分類契約全体 | PT + 代表 BE | Required | Pass（PT） | `evidence/sv659/` matrix GJ-P01、K-GJ-01 は §3.1 proofs 参照 |
| GJ-P02 `encode_frame_layout` | emit layout の byte 一致 | PT | PT十分 | Pass（PT） | 同上 |
| GJ-P03 `encode_seq0_replays_clean` | seq0 frame の payload 同一復元 | PT + BE(固定長) | Required | Pass（PT + K-GJ-02 BE） | K-GJ-02 Pass（固定 12B seq0 単 record の内側のみ） |
| GJ-P04 `encode_nonzero_seq_is_gap` | seq≠0 単一 frame は `SequenceGap` | PT + BE | Required候補 | Pass（PT + K-GJ-03 BE） | K-GJ-03 Pass（固定 8B 任意非零 seq 単 record の内側のみ） |
| GJ-P05 `encode_stream_roundtrip` | 連番 stream の順序・payload 保持 | PT | PT十分 | Pass（PT） | 全長 BE への転用なし |
| GJ-P06 `single_byte_corruption_never_verifies_past_it` | 1 byte 変異は k 以降を intact 化しない | PT（mutation 検証済） | Required | Pass（PT + mutation killed） | `evidence/sv659/mutation-runs.jsonl` M-GJ-CRC |
| GJ-P07 `truncation_is_torn_tail_or_boundary_clean` | 切断位置で `TornTail`/`CleanEnd` | PT | PT十分 | Pass（PT） | Recovery ordering への接続条件 |
| GJ-P08 `trailing_garbage_stops_at_boundary` | 有効 stream 後の非 magic tail は境界で停止 | PT | PT十分 | Pass（PT） | K-GJ-01 任意 stream 領域で補完予定 |
| GJ-P09 `journal_payload_serde_roundtrip` | 全 6 variant の serde 無損失往復 | PT | PT十分 | Pass（PT） | serde は Kani 対象外（§4.4） |
| GJ-P10 `journal_payload_rejects_unknown_fields` | inner record の未知 field 拒否 | PT | PT十分 | Pass（PT） | 同上 |
| GJ-P11 `u128_tagged_id_serde_contract` | tagged-id 文字列契約 | PT | PT十分 | Pass（PT） | 対象は 3 種 id |
| GJ-P12 `encode_frame_over_cap_refused` | `MAX_PAYLOAD` 超で `None` | Example + PT | Example十分 | Pass | cap 超全長は未証明 |
| GJ-P13 `encode_frame_at_cap_roundtrips` | `MAX_PAYLOAD` ちょうどで roundtrip | Example | Example十分 | Pass | 固定 16 MiB の 1 例 |
| GJ-P14 `saved_record_rejects_unknown_field` | `Saved` record の未知 field 拒否 | Example | Example十分 | Pass | 他 variant は GJ-P09/P10 |
| K-GJ-01 replay 分類契約 proofs | ≤44B 任意 stream の分類契約を coverage-preserving に分割（exact-length 45 shard + class oracle + trailing outcome shard） | Bounded Exhaustive（未完了） | Required | **NotRun（分解継続中）** | slice 49 時点 merge accounting 543 行・240 Pass / 303 Required・NotRun / 0 Fail。`evidence/sv659/slice*-report.md`、T=8/T=14/T=15 系列は完結、T=0〜T=13 に残余 parent |
| K-GJ-02 `encode_replay_roundtrip_bounded` | 固定 12B payload・seq0 単 record roundtrip | Bounded Exhaustive | Required | Pass | `evidence/sv659/formal-proof-runs.jsonl`、可変長・複数 record・full stream は対象外 |
| K-GJ-03 `nonzero_seq_is_gap_bounded` | 固定 8B payload・任意 seq≠0 が `SequenceGap` | Bounded Exhaustive | Required候補 | Pass | 同上、複数 record 欠番・上位 resume は対象外 |

### 3.2 Recording Staging Journal

製品契約: `replay_journal(&[u8])` は gateway と同型の分類契約
（`StopReason` 集合・`prefix_len`・連番 seq・`last_seq` = 最終
intact record）。`encode_record`/`JournalAppender` は記述 layout
（LE magic `0x4A52`/version/kind∈{1,2,3}/seq/len/payload/crc32）を
emit し、`JournalAppender::encode_next` が seq 採番を所有する。
`resumed(n)` は n から採番するが fresh replay では `SequenceGap`
で止まる（途中再開の非互換を pin）。Chunk payload は
`58 + 48*n` byte で `MAX_PAYLOAD`(1 MiB) cap を持つ。

| Property | 契約（要約） | 必要保証 | 要求状態 | 現行 verdict | 証跡 |
| --- | --- | --- | --- | --- | --- |
| RJ-P01 `replay_journal_arbitrary_bytes_contract` | 任意 byte 列で分類契約全体 | PT + 代表 BE | Required | Pass（PT + K-RJ-01 BE） | K-RJ-01 Pass（§3.2 proofs） |
| RJ-P02 `encode_record_layout` | emit layout の byte 一致 | PT | PT十分 | Pass（PT） | span count 飽和・cap exact は別 test |
| RJ-P03 `encode_record_seq0_replays` | seq0 record が全 3 kind で復元 | PT + BE(固定長 kind) | Required | Pass（PT + K-RJ-02 BE） | Chunk は PT + cap 例証で補完 |
| RJ-P04 `encode_record_nonzero_seq_is_gap` | seq≠0 単一 record は `SequenceGap` | PT | Required候補 | Pass（PT） | 録音側小 harness 追加可否は未評価 |
| RJ-P05 `appender_stream_roundtrip_and_seq_discipline` | Appender の連番採番と stream 保持 | PT | PT十分 | Pass（PT） | resume 接続は未証明 |
| RJ-P06 `resumed_appender_frames_gap_as_fresh_stream` | `resumed(n)` の fresh replay は `SequenceGap` | PT（契約 pin） | PT十分 | Pass（PT） | Recovery モデルの前提条件 |
| RJ-P07 `single_byte_corruption_never_verifies_past_it` | 1 byte 変異は k 以降を intact 化しない | PT（mutation 検証済） | Required | Pass（PT + mutation killed） | `evidence/sv659/mutation-runs.jsonl` M-RJ-SEQ 系 |
| RJ-P08 `truncation_is_torn_tail_or_boundary_clean` | 切断位置で `TornTail`/`CleanEnd` | PT | PT十分 | Pass（PT） | Recovery ordering への接続条件 |
| RJ-P09 `trailing_garbage_stops_at_boundary` | 有効 stream 後の非 magic tail は record 境界で停止 | PT | PT十分 | Pass（PT） | K-RJ-01 領域で補完 |
| RJ-P14 `chunk_record_over_cap_refused` | `MAX_PAYLOAD` 超で `None` | Example | Example十分 | Pass | u16=65535 付近全境界は未証明 |
| RJ-P15 `chunk_record_at_cap_boundary` | 21844 spans in-cap・21845 over-cap | Example | Example十分 | Pass | 中間全 n は未証明 |
| K-RJ-01 replay 分類契約 proofs | ≤44B 任意 stream の分類契約を exact-length 45 shard + class oracle に分割 | Bounded Exhaustive | Required | **Pass**（slice15） | `evidence/sv659/verification.md` slice 15。44B 超・valid record decode 成功・非空 verified records・Chunk allocation・FS recovery は対象外 |
| K-RJ-02 `encode_replay_roundtrip_checkpoint/finalize_bounded` | Checkpoint/Finalize 固定長 kind・seq0・単 record roundtrip（2 shard） | Bounded Exhaustive | Required | Pass（slice6） | Chunk・可変長・複数 record・cap・FS recovery は対象外 |

### 3.3 CRC32 / integrity digest

製品契約: 一括 `crc32` と逐次 `Crc32::{new,update,finish}` が任意
分割点で一致（同一の hybrid CRC 状態遷移を共有）。`digest_fold`/
`IntegrityDigest` は `acc*K^v` fold が決定的で `to_hex` は固定
16 文字 lowercase hex。CRC32 は改竄検出のための integrity
checksum であり、暗号学的衝突耐性を主張しない。

| Property | 契約（要約） | 必要保証 | 要求状態 | 現行 verdict | 証跡 |
| --- | --- | --- | --- | --- | --- |
| RJ-P10 `crc32_incremental_matches_oneshot` | incremental/one-shot の任意分割一致 | PT + 代表 BE | Required | Pass（PT + K-RJ-03 BE） | K-RJ-03 Pass（固定 16B・split ≤16 の内側のみ） |
| RJ-P11 `digest_fold_chain_is_deterministic` | fold 連鎖の決定性と hex 固定形 | PT | PT十分 | Pass（PT） | 衝突耐性は契約外 |
| K-RJ-03 `crc32_split_equivalence_bounded` | 固定 16B・split ≤16 で incremental=one-shot | Bounded Exhaustive | Required | Pass（slice2/3） | 16B 超・3 以上分割・任意長数学証明は対象外 |

### 3.4 Session Transition

製品契約: `legal_transition` と `require_transition` が 4×4 pair
全域で一致。legal は `Created→Open`/`Open→Closed`/`Closed→
Finalized` の 3 forward edge のみ。`accepts_registration` iff
`Open`、`accepts_take_verification` iff `Open|Closed`。

| Property | 契約（要約） | 必要保証 | 要求状態 | 現行 verdict | 証跡 |
| --- | --- | --- | --- | --- | --- |
| RJ-P12 `session_transition_agrees_with_require` | legal/require の 4×4 一致・3 forward edge のみ | PT + 全域 BE | Required | Pass（PT + K-RJ-04 BE） | K-RJ-04 Pass（有限全域） |
| RJ-P13 `session_acceptance_gates_are_total` | registration iff Open・take verification iff Open/Closed | PT + 全域 BE | Required | Pass（PT + K-RJ-04 BE） | 同上 |
| K-RJ-04 `session_transitions_exhaustive` | 4×4 全 pair + acceptance gate の全域 | Bounded Exhaustive（有限全域） | Required | Pass（slice4） | 上位 workflow・crash recovery・永続化 ordering は対象外 |

### 3.5 Authorization Boundary

製品契約は 4 層に分離する（`docs/designs/issue-659-verification-
redesign.md` §7.1）: (1) WireRequest 解釈層（`WireRequest::parse`
— caller/authority/implicit target を受け取らない、unknown nested
key を拒否、エラー分類を閉じる）、(2) bind/Operation 解釈層
（wire 入力が target/principal/project を偽装できない）、(3) 純粋
認可判定層（immutable snapshot 入力から decision/effects/budget
消費を計算 — proof 適性が最も高い）、(4) 外部 store/oracle/clock
層（revocation・permit spend・resource resolution・時刻の副作用
供給 — conformance/model で扱う）。

`WireRequest::parse` の契約: 任意 `serde_json::Value` で panic
しない、`Err` は閉じた 3 分類（`MalformedRequest`/
`SelfDeclaredAuthority`/`ImplicitTargetRejected`）、forbidden
authority/implicit-target の全 key は top-level で拒否（注入 field
名を echo、implicit より先に評価）、同 key を `args` 等の非走査
位置に nest しても拒否にならない（top-level 限定）、受理入力は
allow-list 構造契約を満たす（test 内独立 model checker で検証）。

`GrantPolicy` の契約: 決定は閉じた `AuthorizationDecision` 集合、
deny reason は契約文字列集合（test 内 `DENY_REASONS` 13 個に pin）、
未 bind agent は全 8 stage で一律 `"no applicable authorization"`
（存在秘匿）、trusted human は descriptor 一致で全 stage
`PermitForStage`（descriptor mismatch は human 短絡より先に deny）、
`DelegatedApply`+`Commit` は apply budget を単調消費
（Permit 1 回 = 1 unit・枯渇後は `"apply budget exhausted"`）、
preflight と全 `Deny` は `consumed_applies` を動かさない、
`evaluate_commit` ≡ `decide(Commit)`、scope coverage は再評価・
resource 重複 dedup で不変、未解決/未カバー resource は
`"target outside grant scope"`、create 欠陥は
`"creation outside grant constraints"`、`effects.unsupported`
非空は `"unverifiable effects"`、disclosure/transfer が
`data_access` 外なら `"data access outside grant"`。

| Property | 契約（要約） | 必要保証 | 要求状態 | 現行 verdict | 証跡 |
| --- | --- | --- | --- | --- | --- |
| GW-P01 `documented_forbidden_lists_stay_in_product` | documented forbidden key は製品 const に残る | PT（mutation 検証済） | Required | Pass（PT + M-WIRE-TOKEN killed） | `evidence/sv659/mutation-runs.jsonl` |
| GW-P02 `parse_never_panics_and_errors_are_closed` | 任意 JSON で panic せず Err は 3 分類 | PT 必須 + BE 候補 | Deferred BE | Pass（PT + slice43 oracle） | `wire_parse_public_explicit_state_oracle` 524,397 行 Pass |
| GW-P03 `accepted_values_satisfy_allowlist_model` | 受理入力は独立 allow-list model を満たす | PT + 独立 model | Required | Pass（PT + slice43 oracle 受理行照合） | 同上 |
| GW-P04 `authority_fields_rejected` | top-level authority key は `SelfDeclaredAuthority` で field echo | PT（mutation 検証済） | Required候補 | Pass（PT + M-WIRE-TOKEN killed + slice9 BE） | `top_level_authorization_scan_bounded` Pass |
| GW-P05 `implicit_target_fields_rejected` | top-level implicit-target key は `ImplicitTargetRejected` | PT | Required候補 | Pass（PT + slice9 BE） | 同上 |
| GW-P06 `authority_precedes_implicit_target` | 両方存在時は authority 拒否が優先 | PT | Required候補 | Pass（PT + slice9 BE） | 同上 |
| GW-P07 `forbidden_keys_nested_under_args_not_rejected` | `args` 配下の同名 key は top-level 拒否にしない | PT 十分 + 有限射影 oracle | PT十分 | Pass（PT + slice44/45/46 oracle） | `wire_forbidden_position_explicit_state_oracle` 518 行、args schema/depth oracle |
| GW-P08 `unknown_nested_keys_are_malformed` | capability/schema 等の未知 nested key は `Malformed` | PT 必須 + BE 候補 | Deferred BE | Pass（PT + slice43 oracle 13 site 網羅） | `wire_parse_public_explicit_state_oracle` |
| GW-P09 `missing_required_keys_are_malformed` | required key 欠落は `Malformed` | PT | PT十分 | Pass（PT） | slice43 oracle の required 除去行でも補強 |
| GP-P01 `unbound_agent_gets_uniform_no_auth` | authority chain 失敗は全 8 stage で一律拒否 | PT→BE候補 | Required | Pass（PT + slice10/12 BE・conformance） | `task_permit_activation_bounded`/`grant_binding_bounded` + 公開 PT |
| GP-P02 `human_permitted_at_every_stage` | descriptor 一致の trusted human は全 stage Permit・budget 非消費 | PT→BE候補 | Required | Pass（PT + slice10 BE） | `descriptor_gate_bounded` + 公開 PT |
| GP-P03 `descriptor_mismatch_denies_first` | descriptor mismatch は human 短絡より先に deny | PT→BE候補 | Required | Pass（PT + slice10 BE + M-POL-DENY-ORDER killed） | 同上 |
| GP-P04 `delegated_apply_commit_spend_is_monotone` | Commit のみが grant へ消費要求・単調消費 | PT→BE/Model候補 | Required | Pass（PT + slice11 BE + M-POL-BUDGET killed） | `stage_consumption_request_bounded`/`apply_budget_state_machine_bounded` |
| GP-P05 `preflight_and_deny_never_spend` | 非 Commit/effects/Deny は budget を消費しない | PT | Required | Pass（PT + slice11 BE） | 同上 |
| GP-P06 `commit_entry_points_agree` | `evaluate_commit` ≡ `decide(Commit)` | PT | PT十分 | Pass（PT） | 公開 API 接続条件 |
| GP-P07 `decisions_stay_in_closed_set` | decision 閉集合・deny reason 13 集合 | PT | PT十分 | Pass（PT） | literal pin 維持 |
| GP-P08 `unresolved_or_uncovered_target_denies` | unresolved/scope 外 target は `"target outside grant scope"` | PT + 代表 BE | Required候補 | Pass（PT + slice13 BE + slice41 oracle） | `exact_resource_membership/coverage`/`scoped_effects_denial_bounded` + `scoped_effects_public_explicit_state_oracle` 64,000 行 |
| GP-P09 `create_target_defects_deny` | create 4 欠陥は `"creation outside grant constraints"` | PT + 代表 BE | Required候補 | Pass（PT + slice14 BE） | `create_target_defects_bounded`、placement 全形態は未証明 |
| GP-P10 `effects_recheck_actual_resources_and_classes` | unsupported/disclosure/transfer/uncovered は対応 reason で deny | PT + 代表 BE | Required候補 | Pass（PT + slice13 BE + slice41 oracle） | `scoped_effects_denial_bounded` + `scoped_effects_public_explicit_state_oracle` |
| GP-P11 `coverage_stable_under_repeat_and_dedup` | 重複 resource・反復評価で decision 不変 | PT 必須 + 有限 oracle | Deferred BE | Pass（PT + slice42 oracle） | `coverage_repeat_dedup_public_explicit_state_oracle` 17,952 行×3 eval×8 stage |
| GP-P12 `grant_dimension_denies_stay_in_contract` | revoked/expired/superseded/capability/permissions/data_access は対応 reason | PT→BE候補 | Required | Pass（PT + slice10 BE 4 harness） | capability/permissions/data-access/ordering の有限射影 |

Authorization の bounded proof/oracle 一覧（すべて製品 source の
public seam または production helper を直接呼ぶ。証跡は
`evidence/sv659/verification.md`・`formal-proof-runs.jsonl`・
`sliceNN-*-boundary.md`）:

- Kani: `wire::proofs::top_level_authorization_scan_bounded`（slice9）、
  `policy::proofs::{task_permit_activation,grant_binding,
  descriptor_gate,grant_capability_set,grant_permission_set,
  grant_data_access_set,grant_dimension_order,
  stage_consumption_request,apply_budget_state_machine,
  exact_resource_membership,exact_resource_coverage,
  scoped_effects_denial,create_target_defects}_bounded`（slice10-14）、
  `bind_args::proofs::{schema_ref_compatibility,
  consistency_domain_legality}_bounded`（slice45）。
- Explicit-state oracle: `wire_parse_public_explicit_state_oracle`
  （slice43）、`wire_forbidden_position_explicit_state_oracle`
  （slice44）、`wire_args_depth_explicit_state_oracle`・
  `args_schema_validate_explicit_state_oracle`・
  `bind_args_schema_explicit_state_oracle`・
  `args_depth_explicit_state_oracle`（slice45/46）、
  `scoped_effects_public_explicit_state_oracle`（slice41）、
  `coverage_repeat_dedup_public_explicit_state_oracle`（slice42）。
- Conformance: `formal_journal::conformance` module が公開
  `parse_wire`→`Gateway::bind`、instrumented dependency trace、
  InMemory/File store equivalence、ProjectOracle/Clock conformance を
  pin する（slice12。新規 proof ではない）。

### 3.6 Recovery ordering

製品契約は crash point を跨ぐ ordering property であり、codec の
局所 proof では表現できない。状態 inventory・crash point
（CP1〜CP7）・ordering property（§3.6 表）の正本は
`docs/designs/issue-659-verification-redesign.md` §8。

| ordering property | 内容（design §8.3） | 現行 verdict | 証跡 |
| --- | --- | --- | --- |
| ROP-1 | checkpoint は依存 media sync 後にのみ durable frontier へ入る | Pass*（bounded model） | slice40 explicit-state model |
| ROP-2 | durable frontier は単調に進み後退しない | Pass*（bounded model） | 同上 |
| ROP-3 | finalized ref は replay の verified checkpoint を越えない | Pass*（bounded model） | 同上 |
| ROP-4 | commit retry は registry 済み identity を再適用せず、成功応答と registry/marker が矛盾しない | Pass*（bounded model） | 同上 |
| ROP-5 | close/finalize/session 遷移の合法性 | Pass*（bounded model + K-RJ-04） | 同上 + K-RJ-04 |
| ROP-6 | resume 後の appender seq は既存 prefix と衝突しない（fresh stream の gap pin は RJ-P06） | Pass*（bounded model + RJ-P06 pin） | 同上 + RJ-P06 |

`Pass*` は bounded model（media ≤2 chunks・commit ≤2 attempts・
run あたり高々 1 crash）の内側だけの保証であり、複数 crash/recovery
cycle・media 3 chunk 以上・commit 3 attempt 以上・並行 writer・
liveness・OS ごとの fsync 意味論差・gateway commit journal・
Authorization budget/revoke 並行性へ転用しない。byte-level CRC・
torn record・payload cap・sequence gap の decode は codec の
Property Test/Kani proof に委ね、record・chunk を原子単位として
扱う。モデルと製品実装の対応は design §8.5 に固定する。

## 4. Verification Design

### 4.1 粒度と Subject

- **Subject は原則として製品実装そのもの**。codec・session・
  wire/policy の proof/oracle は `src/` の関数を直接呼び、codec の
  「モデル写し」は存在しない。oracle は契約 predicate と期待値の
  独立再計算（test-local `model_allows`、handwritten truth table、
  参照 CRC）のみを持つ。
- Authorization は §3.5 の 4 層に従い、pure 判定 core を production
  seam/helper へ分離して proof し、公開入口への接続は PT/conformance/
  public explicit-state oracle で確認する。局所 proof の結果を
  `parse`/`bind`/store/oracle/clock 接続や認可全体へ転用しない。
- Recovery は製品実装ではなく明示的な有限状態モデル
  （`tools/check-recovery-ordering-model.mjs`）で ordering を検査し、
  製品対応は design §8.5 の関数境界で固定する。モデル Pass を
  製品実装の proof と同一視しない。

### 4.2 手法選定と理由

| 手法 | 選定理由 | 適用 |
| --- | --- | --- |
| proptest（`mise run test-formal`） | pseudo-random 生成 + shrink で常時実行可能。serde 結合部・複雑な生成列・公開入口接続に適する | 全 50 PT（GJ/GW/GP/RJ） |
| Kani bounded proof（`mise run test-formal-kani`） | pure contract core の有界 symbolic exhaustive。固定長・有限状態に限定すれば実用予算内で完走する | K-GJ/K-RJ 系 + Authorization 局所 proof |
| deterministic explicit-state oracle | 公開 seam に対し有限状態を全行走査し handwritten expectation と照合。serde/`Arc<dyn>`/store/FS/clock を含む領域を proof なしで網羅できる | Authorization public oracle 8 件 |
| explicit-state model checker | crash/interleaving を重複排除付き全探索。Kani/proptest の局所 proof では crash 前後順序を表現できない | Recovery ordering（`test-formal-recovery-model`） |
| TLA+/Lean | 評価済み候補（旧 tool-fit 表）— 現行は採用せず。Recovery は同等の explicit-state model で代替、算術系は未着手 | 候補のみ・実装済みと分離 |

固定昇格路ではなく Property・保証種別・実行予算に応じて選ぶ
（POLICIES.md §6.3）。serde_json は Kani 対象外（CBMC 変換コストが
非実用的 — rf806 の実測所見と同判断）で、`Arc<dyn>`・store
lock・filesystem・実時計も pure proof に直接写せないため、
conformance/oracle で接続する。

### 4.3 入力/状態領域・Bound・仮定

領域プロファイルの正本は design §4。要約:

| 領域 | 内容 | 用途 |
| --- | --- | --- |
| D-GJ-RANDOM / D-RJ-RANDOM | 任意 byte 列 0..=512B | replay 系 PT |
| K-STREAM44 | 長さ 0..=44B の完全任意 byte 列（長さ分割 shard の union） | K-GJ-01/K-RJ-01 分類契約 |
| K-FIXED12 / K-FIXED8 | 固定長 payload（12B/8B）・seq0 または任意非零 seq・単 record | K-GJ-02/K-GJ-03 roundtrip/gap |
| K-FIXED-KINDS | Checkpoint/Finalize 固定長 kind・seq0・単 record（2 shard） | K-RJ-02 |
| K-CRC16 | 固定 16B・split ≤16 | K-RJ-03 |
| K-SESSION4 | `SessionState` 4×4 + acceptance gate（有限全域） | K-RJ-04 |
| D-WIRE-JSON / D-WIRE-NEAR | 深さ ≤4・container ≤8 child・near-valid request | wire PT |
| D-POL-SPINE / D-POL-BUDGET | id 列 + defect 駆動 rig・budget ≤5・commit ≤budget+2 | policy PT |
| 有限キー射影 | 独立 13+5 リテラルの全 2^18 部分集合 | wire scan BE |
| 有限 truth table | 8 stage×3 approval×preflight 48、scope/effects 代表、create 4 欠陥、grant 次元 | GrantPolicy BE |
| explicit-state 行 | 64,000 / 524,397 / 518 / 221 / 130 / 148 / 56 / 17,952 行等（§3.5） | public oracle |
| recovery model | media ≤2 chunks・commit ≤2 attempts・≤1 crash/run | ordering model |

Kani の bound/仮定（`#[kani::unwind]` は loop 反復上限で、bound
超過は unwinding assertion として検出される — silent な未完検証
ではない）:

- `STREAM_LEN = 44`（gateway/recording 共通）: 全 `StopReason`
  経路が到達可能だが、recording の最小 valid frame は Finalize の
  45 byte なので valid record decode 成功・非空 verified records・
  Chunk allocation を覆わない。44B proof の分類保証は
  malformed/truncated stream と空入力の境界であり、round-trip や
  cap の証明へ転用しない。gateway の最小 valid frame は 20 byte で
  zero-length valid frame を含む。
- 固定長 payload（12/8B）と固定 kind（Checkpoint/Finalize）は
  symbolic allocation を避ける抽象化。可変長・複数 record・Chunk
  は PT と concrete boundary test に残り、未証明領域として管理する。
- coverage-preserving 分解: K-RJ-01 は入力長を 45 shard に分割
  （各 shard は byte 内容を完全に任意、union は旧 `len ≤ 44` を
  重複なく覆う）。K-GJ-01 はさらに先頭 payload 長・末尾長・
  outcome（`first_bad_checksum`/`first_sequence_gap`/
  `first_accepted`）で分割し、class oracle は追加 oracle であり
  分割の代替ではない。
- `nonzero_seq_is_gap_bounded` の `assume(seq != 0)` は証明対象の
  前件であり入力絞り込みではない。
- `#[kani::solver(kissat)]` は K-GJ-01 の accepted-outcome 1 child
  のみに採用した cost 境界であり、proof 内容や保証範囲を変えない
  （slice37。default CaDiCaL を canonical とする）。

### 4.4 境界・依存・抽象化

- **serde 境界**: `JournalPayload` serde 往復・`deny_unknown_fields`・
  tagged-id・`WireRequest` の serde 結合部は proptest/oracle 専任。
- **外部依存境界**: `Arc<dyn …>` store/oracle/clock・filesystem・
  実時計は pure proof に写さず、公開 conformance（slice12）と
  deterministic oracle で接続する。
- **Chunk 境界**: `Vec<JournalSpan>` の symbolic span count に対する
  `Vec::with_capacity` は CBMC コストのため Kani 対象外。Chunk は
  PT + cap 実測（RJ-P14/P15）で補完し、BE へ拡大しない。
- **cap 値**: gateway `MAX_PAYLOAD = 1 << 24`(16 MiB)、recording
  `MAX_PAYLOAD = 1 << 20`(1 MiB) で値が違う。一括りにしない。
- **抽象化の記録**: `BTreeSet` は typed iterator 射影で有限 proof
  し実 container shell は deterministic test で接続（internals/
  iterator completion は証明しない）。illegal-transition error text
  は有限 static lookup で構成（`format!` の solver 入力混入を回避、
  slice4）。proptest-only test code は `cfg(not(kani))` で Kani
  codegen 対象から外す（slice4）。これらは製品契約を弱めない
  test-only/内部構造の整理であり、`cfg(kani)` による製品実装置換は
  行わない。

### 4.5 契約合成・接続条件

局所 proof が上位契約を構成するには接続条件が必要である。例:
K-GJ-02（固定長 roundtrip）と K-GJ-03（単 record gap）は
GJ-P03/GJ-P04 の内側を補強するが、GJ-P05 の全 stream roundtrip・
resume/recovery ordering・Chunk/cap 境界・FS durability を証明
しない。Authorization の局所 proof は公開 `parse`/`bind`/store
接続を PT/conformance/public oracle で別途確認する。Recovery
model は codec proof に byte-level decode を委ね、ordering だけを
扱う。これらの接続条件を満たさない限り、個別 Pass を対象全体の
保証へ合成しない。

## 5. Assurance Coverage

### 5.1 実装/モデルの区別

| 検証 | 対象 | 保証種別 |
| --- | --- | --- |
| proptest PT（50 件） | 製品実装 | Property Tested（pseudo-random・bound 内） |
| Kani K-* proofs | 製品実装（pure contract core） | Bounded Exhaustive（記録した bound の内側） |
| explicit-state oracle（8 件） | 製品 public seam + test-local 独立 expectation | Bounded Exhaustive（有限行の全走査・test 実装） |
| conformance module | 製品公開入口 + instrumented 依存 | Property Tested（接続契約） |
| recovery model | 明示的有限状態モデル（製品対応は design §8.5） | Model Checked（bounded） |
| Example 固定例（GJ-P12-14, RJ-P14/15） | 製品実装 | Example Tested |

局所 proof・抽象モデル・Property Test を同一視しない。Kani の
Bounded Exhaustive は symbolic bound の内側だけ、oracle の全行
走査は定義した有限状態の内側だけ、model の Pass は bounded 状態
空間の内側だけを保証する。

### 5.2 補完検証

- PT は BE が届かない領域（serde・可変長・複数 record・公開入口
  接続）を補完し、BE は PT の bound 外を固定長/有限状態で補強する。
- mutation 証跡（`evidence/sv659/mutation-runs.jsonl`）は oracle の
  検出能力を示すが、assurance kind を引き上げない。
- 旧 proof（sv601 の 7 Kani harness）と現行検証の対応: K-GJ-01 は
  exact-length/outcome 分割へ、K-RJ-01 は exact-length matrix へ
  coverage-preserving に再構成され、K-GJ-02/03・K-RJ-02/03/04 は
  現行 harness として維持される。対応表の正本は design §5.5 と
  `evidence/sv659/inventory.json`。

### 5.3 除外・残留リスク・未証明領域

- **Journal codec**: 44B 超 stream、cap 近傍の有効 payload、
  Chunk allocation/symbolic span count、複数 record、valid record
  decode 成功経路（recording は最小 valid frame 45B のため 44B
  領域に非含有）、FS/durable recovery、file journal。
- **Authorization**: raw JSON bytes、duplicate keys、深い/巨大
  JSON、serde/Value internals、allocation failure、args の業務
  意味、`BTreeSet` internals/iterator completion、Dynamic/Snapshot
  の全次元、related graph traversal、複数 resource cardinality
  全域、creates/placement 全形態、effect 導出全域、real prepared
  effects、serde 変換の双方向等価、受理 model の逆向き含意、
  budget/revoke 並行性、durable ordering、transport 認証、実
  executor、FS crash、append/fsync fault、時計源単調性、認可
  製品全体。
- **Recovery**: 複数 crash/recovery cycle、media ≥3 chunk、
  commit ≥3 attempt、並行 writer、liveness、OS fsync 意味論差、
  directory entry 未確定の新規作成、manifest content hash 衝突、
  gateway commit journal、Authorization 並行性。
- **将来候補（未導入・未証明）**: CommitGate CAS/idempotency
  ledger の Kani 候補、WorkflowCoordinator FSM replay・CommitGate
  ordering の TLA+ 候補、PPQN/routing/mix-order 算術の Lean 候補、
  `syn.*` operation-sequence の PT 候補（旧 tool-fit 評価）。
  これらは実装済み・証明済みと分離する。
- **既知の同期不足**: `evidence/sv659/inventory.json` の
  `kani_proofs` 件数と現行 source の `#[kani::proof]` 数に差異が
  ある（closeout reassessment B-04 で記録済み）。matrix の
  rerun method 参照・verify skill の harness 網羅・統合 cost
  comparison・peak memory 計測・runner full cause classifier も
  未整備であり、`evidence/sv659-closeout-reassessment.md` を正本
  とする。

## 6. Execution and Budget

### 6.1 正規入口と選択実行

| Lane | 正規入口 | 環境要件 | verdict 語彙 |
| --- | --- | --- | --- |
| Property Test | `mise run test-formal` | なし（pure Rust・CI と同一入口） | test pass/fail |
| Recovery model | `mise run test-formal-recovery-model` | なし（node checker） | lane pass/fail（canonical 2 model + negative control 6 件の検出を要求） |
| Kani bounded proof | `mise run test-formal-kani` | native `cargo kani`、または `cargo`+`cargo kani` を持つ WSL2 distro | runner JSON `pass`/`fail`/`not_run` |

選択実行: `KANI_PACKAGE=synvelis-gateway|synvelis-recording` で
1 package、`KANI_HARNESS=<filter>` で 1 harness filter を `cargo
kani --harness` へ渡す。未知 package・空/whitespace harness は
verification 開始前の `configuration_error`（exit 2）。複数
filter・glob・正規表現・exact 指定の独自文法はない。`KANI_JOBS`
既定 4（環境リソース調整であり証明 bound ではない）。
`test-formal-kani` は manual/opt-in lane で CI-required gate では
ない。環境検出・provision 手順・lane の詳細運用は
`.agents/skills/verify-synvelis/SKILL.md` の Formal verification
節を正本とする。

### 6.2 予算と実行契機

- Kani Verification Time の実用予算は proof ごとに 300 秒
  （lane 全体の初期予算は設計上の目安）。runner は timeout を
  持たないため、shell/ supervisor 側で外部 budget を監視し、
  Kani Verification Time・runner elapsed・shell wall-clock を
  分けて記録する。timeout・外部停止・exit 15・bare exit 0 を
  Pass にしない。
- `KANI_JOBS=2`→`1` で peak memory を抑える（CBMC solver は
  1 process あたり数 GiB）。共有・小 RAM ホストでは serial を
  優先する。
- 実行契機: 対象コード・harness・model・bound・仮定・tool の変更時
  （§7 の変更影響評価）、および Required proof の受入時。
  `mise run test-formal` は常時実行可能な回帰入口、
  `test-formal-kani`/`test-formal-recovery-model` は変更影響の
  ある selective lane を選択実行する。

### 6.3 環境要件

- Kani lane は §6.1 表の環境（native `cargo kani`、または
  `cargo`+`cargo kani` を持つ WSL2 distro）を要求する。環境欠如は
  `not_run`（`environment_blocked`）で exit 0 — fake pass しない。
- provision・環境検出の手順正本は
  `.agents/skills/verify-synvelis/SKILL.md` の Formal verification
  節。`tools/run-formal-kani.mjs` の provision 参照先も同節を指す。

## 7. Maintenance

### 7.1 変更影響評価と再検証

対象コード・harness・model・bound・仮定・tool が変わったとき、
影響を受ける Property を判定し、該当 lane を再実行し、検出能力を
確認し、evidence/sync-commit 記録を同期する（POLICIES.md §6.6）。
手順の正本は `.agents/skills/verify-synvelis/SKILL.md` の
change-impact procedure。局所 proof の変更は接続条件
（§4.5）と coverage accounting への影響を併せて評価する。

### 7.2 検出能力（mutation-fail）

Property suite は緑であることだけでなく、壊れた実装を検出できる
ことが証拠として必要。手順: 対象関数の契約を 1 箇所だけ一時的に
破り → canonical `mise run test-formal`（または対象 test）で
shrink つき `fail` を記録 → 完全 revert → 緑へ戻ることを再実行で
確認 → mutant/revert/post-revert の 3 点セットを
`evidence/sv659/mutation-runs.jsonl` に記録。複数 mutation を
同時に重ねない。mutation killed は oracle の検出能力証拠であり
assurance kind を引き上げない。source 一時変異の占有は
coordinator へ申請してから行う。

### 7.3 同期管理

- 証跡の正本: `evidence/sv659/formal-proof-runs.jsonl`（invocation
  ledger）、`mutation-runs.jsonl`（mutation ledger）、
  `cost-mutation-matrix.json`（cost/mutation matrix）、
  `inventory.json`（Property/test inventory）、
  `authorization-boundary-matrix.json`（GW/GP matrix）、
  `verification.md` + `sliceNN-report.md` + `sliceNN-*-boundary.md`
  （slice 別実走記録と境界定義）。sv601 の baseline は
  `evidence/sv601/`。
- Sync Commit: coverage が完了していない対象の全域 Sync Commit は
  更新しない。局所 shard・個別 proof の Pass には個別の対象
  SHA/source hash を残す。closeout 判定語彙は
  `docs/specs/sv659-closeout-reassessment.md` と
  `evidence/sv659-closeout-reassessment.md` を正本とする。
- Property 追加・変更時は inventory ID 規則・matrix・本 catalog・
  verify skill を同期し、欠番・重複・stale な rerun method を
  解消する（closeout B-04 の既知不足を参照）。

## 8. Evidence and Traceability

### 8.1 証跡の配置

| 場所 | 内容 |
| --- | --- |
| `evidence/sv601/` | #601 baseline: `verification.md`（lane/bound/mutation 記録）、`runs.jsonl`、`test-formal-kani.log`。一部の bound 要約は現行 harness と不一致の履歴的記録を含む（design §2 注記） |
| `evidence/sv659/verification.md` | #659 slice 別の実走 ledger（slice 1〜46） |
| `evidence/sv659/formal-proof-runs.jsonl` | proof invocation の機械可読 ledger（`schema: syn.sv659.formal-proof-run/v1`） |
| `evidence/sv659/mutation-runs.jsonl` | mutation killed の ledger |
| `evidence/sv659/cost-mutation-matrix.json` | cost/mutation matrix |
| `evidence/sv659/inventory.json` | Property/test inventory（`kani_proofs` 件数は現行 source と差異あり — §5.3） |
| `evidence/sv659/authorization-boundary-matrix.json` | GW-P01〜P09・GP-P01〜P12 の保証・境界・手法の正本 |
| `evidence/sv659/sliceNN-report.md` / `sliceNN-*-boundary.md` | slice 16〜48 の実走報告と境界定義 |
| `evidence/sv659-closeout-reassessment.md` | #659 closeout 判定の正本（verdict・blocking row） |
| `docs/specs/sv659-closeout-reassessment.md` | close 判定の語彙と受入行の読み方 |

### 8.2 関連文書・Issue

- `docs/designs/issue-659-verification-redesign.md` — #659 の
  ledger/matrix 設計・保証設計・失敗分類・Recovery inventory の
  正本（slice 1〜48 の設計判断を含む）。
- `docs/test-specs/issue-659-verification-redesign.md` — #659 の
  検証仕様（slice 別 matrix/oracle）。
- 関連 Issue: `scarecrow173/synvelis#601`（導入元）、
  `scarecrow173/synvelis#659`（再設計・進行中）、
  `scarecrow173/synvelis#662`（本再構成）、
  `scarecrow173/ruviform#1014`（共通ポリシー正本）、
  `scarecrow173/ruviform#1015`（runner 還元候補）、
  `scarecrow173/audio-lens#278`（同種の文書再構成）。
- 製品契約の正本は §2 の各 crate source と既存製品仕様。
  `POLICIES.md` §6.6 が本書を Property・検証仕様の置き場所と
  定める。


## synvelis#659 slice 49 K-GJ-01 short-tail T=14 系列完結

slice 20 の short-tail outcome 分割を `trailing::p04::t14`、`trailing::p03::t14`、`trailing::p02::t14`、`trailing::p01::t14`、`trailing::p00::t14` へ coverage-preserving に適用する。共通の形状は `T < 16` であり、`n = 20 + P + T` がそれぞれ38、37、36、35、34である。子は正規入口で `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p04_t14 KANI_JOBS=1 mise run test-formal-kani` など、各 module 名を指定して選択する。exact harness は各 parent の `first_bad_checksum`、`first_sequence_gap`、`first_accepted` である。

各 parent は、先頭フレームの CRC 不一致、seq 不一致、受理の3件へ分解する。`T < 16` では第2ヘッダーへ到達せず、受理後は `T=0` なら `CleanEnd`、`T>0` なら `TornTail` である。oracle、production seam、wire 検査順、payload と残り byte の任意性、unwinding assertion は変更しない。solver attribute は追加せず、default CaDiCaL を canonical とする。baseline は merge 後の main coverage（slice48 merged、PR #979 取込済み）の533行・225 Pass / 308 Required・NotRun / 0 Fail を直接使う。slice49 の対象選定・freeze は pre-#979 base の slice47 coverage（529行・219 Pass / 310 Required・NotRun / 0 Fail）で実施し、旧 merge accounting 539行・234 Pass / 305 Required・NotRun / 0 Fail は pre-#979 基準の値である。実走 verdict は 15 Pass / 0 Fail / 0 NotRun-or-Missing で、merge accounting は543行・240 Pass / 303 Required・NotRun / 0 Fail である。T=14 系列（P00〜P10）は本 slice で完結だが、T=0、T=1〜T=13 などには残余 parent があるため K-GJ-01 全域の完了宣言はしない。全域 Sync Commit は更新しない。coverage accounting、lane ledger、実走 verdict、cost、mutation/revert、未完走時の原因分類は [slice49 evidence](../../evidence/sv659/slice49-report.md) に記録する。

## synvelis#659 slice 50 K-GJ-01 short-tail T=0 系列完結

slice 20 の short-tail outcome 分割を `trailing::p22::t00`、`trailing::p21::t00`、`trailing::p20::t00`、`trailing::p19::t00`、`trailing::p18::t00`、`trailing::p17::t00`、`trailing::p16::t00` へ coverage-preserving に適用する。共通の形状は `T < 16` であり、`n = 20 + P + T` がそれぞれ42、41、40、39、38、37、36である。子は正規入口で `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p22_t00 KANI_JOBS=1 mise run test-formal-kani` など、各 module 名を指定して選択する。exact harness は各 parent の `first_bad_checksum`、`first_sequence_gap`、`first_accepted` である。

各 parent は、先頭フレームの CRC 不一致、seq 不一致、受理の3件へ分解する。`T < 16` では第2ヘッダーへ到達せず、受理後は `T=0` なら `CleanEnd`、`T>0` なら `TornTail` である。oracle、production seam、wire 検査順、payload と残り byte の任意性、unwinding assertion は変更しない。solver attribute は追加せず、default CaDiCaL を canonical とする。baseline は merge 後の main coverage（slice49 merged、PR #980 取込済み）の543行・240 Pass / 303 Required・NotRun / 0 Fail を直接使う。実走 verdict は 21 Pass / 0 Fail / 0 NotRun-or-Missing で、merge accounting は557行・261 Pass / 296 Required・NotRun / 0 Fail である。T=0 系列（P00〜P24、P23 は直接 Pass）は本 slice で完結だが、T=1〜T=13、T=16〜T=24 などには残余 parent があるため K-GJ-01 全域の完了宣言はしない。全域 Sync Commit は更新しない。coverage accounting、lane ledger、実走 verdict、cost、mutation/revert、未完走時の原因分類は [slice50 evidence](../../evidence/sv659/slice50-report.md) に記録する。

## synvelis#659 slice 51 K-GJ-01 header-only T=19 系列完結

slice 21/22 の header-without-crc outcome 分割を `trailing::p00::t19`、`trailing::p01::t19`、`trailing::p02::t19`、`trailing::p03::t19` へ coverage-preserving に適用する。共通の形状は `16 <= T <= 19` かつ `P + T <= 24` であり、`n = 20 + P + T` がそれぞれ39、40、41、42である。子は正規入口で `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p00_t19 KANI_JOBS=1 mise run test-formal-kani` など、各 module 名を指定して選択する。exact harness は各 parent の `first_bad_checksum`、`first_sequence_gap`、`accepted_bad_magic`、`accepted_bad_version`、`accepted_bad_reserved`、`accepted_declared_length`、`accepted_truncated_payload_or_crc` である。

各 parent は、先頭フレームの CRC 不一致・seq 不一致と、受理後の第2ヘッダー終端5結果（bad magic・bad version・bad reserved・declared length・truncated payload/crc）へ分解する。`16 <= T <= 19` では第2フレームは完結せず、受理後は prefix=FIRST_END=20+P・records=1 である。oracle、production seam、wire 検査順、payload と残り byte の任意性、unwinding assertion は変更しない。solver attribute は追加せず、default CaDiCaL を canonical とする。baseline は merge 後の main coverage（slice50 merged、PR #981 取込済み）の557行・261 Pass / 296 Required・NotRun / 0 Fail を直接使う。実走 verdict は 28 Pass / 0 Fail / 0 NotRun-or-Missing で、merge accounting は581行・289 Pass / 292 Required・NotRun / 0 Fail である。T=19 系列（P00〜P05、P04 は slice21 で分解済み、P05 は slice18 で直接 Pass）は本 slice で header-only 領域初の完結系列となるが、T=1〜T=13、T=16〜T=18、T=20〜T=24 などには残余 parent があるため K-GJ-01 全域の完了宣言はしない。全域 Sync Commit は更新しない。coverage accounting、lane ledger、実走 verdict、cost、mutation/revert、未完走時の原因分類は [slice51 evidence](../../evidence/sv659/slice51-report.md) に記録する。

## synvelis#659 slice 52 K-GJ-01 short-tail T=13 系列完結

slice 27/28 の short-tail outcome 分割を `trailing::p11::t13`（n=44）から `trailing::p00::t13`（n=33）までの12 parent へ coverage-preserving に適用する。共通の形状は `T = 13`（`T < 16`、`P + T <= 24`）であり、`n = 20 + P + 13` がそれぞれ44、43、42、41、40、39、38、37、36、35、34、33である。子は正規入口で `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p11_t13 KANI_JOBS=1 mise run test-formal-kani` など、各 module 名を指定して選択する。exact harness は各 parent の `first_bad_checksum`、`first_sequence_gap`、`first_accepted` である。

各 parent は、先頭フレームの CRC 不一致、seq 不一致、受理の3件へ分解する。`T < 16` では第2ヘッダーへ到達せず、受理後は `T=0` なら `CleanEnd`、`T>0` なら `TornTail` である。T=13 では受理後は prefix=FIRST_END=20+P・records=1・stop=TornTail である。oracle、production seam、wire 検査順、payload と残り byte の任意性、unwinding assertion は変更しない。solver attribute は追加せず、default CaDiCaL を canonical とする。baseline は merge 後の main coverage（slice51 merged、PR #984 取込済み）の581行・289 Pass / 292 Required・NotRun / 0 Fail を直接使う。実走 verdict は 36 Pass / 0 Fail / 0 NotRun-or-Missing で、merge accounting は605行・325 Pass / 280 Required・NotRun / 0 Fail である。T=13 系列（P00〜P11）は本 slice で完結系列となるが、T=1〜T=12、T=16〜T=18、T=20〜T=24 などには残余 parent があるため K-GJ-01 全域の完了宣言はしない。全域 Sync Commit は更新しない。coverage accounting、lane ledger、実走 verdict、cost、mutation/revert、未完走時の原因分類は [slice52 evidence](../../evidence/sv659/slice52-report.md) に記録する。

## synvelis#659 slice 53 K-GJ-01 short-tail T=12 系列完結

slice 27/28 の short-tail outcome 分割を `trailing::p12::t12`（n=44）から `trailing::p00::t12`（n=32）までの13 parent へ coverage-preserving に適用する。共通の形状は `T = 12`（`T < 16`、`P + T <= 24`）であり、`n = 20 + P + 12` がそれぞれ44、43、42、41、40、39、38、37、36、35、34、33、32である。子は正規入口で `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p12_t12 KANI_JOBS=1 mise run test-formal-kani` など、各 module 名を指定して選択する。exact harness は各 parent の `first_bad_checksum`、`first_sequence_gap`、`first_accepted` である。

各 parent は、先頭フレームの CRC 不一致、seq 不一致、受理の3件へ分解する。`T < 16` では第2ヘッダーへ到達せず、受理後は `T=0` なら `CleanEnd`、`T>0` なら `TornTail` である。T=12 では受理後は prefix=FIRST_END=20+P・records=1・stop=TornTail である。oracle、production seam、wire 検査順、payload と残り byte の任意性、unwinding assertion は変更しない。solver attribute は追加せず、default CaDiCaL を canonical とする。baseline は merge 後の main coverage（slice52 merged、PR #985 取込済み）の605行・325 Pass / 280 Required・NotRun / 0 Fail を直接使う。実走 verdict は 39 Pass / 0 Fail / 0 NotRun-or-Missing で、merge accounting は631行・364 Pass / 267 Required・NotRun / 0 Fail である。T=12 系列（P00〜P12）は本 slice で完結系列となるが、T=1〜T=11、T=16〜T=18、T=20〜T=24 などには残余 parent があるため K-GJ-01 全域の完了宣言はしない。全域 Sync Commit は更新しない。coverage accounting、lane ledger、実走 verdict、cost、mutation/revert、未完走時の原因分類は [slice53 evidence](../../evidence/sv659/slice53-report.md) に記録する。

## synvelis#659 slice 54 K-GJ-01 short-tail T=11 系列完結

slice 27/28 の short-tail outcome 分割を `trailing::p13::t11`（n=44）から `trailing::p00::t11`（n=31）までの14 parent へ coverage-preserving に適用する。共通の形状は `T = 11`（`T < 16`、`P + T <= 24`）であり、`n = 20 + P + 11` がそれぞれ44、43、42、41、40、39、38、37、36、35、34、33、32、31である。子は正規入口で `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p13_t11 KANI_JOBS=1 mise run test-formal-kani` など、各 module 名を指定して選択する。exact harness は各 parent の `first_bad_checksum`、`first_sequence_gap`、`first_accepted` である。

各 parent は、先頭フレームの CRC 不一致、seq 不一致、受理の3件へ分解する。`T < 16` では第2ヘッダーへ到達せず、受理後は `T=0` なら `CleanEnd`、`T>0` なら `TornTail` である。T=11 では受理後は prefix=FIRST_END=20+P・records=1・stop=TornTail である。oracle、production seam、wire 検査順、payload と残り byte の任意性、unwinding assertion は変更しない。solver attribute は追加せず、default CaDiCaL を canonical とする。baseline は merge 後の main coverage（slice53 merged、PR #987 時点）の631行・364 Pass / 267 Required・NotRun / 0 Fail を直接使う。実走 verdict は 42 Pass / 0 Fail / 0 NotRun-or-Missing で、merge accounting は659行・406 Pass / 253 Required・NotRun / 0 Fail である。T=11 系列（P00〜P13）は本 slice で完結系列となるが、T=1〜T=10、T=16〜T=18、T=20〜T=24 などには残余 parent があるため K-GJ-01 全域の完了宣言はしない。全域 Sync Commit は更新しない。coverage accounting、lane ledger、実走 verdict、cost、mutation/revert、未完走時の原因分類は [slice54 evidence](../../evidence/sv659/slice54-report.md) に記録する。
## synvelis#659 slice 55 K-GJ-01 short-tail T=10 系列完結

slice 27/28 の short-tail outcome 分割を `trailing::p14::t10`（n=44）から `trailing::p00::t10`（n=30）までの15 parent へ coverage-preserving に適用する。共通の形状は `T = 10`（`T < 16`、`P + T <= 24`）であり、`n = 20 + P + 10` がそれぞれ44、43、42、41、40、39、38、37、36、35、34、33、32、31、30である。子は正規入口で `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p14_t10 KANI_JOBS=1 mise run test-formal-kani` など、各 module 名を指定して選択する。exact harness は各 parent の `first_bad_checksum`、`first_sequence_gap`、`first_accepted` である。

各 parent は、先頭フレームの CRC 不一致、seq 不一致、受理の3件へ分解する。`T < 16` では第2ヘッダーへ到達せず、受理後は `T=0` なら `CleanEnd`、`T>0` なら `TornTail` である。T=10 では受理後は prefix=FIRST_END=20+P・records=1・stop=TornTail である。oracle、production seam、wire 検査順、payload と残り byte の任意性、unwinding assertion は変更しない。solver attribute は追加せず、default CaDiCaL を canonical とする。baseline は merge 後の main coverage（slice54 merged、PR #988 時点）の659行・406 Pass / 253 Required・NotRun / 0 Fail を直接使う。実走 verdict は 45 Pass / 0 Fail / 0 NotRun-or-Missing で、merge accounting は689行・451 Pass / 238 Required・NotRun / 0 Fail である。T=10 系列（P00〜P14）は本 slice で完結系列となるが、T=1〜T=9、T=16〜T=18、T=20〜T=24 などには残余 parent があるため K-GJ-01 全域の完了宣言はしない。全域 Sync Commit は更新しない。coverage accounting、lane ledger、実走 verdict、cost、mutation/revert、未完走時の原因分類は [slice55 evidence](../../evidence/sv659/slice55-report.md) に記録する。
## synvelis#659 slice 56 K-GJ-01 short-tail T=9 系列完結

slice 27/28 の short-tail outcome 分割を `trailing::p15::t09`（n=44）から `trailing::p00::t09`（n=29）までの16 parent へ coverage-preserving に適用する。共通の形状は `T = 9`（`T < 16`、`P + T <= 24`）であり、`n = 20 + P + 9` がそれぞれ44、43、42、41、40、39、38、37、36、35、34、33、32、31、30、29である。子は正規入口で `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p15_t09 KANI_JOBS=1 mise run test-formal-kani` など、各 module 名を指定して選択する。exact harness は各 parent の `first_bad_checksum`、`first_sequence_gap`、`first_accepted` である。

各 parent は、先頭フレームの CRC 不一致、seq 不一致、受理の3件へ分解する。`T < 16` では第2ヘッダーへ到達せず、受理後は `T=0` なら `CleanEnd`、`T>0` なら `TornTail` である。T=9 では受理後は prefix=FIRST_END=20+P・records=1・stop=TornTail である。oracle、production seam、wire 検査順、payload と残り byte の任意性、unwinding assertion は変更しない。solver attribute は追加せず、default CaDiCaL を canonical とする。baseline は merge 後の main coverage（slice55 merged、PR #989 時点）の689行・451 Pass / 238 Required・NotRun / 0 Fail を直接使う。実走 verdict は 48 Pass / 0 Fail / 0 NotRun-or-Missing で、merge accounting は721行・499 Pass / 222 Required・NotRun / 0 Fail である。T=9 系列（P00〜P15）は本 slice で完結系列となるが、T=1〜T=7、T=16〜T=18、T=20〜T=24 などには残余 parent があるため K-GJ-01 全域の完了宣言はしない。全域 Sync Commit は更新しない。coverage accounting、lane ledger、実走 verdict、cost、mutation/revert、未完走時の原因分類は [slice56 evidence](../../evidence/sv659/slice56-report.md) に記録する。
## synvelis#659 slice 57 K-GJ-01 short-tail T=7 系列完結

slice 27/28 の short-tail outcome 分割を `trailing::p17::t07`（n=44）から `trailing::p00::t07`（n=27）までの残り17 parent へ coverage-preserving に適用する。T=7 系列は P00〜P17 の18件であり、P05 は slice23 で分解済みのため本 slice の対象は17件である。共通の形状は `T = 7`（`T < 16`、`P + T <= 24`）であり、`n = 20 + P + 7` がそれぞれ44、43、42、41、40、39、38、37、36、35、34、33、31、30、29、28、27である（P05=n=32 は slice23 分解済みで対象外）。子は正規入口で `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p17_t07 KANI_JOBS=1 mise run test-formal-kani` など、各 module 名を指定して選択する。exact harness は各 parent の `first_bad_checksum`、`first_sequence_gap`、`first_accepted` である。

各 parent は、先頭フレームの CRC 不一致、seq 不一致、受理の3件へ分解する。`T < 16` では第2ヘッダーへ到達せず、受理後は `T=0` なら `CleanEnd`、`T>0` なら `TornTail` である。T=7 では受理後は prefix=FIRST_END=20+P・records=1・stop=TornTail である。oracle、production seam、wire 検査順、payload と残り byte の任意性、unwinding assertion は変更しない。solver attribute は追加せず、default CaDiCaL を canonical とする。baseline は merge 後の main coverage（slice56 merged、PR #990 時点）の721行・499 Pass / 222 Required・NotRun / 0 Fail を直接使う。実走 verdict は 51 Pass / 0 Fail / 0 NotRun-or-Missing で、merge accounting は755行・550 Pass / 205 Required・NotRun / 0 Fail である。T=7 系列（P00〜P17、P05 は slice23 分解済み）は本 slice で完結系列となるが、T=1〜T=6、T=16〜T=18、T=20〜T=24 などには残余 parent があるため K-GJ-01 全域の完了宣言はしない。全域 Sync Commit は更新しない。coverage accounting、lane ledger、実走 verdict、cost、mutation/revert、未完走時の原因分類は [slice57 evidence](../../evidence/sv659/slice57-report.md) に記録する。
## synvelis#659 slice 58 K-GJ-01 short-tail T=6 系列完結

slice 27/28 の short-tail outcome 分割を `trailing::p18::t06`（n=44）から `trailing::p00::t06`（n=26）までの19 parent へ coverage-preserving に適用する。T=6 系列は P00〜P18 の19件であり、全件が coverage 上 Required / NotRun で本 slice の対象となる。共通の形状は `T = 6`（`T < 16`、`P + T <= 24`）であり、`n = 20 + P + 6` がそれぞれ44、43、42、41、40、39、38、37、36、35、34、33、32、31、30、29、28、27、26である。子は正規入口で `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p18_t06 KANI_JOBS=1 mise run test-formal-kani` など、各 module 名を指定して選択する。exact harness は各 parent の `first_bad_checksum`、`first_sequence_gap`、`first_accepted` である。

各 parent は、先頭フレームの CRC 不一致、seq 不一致、受理の3件へ分解する。`T < 16` では第2ヘッダーへ到達せず、受理後は `T=0` なら `CleanEnd`、`T>0` なら `TornTail` である。T=6 では受理後は prefix=FIRST_END=20+P・records=1・stop=TornTail である。oracle、production seam、wire 検査順、payload と残り byte の任意性、unwinding assertion は変更しない。solver attribute は追加せず、default CaDiCaL を canonical とする。baseline は merge 後の main coverage（slice57 merged、PR #991 時点）の755行・550 Pass / 205 Required・NotRun / 0 Fail を直接使う。実走 verdict は 57 Pass / 0 Fail / 0 NotRun-or-Missing で、merge accounting は793行・607 Pass / 186 Required・NotRun / 0 Fail である。T=6 系列（P00〜P18）は本 slice で完結系列となるが、T=1〜T=5、T=16〜T=18、T=20〜T=24 などには残余 parent があるため K-GJ-01 全域の完了宣言はしない。全域 Sync Commit は更新しない。coverage accounting、lane ledger、実走 verdict、cost、mutation/revert、未完走時の原因分類は [slice58 evidence](../../evidence/sv659/slice58-report.md) に記録する。

## synvelis#659 slice 59 K-GJ-01 short-tail T=5 系列完結

slice 27/28 の short-tail outcome 分割を `trailing::p19::t05`（n=44）から `trailing::p00::t05`（n=25）までの20 parent へ coverage-preserving に適用する。T=5 系列は P00〜P19 の20件であり、全件が coverage 上 Required / NotRun で本 slice の対象となる。共通の形状は `T = 5`（`T < 16`、`P + T <= 24`）であり、`n = 20 + P + 5` がそれぞれ44、43、42、41、40、39、38、37、36、35、34、33、32、31、30、29、28、27、26、25である。子は正規入口で `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p19_t05 KANI_JOBS=1 mise run test-formal-kani` など、各 module 名を指定して選択する。exact harness は各 parent の `first_bad_checksum`、`first_sequence_gap`、`first_accepted` である。

各 parent は、先頭フレームの CRC 不一致、seq 不一致、受理の3件へ分解する。`T < 16` では第2ヘッダーへ到達せず、受理後は `T=0` なら `CleanEnd`、`T>0` なら `TornTail` である。T=5 では受理後は prefix=FIRST_END=20+P・records=1・stop=TornTail である。oracle、production seam、wire 検査順、payload と残り byte の任意性、unwinding assertion は変更しない。solver attribute は追加せず、default CaDiCaL を canonical とする。baseline は merge 後の main coverage（slice58 merged、PR #1010 時点）の793行・607 Pass / 186 Required・NotRun / 0 Fail を直接使う。実走 verdict は 60 Pass / 0 Fail / 0 NotRun-or-Missing で、merge accounting は833行・667 Pass / 166 Required・NotRun / 0 Fail である。T=5 系列（P00〜P19）は本 slice で完結系列となるが、T=1〜T=4、T=16〜T=18、T=20〜T=24 などには残余 parent があるため K-GJ-01 全域の完了宣言はしない。全域 Sync Commit は更新しない。coverage accounting、lane ledger、実走 verdict、cost、mutation/revert、未完走時の原因分類は [slice59 evidence](../../evidence/sv659/slice59-report.md) に記録する。
