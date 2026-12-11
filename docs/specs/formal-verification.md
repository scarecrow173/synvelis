---
id: "SPEC-sv601frmlvrf0slice1"
type: "spec"
status: "proposed"
title: "Issue #601 Formal Verification — journal wire codec + authorization boundary の proptest + Kani 検証基盤"
created: "2026-11-23"
updated: "2026-11-26"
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
  refines: []
  refined-by: []
  derives-from:
    - "https://github.com/scarecrow173/synvelis/issues/601"
    - "https://github.com/scarecrow173/ruviform/issues/806"
  derived-by: []
---

# Formal Verification — journal wire codec + authorization boundary（synvelis-gateway / synvelis-recording）

Issue `scarecrow173/synvelis#601` の実装 spec。
`scarecrow173/ruviform#1014` で決定され、`POLICIES.md` §6 に正本
として置かれた形式的検証原則が上位ポリシーである。本文書は Issue
#601 で導入した journal wire codec / authorization boundary の
Property・検証仕様を記録する。ここに記載する proptest + Kani lane
は固定昇格路ではなく、既存の issue-specific lane である。
Journal/Authorization 検証の再設計と移行は
`scarecrow173/synvelis#659` が担う。

slice 1 は unsafe を含まない 2 つの journal wire codec を、slice 2
は `synvelis-gateway` の authorization boundary（
`WireRequest::parse` と `GrantPolicy`）を対象に proptest を常設
する。Kani lane は slice 1 の journal codec harness を維持し、slice
2 対象は serde_json / `Arc<String>` / dyn trait 依存のため
bounded-proof 適用を保留する（tool-fit 候補評価を参照）。先行実装
`scarecrow173/ruviform#806` の lane 構成・証跡形式を踏襲する。

## 対象と検証する契約

| 対象 | ファイル | 契約 |
| --- | --- | --- |
| `replay(&[u8])` | `crates/synvelis-gateway/src/journal.rs` | 任意入力で panic しない・`stop` は閉じた `StopReason` 集合（`CleanEnd`/`TornTail`/`BadMagic`/`BadVersion`/`BadReserved`/`BadLength`/`BadChecksum`/`SequenceGap`）・`prefix_len ≤ len`・`CleanEnd` iff 全 byte 検証・検証 record の seq は 0 から連番・検証済み prefix 単体は必ず `CleanEnd` |
| `encode_frame` | 同上 | 記述 layout（LE magic `0x4A4A`/version/reserved=0/seq/payload_len/payload/crc32）を emit し、`payload_len ≤ MAX_PAYLOAD` で `Some`、超過で `None`、seq0 frame は replay で payload 同一復元 |
| `replay_journal(&[u8])` | `crates/synvelis-recording/src/journal.rs` | 同上の分類契約（`StopReason` 集合・`prefix_len`・連番 seq・`last_seq` = 最終 intact record） |
| `encode_record` / `JournalAppender` | 同上 | 記述 layout（LE magic `0x4A52`/version/kind∈{1,2,3}/seq/len/payload/crc32）。`JournalAppender::encode_next` が seq 採番を所有し、連番 stream は全 3 kind（`Chunk`/`Checkpoint`/`Finalize`）で `CleanEnd` 往復。`JournalAppender::resumed(n)` は n から採番するが、その stream 単体は seq0 起点を要求する replay に対し `SequenceGap` で止まる（途中再開の非互換を pin） |
| `JournalPayload` serde | `crates/synvelis-gateway/src/commit.rs` | 全 6 variant（`Committed`/`Rejected`/`Conflicted`/`Indeterminate`/`Policy`/`Saved`）が `serde_json` を無損失往復し、inner record の `deny_unknown_fields` が注入未知 field を拒否 |
| u128 tagged-id serde | `crates/synvelis-gateway/src/id.rs` | `"<kind>-<32 lowercase hex>"` 文字列として直列化・無損失往復・誤 tag・malformed hex（非 hex 文字・長さ 32 以外）を拒否 — u128 を JSON number として運ばない wire 契約 |
| `WireRequest::parse` | `crates/synvelis-gateway/src/wire.rs` | 任意 `serde_json::Value` で panic しない・`Err` は閉じた 3 分類（`MalformedRequest`/`SelfDeclaredAuthority`/`ImplicitTargetRejected`）のみ・`FORBIDDEN_AUTHORITY_FIELDS` の全 key は top-level で `SelfDeclaredAuthority`（注入 field 名を echo、implicit より先に評価）・`FORBIDDEN_IMPLICIT_TARGET_FIELDS` は `ImplicitTargetRejected`・同 key を `args` 等の非走査位置に nest しても拒否にならない（top-level 限定）・受理入力は allow-list 構造契約を満たす（test 内の独立 model checker で検証）・`capability`/`schema`/`target`(既知 shape)/`consistency`(既知 kind) 内部の未知 key は `MalformedRequest`（internally tagged enum で `deny_unknown_fields` が無効な分を explicit scan で補う） |
| `GrantPolicy`（`decide`/`evaluate_commit`/`evaluate_effects`） | `crates/synvelis-gateway/src/policy.rs` | 決定は閉じた `AuthorizationDecision` 集合・deny reason は契約文字列集合（test 内 `DENY_REASONS` 13 個に pin）・未 bind agent は全 8 stage で一律 `"no applicable authorization"`（存在秘匿）・trusted human は descriptor 一致で全 stage `PermitForStage`（descriptor mismatch は human 短絡より先に deny）・`DelegatedApply`+`Commit` は apply budget を単調消費（Permit 1 回 = 1 unit・枯渇後は `"apply budget exhausted"`・`try_consume_apply` と整合）・preflight と全 `Deny` は `consumed_applies` を動かさない・`evaluate_commit` ≡ `decide(Commit)`（同一評価・同一 spend）・scope coverage は再評価・resource 重複 dedup で不変・未解決/未カバー resource は `target outside grant scope`・create 欠陥は `creation outside grant constraints`・`effects.unsupported` 非空は `unverifiable effects`・disclosure/transfer が `data_access` 外なら `data access outside grant` |
| `crc32` / `Crc32` | `crates/synvelis-recording/src/crc32.rs` | 一括 `crc32` と逐次 `Crc32::{new,update,finish}` が任意分割点で一致（同一の hybrid CRC 状態遷移を共有） |
| `digest_fold` / `IntegrityDigest` | 同上 | `acc*K^v` fold が決定的（raw `digest_fold` 連鎖 = `IntegrityDigest::fold` 連鎖）・`to_hex` は固定 16 文字 lowercase hex |
| session SM | `crates/synvelis-recording/src/session.rs` | `legal_transition` と `require_transition` が 4×4 pair 全域で一致・legal は `Created→Open`/`Open→Closed`/`Closed→Finalized` の 3 forward edge のみ・`accepts_registration` iff `Open`・`accepts_take_verification` iff `Open\|Closed` |
| corruption 耐性 | 両 journal | frame の全 byte は直接 field 検査または末尾 CRC で覆われるため、record k 内部の 1 byte 変異は絶対に k 以降を intact 化できない（replay は k の直前で必ず停止） |

## Lane 構成

| Lane | 実行 | 環境要件 |
| --- | --- | --- |
| `mise run test-formal` | `cargo test --locked -p synvelis-gateway -p synvelis-recording --test formal_journal` | なし（pure Rust・MSRV 内・CI と同一入口） |
| `mise run test-formal-kani` | `node tools/run-formal-kani.mjs` → `cargo kani --tests -j4 --output-format terse -p synvelis-gateway -p synvelis-recording` | ネイティブ `cargo kani`、または `cargo` + `cargo kani` を持つ WSL2 ディストロ |

`test-formal` は追加環境なしで常時実行できる property-test
lane。`test-formal-kani` は環境検出つきの bounded-proof lane
（manual/opt-in — CI-required gate ではない）で、
`tools/run-formal-kani.mjs` が次の順に解決する。

1. ネイティブ `cargo kani` があればそれを使う。
2. なければ `wsl.exe -l -q` でディストロを列挙し、`cargo` と
   `cargo kani` の両方が PATH にあるものを先着で採用する
   （`docker-desktop` は除外 — kani を抱かない実行専用 distro）。
3. カレントの Windows パスを `wslpath -a` で `/mnt/<drive>/...` に
   写像し、WSL 側は
   `CARGO_TARGET_DIR=$HOME/.cache/synvelis-kani/target` の WSL
   ネイティブ領域で実行する（`/mnt` 越しのビルド IO を避け、
   Windows 側の managed target dir も不変に保つ）。
4. どちらも見つからなければ `not_run`（`environment_blocked`）を
   JSON verdict で報告して exit 0 — 環境欠如は fail でも pass でも
   ない。真の検証失敗（CBMC が反例を返した場合）のみ `fail` +
   exit 1。

並列度: runner は `cargo kani -j${KANI_JOBS}`（default 4、rf806
precedent と同一）を渡す。CBMC solver は 1 プロセスあたり数 GiB を
消費するため、共有・小 RAM ホストでは `KANI_JOBS=2`（完全 serial は
`KANI_JOBS=1`）で peak memory を抑える。これは証明 bound ではなく
環境リソースの調整であり、証明内容は変わらない（slice-1 実測:
`-j4` 時に sibling CBMC ワークロード併存の WSL2 31 GiB ホストで
OOM-kill が発生 → `-j2` で再実行）。

## proptest の bound と coverage 仮定

proptest は pseudo-random 生成 + shrink で「緑」を得る — bound 内の
網羅ではなく、bound を正直に記録する。

| 生成器 | Bound | 補完 |
| --- | --- | --- |
| 任意 byte 列（replay 系） | 0..=512 byte | 構造を持つ入力は encode 済み stream + 変異系 property がカバー |
| journal payload body（gateway） | 0..=384 byte/record・0..=8 record | `MAX_PAYLOAD`(16 MiB) cap は `encode_frame_at_cap_roundtrips`（実測）+ `encode_frame_over_cap_refused`（4 case）で担保 |
| `RecordPayload`（recording） | spans 0..=6・0..=8 record | `u16` count field 飽和 + `MAX_PAYLOAD`(1 MiB) cap は `chunk_record_at_cap_boundary`（fixed 58 byte + 48 byte/span → exact 21844 = in-cap・21845 = over-cap）で担保 |
| `JournalPayload` | 全 6 variant・nested policy graph は bounded（refs ≤32 char・sets ≤4・state ≤256 byte） | `CommitRecord`/`Grant` 全フィールド生成 |
| u128 tagged-id | 任意 u128 | tag 文字列形状は `check_tagged_id` が kind 別に pin |
| 任意 JSON（`WireRequest::parse` no-panic/閉集合） | 深さ ≤4・container あたり ≤8 child・文字列 ≤24 char・object key は通常識別子に forbidden key を低頻度混合 | near-valid `arb_wire_request` が受理側構造をカバー・forbidden 注入系 property が分類を個別 pin |
| near-valid wire request | 構造適合の required 5 field + optional（target/args/task/grant/idempotency_key） | 受理判定は test 内 model checker — 製品内部表現の写しではなく契約の独立再実装 |
| policy spine（`GrantPolicy`） | task/grant/principal/project/adapter の id 列のみ生成。record/Oracle/Rig は defect 軸で構築し fresh `InMemoryPolicyStore` ごと使用（budget ≤5・commit 反復 ≤budget+2・request は `parse_wire`+`bind` の実経路のみ） | 権限・binding・scope の組合せ爆発は defect 駆動生成で抑止 — 境界到達を保証するため生成時に整列させる |

仮定: proptest の case 数は既定（256/property、cap 系のみ 4 case）。
policy suite のみ case ごとに rig 全体を構築するため 64 case に
抑える。「閉じた `StopReason` 集合」は型の exhaustiveness で
compile-time に保証される（新 variant 追加はコンパイルエラー）
— runtime assertion ではなく型で pin する設計。
`WireRequest::parse` の「閉じたエラー分類」と `GrantPolicy` の
「閉じた決定集合」も同じく exhaustive match と deny-reason 文字列
集合への pin で担保する。

## Kani の bound と仮定

証明は全入力ではなく bounded symbolic input に対する exhaustive
検証（CBMC の性質上、未証明領域は残る — 正直な bound 記録が必須）。

| Harness | Bound | 未証明領域 | 補完 |
| --- | --- | --- | --- |
| `gateway::replay_exact_len00_bounded` … `replay_exact_len44_bounded` | stream = 長さ 0..=44 byte の完全任意 byte 列を45分割。`#[kani::unwind(64)]`。slice16 の部分実走は後掲。全45件の Pass 未取得のため K-GJ-01 全体は Required / NotRun | 44 byte 超 stream・cap 近傍の有効 payload・file/recovery。cap 超過 length field の拒否は bound 内でも到達可能。部分 Pass を全域へ転用しない | proptest `replay_arbitrary_bytes_contract`（≤512B）、class/payload00 oracle、cap 実測 test |
| `gateway::replay_partition_*` | 長さ 20..=44 byte を先頭ヘッダー不正、先頭フレーム不足、完全な先頭フレームの payload 長 0..=24 に分割。最初の2 shard の unwind 上限は4で、完全フレームは payload 長に応じて20、27、34、40。実走は後掲 | seq・CRC・payload・後続 byte は任意。全域 verdict は長さ 0..=19 と全分割の完走状況から判定する | 同上。payload00/payload24 および2件の最小 frame の独立 class oracle を併用 |
| `gateway::encode_replay_roundtrip_bounded` | payload = 固定 12 byte 任意列・seq0。`#[kani::unwind(48)]` | symbolic 長 payload（`Vec` 確保・memcpy の symbolic bound unwind を避けるため固定長） | proptest `encode_seq0_replays_clean`/`encode_stream_roundtrip` |
| `gateway::nonzero_seq_is_gap_bounded` | payload = 固定 8 byte 任意列・seq = 0 以外任意 u64。`#[kani::unwind(48)]` | —（全 seq≠0 を symbolic に尽くす） | proptest `encode_nonzero_seq_is_gap` |
| `recording::replay_exact_len00_bounded` … `recording::replay_exact_len44_bounded`（K-RJ-01 exact-length matrix） | 各 harness は固定長 0..=44 byte のいずれか 1 長さで、byte 内容は完全に任意。45 harness の union は元の ≤44 byte 任意 byte 列を重複なく覆う。`#[kani::unwind(40)]` | 44 byte 超 stream・valid record decode 成功経路（最小 valid frame は 45 byte）・非空 verified records・Chunk allocation・複数 record | proptest `replay_journal_arbitrary_bytes_contract` + cap 実測 test + `short_complete_frame_classification_branches` |
| `recording::encode_replay_roundtrip_checkpoint_bounded` / `recording::encode_replay_roundtrip_finalize_bounded` | `Checkpoint`/`Finalize` を kind 別 harness に分割し、各 shard で全 field symbolic・seq0。`#[kani::unwind(64)]` | `Chunk` kind（`Vec<JournalSpan>` は symbolic span count に対し `Vec::with_capacity` で symbolic 確保 — CBMC コストのため除外）・symbolic payload 長・複数 record・FS recovery | proptest `encode_record_seq0_replays`（全 3 kind）+ Chunk cap 境界 test |
| `recording::crc32_split_equivalence_bounded` | input = 固定 16 byte 任意列・split ≤16 symbolic。`#[kani::unwind(24)]` | 16 byte 超入力・3 以上の分割 | proptest `crc32_incremental_matches_oneshot`（≤256B・≤4 分割） |
| `recording::session_transitions_exhaustive` | 4×4 = 全 16 pair concrete 展開 + 各 state の acceptance gate。`#[kani::unwind(8)]` | —（状態空間を全域網羅 — bound ではなく全数証明） | proptest `session_transition_agrees_with_require`/`session_acceptance_gates_are_total` |

仮定:

- K-RJ-01 の exact-length matrix は入力長を const generic な harness 境目で
  0..=44 に分割する。各 harness は byte 内容を完全に任意とし、長さ以外の
  入力制限 assume を置かない。したがって 45 harness の union は旧
  `len <= 44` の入力領域を coverage-preserving に覆う。補助の class 別
  harness（bad magic/version、cap、incomplete boundary、complete frame）
  は期待 `StopReason` を pin する追加 oracle であり、exact-length matrix
  の代替ではない。`nonzero_seq_is_gap_bounded` の `assume(seq != 0)` は
  証明対象の前件（non-zero seq の場合の契約）であって入力絞り込みではない。
- `STREAM_LEN = 44`（gateway/recording 共通）では全 `StopReason` 経路が
  到達可能である。ただし recording の最小 valid frame は Finalize の
  16+25+4=45 byte なので、44 byte 以下では valid record decode 成功、
  verified record の非空列、Chunk allocation 経路を覆わない。44 byte
  proof の分類保証は malformed/truncated stream と空入力の境界であり、
  round-trip や cap の証明へ転用しない。`#[kani::unwind(40)]` は、
  44 byte 入力で CRC 対象が最大 14+24=38 byte であるという wire 上の
  上界に余裕を加えた coverage-preserving な境界である。
- `#[kani::unwind(N)]` は replay/crc loop（gateway crc は bitwise
  実装で byte あたり内側 8 loop、recording は大入力では table-driven、64 byte 以下では
  4-bit table の small-input path で byte あたり 2 step）の unwind 上限。bound 超過は unwinding
  assertion として検出される — silent な未完検証ではない。
- serde_json は Kani 対象外: `JournalPayload` の serde 往復・
  `deny_unknown_fields`・tagged-id 契約は proptest 専任（serde の
  CBMC 変換コストが非実用的 — rf806 の実測所見と同判断）。
- symbolic `&str`/`String` を必要とする型は harness に持ち込まず、
  固定長 byte 列と Copy struct 群に限定する。

## Model 対 Product の区別

本 slice が検証するのは **製品実装そのもの** （`replay` /
`encode_frame` / `replay_journal` / `encode_record` / `JournalAppender` /
`crc32` / `digest_fold` / session SM / `JournalPayload` serde は全て
製品 source を直接呼ぶ）。codec の「モデル写し」は存在しない —
property suite の oracle は契約 predicate（`prefix_len ≤ len`・連番
seq・`CleanEnd` iff 全消費・期待 layout byte・期待 stop class）と、
期待値の独立再計算（`ends[]` からの record 境界再構成、独立な crc32
呼出しによる frame 検査）のみ。状態機械や数学的定理について
TLA+ spec・Lean proof 等の model-based technique を選ぶ場合は wire
layout 等の「モデル」を別途書くことになるが、本 slice の正本は製品
実装であり、model/product 乖離リスクは mutation-fail
証跡（下記）で「predicate が実装破壊を実際に検出できる」ことの側
から閉じる。

slice 2 も同じ方針で、加えて 3 つの独立判定を test 側に置く。
`WireRequest::parse` の受理側は test 内の **独立 model checker**
（top-level/必須/nested allow-list を契約から再実装した
`model_allows`）を通し、「parse が受理した入力は必ず model を
満たす」向きで pin する — 製品内部の `deny_extra_keys` 表の写し
ではなく、乖離があれば property が fail し、mutation-fail 証跡が
検出能力を裏付ける。拒否側の注入は製品 const ではなく test-local
な literal list（`AUTHORITY_FIELDS` / `IMPLICIT_TARGET_FIELDS`）
から生成し、`documented ⊆ product` の subset property で pin する
— 製品表から entry が消えても注入は契約どおり残り、削除が
「test 空間の縮小」として隠れない（`DENY_REASONS` の literal pin
と同じ理屈。実際に `"token"` 削除 mutant が検出不能だった探査 run
を経てこの構造になった。`evidence/sv601/verification.md` slice 2
節参照）。`GrantPolicy` の oracle は契約 predicate（閉じた決定集合・
deny reason 集合・一律 NO_AUTH・scope 欠陥の固定 reason）と
store 側 counter（`consumed_applies` の単調性・
`try_consume_apply` との整合）の独立再検査であり、これも製品実装
を直接呼んで判定する。

## Kani 環境のプロビジョニング

`test-formal-kani` が `not_run`（`environment_blocked`）を返す環境
では、次のいずれかを用意する。

- Linux / macOS: `rustup` + `cargo install --locked kani-verifier` +
  `cargo kani setup`（CBMC 等の solver は `kani-verifier` の
  setup が取得する）。
- Windows: WSL2 ディストロ内で同上。lane は `wsl.exe -l -q` で
  列挙した各ディストロに `cargo` + `cargo kani` があるかを先着
  検出し、カレント Windows パスを `wslpath` で `/mnt/<drive>/` へ
  写像して実行する。ビルド成果物は WSL ネイティブ側
  （`CARGO_TARGET_DIR=$HOME/.cache/synvelis-kani/target`）に置き、
  `/mnt` 越しの遅い IO と Windows 側 managed target の混線を避ける。

solver 取得はネットワーク依存のため、CI で Kani を必須化する場合は
イメージ焼き込み等の別途検討が必要（本 slice の scope 外 — lane は
manual/opt-in）。

## Mutation-fail 証跡（「fail できること」の証明）

プロパティ suite は緑であることだけでなく、壊れた実装を検出できる
ことが証拠として必要。手順:

1. 対象関数の契約を 1 箇所だけ一時的に破る（例: `replay` の CRC
   検査を skip する、seq 欠番検査を外す、recording の kind gate を
   緩める）。
2. `mise run test-formal`（または対象 `--test` 単独）を実行し、
   該当 property が shrink つきで `fail` することを記録する。
3. 変異を完全に revert し、緑に戻ったことを再実行で確認する。

変異・観測した fail・revert の 3 点セットを `evidence/sv601/` に
記録する。変異の持ち越し（revert 漏れ）は禁止 — verification.md に
revert 後の再検証結果を残す。source 一時変異の占有は coordinator
へ申請してから行う。

## 判定語彙と fail-closed

`pass` / `fail` / `not_run` / `unsupported` / `blocked` — verify-
synvelis skill の実行 verdict 語彙に従う。環境欠如は `not_run` +
`environment_blocked` で exit 0、証拠のない lane を `pass` と記録
しない。ローカル検証は変更範囲の検証であり、merge 後の対象 SHA
に対する必須 CI 結果が統合検証の証拠（本記録はそれを代替しない）。

実行 verdict は保証そのものではない。保証種別（Example Tested /
Property Tested / Bounded Exhaustive / Model Checked / Theorem
Proved 等）、対象（実装 / モデル / 抽象化）、同期状態、失敗原因
（Product Defect / Model Error / Resource Limit / Environment 等）
は独立軸として記録する。既存語彙と機械可読形式は維持し、不足情報
を補う。Timeout・OOM・環境不足・exit 0・CI green を Proof Pass と
しない。現行 runner の失敗原因分類は限定的であり、再設計は
`scarecrow173/synvelis#659` が担う。

## synvelis#659 slice 1 の同期点（2026-11-26）

本節は Issue #601 当時の記録を置き換えるものではない。slice 1 で確定した
設計判断のうち、本 spec と直接関係する同期点だけを記録する。完全な
inventory、必要保証、境界、未証明領域、Authorization 分離案、Recovery
ordering inventory、失敗分類、再実行設計は
`docs/designs/issue-659-verification-redesign.md` を正本とする。最終的な
Verification Specification の再構成と証跡/手順分離は `scarecrow173/synvelis#662`
が担うため、本節はその構成を先取りしない。

- 対象 inventory は Property/Example Test 50 件（gateway journal 14、wire 9、
  policy 12、recording 15）と既存 Kani proof 7 件である。対応表の補助証跡は
  `evidence/sv659/inventory.json`。
- Journal/CRC32/session の代表的重要 Property は `K-RJ-01`、`K-RJ-02`、
  `K-RJ-03`、`K-RJ-04`、`K-GJ-01` とする。`K-GJ-02`/`K-GJ-03` は pass 済みの
  回帰 proof として維持する。いずれも bound 内の局所保証であり、任意長、
  cap 経路、Chunk allocation、永続化 recovery、製品全体への転用はしない。
- Authorization は WireRequest 解釈、bind/Operation 解釈、純粋認可判定、
  外部 store/oracle/clock の 4 層に分けて検証する。serde 結合部は proptest、
  pure structural scan と pure decision core を bounded proof の候補とする。
- Recovery/操作順序は crash point をまたぐため TLA+ または同等の ordering
  model が必要と判定した。model 本体、atomic action、同期仮定は次 slice で確定する。
- Kani 失敗は timeout/OOM/環境不足/exit 0 と証明結果を分け、
  `environment_absent`、`path_mapping`、`compile`、`symex`、`solver`、`memory`、
  `parallelism`、`infrastructure`、`product_oracle_failure` の原因分類で記録する
  設計とした。runner 実装は slice 1 では変更しなかった。

Issue #601 当時の lane・bound・tool-fit 評価は引き続き現行実装の説明として
有効だが、新規 proof の優先順位と保証転用禁止の解釈は #659 の matrix に従う。

## synvelis#659 slice 2 の同期点（2026-11-26）

本節は selective proof の再実行方法と実走結果だけを同期する。Verification
Specification の再構成と証跡/手順分離は引き続き `scarecrow173/synvelis#662`
に委譲する。

- `tools/run-formal-kani.mjs` は env による選択実行を受け付ける。
  `KANI_PACKAGE=synvelis-recording` または `synvelis-gateway` は 1 package
  だけを `-p` 対象にし、`KANI_HARNESS=<filter>` は `cargo kani --harness`
  へ 1 回だけ渡す。未知の package、空文字、whitespace-only harness は
  verification 開始前の `configuration_error` で nonzero 終了する。複数
  filter、glob、正規表現、exact 指定の独自文法はない。`KANI_JOBS` の既定は
  4 で、本 slice の selective run は 1 を使った。
- 選択実行の JSON verdict は lane、verdict、reason、package/packages、
  harness、jobs、environment、elapsed seconds、exit code、match した
  harness 件数を含む。zero-match probe では Kani が `Please specify the
  fully-qualified name of a harness.` を返し、runner は
  `harnesses_matched=0`・exit 1 を記録した。0 harness を pass としない。
- `K-RJ-03`（`crc32_split_equivalence_bounded`）は sync
  `24d2e2a25291d4e8ec75c7f1ea41bad049421be5`・WSL2 Ubuntu・Kani 0.68.0・
  CBMC 6.11.0 で Pass した。結果は `VERIFICATION:- SUCCESSFUL`、0/131
  failed（1 unreachable）、Verification Time 282.0517s、runner wall-clock
  310.115s である。保証は固定 16 byte・split ≤16 の incremental/one-shot
  同値に限られ、任意長、3 以上の分割、暗号学的衝突耐性は対象外である。
- `K-RJ-04`（`session_transitions_exhaustive`）は同じ sync・環境で solver
  が 300s 予算内に完了せず、runner wall-clock 634.49s で invocation を外部
  停止した。反例と unwinding assertion は出ていないため、cause class
  `solver` の NotRun である。製品欠陥や proof 成功として記録しない。
- 詳細な invocation 証跡は `evidence/sv659/formal-proof-runs.jsonl` と同じ
  ディレクトリの raw output artifact に記録する。full lane（全 7 proof
  一括実行）と `K-RJ-01`/`K-RJ-02`/`K-GJ-01` は本 slice では実行していない。

## synvelis#659 slice 3 の同期点（2026-11-26）

本節は selective proof の cost、mutation matrix、再実行方法だけを同期する。Verification Specification の再構成は引き続き `scarecrow173/synvelis#662` に委譲する。

- 低コスト selective proof は sync `34e69fb27774f41f6aded1a24320be90ffd7477a`・WSL2 Ubuntu・Kani 0.68.0・CBMC 6.11.0・`KANI_JOBS=1` で再実行した。K-GJ-02 は Verification Time 33.076668s・runner wall-clock 104.125s、K-GJ-03 は 24.030256s・67.862s、K-RJ-03 は 234.04366s・288.605s で、いずれも raw output に `VERIFICATION:- SUCCESSFUL` がある。runner wall-clock は compile/loading を含むため Verification Time と混ぜない。
- 接続条件は限定的である。K-GJ-02 は固定 12 byte・seq0・単 record、K-GJ-03 は固定 8 byte・任意非零 seq・単 record、K-RJ-03 は固定 16 byte・split ≤16 の 2 分割だけを示す。可変長、複数 record、full stream、resume/recovery ordering、Chunk/cap 境界、FS durability、暗号学的耐性は残る。
- mutation matrix は M-GJ-CRC、M-RJ-SEQ、M-WIRE-TOKEN、M-POL-DENY-ORDER、M-POL-BUDGET の 5 件で、すべて killed だった。各 mutation は 1 件ずつ適用し、canonical `mise run test-formal` で exit 101 と検出 test を記録し、完全 revert 後に exit 0 へ戻した。mutation killed は oracle の検出能力証拠であり、Property の assurance kind を引き上げない。
- machine-readable な正本は `evidence/sv659/formal-proof-runs.jsonl`、`evidence/sv659/mutation-runs.jsonl`、`evidence/sv659/cost-mutation-matrix.json` とする。historical baseline として sv601 の K-GJ-02 45.5s・K-GJ-03 31.4s、slice2 の K-RJ-03 282.0517s/310.115s を併記するが、環境差・cache 状態差から性能因果は断定しない。
- full lane（全 7 proof 一括実行）、K-RJ-01/K-RJ-02/K-GJ-01/K-RJ-04、Authorization pure core、Recovery ordering model は本 slice でも実行していない。

## synvelis#659 slice 4 の同期点（2026-11-28）

本節は K-RJ-04 `session_transitions_exhaustive` の boundary 再設計、実走結果、再実行方法だけを同期する。Verification Specification 全体の再構成は引き続き `scarecrow173/synvelis#662` に委譲する。

- selective rerun は `KANI_PACKAGE=synvelis-recording KANI_HARNESS=session_transitions_exhaustive KANI_JOBS=1 mise run test-formal-kani` である。slice 4 の実行では runner が timeout を持たないため shell 側の外部 wrapper で budget を監視したが、wrapper は発火せず自然終了した。Pass 判定は raw output の `VERIFICATION:- SUCCESSFUL`、0/269 failed（4 unreachable）、runner verdict `pass`、exit 0、runner JSON `harnesses_matched=1` である。
- 結果は sync `dbddb52f20d8a98e9f5a9d6e1a6571307cfb7659`・WSL2 Ubuntu・Kani 0.68.0・CBMC 6.11.0 で Pass、Verification Time 5.1956944s、runner wall-clock 30.248s、shell wall-clock 32s だった。runner/shell の時間には compile/loading を含むため Verification Time と混ぜない。
- boundary は 2 層である。test-only 側では proptest strategy・Property Test・concrete boundary test を `cfg(not(kani))` で Kani codegen 対象から外すが、通常の `mise run test-formal` では同じ 15 件を維持する。製品側では `require_transition` が返す illegal-transition error text を有限 static lookup から構成する。文字列契約、状態数、3 forward edge、acceptance gate、harness 名、`kani::unwind(8)` は変えない。
- 切り分けの結果、proptest-only test code は solver 支配因ではなかった。cfg-only でも proof は完了しなかった。支配要因は `format!` 経由の illegal-transition error construction で、GOTO symbol map では `format` 39 entry・`fmt` 738 entry・`alloc` 1109 entry だったものが、再設計後は `format` 0・`fmt` 42・`alloc` 618 へ減り、proof は 5.1956944s で完走した。peak memory は計測基盤がないため unmeasured とする。
- Pass の保証は `SessionState` 4×4 pair と acceptance gate の有限全域に限る。recording workflow、crash recovery、永続化 ordering、製品全体へ転用しない。


## synvelis#659 slice 5 の同期点（2026-11-28）

本節は K-RJ-01 `replay_journal_contract_bounded` の baseline、boundary 再設計、再実行方法だけを同期する。Verification Specification 全体の再構成は引き続き `scarecrow173/synvelis#662` に委譲する。

- selective rerun は `KANI_PACKAGE=synvelis-recording KANI_HARNESS=replay_journal_contract_bounded KANI_JOBS=1 mise run test-formal-kani` である。runner が timeout を持たないため、slice 5 では shell 側 wrapper で compile/loading を含む外部 budget を監視した。wrapper exit 124、cargo-kani exit 143、runner verdict `fail` を proof failure や Pass と混同しない。
- baseline は現行 harnessに対して 2 回記録した。360s wrapper は runner elapsed 356.808s・shell 361s、420s wrapper は runner elapsed 418.234s・shell 420s で、いずれも `VERIFICATION:- SUCCESSFUL` がなく、cause class `solver` の NotRun である。反例、unwinding assertion failure、product oracle failure は観測していない。
- 再設計では入力領域 ≤44 byte、任意 byte、harness の prefix/seq/CleanEnd/prefix 再 replay oracle、製品 `replay_journal` 呼出しを維持した。製品内部では固定 endian field の direct read、最小 valid frame 45 byte に基づく start-attempt cap と short-input frontier、small input の 4-bit table CRC を導入し、harness は `unwind(40)` とした。`unwind(40)` は ≤44 byte stream で CRC 対象が最大 38 byte という上界に余裕を持たせた coverage-preserving な境界である。
- 最終 selective proof は sync base `240aaf0f262b13c27d62030f82a3843412f0cc37` に対し、worktree diff hash `80c014a6f475369c9f463172df1e8727f4b39cdb3f8c556bfea99c1efbdbbb2d`（commit `3a7c7c973704b7d3c1cabc3041d5686735cebb81` と一致） で実行したが、runner elapsed 354.804s・shell 364s・wrapper exit 124 で外部停止し、`VERIFICATION:- SUCCESSFUL` はなかった。したがって現行 verdict は Pass ではなく NotRun/cause class `solver` であり、Required proof 完了とは記録しない。peak memory は計測基盤がないため unmeasured とする。
- 仮に将来この proof が Pass しても、保証は ≤44 byte stream の分類契約の内側だけである。最小 valid frame は 45 byte なので valid record decode 成功や非空 verified records を含まず、任意長、cap、Chunk allocation、FS recovery、round-trip proof へ転用しない。

## synvelis#659 slice 6 の同期点（2026-11-28）

本節は K-RJ-02 recording encode/replay round-trip の baseline、boundary 再設計、再実行方法だけを同期する。

- selective rerun は kind 分割後の 2 件である。`KANI_PACKAGE=synvelis-recording KANI_HARNESS=encode_replay_roundtrip_checkpoint_bounded KANI_JOBS=1 mise run test-formal-kani` と `KANI_PACKAGE=synvelis-recording KANI_HARNESS=encode_replay_roundtrip_finalize_bounded KANI_JOBS=1 mise run test-formal-kani`。両 shard の実行が必要である。
- baseline の単一 harness は sync `9ead7011fb4cfcd74092dc8c04d16668174b66b8` で runner elapsed 575.481s・shell 577.190s の後 `CBMC failed with status 15` / `VERIFICATION:- FAILED` だった。反例と unwinding assertion failure はなく product oracle failure ではない。cause class は `infrastructure` と記録する。sibling load/memory pressure は観測したが因果は断定しない。
- 再設計は wire format、公開 API、payload layout、CRC coverage、seq0、CleanEnd/1 record/payload equality oracle を変えない。fixed-size frame を固定位置 write で一度だけ構成し、Checkpoint/Finalize の kind 選択を 2 shard に分割した。両 shard は元の入力領域を覆い、全固定 field は symbolic のままである。
- proof execution head `e68b3668ed86d05ec5467be6867c2e578861bd15` で Checkpoint は 0/1521 failed（35 unreachable）・Verification Time 154.95334s・runner 201.913s・shell 206.331s、Finalize は 0/1521 failed（34 unreachable）・Verification Time 211.01071s・runner 258.253s・shell 263.744sで Pass した。両方とも 300s Verification Time budget 内である。peak memory は unmeasured。`e68b3668ed86d05ec5467be6867c2e578861bd15` は proof/product code を含む実行基準 head であり、PR head はその docs/evidence/skill 同期だけを加えた descendant である（初回 evidence sync head `aac1cff2c0f06c15206f289cf4d93cc3282f51c1`。後続の docs-only correction も proof/product code を変えない）。
- この Pass は Checkpoint/Finalize 固定長 kind・seq0・単一 record の内側だけの保証であり、Chunk、可変長、複数 record、cap、任意 corrupted stream、FS recovery、製品全体へ転用しない。

## synvelis#659 slice 7 の同期点（2026-11-29）

本節は K-GJ-01 `replay_contract_bounded` の baseline、cause 分類、再実行方法だけを同期する。Verification Specification 全体の再構成は引き続き `scarecrow173/synvelis#662` に委譲する。

- selective rerun は `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=replay_contract_bounded KANI_JOBS=1 mise run test-formal-kani` である。runner が timeout を持たないため、slice 7 では shell 側 wrapper で compile/loading を含む外部 budget を監視した。wrapper exit 124、cargo-kani exit 143、runner verdict `fail` を proof failure や Pass と混同しない。
- baseline は runner elapsed 358.582s・shell 360s で外部停止した。最終 head 相当の実行も runner elapsed 358.64s・shell 361s で外部停止した。いずれも `VERIFICATION:- SUCCESSFUL`、反例、unwinding assertion failure はなく、cause class `solver` の NotRun である。product oracle failure ではない。peak memory は unmeasured。
- input-domain partition（長さ帯と先頭 frame の CRC 到達/一致）と、fixed-offset parse、short-input frontier、small CRC、proptest-only code 除外の対照を試したが、最も簡単な `len00_19` 域でも 180〜240s shell budget で外部停止した。proof を通せない再設計を残す根拠がないため、最終コードは baseline の製品 `journal.rs` と harness を維持する。CRC32 実装は変更していないため、M-GJ-CRC の既存 mutation 証拠は有効である。
- 現行 verdict は Pass ではないため、≤44 byte stream に対する新しい形式的保証はない。仮に将来 Pass しても、保証は ≤44 byte arbitrary byte stream の gateway replay 分類契約の内側だけである。gateway の最小 valid frame は 20 byte であり、この領域には zero-length valid frame と一部の非空 valid records が含まれるが、44 byte 超、`MAX_PAYLOAD`/cap、可変長大 payload、file journal、FS recovery、Authorization、製品全体へ転用しない。
- 次の coverage-preserving 分解は input-domain partition だけでなく、replay loop、dynamic `Vec<JournalRecord>` allocation/copy、prefix 再 replay、parse loop の責務を分離し、zero-length valid frame と非空 verified records を coverage から落とさない設計を要する。

## synvelis#659 slice 8 の同期点（2026-12-01）

[Authorization boundary matrix](../../evidence/sv659/authorization-boundary-matrix.json) は GW-P01〜P09・GP-P01〜P12 を公開 WireRequest、bind/Operation、局所認可判定、外部依存の四層に対応付ける。後続 Required BE の入口は、`WireRequest::parse` が使う構造 scan と、`GrantPolicy` / store が使う descriptor・binding・grant 次元・消費規則の局所 helper である。公開結果への接続は [slice 8 の検証仕様](../test-specs/issue-659-verification-redesign.md#slice-8-authorization-boundary-oracle) に従う。

slice 8 は設計のみで、helper 抽出・Required proof・ordering model は未実施である。JSON deserialize、adapter の authority、永続化・並行更新は局所 proof の保証外であり、既存 PT はこの証明を代替しない。Verification Specification 全体の再構成は引き続き `scarecrow173/synvelis#662` に委譲する。

## synvelis#659 slice 9 Authorization wire scan

Required BE `wire::proofs::top_level_authorization_scan_bounded` は、`WireRequest::parse` と同じ `scan_top_level_keys` を直接呼ぶ。独立した 13 authority + 5 implicit リテラルの全 `2^18` 部分集合（`kani::unwind(24)`）で分類・クラス優先順位・先頭一致キーを照合し、空集合を含む四つの分類入力の到達を確認する。値は helper に渡さない。`parse` との接続は実 `Map` 上の分類、field echo、複数クラスの値を変えた競合、成功側受理、`args` 非再走査を公開 PT で別に確認する。

```sh
KANI_PACKAGE=synvelis-gateway KANI_HARNESS=wire::proofs::top_level_authorization_scan_bounded \
KANI_JOBS=1 mise run test-formal-kani
```

Kani Verification Time の予算は 300 秒。最終 code head では 79.09208 秒で Pass（該当 1 harness、失敗 0、到達 4/4）。実行結果は [slice 9 の証跡](../../evidence/sv659/verification.md#slice-9-authorization-wire-scan) を参照する。この BE は任意文字列集合、raw JSON duplicate key、深さ、allocation、internally tagged enum 変換、nested allow-list、`args` の意味論を検証しない。`parse` 全体、bind、GrantPolicy、認可全体の証明にはならない。

## synvelis#659 slice 10 GrantPolicy

以下は [局所判定境界](../../evidence/sv659/slice10-grant-policy-boundary.md) 用の選択レーンである。各行は別々に実行し、harness が 1 件一致すること、`VERIFICATION:- SUCCESSFUL`、失敗 0、成功側 cover 到達、および Kani Verification Time 300 秒以内を確認する。起動・コンパイル込みの外部監視は 360 秒。

```sh
KANI_PACKAGE=synvelis-gateway KANI_HARNESS=policy::proofs::task_permit_activation_bounded KANI_JOBS=1 mise run test-formal-kani
KANI_PACKAGE=synvelis-gateway KANI_HARNESS=policy::proofs::grant_binding_bounded KANI_JOBS=1 mise run test-formal-kani
KANI_PACKAGE=synvelis-gateway KANI_HARNESS=policy::proofs::descriptor_gate_bounded KANI_JOBS=1 mise run test-formal-kani
KANI_PACKAGE=synvelis-gateway KANI_HARNESS=policy::proofs::grant_capability_set_bounded KANI_JOBS=1 mise run test-formal-kani
KANI_PACKAGE=synvelis-gateway KANI_HARNESS=policy::proofs::grant_permission_set_bounded KANI_JOBS=1 mise run test-formal-kani
KANI_PACKAGE=synvelis-gateway KANI_HARNESS=policy::proofs::grant_data_access_set_bounded KANI_JOBS=1 mise run test-formal-kani
KANI_PACKAGE=synvelis-gateway KANI_HARNESS=policy::proofs::grant_dimension_order_bounded KANI_JOBS=1 mise run test-formal-kani
```

GP-P01 の Kani 対象は取得済みの値を借用する activation と grant binding の比較であり、lookup の合成全体は Kani では証明しない。全 16 欠陥 × 8 stage の公開 reason、stage/effects の短絡および消費呼出しゼロは `mise run test-formal` の接続 PT で確認する。局所 proof は実 store/oracle/clock、bind/serde、並行更新、scope/effects の exact 判定、budget の store 遷移、Recovery または認可全体を証明しない。結果は [slice 10 の証跡](../../evidence/sv659/verification.md#slice-10-grantpolicy-の局所判定) を参照する。

GP-P12 は旧単一 harness の 32,768 入力から、集合述語はそれぞれ 4・16・16 の全入力を取り、順序判定は revoked × 期限境界 × epoch 境界 × 三つの述語結果の全 256 入力を取る。capability だけは実 `BTreeSet` の直接検証が solver/resource non-completion だったため、production shell が呼ぶ typed membership core を有限 iterator 射影で検証し、実 container shell は deterministic test で接続する。射影は同一 ID の要求版・異版の全 4 subset と実 `CapabilityRef` 値等価を保持し、結論 boolean を oracle へ渡さない。production は証明対象の述語を順序判定から遅延評価する。公開入口の接続は PT で確認するが、32,768 入力を単一 harness で走査したわけではなく、production の接続自体、`BTreeSet` 内部構造・iterator 完走も形式証明していない。[境界定義](../../evidence/sv659/slice10-grant-policy-boundary.md) と [分離後の実走証跡](../../evidence/sv659/verification.md#gp-p12-集合述語と順序判定) を参照する。

分離・capability 射影後は permissions・data-access・順序判定・capability membership core が Pass。capability の direct `BTreeSet` proof は resource non-completion だった歴史的記録であり、現行の Pass を任意集合や container 内部の証明へ拡大解釈しない。

## synvelis#659 slice 11 GrantPolicy budget consumption

以下は [局所判定境界](../../evidence/sv659/slice11-budget-consumption-boundary.md) 用の選択レーンである。各行は別々に実行し、harness が 1 件一致すること、`VERIFICATION:- SUCCESSFUL`、失敗 0、成功側 cover 到達、および Kani Verification Time 300 秒以内を確認する。起動・コンパイル込みの外部監視は 360 秒。

```sh
KANI_PACKAGE=synvelis-gateway KANI_HARNESS=policy::proofs::stage_consumption_request_bounded KANI_JOBS=1 mise run test-formal-kani
KANI_PACKAGE=synvelis-gateway KANI_HARNESS=policy::proofs::apply_budget_state_machine_bounded KANI_JOBS=1 mise run test-formal-kani
```

`stage_consumption_request_bounded` は 8 stage × 3 approval × preflight 枯渇 bool の全 48 入力を走査し、`DelegatedApply` の `Commit` だけが対象 grant への消費要求になることを照合する。`apply_budget_state_machine_bounded` は revoked・期限境界・epoch 境界・budget `None/0..=6`・consumed `0..=7` の有限射影で成功時 +1 / 拒否時遷移なしを照合し、同じ transition を 4 回繰り返す列で finite budget の exact 飽和と `None` の bounded 到達を確認する。両方の harness は成功側到達を cover する。

公開 shell が消費要求を atomic store API へ渡し、false を Permit に変換しないこと、preflight/非 commit/Deny が消費しないこと、失敗時の fresh read と理由順序は `mise run test-formal` の接続 PT で確認する。局所 proof は実 store の lock、durable 記録順序、project commit/revoke fence、crash・並行 commit、`None` budget の全 `u64` 飽和加算、Recovery または認可全体を証明しない。結果は [slice 11 の証跡](../../evidence/sv659/verification.md#slice-11-grantpolicy-の-budget-消費) を参照する。

## synvelis#659 slice 12 Authorization bind / external dependency conformance

本 slice は新規 Kani proof を追加しない。`Arc<dyn ...>`、store lock、filesystem、実時計は pure proof に直接写せない blocked 領域なので、公開 PT/conformance で接続し、既存 selective proof regression 3 件を再実行する。各行は別々に実行し、harness が 1 件一致すること、`VERIFICATION:- SUCCESSFUL`、失敗 0、成功側 cover 到達、Verification Time/runner elapsed/shell wall-clock/exit を記録する。peak memory は計測手段がなければ `unmeasured` と記録する。

```sh
KANI_PACKAGE=synvelis-gateway KANI_HARNESS=policy::proofs::stage_consumption_request_bounded KANI_JOBS=1 mise run test-formal-kani
KANI_PACKAGE=synvelis-gateway KANI_HARNESS=policy::proofs::apply_budget_state_machine_bounded KANI_JOBS=1 mise run test-formal-kani
KANI_PACKAGE=synvelis-gateway KANI_HARNESS=policy::proofs::grant_dimension_order_bounded KANI_JOBS=1 mise run test-formal-kani
```

公開 bind/store/oracle/clock conformance は `mise run test-formal` の `formal_journal::conformance` module が担う。selective Pass は既存局所 proof の regression であり、本 slice の外部依存 conformance、認可全体、Recovery ordering、scope/effects exact bounded proof を証明しない。結果は [slice 12 の証跡](../../evidence/sv659/verification.md#slice-12-authorization-bind--external-dependency-conformance) を参照する。

## Tool-fit 候補評価（再設計は synvelis#659）

以下は固定順序ではなく、Property が要求する保証強度に対する
tool-fit 候補の記録である。適用可否・境界・予算は `POLICIES.md`
§6 に従って個別に決める。Journal/Authorization 検証の実際の再設計
と移行は `scarecrow173/synvelis#659` に委譲する。

### Kani（bounded model checking）候補

| 候補 target | 対象 crate / 契約 | Kani が向く理由 |
| --- | --- | --- |
| `WireRequest::parse` | `synvelis-gateway` wire layer — forbidden authority/implicit-target field gate・envelope 検証 | **slice 2 で proptest 化済み**。slice 9 でトップレベルの有限キー射影を Kani 対象とした。`serde_json::Value` を入力とする `parse` 全体への適用は引き続き保留 |
| `GrantPolicy::evaluate_commit` | `synvelis-gateway` — grant/task/epoch/scope/effects の評価分岐 | slice 2 で proptest 化し、slice 10 で descriptor・binding・grant 次元の局所判定を Kani 対象にした。`evaluate_commit` 全体への Kani 適用は対象外。 |
| CommitGate CAS / idempotent ledger | `synvelis-gateway` — expected-revision CAS・`JournalIdem` keyed retry の replay 契約 | 有限状態の ledger 不変条件（同一 key は同一 outcome を replay・CAS 衝突は Conflicted）を bounded trace で尽きられる |

### TLA+ 候補（ordering / state machine）

| 候補 target | 契約 |
| --- | --- |
| WorkflowCoordinator FSM replay | replay が FSM を一意に再構成し、中断再開で分岐しない ordering 契約 |
| Recording crash recovery | torn tail 切詰め・`OpenReport` 報告・reopen 後追記の crash/再起動 ordering |
| CommitGate ordering | revoke/commit の journal order・fence 内再評価と append の原子性 |

### Lean 候補（全サイズ算術不変条件）

| 候補 target | 契約 |
| --- | --- |
| PPQN / routing / mix-order 算術 | tick 変換・graph 辺順序・mix 累積の overflow なし・単調性など、bounded ではなく全サイズの証明が要る算術 |

### property-only（proptest 継続候補）

- `syn.*` operation-sequence 契約: `AppService` 経由の operation
  列に対する replay/冪等/outcome 安定性 — 生成列が複雑で symbolic
  化の費用対効果が薄いため proptest を主たる手法とし、契約の硬い core
  が切り出せた時点で Kani 適用を個別に評価する。

本 slice で確立した「coverage 記録 + sync commit + 1 コマンド
再実行 + mutation-fail 証跡」の型を、Property に対して選定された
検証手法にも適用する。


## synvelis#659 slice 13 Exact scope/effects selective proof

次の harness は slice 13 の selective proof である。

```sh
KANI_PACKAGE=synvelis-gateway KANI_HARNESS=policy::proofs::exact_resource_membership_bounded KANI_JOBS=1 mise run test-formal-kani
KANI_PACKAGE=synvelis-gateway KANI_HARNESS=policy::proofs::exact_resource_coverage_bounded KANI_JOBS=1 mise run test-formal-kani
KANI_PACKAGE=synvelis-gateway KANI_HARNESS=policy::proofs::scoped_effects_denial_bounded KANI_JOBS=1 mise run test-formal-kani
```

`exact_resource_membership_bounded` は 2 resource の有限 subset に対する typed iterator membership を検証する。`exact_resource_coverage_bounded` は Known flag × membership boolean の 4 行を検証する。`scoped_effects_denial_bounded` は resource 最大2、transfer 0/1 の代表 truth table で、unsupported 支配、read/write/delete/create/disclosure/provider transfer の順序、lazy short-circuit、成功側到達を検証する。

実 `BTreeSet` 内部、node 探索、iterator completion、Dynamic/Snapshot scope、related closure、effects 導出全域、実 executor、Recovery ordering は保証しない。実 container shell は `exact_resource_btree_shell_matches_bounded_truth_table`、公開 `evaluate_effects` は `effects_uncovered_write_denies_exact_scope`、prepared effects metadata は `prepared_effects_metadata_feeds_public_authorization_path` で接続する。Kani の ICE/timeout/external stop は Pass にしない。


## synvelis#659 slice 14 create target defects selective proof

次の harness は slice 14 の selective proof である。

```sh
KANI_PACKAGE=synvelis-gateway KANI_HARNESS=policy::proofs::create_target_defects_bounded KANI_JOBS=1 mise run test-formal-kani
```

`create_target_defects_bounded` は `create_within` 有無、親 Known/Unresolved、親許可、kind 許可の有限射影を対象に、missing create axis → parent resolution → parent constraint → kind constraint の順序、lazy short-circuit、4 欠陥と成功側到達を検証する。親集合と kind 集合は production shell が供給する typed iterator 射影へ接続し、`BTreeSet` 内部や iterator completion は証明しない。

公開接続は `create_target_public_matrix_fail_closed_without_budget` が 4 欠陥の opaque reason・oracle probe・apply budget 非消費を、`create_target_positive_consumes_commit_budget` が正常 commit の 1 unit 消費を、`create_effect_public_path_matches_target_axis_contract` が typed `CreateEffect` 経路の同 seam 利用を照合する。placement 必須時の missing range は fail-closed を接続するが、placement 全形態、range 端点・型不一致、args-derived/typed placement の全データ接続、実 project 作成後状態は対象外である。結果は [slice 14 の証跡](../../evidence/sv659/verification.md#slice-14-create-target-defects-bounded-proof) を参照する。

selective regression として次も再実行する。

```sh
KANI_PACKAGE=synvelis-gateway KANI_HARNESS=policy::proofs::exact_resource_membership_bounded KANI_JOBS=1 mise run test-formal-kani
KANI_PACKAGE=synvelis-gateway KANI_HARNESS=policy::proofs::exact_resource_coverage_bounded KANI_JOBS=1 mise run test-formal-kani
KANI_PACKAGE=synvelis-gateway KANI_HARNESS=policy::proofs::grant_dimension_order_bounded KANI_JOBS=1 mise run test-formal-kani
KANI_PACKAGE=synvelis-gateway KANI_HARNESS=policy::proofs::scoped_effects_denial_bounded KANI_JOBS=1 mise run test-formal-kani
```

## synvelis#659 slice 15 K-RJ-01 exact-length decomposition

本節は K-RJ-01 recording replay 分類契約の coverage-preserving 分解、再実行方法、保証範囲だけを同期する。K-GJ-01、Recovery ordering、gateway proof、full lane は対象外である。

- selective rerun は `KANI_PACKAGE=synvelis-recording KANI_HARNESS=replay_exact_len KANI_JOBS=1 mise run test-formal-kani` である。filter は `proofs::replay_exact_len00_bounded` … `proofs::replay_exact_len44_bounded` の 45 harness に一致する。class 別 oracle は `KANI_PACKAGE=synvelis-recording KANI_HARNESS=replay_len KANI_JOBS=1 mise run test-formal-kani`、zero-length payload の強い分類 oracle は `KANI_PACKAGE=synvelis-recording KANI_HARNESS=replay_len44_complete_payload00_bounded KANI_JOBS=1 mise run test-formal-kani` で再実行する。
- 分解は入力長だけを harness 境界で固定する。各 exact-length harness は byte 内容を完全に任意とし、magic/version/kind/seq/payload_len/payload/crc/trailing byte を条件で絞らない。45 shard の union は旧 `len <= 44` 入力領域を重複なく覆う。class 別 shard は追加 oracle であり、coverage の代替ではない。
- 原因分類は solver bound である。dynamic length shard は header 未到達だけの領域でも 180 秒 budget を超え、complete-frame shard と symbolic trailing shardも外部停止した。一方、len44 固定の完全任意 byte probe と exact len/payload probe は完走した。したがって最小未完走境界は「CRC 単独」ではなく「動的 slice 長を含む solver 入力」である。timeout/exit 143/exit 124 は Pass に数えない。
- 製品側では 45 byte 未満では valid record が存在しない wire invariant を `parse_short_frame_prefix` に分離し、short input が `decode_payload` と Chunk allocation へ到達しないことを明示した。wire format、CRC32、stop 優先順位、公開契約は変えない。45 byte 以上は general replay を使う。
- exact-length matrix は WSL2 Ubuntu・Kani 0.68.0・CBMC 6.11.0・`KANI_JOBS=1` で 45/45 harness `VERIFICATION:- SUCCESSFUL`、failed checks 0、runner verdict pass、exit 0 だった。最大 Verification Time は `replay_exact_len36_bounded` の 17.80634 秒で、45 件の Verification Time 合計は 230.89725592 秒、runner elapsed は 379.508 秒だった。Verification Time はいずれも 300 秒 budget 内である。runner elapsed は compile/loading と直列 45 件の合計を含むため、個々の proof budget と混同しない。
- 補助 class shard 15 件も `VERIFICATION:- SUCCESSFUL`・failed checks 0・runner verdict pass で、Verification Time 合計 49.69999255 秒、最大は `replay_len44_complete_frame_bounded` の 10.663963 秒だった。zero-length payload frame oracle は独立 CRC 再計算で `BadChecksum`/`SequenceGap`/`BadLength` の優先順位を pin する。
- 保証は ≤44 byte 任意入力の malformed/truncated stream と空入力の分類契約に限る。この領域では valid record が存在しないため、valid record decode 成功、非空 verified records、非空 prefix 再 replay、Chunk allocation、複数 record、44 byte 超、cap 近傍の大 frame、FS recovery は保証しない。valid decode 成功は K-RJ-02 の Checkpoint/Finalize round-trip proof が固定長 kind・seq0・単一 record に限って補う。zero-length payload frame は valid record ではなく、CRC が正しく seq 0 でも payload shape 不正で `BadLength` である。

## synvelis#659 slice 16 K-GJ-01 gateway replay decomposition

K-GJ-01 は **Required / NotRun** のままである。長さ 0..=44 の45 harness を定義したことと、全45件を証明したことを区別する。実走した shard ごとの verdict、対象 SHA/source hash、cost、mutation/revert は [slice16 evidence](../../evidence/sv659/verification.md#slice-16-gateway-replay-decomposition) と [matrix](../../evidence/sv659/slice16-cost-mutation-matrix.json) を正本とする。

- `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=replay_exact_len KANI_JOBS=1 mise run test-formal-kani` は45件を選ぶ。部分再実行は `replay_exact_len0`（00..09）、`replay_exact_len1`（10..19）、`replay_exact_len20_bounded` 等を用いる。旧 monolithic `replay_contract_bounded` は45件に置き換えた。
- 各 harness は固定長 `[u8; N]` 全体を `kani::any()` で生成し、byte 内容に assume を置かない。union は旧 `len <= 44` 領域を重複なく覆う。production `replay` の panic 不在、prefix 上限、CleanEnd iff 全 byte 検証、seq の0起点連番、prefix 再 replay の CleanEnd を維持し、records 同一性も追加で検査する。unwinding assertions を無効化しない。
- production の走査回数を `len / (HEADER_LEN + 4) + 1` に明示した。成功 frame は最低20 byteを消費し、最後に終端分類を1回行う。wire format、検査順、CRC、allocation/copy、公開 API を変えず、proof-only parser/model/stub を導入しない。44 byte 専用の製品分岐も置かない。
- `KANI_HARNESS=replay_class_` は補助 class oracle を選ぶ。bad magic/version/reserved、cap超過 length、torn payload、payload00/payload24、最小 frame 2件を対象にする。complete frame の oracle は test-local CRC と literal wire header を用い、CRC 不一致 → seq gap →受理の優先順位を pin する。slice 26 以降、payload00/payload24 と最小 frame 2件は monolithic parent ではなく outcome shard へ分解し、親と子を二重計上しない。class oracle は任意 byte matrix の代替ではない。
- 44 byte 全契約、初回 replay 単独、走査上限候補、固定長 prefix 再 replay 候補は、いずれも CBMC の300秒予算で外部停止した。fixed44 全 prefix の一括展開候補は最終コードに残さない。class/最小 frame の導出済み prefix 値は assert 後に固定長再検証する。cause は Resource Limit / external CBMC timeout で、terse output から Symex と Solver の内部段階は一意に確定できない。CPU の増加を伴う未完走を deadlock と断定せず、監視側停止を OOM や製品反例と混同しない。
- 最小 valid frame は20 byteなので、44 byte 内でも valid record、非空 payload、2件の record、allocation、非空 verified prefix に到達する。短い入力域の Pass だけではこれらを保証しない。44 byte 超、cap近傍の有効 payload、file/FS/recovery、Authorization、製品全体は保証外である。cap超過 length field の拒否は44 byte内でも到達可能である。

全域未完了のため K-GJ-01 の全域 Sync Commit は更新しない。実走済みの局所 shard と K-GJ-02/03 回帰には個別の対象 SHA/source hash を残す。次は exact input length に加えて先頭 payload length を固定し、malformed header・cap/torn域との union を監査する。必要なら production parse/CRC と allocation の seam を分けるが、下位契約と caller 接続を検証せず上位 K-GJ-01 を Pass としない。Recovery/Authorization 等の残る blocking row は別の未完了事項であり、この slice で完了扱いにしない。

oracle の seq 走査と records 深い比較も入力長由来の固定上限へ分解した。`records.len() <= input_len / 20` と payload 長上限を assume せず assert し、record 数・全 seq・payload 長・全 byte を比較する。上限内の全要素を検査するので元の Vec 同一性と等価で、上限超過は失敗する。`JournalRecord` の field は `..` なしの網羅的 destructuring で扱い、field 追加時に oracle 更新を要求する。

## synvelis#659 slice 17 K-GJ-01 先頭フレーム分割

長さ 20..=44 の任意入力を、不正ヘッダー、正常ヘッダーで先頭フレーム不足、正常ヘッダーで先頭フレームが収まる payload 長 0..=24 の各領域に分割する。入力長 0..=19 は既存の exact-length harness を使う。完全な先頭フレームの shard でも、seq、payload、CRC、後続 byte は任意であり、CRC/seq の通過や第2フレームの有無を仮定しない。

各 shard は production `replay` を呼び、prefix 上限、CleanEnd と全 byte 検証の同値、0起点の seq 連番と、prefix 再 replay の CleanEnd・全 record 同一性を検査する。wire 検査順は magic、version、reserved、length/cap、入力残量、CRC、seq である。借用フレーム解析版では既存の2フレーム class が外側予算で停止したため、最終の入力分割は slice 16 の production 実装を対象とする。

`replay_len43_payload23_bounded` は len43 かつ `P=23` の固定入力形状の診断 shard である。この形状は、完全な P23 frame に末尾を含み得る shard の部分集合である。

K-GJ-01 全域は **Required / NotRun**。可変末尾の P23 shard が CBMC の外側予算で停止したため、全域 Sync Commit は未更新である。実走範囲と局所 verdict は [slice17 evidence](../../evidence/sv659/verification.md#slice-17-gateway-replay-decomposition) に記録する。最小 valid frame は 20 byte であり、保証対象は 44 byte 以内の stream に限る。cap 近傍の有効 payload、44 byte 超、file/FS/recovery、Authorization および製品全体は保証範囲外である。

## synvelis#659 slice 18 K-GJ-01 末尾長分割

先頭フレームが収まる入力では、入力長 `n` と先頭 payload 長 `P` を固定する。先頭フレーム末尾は `E = 20 + P`、残量は `T = n - E` である。残量 0〜15 byte、16〜19 byte、20 byte 以上をそれぞれ分ける。20 byte 以上では第2ヘッダー不正、正常ヘッダーでフレーム不足、収まる第2 payload 長 `Q = 0..=T-20` に分ける。

各 shard で本番 `replay` を用いる。仕様値とテスト側 CRC から停止理由、受理数と prefix を期待し、受理した payload の全 byte を入力と比較する。従来の prefix 上限、CleanEnd と全 byte 検証の同値、0起点 seq 連番、verified prefix の CleanEnd と全 record 同一性も検査する。CRC・seq・payload は第1、第2フレームとも任意である。

K-GJ-01 全域の状態、実走結果、対象 SHA と未完走の分類は [slice18 evidence](../../evidence/sv659/slice18-report.md) に記録する。全域 Sync Commit は未更新である。

## synvelis#659 slice 19 K-GJ-01 完全フレームの結果による分割

slice 18 の `P24/T00` と `P01/T23/Q03` を、それぞれ3件と5件に置き換える。完全な先頭フレームを CRC 不一致、CRC 一致かつ seq 不一致、CRC と seq の一致に分ける。第2フレームが収まる親では、先頭が受理される領域だけを第2フレームの同じ三条件で分ける。先頭拒否時の第2フレームは、親の固定ヘッダーと宣言長の下で残りの byte が任意である。

各子は本番 `replay` を呼び、期待停止理由、prefix、受理数および payload の全 byte を検査する。prefix 上限、CleanEnd と全 byte 検証の同値、0起点 seq 連番、verified prefix の再 replay も検査する。入力生成にはテスト側の独立 CRC を用いる。分割の根拠と実走状態は [slice19 evidence](../../evidence/sv659/slice19-report.md) に記録する。全域の判定は Required / NotRun であり、全域 Sync Commit は未更新である。

## synvelis#659 slice 20 K-GJ-01 outcome 分割の一般化

slice 19 の outcome 分割を、固定長 parent へ再利用できる共有 helper と harness 生成 macro に移す。`T = 0..=15` の parent は先頭フレームの三結果に、`T = 20..=24` かつ第2フレームが収まる parent は先頭の二つの拒否と、先頭受理後の第2フレームの三結果に分ける。新しい代表は `trailing::p20::t04` と `trailing::p00::t21::q00` で、既存の `P24/T00` と `P01/T23/Q03` も同じ実装を使う。

各子は本番 `replay` を呼び、停止理由、prefix、受理数、payload の全 byte、0起点 seq、CleanEnd の同値、verified prefix の再 replay を検査する。CRC 不一致は独立 CRC との非零 xor 差分で構成し、seq 不一致と受理の領域は排他的である。`T = 16..=19`、第2ヘッダー拒否、第2フレーム不足は終端分類の条件が異なるため、この macro の対象外に残す。実走結果と coverage accounting は [slice20 evidence](../../evidence/sv659/slice20-report.md) に記録し、全域 Sync Commit は更新しない。

## synvelis#659 slice 21 K-GJ-01 header-only terminal 分割

`T = 16..=19` の固定長 parent を、先頭フレームの CRC 不一致、seq 不一致、受理と、受理後の第2ヘッダー terminal の bad magic、bad version、bad reserved、declared length、truncated payload-or-crc に分解する。代表 parent は `trailing::p00::t16` と `trailing::p04::t19` で、子は正規入口で `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=outcomes::p00_t16 KANI_JOBS=1 mise run test-formal-kani` または `outcomes::p04_t19` を指定して選択する。

`T <= 19` では payload 長0の第2フレームでも CRC field まで収まらない。したがって terminal には第2 CRC/seq がなく、cap 超過は `BadLength`、cap 内の宣言長は `TornTail` である。各子は本番 `replay` を呼び、停止理由、prefix、受理数、payload、0起点 seq、CleanEnd の同値、verified prefix の再 replay を検査する。分類条件は検査順に沿った排他的な決定木で、wire 検査順、production seam、oracle、unwinding assertion を変更しない。coverage accounting、実走 verdict、cost、mutation/revert は [slice21 evidence](../../evidence/sv659/slice21-report.md) に記録し、全域 Sync Commit は更新しない。

## synvelis#659 slice 22 K-GJ-01 header-only terminal の parent 一般化

slice 21 の terminal 分割を `trailing::p01::t17` と `trailing::p02::t18` へ coverage-preserving に適用する。共通の compile-time 形状は `16 <= T <= 19` かつ `P + T <= 24` であり、後者は `n = 20 + P + T <= 44` と同値である。子は正規入口で `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=outcomes::p01_t17 KANI_JOBS=1 mise run test-formal-kani` または `outcomes::p02_t18` を指定して選択する。

各 parent は、先頭フレームの CRC 不一致、seq 不一致、受理と、受理後の bad magic、bad version、bad reserved、cap 超過 declared length、cap 内 truncated payload-or-crc の7件へ分解する。`T <= 19` では第2 CRC/seq に到達しない。oracle、production seam、wire 検査順、payload の任意性、unwinding assertion は変更しない。coverage accounting、実走 verdict、cost、mutation/revert、未完走時の原因分類は [slice22 evidence](../../evidence/sv659/slice22-report.md) に記録し、全域 Sync Commit は更新しない。

## synvelis#659 slice 23 K-GJ-01 short-tail の parent 一般化

slice 20 の short-tail outcome 分割を `trailing::p00::t00`、`trailing::p05::t07`、`trailing::p09::t15` へ coverage-preserving に適用する。共通の形状は `T < 16` であり、`n = 20 + P + T` がそれぞれ20、32、44である。子は正規入口で `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=outcomes::p00_t00 KANI_JOBS=1 mise run test-formal-kani`、`outcomes::p05_t07`、`outcomes::p09_t15` を指定して選択する。

各 parent は、先頭フレームの CRC 不一致、seq 不一致、受理の3件へ分解する。`T < 16` では第2ヘッダーへ到達せず、受理後は `T=0` なら `CleanEnd`、`T>0` なら `TornTail` である。oracle、production seam、wire 検査順、payload と残り byte の任意性、unwinding assertion は変更しない。coverage accounting、実走 verdict、cost、mutation/revert、未完走時の原因分類は [slice23 evidence](../../evidence/sv659/slice23-report.md) に記録し、全域 Sync Commit は更新しない。

## synvelis#659 slice 24 K-GJ-01 short-tail の追加 parent 一般化

slice 20 の short-tail outcome 分割を `trailing::p01::t00`、`trailing::p06::t08`、`trailing::p10::t14` へ coverage-preserving に適用する。共通の形状は `T < 16` であり、`n = 20 + P + T` がそれぞれ21、34、44である。子は正規入口で `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=outcomes::p01_t00 KANI_JOBS=1 mise run test-formal-kani`、`outcomes::p06_t08`、`outcomes::p10_t14` を指定して選択する。

各 parent は、先頭フレームの CRC 不一致、seq 不一致、受理の3件へ分解する。`T < 16` では第2ヘッダーへ到達せず、受理後は `T=0` なら `CleanEnd`、`T>0` なら `TornTail` である。oracle、production seam、wire 検査順、payload と残り byte の任意性、unwinding assertion は変更しない。coverage accounting、実走 verdict、cost、mutation/revert、未完走時の原因分類は [slice24 evidence](../../evidence/sv659/slice24-report.md) に記録し、全域 Sync Commit は更新しない。

## synvelis#659 slice 25 K-GJ-01 short-tail の追加 parent 一般化

slice 20 の short-tail outcome 分割を `trailing::p02::t00`、`trailing::p07::t08`、`trailing::p08::t15` へ coverage-preserving に適用する。共通の形状は `T < 16` であり、`n = 20 + P + T` がそれぞれ22、35、43である。子は正規入口で `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=outcomes::p02_t00 KANI_JOBS=1 mise run test-formal-kani`、`outcomes::p07_t08`、`outcomes::p08_t15` を指定して選択する。

各 parent は、先頭フレームの CRC 不一致、seq 不一致、受理の3件へ分解する。`T < 16` では第2ヘッダーへ到達せず、受理後は `T=0` なら `CleanEnd`、`T>0` なら `TornTail` である。oracle、production seam、wire 検査順、payload と残り byte の任意性、unwinding assertion は変更しない。coverage accounting、実走 verdict、cost、mutation/revert、未完走時の原因分類は [slice25 evidence](../../evidence/sv659/slice25-report.md) に記録し、全域 Sync Commit は更新しない。

## synvelis#659 slice 26 K-GJ-01 class oracle timeout decomposition

補助 class oracle のうち `replay_class_payload00_bounded`、`replay_class_payload24_bounded`、`replay_class_two_minimum_frames_bounded` の monolithic parent を outcome shard へ置き換える。子は正規入口で `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=replay_class_payload00_outcomes KANI_JOBS=1 mise run test-formal-kani`、`replay_class_payload24_outcomes`、`replay_class_two_minimum_frames_outcomes` を指定して選択する。`replay_class_` は malformed/cap/torn の既存 oracle とこれらの子をまとめて選択するが、削除した親行を集計へ戻さない。

payload00/payload24 の3件は、格納 checksum `S`、独立 CRC `C`、wire seq `s` について `S != C`、`S = C ∧ s != 0`、`S = C ∧ s = 0` に分解する。最小 frame 2件は seq を親と同じく 0,1 に固定したまま、第1 CRC 不一致、第1 CRC 一致かつ第2 CRC 不一致、両方一致の3件に分解する。CRC 不一致は非零差分による再パラメータ化で構成し、oracle、production seam、wire 検査順、unwinding assertion は変更しない。coverage accounting、実走 verdict、cost driver、mutation/revert、未完走時の原因分類は [slice26 evidence](../../evidence/sv659/slice26-report.md) に記録し、全域 Sync Commit は更新しない。

## synvelis#659 slice 27 K-GJ-01 short-tail の追加 parent 一般化

slice 20 の short-tail outcome 分割を `trailing::p03::t00`、`trailing::p08::t08`、`trailing::p07::t15` へ coverage-preserving に適用する。共通の形状は `T < 16` であり、`n = 20 + P + T` がそれぞれ23、36、42である。子は正規入口で `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=outcomes::p03_t00 KANI_JOBS=1 mise run test-formal-kani`、`outcomes::p08_t08`、`outcomes::p07_t15` を指定して選択する。

各 parent は、先頭フレームの CRC 不一致、seq 不一致、受理の3件へ分解する。`T < 16` では第2ヘッダーへ到達せず、受理後は `T=0` なら `CleanEnd`、`T>0` なら `TornTail` である。oracle、production seam、wire 検査順、payload と残り byte の任意性、unwinding assertion は変更しない。coverage accounting、実走 verdict、cost、mutation/revert、未完走時の原因分類は [slice27 evidence](../../evidence/sv659/slice27-report.md) に記録し、全域 Sync Commit は更新しない。

## synvelis#659 slice 28 K-GJ-01 short-tail の追加 parent 一般化

slice 20 の short-tail outcome 分割を `trailing::p04::t00`、`trailing::p09::t08`、`trailing::p06::t15` へ coverage-preserving に適用する。共通の形状は `T < 16` であり、`n = 20 + P + T` がそれぞれ24、37、41である。子は正規入口で `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=outcomes::p04_t00 KANI_JOBS=1 mise run test-formal-kani`、`outcomes::p09_t08`、`outcomes::p06_t15` を指定して選択する。

各 parent は、先頭フレームの CRC 不一致、seq 不一致、受理の3件へ分解する。`T < 16` では第2ヘッダーへ到達せず、受理後は `T=0` なら `CleanEnd`、`T>0` なら `TornTail` である。oracle、production seam、wire 検査順、payload と残り byte の任意性、unwinding assertion は変更しない。coverage accounting、実走 verdict、cost、mutation/revert、未完走時の原因分類は [slice28 evidence](../../evidence/sv659/slice28-report.md) に記録し、全域 Sync Commit は更新しない。

## synvelis#659 slice 29 K-GJ-01 short-tail の追加 parent 一般化

slice 20 の short-tail outcome 分割を `trailing::p05::t00`、`trailing::p10::t08`、`trailing::p05::t15` へ coverage-preserving に適用する。共通の形状は `T < 16` であり、`n = 20 + P + T` がそれぞれ25、38、40である。子は正規入口で `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=outcomes::p05_t00 KANI_JOBS=1 mise run test-formal-kani`、`outcomes::p10_t08`、`outcomes::p05_t15` を指定して選択する。

各 parent は、先頭フレームの CRC 不一致、seq 不一致、受理の3件へ分解する。`T < 16` では第2ヘッダーへ到達せず、受理後は `T=0` なら `CleanEnd`、`T>0` なら `TornTail` である。oracle、production seam、wire 検査順、payload と残り byte の任意性、unwinding assertion は変更しない。coverage accounting、実走 verdict、cost、mutation/revert、未完走時の原因分類は [slice29 evidence](../../evidence/sv659/slice29-report.md) に記録し、全域 Sync Commit は更新しない。

## synvelis#659 slice 30 K-GJ-01 short-tail の追加 parent 一般化

slice 20 の short-tail outcome 分割を `trailing::p06::t00`、`trailing::p11::t08`、`trailing::p04::t15` へ coverage-preserving に適用する。共通の形状は `T < 16` であり、`n = 20 + P + T` がそれぞれ26、39、39である。子は正規入口で `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p06_t00 KANI_JOBS=1 mise run test-formal-kani`、`trailing::outcomes::p11_t08`、`trailing::outcomes::p04_t15` を指定して選択する。

各 parent は、先頭フレームの CRC 不一致、seq 不一致、受理の3件へ分解する。`T < 16` では第2ヘッダーへ到達せず、受理後は `T=0` なら `CleanEnd`、`T>0` なら `TornTail` である。oracle、production seam、wire 検査順、payload と残り byte の任意性、unwinding assertion は変更しない。coverage accounting、実走 verdict、cost、mutation/revert、未完走時の原因分類は [slice30 evidence](../../evidence/sv659/slice30-report.md) に記録し、全域 Sync Commit は更新しない。

## synvelis#659 slice 31 K-GJ-01 short-tail の追加 parent 一般化

slice 20 の short-tail outcome 分割を `trailing::p07::t00`、`trailing::p12::t08`、`trailing::p03::t15` へ coverage-preserving に適用する。共通の形状は `T < 16` であり、`n = 20 + P + T` がそれぞれ27、40、38である。子は正規入口で `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p07_t00 KANI_JOBS=1 mise run test-formal-kani`、`trailing::outcomes::p12_t08`、`trailing::outcomes::p03_t15` を指定して選択する。

各 parent は、先頭フレームの CRC 不一致、seq 不一致、受理の3件へ分解する。`T < 16` では第2ヘッダーへ到達せず、受理後は `T=0` なら `CleanEnd`、`T>0` なら `TornTail` である。oracle、production seam、wire 検査順、payload と残り byte の任意性、unwinding assertion は変更しない。coverage accounting、実走 verdict、cost、mutation/revert、未完走時の原因分類は [slice31 evidence](../../evidence/sv659/slice31-report.md) に記録し、全域 Sync Commit は更新しない。

## synvelis#659 slice 32 K-GJ-01 short-tail の追加 parent 一般化

slice 20 の short-tail outcome 分割を `trailing::p08::t00`、`trailing::p13::t08`、`trailing::p02::t15` へ coverage-preserving に適用する。共通の形状は `T < 16` であり、`n = 20 + P + T` がそれぞれ28、41、37である。子は正規入口で `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p08_t00 KANI_JOBS=1 mise run test-formal-kani`、`trailing::outcomes::p13_t08`、`trailing::outcomes::p02_t15` を指定して選択する。

各 parent は、先頭フレームの CRC 不一致、seq 不一致、受理の3件へ分解する。`T < 16` では第2ヘッダーへ到達せず、受理後は `T=0` なら `CleanEnd`、`T>0` なら `TornTail` である。oracle、production seam、wire 検査順、payload と残り byte の任意性、unwinding assertion は変更しない。coverage accounting、実走 verdict、cost、mutation/revert、未完走時の原因分類は [slice32 evidence](../../evidence/sv659/slice32-report.md) に記録し、全域 Sync Commit は更新しない。

## synvelis#659 slice 33 K-GJ-01 short-tail の追加 parent 一般化

slice 20 の short-tail outcome 分割を `trailing::p09::t00`、`trailing::p14::t08`、`trailing::p01::t15` へ coverage-preserving に適用する。共通の形状は `T < 16` であり、`n = 20 + P + T` がそれぞれ29、42、36である。子は正規入口で `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p09_t00 KANI_JOBS=1 mise run test-formal-kani`、`trailing::outcomes::p14_t08`、`trailing::outcomes::p01_t15` を指定して選択する。

各 parent は、先頭フレームの CRC 不一致、seq 不一致、受理の3件へ分解する。`T < 16` では第2ヘッダーへ到達せず、受理後は `T=0` なら `CleanEnd`、`T>0` なら `TornTail` である。oracle、production seam、wire 検査順、payload と残り byte の任意性、unwinding assertion は変更しない。merge accounting は493行・165 Pass / 328 Required・NotRun / 0 Failである。coverage accounting、実走 verdict、cost、mutation/revert、未完走時の原因分類は [slice33 evidence](../../evidence/sv659/slice33-report.md) に記録し、全域 Sync Commit は更新しない。

## synvelis#659 slice 34 K-GJ-01 short-tail の追加 parent 一般化

slice 20 の short-tail outcome 分割を `trailing::p10::t00`、`trailing::p15::t08`、`trailing::p00::t15` へ coverage-preserving に適用する。共通の形状は `T < 16` であり、`n = 20 + P + T` がそれぞれ30、43、35である。子は正規入口で `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p10_t00 KANI_JOBS=1 mise run test-formal-kani`、`trailing::outcomes::p15_t08`、`trailing::outcomes::p00_t15` を指定して選択する。

各 parent は、先頭フレームの CRC 不一致、seq 不一致、受理の3件へ分解する。`T < 16` では第2ヘッダーへ到達せず、受理後は `T=0` なら `CleanEnd`、`T>0` なら `TornTail` である。oracle、production seam、wire 検査順、payload と残り byte の任意性、unwinding assertion は変更しない。merge accounting は499行・174 Pass / 325 Required・NotRun / 0 Fail である。`trailing::p00::t15` の3 child がすべて Pass したため、T=15 系列（P00〜P09）はこの slice で完了する。ただし K-GJ-01 全域は未完了であり、全域 Sync Commit は更新しない。coverage accounting、実走 verdict、cost、mutation/revert、未完走時の原因分類は [slice34 evidence](../../evidence/sv659/slice34-report.md) に記録する。

## synvelis#659 slice 35 K-GJ-01 short-tail の追加 parent 一般化

slice 20 の short-tail outcome 分割を `trailing::p11::t00`、`trailing::p16::t08`、`trailing::p09::t14` へ coverage-preserving に適用する。共通の形状は `T < 16` であり、`n = 20 + P + T` がそれぞれ31、44、43である。子は正規入口で `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p11_t00 KANI_JOBS=1 mise run test-formal-kani`、`trailing::outcomes::p16_t08`、`trailing::outcomes::p09_t14` を指定して選択する。

各 parent は、先頭フレームの CRC 不一致、seq 不一致、受理の3件へ分解する。`T < 16` では第2ヘッダーへ到達せず、受理後は `T=0` なら `CleanEnd`、`T>0` なら `TornTail` である。oracle、production seam、wire 検査順、payload と残り byte の任意性、unwinding assertion は変更しない。全件 Pass 時の merge accounting は505行・183 Pass / 322 Required・NotRun / 0 Fail である。T=15 系列（P00〜P09）は slice34 で完結済みだが、T=8 と T=14 は残余 parent があるため完了宣言しない。K-GJ-01 全域は未完了であり、全域 Sync Commit は更新しない。coverage accounting、実走 verdict、cost、mutation/revert、未完走時の原因分類は [slice35 evidence](../../evidence/sv659/slice35-report.md) に記録する。

## synvelis#659 slice 36 K-GJ-01 short-tail の追加 parent 一般化

slice 20 の short-tail outcome 分割を `trailing::p12::t00`、`trailing::p05::t08`、`trailing::p08::t14` へ coverage-preserving に適用する。共通の形状は `T < 16` であり、`n = 20 + P + T` がそれぞれ32、33、42である。子は正規入口で `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p12_t00 KANI_JOBS=1 mise run test-formal-kani`、`trailing::outcomes::p05_t08`、`trailing::outcomes::p08_t14` を指定して選択する。

各 parent は、先頭フレームの CRC 不一致、seq 不一致、受理の3件へ分解する。`T < 16` では第2ヘッダーへ到達せず、受理後は `T=0` なら `CleanEnd`、`T>0` なら `TornTail` である。oracle、production seam、wire 検査順、payload と残り byte の任意性、unwinding assertion は変更しない。全件 Pass 時の merge accounting は511行・192 Pass / 319 Required・NotRun / 0 Fail である。実走では `trailing::outcomes::p12_t00::first_accepted` が external CBMC timeout により NotRun、残り8 child が Pass だったため、merge accounting は511行・191 Pass / 320 Required・NotRun / 0 Fail である。timeout は反例や製品欠陥ではなく、当該 requirement は Required / NotRun のまま残す。T=15 系列（P00〜P09）は slice34 で完結済みだが、T=0、T=8、T=14 は残余 parent があるため完了宣言しない。K-GJ-01 全域は未完了であり、全域 Sync Commit は更新しない。coverage accounting、実走 verdict、cost、mutation/revert、未完走時の原因分類は [slice36 evidence](../../evidence/sv659/slice36-report.md) に記録する。

## synvelis#659 slice 37 K-GJ-01 accepted-outcome solver-cost boundary

slice37 は `trailing::outcomes::p12_t00::first_accepted` だけを対象に、slice36 で external CBMC timeout だった accepted requirement を coverage を落とさず 300 秒以内の canonical selective Kani Pass へ移す。parent 分解、入力領域、payload/残り byte の任意性、wire 検査順、production seam、oracle、unwinding assertion は変更しない。対象 oracle は `StopReason::CleanEnd`、prefix_len=32、record count=1、seq0、payload equality、verified-prefix replay、record bounds を保持する。

solo rerun は default CaDiCaL で Verification Time 141.20044 秒の Pass だったため、slice36 timeout はこの環境で再現しなかった。一方、Pass control `trailing::outcomes::p11_t00::first_accepted` は 251.43196 秒で、入力長だけでは cost 順序を説明できなかった。direct cargo/kani `--solver kissat` auxiliary probe は 79.10472 秒と 86.829025 秒で2回 Pass したが、runner には solver 入口がないため canonical verdict にはしない。probe は proof weakening ではなく再現したため、対象 child 限定で `#[kani::solver(kissat)]` を採用する。採用後の canonical selective Kani は Verification Time 255.68484 秒・0/689 failed checks で Pass した。最初の canonical lane は 300 秒 budget 内だが境界近傍であり、auxiliary probe ほどの短縮は再現しなかった。ただし最終 regression では 73.90389 秒で再 Pass し、probe と同程度の cost も canonical lane で確認した。solver-specific cost への依存と run 間変動による再発リスクを残件として管理する。

coverage accounting は既存 `first_accepted` 1 child が Pass 側へ移るため、511行・192 Pass / 319 Required・NotRun / 0 Fail を期待する。finer split は行わず、parent/child/diagnostic run、solver probe、staged variant は二重計上しない。actual verdict の正本は [slice37 evidence](../../evidence/sv659/slice37-report.md) と `slice37-coverage-audit.json` に記録する。K-GJ-01 全域は未完了であり、全域 Sync Commit は更新しない。

## synvelis#659 slice 38 K-GJ-01 short-tail の追加 parent 一般化

slice 20 の short-tail outcome 分割を `trailing::p13::t00`、`trailing::p04::t08`、`trailing::p07::t14` へ coverage-preserving に適用する。共通の形状は `T < 16` であり、`n = 20 + P + T` がそれぞれ33、32、41である。子は正規入口で `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p13_t00 KANI_JOBS=1 mise run test-formal-kani`、`trailing::outcomes::p04_t08`、`trailing::outcomes::p07_t14` を指定して選択する。exact harness は各 parent の `first_bad_checksum`、`first_sequence_gap`、`first_accepted` である。

各 parent は、先頭フレームの CRC 不一致、seq 不一致、受理の3件へ分解する。`T < 16` では第2ヘッダーへ到達せず、受理後は `T=0` なら `CleanEnd`、`T>0` なら `TornTail` である。oracle、production seam、wire 検査順、payload と残り byte の任意性、unwinding assertion は変更しない。solver attribute は追加せず、default CaDiCaL を canonical とする。corrected baseline は511行・192 Pass / 319 Required・NotRun / 0 Fail で、slice37 audit の short-tail 235・T00=9 は合計と整合しない historical artifact なので引き継がない。slice38 baseline は short_tail 236・T00=10 とする。実走 verdict は 9 Pass / 0 Fail / 0 NotRun-or-Missing で、merge accounting は517行・201 Pass / 316 Required・NotRun / 0 Fail である。T=15 系列（P00〜P09）は slice34 で完結済みだが、T=0、T=8、T=14 は残余 parent があるため完了宣言しない。K-GJ-01 全域は未完了であり、全域 Sync Commit は更新しない。coverage accounting、実走 verdict、cost、mutation/revert、未完走時の原因分類は [slice38 evidence](../../evidence/sv659/slice38-report.md) に記録する。

## synvelis#659 slice 39 K-GJ-01 short-tail の追加 parent 一般化

slice 20 の short-tail outcome 分割を `trailing::p14::t00`、`trailing::p03::t08`、`trailing::p06::t14` へ coverage-preserving に適用する。共通の形状は `T < 16` であり、`n = 20 + P + T` がそれぞれ34、31、40である。子は正規入口で `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p14_t00 KANI_JOBS=1 mise run test-formal-kani`、`trailing::outcomes::p03_t08`、`trailing::outcomes::p06_t14` を指定して選択する。exact harness は各 parent の `first_bad_checksum`、`first_sequence_gap`、`first_accepted` である。

各 parent は、先頭フレームの CRC 不一致、seq 不一致、受理の3件へ分解する。`T < 16` では第2ヘッダーへ到達せず、受理後は `T=0` なら `CleanEnd`、`T>0` なら `TornTail` である。oracle、production seam、wire 検査順、payload と残り byte の任意性、unwinding assertion は変更しない。solver attribute は追加せず、default CaDiCaL を canonical とする。baseline は slice38 merged coverage の517行・201 Pass / 316 Required・NotRun / 0 Fail を直接使い、slice37 の historical artifact correction は引き継がない。実走 verdict は 9 Pass / 0 Fail / 0 NotRun-or-Missing で、merge accounting は523行・210 Pass / 313 Required・NotRun / 0 Fail である。T=15 系列（P00〜P09）は slice34 で完結済みだが、T=0、T=8、T=14 は残余 parent があるため完了宣言しない。K-GJ-01 全域は未完了であり、全域 Sync Commit は更新しない。coverage accounting、lane ledger、実走 verdict、cost、mutation/revert、未完走時の原因分類は [slice39 evidence](../../evidence/sv659/slice39-report.md) に記録する。

## synvelis#659 slice 40 Recovery/ordering explicit-state model

slice 40 は design §8 の Recovery/ordering necessity に対し、TLA+/TLC の代わりとなる有限 explicit-state model を導入する。対象は recording checkpoint/recovery ordering と recording commit idempotency ordering で、K-GJ-01 の残余 parent、Authorization の Deferred BE、runner full cause classifier、peak memory 計測基盤、全件 cost comparison は対象外である。

正規再実行は `mise run test-formal-recovery-model`、machine-readable evidence 付きは `mise run test-formal-recovery-model -- --out evidence/sv659/slice40-recovery-ordering-model.json` とする。lane は canonical model 2 件と negative control 6 件を含む。canonical model が両方 `pass` で、media sync 前 checkpoint、resume seq 衝突、scan が durable prefix を落とす操作、違法 session finalize、registry 無視 retry、registry entry を伴わない commit 適用がすべて `killed` のときだけ Pass とする。direct `node` 実行は補助証拠にとどめる。

モデルは media 2 chunk・commit 2 attempt・run あたり高々 1 crash の有限状態空間を探索する。recording model では terminal finalized state 到達後の crash を探索しない。finalized ref は atomic publication であり、crash はその ref を残すか失うかだけで、verified frontier を越える内容へ変更しないため、この bounded safety model では反例を増やさないと仮定する。media/journal record と chunk は原子単位であり、byte-level CRC、torn record、payload cap、sequence gap の decode は既存 codec Property Test/Kani proof に委ねる。`publish_atomic` は atomic rename までを 1 action とし、directory sync 前の公開物は crash 後に残る場合と消える場合の両方を探索する。stream file の directory entry は安定していると仮定し、checkpoint の dir sync は製品実装どおり frontier 条件ではなく evidence として扱う。commit 成功は live project mutation と directory-sync 済み marker publication を意味し、project save 完了を意味しない。未 save mutation と `applied_commits` entry は同じ project mutation に含まれるため crash で一体として消え、再適用は同じ lineage での二重適用ではない。

この Pass を製品全体・実ファイルシステム全域・複数 stream・並行 writer・gateway commit journal・Authorization budget/revoke 並行性・liveness へ転用しない。sampled RSS は checker process の観測値であり OS-level peak ではない。全域 Sync Commit は更新しない。

## synvelis#659 slice 41 Authorization public explicit-state oracle

slice 41 は GP-P08/GP-P10 の公開合成を deterministic finite explicit-state oracle で接続する。正規実行は次である。

```powershell
mise run test synvelis-gateway scoped_effects_public_explicit_state_oracle
mise run test-formal
$env:KANI_PACKAGE='synvelis-gateway'; $env:KANI_HARNESS='policy::proofs::scoped_effects_denial_bounded'; $env:KANI_JOBS='1'; mise run test-formal-kani
```

`scoped_effects_public_explicit_state_oracle` は immutable snapshot 上の 1 回の完全な `GrantPolicy::evaluate_effects` を atomic action とし、Exact scope mask 2 resource、target resource 4 値、read/write/delete 各 position 5 値、unsupported、disclosure/transfer presence × allowance の 64,000 row を handwritten truth table と照合する。`scoped_effects_denial` を oracle から呼ばず、RequestApply の非消費も確認する。selective Kani は既存の局所 ordering proof regression であり、public oracle そのものの solver proof ではない。

この Pass を Dynamic/Snapshot、複数 resource cardinality/dedup、create/placement、effect 導出、real prepared effects、serde internals、budget/revoke 並行性、liveness、製品全体の authorization 保証へ転用しない。詳細な atomic action と残り Deferred property の有限境界は [slice 41 boundary](../../evidence/sv659/slice41-authorization-explicit-state-boundary.md) を参照する。

## synvelis#659 slice 42 GP-P11 repeat/dedup public explicit-state oracle

slice 42 は GP-P11（`coverage_stable_under_repeat_and_dedup`）の公開合成を deterministic finite explicit-state oracle で接続する。正規実行は次である。

```powershell
mise run test synvelis-gateway coverage_repeat_dedup_public_explicit_state_oracle
mise run test-formal
$env:KANI_PACKAGE='synvelis-gateway'; $env:KANI_HARNESS='policy::proofs::scoped_effects_denial_bounded'; $env:KANI_JOBS='1'; mise run test-formal-kani
$env:KANI_PACKAGE='synvelis-gateway'; $env:KANI_HARNESS='policy::proofs::stage_consumption_request_bounded'; $env:KANI_JOBS='1'; mise run test-formal-kani
```

`coverage_repeat_dedup_public_explicit_state_oracle` は immutable snapshot 上の 1 回の完全な `GrantPolicy::evaluate_effects` を atomic action とし、scope 11 行（Exact mask 8 + Dynamic `max_members` ∈ {None, 1, 2}）× target 17 行（`ResourceSet` id 列 16 + None-target runtime control 1）× effect 96 行（read 6 × write 4 × delete 4）の 17,952 row、各 row で dedup 済み・重複 1 回目・重複 2 回目の 3 evaluation × 8 stage、合計 430,848 evaluations を handwritten expectation と照合する。fixture capability に `ResourceSet` target が無いため、公開 `schemas_mut`/`register_capability` seam で test-only capability `synvelis.test.bulk-note` を登録し、real `parse_wire` + `bind` で重複を保持した `OperationTarget::ResourceSet.resources` を作る。oracle は production の coverage helper を呼ばず、repeat stability・dedup invariance（target 側・effects 側）・decision の handwritten 一致・Commit stage の正確な 1 unit 消費を確認する。Dynamic counter は 1 evaluation 内で target と effects に共有されるため、合算 cap 超過 row が counter 合成を証明する。

この Pass を Dynamic `max_members` 以外の次元、Snapshot、related graph traversal、creates/placement、effect 導出、real prepared effects、serde internals、budget/revoke 並行性、liveness、製品全体の authorization 保証へ転用しない。詳細な atomic action と除外領域は [slice 42 boundary](../../evidence/sv659/slice42-coverage-dedup-explicit-state-boundary.md) を参照する。

## synvelis#659 slice 43 GW-P02/GW-P03/GW-P08 serde parse public explicit-state oracle

slice 43 は GW-P02（`parse_never_panics_and_errors_are_closed`）、GW-P03（`accepted_values_satisfy_allowlist_model`）、GW-P08（`unknown_nested_keys_are_malformed`）の serde parse residual を deterministic finite explicit-state oracle で接続する。正規実行は次である。

```powershell
mise run test synvelis-gateway wire_parse_public_explicit_state_oracle
mise run test-formal
$env:KANI_PACKAGE='synvelis-gateway'; $env:KANI_HARNESS='wire::proofs::top_level_authorization_scan_bounded'; $env:KANI_JOBS='1'; mise run test-formal-kani
```

`wire_parse_public_explicit_state_oracle` は immutable な `serde_json::Value` 1 個に対する 1 回の完全な `WireRequest::parse` を atomic action とし、GW-P03 は受理行に test-local 独立 `model_allows` を 1 回照合する。有限状態は非 object トップレベル 12 row、forbidden-key 2^18 subset × 2 base（適合 request と required `project` 欠落の serde 不通過 base、scan 分類の serde 先行性を全行で証明）= 524,288 row、構造射影 97 row（required 除去・leaf 型・optional presence・consistency 5 kind・target 3 shape・serde#2123 wrong-position key・未知キー注入 13 site・最小 forbidden object 6）の合計 524,397 row である。handwritten expectation は `Ok`/`Malformed`/`Authority(field)`/`ImplicitTarget(field)` の閉じた 4 分類で、`Err` が契約 3 variant 以外なら即座に失敗する。未知キー注入は `top-level`/`capability`/`capability.version`/`schema`/`schema.version`/`target`×3 shape/`consistency`×5 kind の 13 site を全て `MalformedRequest` と確認する。

oracle は `model_allows` の `target` null 取り扱いの潜在的精度不足を初回実行で検出し、serde の `Option` absent 意味論に合わせて test-local model のみを修正した（production 変更なし）。これは Able-to-Fail が mutation 以外でも機能した実例である。`capability`/`schema`/両 version は serde `deny_unknown_fields` が通常 struct に効くため scan なしでも Malformed になるが、`target`/`consistency` は internally tagged enum で serde#2123 により明示 scan が唯一の強制点であり、wrong-position key 行がその穴を直接検査する。

この Pass を raw JSON bytes、duplicate keys、深い/巨大 JSON、serde/Value internals、allocation failure、args semantics（presence 以外）、serde 変換の双方向等価、受理 model の逆向き含意、budget/revoke 並行性、liveness、製品全体の parse/authorization 保証へ転用しない。詳細な atomic action と除外領域は [slice 43 boundary](../../evidence/sv659/slice43-wire-parse-explicit-state-boundary.md) を参照する。

## synvelis#659 slice 44 GW-P07 forbidden-key position public explicit-state oracle

slice 44 は GW-P07（`forbidden_keys_nested_under_args_not_rejected`）の残存領域「任意深さ」と top-level 限定分類契約の補完境界を deterministic finite explicit-state oracle で接続する。正規実行は次である。

```powershell
mise run test synvelis-gateway wire_forbidden_position_explicit_state_oracle
mise run test-formal
$env:KANI_PACKAGE='synvelis-gateway'; $env:KANI_HARNESS='wire::proofs::top_level_authorization_scan_bounded'; $env:KANI_JOBS='1'; mise run test-formal-kani
```

`wire_forbidden_position_explicit_state_oracle` は slice 43 と同じく immutable な `serde_json::Value` 1 個に対する 1 回の完全な `WireRequest::parse` を atomic action とし、GW-P03 は受理行に test-local 独立 `model_allows` を 1 回照合する。有限状態は契約キー全 18 件（authority 13 + implicit target 5 の test-local literal）の位置分割で、`args` subtree 5 代表位置 × 18 = 90 row（全て受理・payload 6 種回転）、製品管理 owned nested object 12 site × 18 = 216 row（全て `MalformedRequest`・authority/implicit 分類漏洩を variant mismatch で即検出）、文字列値 leaf 11 代表位置 × 18 = 198 row（契約はキー位置のみを対象として受理）、優先順位・合成 14 row（top-level 分類の優先・nested deny の独立発火・未知 tag・args 不透明性・非文字列 leaf・複数深さ同時 args）の合計 518 row である。`position_sites` BTreeSet で 34 site の完全一致到達を要求する。

この Pass を任意深さ・任意形状の args、`Gateway::bind` の args schema 解釈、raw JSON bytes、duplicate keys、深い/巨大 JSON、serde/Value internals、allocation failure、受理 model の逆向き含意、budget/revoke 並行性、liveness、製品全体の parse/authorization 保証へ転用しない。詳細な atomic action と除外領域は [slice 44 boundary](../../evidence/sv659/slice44-forbidden-position-explicit-state-boundary.md) を参照する。

## synvelis#659 slice 45 args schema semantics public explicit-state oracle

slice 45 は slice 44 GW-P07 row が名指した残存「`Gateway::bind` での args schema semantics」を、`ValueSchema::validate` と `Gateway::parse_wire` + `Gateway::bind` の 2 つの public seam の deterministic finite explicit-state oracle で接続する。正規実行は次である。

```powershell
mise run test synvelis-gateway bind_args
mise run test-formal
$env:KANI_PACKAGE='synvelis-gateway'; $env:KANI_HARNESS='bind_args::proofs::schema_ref_compatibility_bounded'; $env:KANI_JOBS='1'; mise run test-formal-kani
$env:KANI_PACKAGE='synvelis-gateway'; $env:KANI_HARNESS='bind_args::proofs::consistency_domain_legality_bounded'; $env:KANI_JOBS='1'; mise run test-formal-kani
```

`args_schema_validate_explicit_state_oracle` は immutable な `ValueSchema` と `serde_json::Value` 1 個に対する 1 回の `ValueSchema::validate` を atomic action とし、全 10 variant の代表 bounds と bounded composition（object/array/optional/time-range 合成と first-error ordering）で 221 row を構成する。各行は `Result<(), GatewayError>` を `SchemaViolation` の `path`/`reason` 文字列と typed error の閉じた集合まで完全一致で照合し、全 variant の受理側・拒否側到達を BTreeSet で要求する。`bind_args_schema_explicit_state_oracle` は immutable な wire `Value` 1 個に対する 1 回の `Gateway::parse_wire` + `Gateway::bind` を atomic action とし、schema selection 12・fixture Ok 5・pipeline ordering 21・args presence/shape 11・fixture semantics 37・test-local variant matrix 40・disabled 1・dedicated Ok fields 3 の合計 130 row で構成する。row 数は両 oracle とも `assert_eq!` で pin する。

matrix の `Array::max_len` 除去・`Object` の `deny_unknown` 無効化・`Gateway::bind` の args validate skip の 3 mutant を実行していずれも oracle が検出し、byte exact revert 後に再 Pass する。選択 Kani として bind pipeline の局所 pure decision 2 件（`SchemaRef::is_compatible_with` の bounded symbolic domain、`Consistency::allowed_in` の 5×5 全行列）を `bind_args::proofs` に追加する。

この Pass を任意深さ・任意形状の args、args の業務意味、`invoke`/authorization/executor、budget/revoke 並行性、liveness、serde internals、製品全体の parse/bind/authorization 保証へ転用しない。詳細な atomic action と除外領域は [slice 45 boundary](../../evidence/sv659/slice45-args-schema-explicit-state-boundary.md) を参照する。

## synvelis#659 slice 46 args depth bounded projection public explicit-state oracle

slice 46 は slice 44/45 が名指した残存「任意深さの args」を、`WireRequest::parse`・`ValueSchema::validate`・`Gateway::parse_wire` + `Gateway::bind` の公開 seam にわたる深い有限射影の deterministic explicit-state oracle で接続する。正規実行は次である。

```powershell
mise run test synvelis-gateway args_depth
mise run test-formal
$env:KANI_PACKAGE='synvelis-gateway'; $env:KANI_HARNESS='bind_args::proofs'; $env:KANI_JOBS='1'; mise run test-formal-kani
$env:KANI_PACKAGE='synvelis-gateway'; $env:KANI_HARNESS='wire::proofs'; $env:KANI_JOBS='1'; mise run test-formal-kani
```

`wire_args_depth_explicit_state_oracle` は immutable な `serde_json::Value` 1 個に対する 1 回の完全な `WireRequest::parse` を atomic action とし、18 契約 key を `args` 以下の深部 7 site（object chain 4/6/8 edge・object↔array 混在・array root・wide+deep）に置いた 126 row（全受理・payload 6 種回転）・契約 key 文字列の深い値位置 18 row・優先順位/合成 4 row の合計 148 row で構成する。`args_depth_explicit_state_oracle` は section A が immutable な `ValueSchema` + `serde_json::Value` 1 個に対する 1 回の `ValueSchema::validate`（深い合成 schema `args.env.items[i].opt.deep[j].{flag,leaf}` と純粋 object 6 edge chain で受理 8・deep schema 違反 26・first-error ordering 6・pure chain 違反 5 の 45 row）、section B が immutable な wire `Value` 1 個に対する 1 回の `Gateway::parse_wire` + `Gateway::bind`（受理 3・args 段違反 8 の 11 row）を atomic action とし、各行は `Result<(), GatewayError>`/`ErrorEnvelope.code` を handwritten expectation と完全一致で照合する。row 数は全 oracle で `assert_eq!` pin、wire 側は `position_sites` BTreeSet で 11 site の完全一致到達を要求する。

matrix の `Array` 要素 path index 除去・`Optional` の null 委譲・`Object` field 反復逆転の 3 mutant を `schema.rs` に実行していずれも depth oracle が検出し、byte exact revert 後に再 Pass する。wire 側の mutation 補完は slice 44 `M-SV44-GW-ARGS-RECURSIVE-SCAN` が同一 code path を深さ非依存で既に証明するため本 slice では schema 側に限定する。選択 Kani regression として `bind_args::proofs`（2 harness）と `wire::proofs`（1 harness）を非変異 head で実行する。

この Pass を無制限の深さ・形状の args（wire 側は深さ ≤8 edge・schema 側は 7 segment/6 edge の有限射影のみ）、args の業務意味、`invoke`/authorization/executor、budget/revoke 並行性、liveness、serde internals、製品全体の parse/bind/authorization 保証へ転用しない。詳細な atomic action と除外領域は [slice 46 boundary](../../evidence/sv659/slice46-args-depth-explicit-state-boundary.md) を参照する。

## synvelis#659 slice 47 K-GJ-01 short-tail の追加 parent 一般化

slice 20 の short-tail outcome 分割を `trailing::p15::t00`、`trailing::p02::t08`、`trailing::p05::t14` へ coverage-preserving に適用する。共通の形状は `T < 16` であり、`n = 20 + P + T` がそれぞれ35、30、39である。子は正規入口で `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p15_t00 KANI_JOBS=1 mise run test-formal-kani`、`trailing::outcomes::p02_t08`、`trailing::outcomes::p05_t14` を指定して選択する。exact harness は各 parent の `first_bad_checksum`、`first_sequence_gap`、`first_accepted` である。

各 parent は、先頭フレームの CRC 不一致、seq 不一致、受理の3件へ分解する。`T < 16` では第2ヘッダーへ到達せず、受理後は `T=0` なら `CleanEnd`、`T>0` なら `TornTail` である。oracle、production seam、wire 検査順、payload と残り byte の任意性、unwinding assertion は変更しない。solver attribute は追加せず、default CaDiCaL を canonical とする。baseline は slice39 merged coverage の523行・210 Pass / 313 Required・NotRun / 0 Fail を直接使う。slice40〜46 は authorization/recovery 系で trailing replay matrix を変更していない。実走 verdict は 9 Pass / 0 Fail / 0 NotRun-or-Missing で、merge accounting は529行・219 Pass / 310 Required・NotRun / 0 Fail である。T=15 系列（P00〜P09）は slice34 で完結済みだが、T=0、T=8、T=14 は残余 parent があるため完了宣言しない。K-GJ-01 全域は未完了であり、全域 Sync Commit は更新しない。coverage accounting、lane ledger、実走 verdict、cost、mutation/revert、未完走時の原因分類は [slice47 evidence](../../evidence/sv659/slice47-report.md) に記録する。

## synvelis#659 slice 48 K-GJ-01 short-tail T=8 系列完結

slice 20 の short-tail outcome 分割を `trailing::p01::t08`、`trailing::p00::t08` へ coverage-preserving に適用する。共通の形状は `T < 16` であり、`n = 20 + P + T` がそれぞれ29、28である。子は正規入口で `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p01_t08 KANI_JOBS=1 mise run test-formal-kani`、`trailing::outcomes::p00_t08` を指定して選択する。exact harness は各 parent の `first_bad_checksum`、`first_sequence_gap`、`first_accepted` である。

各 parent は、先頭フレームの CRC 不一致、seq 不一致、受理の3件へ分解する。`T < 16` では第2ヘッダーへ到達せず、受理後は `T=0` なら `CleanEnd`、`T>0` なら `TornTail` である。oracle、production seam、wire 検査順、payload と残り byte の任意性、unwinding assertion は変更しない。solver attribute は追加せず、default CaDiCaL を canonical とする。baseline は slice47 merged coverage の529行・219 Pass / 310 Required・NotRun / 0 Fail を直接使う。実走 verdict は 6 Pass / 0 Fail / 0 NotRun-or-Missing で、merge accounting は533行・225 Pass / 308 Required・NotRun / 0 Fail である。T=8 系列（P00〜P16）は本 slice で完結だが、T=0、T=14 などには残余 parent があるため K-GJ-01 全域の完了宣言はしない。全域 Sync Commit は更新しない。coverage accounting、lane ledger、実走 verdict、cost、mutation/revert、未完走時の原因分類は [slice48 evidence](../../evidence/sv659/slice48-report.md) に記録する。
