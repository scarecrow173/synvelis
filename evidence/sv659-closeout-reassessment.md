# synvelis#659 closeout reassessment — 現行 evidence 照合と close 判定

Date: 2026-12-04。対象は Issue #659 の closeout 判定材料の作成であり、新たな形式的検証・Runtime Verification・Issue close ではない。評価対象 SHA は現行 `origin/main` = `4d0933e76551e36a9382416df74daa8c05c7567e` である。本書は既存 matrix・inventory・evidence の verdict を書き換えず、それらを正本入力として照合した結果だけを記録する。

正本入力は Issue #659 本文、`docs/designs/issue-659-verification-redesign.md`、`docs/specs/formal-verification.md`、`docs/test-specs/issue-659-verification-redesign.md`、`evidence/sv659/verification.md`、`evidence/sv659/authorization-boundary-matrix.json`、`evidence/sv659/inventory.json`、`evidence/sv659/formal-proof-runs.jsonl`、`evidence/sv659/mutation-runs.jsonl`、`evidence/sv659/cost-mutation-matrix.json`、merged PR #666/#670/#678/#704/#710/#714/#723/#746/#753/#768/#770/#797/#799/#800/#804/#809 の記録である。ここに書く `Pass` は明示した lane のみの結果であり、製品全体の認可・任意長 Journal・永続化 Recovery・RT・Project 整合性の証明へ転用しない。

## 判定語彙

- `Pass`: 記載した lane で実走し、期待条件を満たした。
- `Pass*`: bounded/local/headless lane では実走済みだが、製品全体や接続条件全体の保証ではない。
- `Fail`: 実走し、期待条件に反した。
- `NotRun`: 必要な検証が未実施、未完走、または timeout/environment/resource により証拠が得られていない。timeout を Pass にしない。
- `Unsupported`: 技術的・能力的に非対応であることが明示された行。Required 行の未実施を Unsupported にしない。
- `Deferred`: 現行判断で後続へ保留された保証。Required の NotRun を Deferred と呼ばない。

## 結論

**Issue #659 は現時点で close できない。** Authorization 側は、wire scan、GrantPolicy の存在秘匿/descriptor/grant 次元/budget、Exact scope/effects、create target について、限定された bounded representative domain と公開接続 PT/conformance の証拠がかなり揃った。一方で、Issue #659 が選定した代表的重要 Property のうち `K-RJ-01` と `K-GJ-01` は solver 未完了の `NotRun`、Recovery/操作順序は「TLA+ または同等の ordering model が必要」と判定されながら model 本体が未実施、cost/sync/skill/evidence 同期にも未解決の欠落がある。

したがって close 判定を変える最小の blocking row は、(1) recording replay proof、(2) gateway replay proof、(3) Recovery ordering model、(4) cost/sync/skill/evidence 整備である。Authorization の bounded proof を製品全体の認可保証へ転用しない。

## merged slice の現在地

| slice / PR | 現行 main に入った内容 | closeout 上の意味 |
| --- | --- | --- |
| #666 / `dc0b2ca7` | verification redesign inventory/matrix 設計 | Property・境界・分類の基盤。AC1/AC2 等の checked row を支える |
| #670/#678 | selective runner interface、低コスト proof cost、初期 mutation matrix | 再実行入口と oracle 検出能力の一部を確立 |
| #704/#710/#714/#723 | K-RJ-04 Pass、K-RJ-01 NotRun、K-RJ-02 Pass、K-GJ-01 NotRun | Journal 代表 proof の成否を確定。2 件の Required replay proof が残る |
| #746 / `3dcf3d5d` | Authorization boundary matrix | GW/GP 21 Property の保証・境界・手法の正本 |
| #753 / `afe8388d` | wire scan bounded proof Pass | GW-P01/P04/P05/P06 の有限キー射影を実走 |
| #768/#770/#797 / `e1e6d18e`/`b8df63d3`/`84fbf789` | GrantPolicy descriptor/binding/grant 次元 proof | GP-P01/P02/P03/P12 の局所 bounded domain を実走 |
| #799 / `744a8528` | delegated-apply budget consumption seam/proof | GP-P04/P05 の消費要求と store 遷移の有限 domain を実走 |
| #800 / `a4b58bed` | bind/store/oracle/clock conformance | 外部依存を pure proof に見せず、公開入口 conformance で接続 |
| #804 / `e7096a10` | Exact scope/effects bounded proof | GP-P08/P10 の representative bounded domain を実走 |
| #809 / `a1aa0688` | create target bounded proof | GP-P09 の create axis representative bounded domain を実走 |

最新の通常 CI 証拠として確認できたのは run `47137830747`（`bc61c936`、success）である。これは #809 を祖先に含むが、評価対象 HEAD `4d0933e7` ではない。HEAD では dependency pin/docs index が進んでおり、本 docs-only reassessment が新たな統合 CI を作るものではない。Issue close 時には、その時点の対象 SHA に対する必須 CI 証拠を別途確認する必要がある。

## unchecked acceptance rows の最新 verdict matrix

| AC | Issue 受入条件 | 最新 verdict | 判定根拠 | blocking row |
| --- | --- | --- | --- | --- |
| AC3 | Journal・CRC32・状態遷移から選定した代表的な重要 Property の形式的証明が事前の実用予算内で完了する | **NotRun** | `K-RJ-02`/`K-RJ-03`/`K-RJ-04`/`K-GJ-02`/`K-GJ-03` は 300s Kani Verification Time 予算内で Pass。しかし設計で代表的重要 Property に固定した `K-RJ-01` recording replay と `K-GJ-01` gateway replay は baseline/final とも外部停止、cause class `solver`、Verification Time 未取得 | B-01, B-02 |
| AC6 | Authorization の各 Property の必要保証・境界・手法を定義し、Required な形式的検証を実走。Property Test で十分とする場合は理由・残留リスクを記録している | **Pass***（bounded/local lane のみ） | matrix は GW-P01〜P09・GP-P01〜P12 に必要保証・境界・手法・残留リスクを持つ。Required の GW scan、GP-P01/P02/P03/P04/P05/P12 は Pass。Required候補の GP-P08/P09/P10 も representative bounded domain で Pass。PT十分行には理由と残留リスクがある。ただし保証は有限射影・代表 truth table・公開接続 PT/conformance に限り、serde/raw JSON 全域、BTreeSet internals、Dynamic/Snapshot、placement 全域、並行 revoke/commit、durable ordering、transport 認証、認可製品全体を含まない | なし（ただし AC13 の同期欠落は残る） |
| AC7 | Recovery・操作順序のモデル検査の必要性を判定し、Required な検証が完了している | **NotRun** | design §8 は TLA+ または同等の state/ordering model が必要と判定済み。しかし CP1〜CP7 を atomic action へ写した model、仮定、有限状態 bound、TLC/Apalache 等の実行証跡は存在しない。`K-RJ-04` の session finite SM Pass は上位操作順序・crash recovery の代替ではない | B-03 |
| AC12 | Required な形式的証明が Pass し、残る未証明領域を管理している | **NotRun** | 未証明領域の記録は広く行われているが、Required の `K-RJ-01`/`K-GJ-01` と Required ordering model が Pass していない。Authorization の Pass も局所 bounded domain であり、公開合成全体の形式証明ではない | B-01, B-02, B-03 |
| AC13 | コスト比較・再実行方法・仕様・スキル・証跡・Sync Commit が整備されている | **NotRun** | 仕様と証跡は充実しつつあるが、統合 cost comparison は slice 11〜14 を含まず、peak memory は全般 `unmeasured`、runner full cause classifier 未実装、検証済み Sync Commit は未更新。さらに inventory/matrix/skill の同期不整合がある（下記） | B-04 |

## close 判定材料

**close 不可。** blocking rows は最小単位で次のとおり。

| ID | blocking row | verdict | 閉じるために必要な最小証拠 |
| --- | --- | --- | --- |
| B-01 | `K-RJ-01 replay_journal_contract_bounded`（recording replay 分類契約） | **NotRun / solver** | coverage-preserving な function/harness 分解後に selective Kani が 300s Verification Time budget 内で `VERIFICATION:- SUCCESSFUL`、failed checks 0、成功側到達を示す。timeout/外部停止は Pass にしない |
| B-02 | `K-GJ-01 replay_contract_bounded`（gateway replay 分類契約） | **NotRun / solver** | replay loop、dynamic `Vec<JournalRecord>` allocation/copy、prefix 再 replay、parse loop を coverage-preserving に分離し、zero-length valid frame と非空 verified records を落とさず selective Kani Pass を得る |
| B-03 | Recovery/操作順序 ordering model | **NotRun** | CP1〜CP7 と ordering property 1〜6 を atomic action/仮定へ写像し、TLA+ または同等の有限 model、製品実装対応、状態 bound、反例/証明証跡、正規再実行入口を作って Required case を実走する |
| B-04 | cost/rerun/spec/skill/evidence/Sync Commit の同期 | **NotRun** | slice 11〜14 を含む全対象 proof/conformance の cost 集約、peak memory 方針、runner cause classifier、inventory/matrix/rerun method/skill の同期、検証済み Sync Commit の更新規則と実値を整備する |

補助的な統合証拠の注意として、最新確認 CI は `bc61c936` success であり、評価 HEAD `4d0933e7` の必須 CI 証拠ではない。ただし現時点で close を止める主因は B-01〜B-04 であり、CI 確認はこれらが解消された後の最終受入で改めて必要になる。

## Journal / CRC32 / session の残り分類

### Required formal proof が残る行

| Property / harness | 現行 verdict | 残り |
| --- | --- | --- |
| GJ-P01 / K-GJ-01 `replay_contract_bounded` | NotRun / solver | ≤44 byte arbitrary stream の gateway replay 分類契約。slice 7 baseline/final は shell 360/361s で外部停止。input-domain partition だけでは `len00_19` でも未完走 |
| RJ-P01 / K-RJ-01 `replay_journal_contract_bounded` | NotRun / solver | ≤44 byte arbitrary stream の recording replay 分類契約。slice 5 baseline runner 418.234s、redesigned final 354.804s で外部停止。valid record decode 成功・非空 verified records・Chunk allocation・cap・FS recovery は bound 外または未証明 |

### bounded formal proof が Pass した行

| harness | verdict / cost | 保証の内側 | 転用禁止 |
| --- | --- | --- | --- |
| K-GJ-02 `encode_replay_roundtrip_bounded` | Pass・VT 33.076668s / runner 104.125s | 固定 12 byte・seq0・単 record round-trip | 可変長、複数 record、full stream、recovery |
| K-GJ-03 `nonzero_seq_is_gap_bounded` | Pass・VT 24.030256s / runner 67.862s | 固定 8 byte・任意非零 seq・単 record gap | 複数 record 欠番、resume/recovery ordering |
| K-RJ-02 Checkpoint/Finalize 2 shards | Pass・VT 154.95334s/211.01071s | Checkpoint/Finalize 固定長 kind・seq0・単 record round-trip | Chunk、可変長、複数 record、cap、任意 corrupted stream、FS recovery |
| K-RJ-03 `crc32_split_equivalence_bounded` | Pass・VT 234.04366s / runner 288.605s | 固定 16 byte・split ≤16 の incremental/one-shot 同値 | 16 byte 超、3 以上分割、任意長数学証明、暗号学的耐性 |
| K-RJ-04 `session_transitions_exhaustive` | Pass・VT 5.1956944s / runner 30.248s | `SessionState` 4×4 と acceptance gate の有限全域 | 上位 workflow、crash recovery、永続化 ordering |

### Property Test / Example Test で十分とされた行、または BE 拡大未決の行

| 分類 | 行 | 判定 |
| --- | --- | --- |
| PT十分 | GJ-P02/P05/P07/P08/P09/P10/P11、RJ-P02/P05/P06/P08/P09/P11 | 生成検査・独立 oracle・必要な mutation/契約 pin で現行の必要保証を満たす。入力全宇宙や FS/recovery 接続を主張しない |
| Example十分 | GJ-P12/P13/P14、RJ-P14/P15 | cap exact/over、serde pin 等の具体境界。有限例を全域証明へ昇格しない |
| Required・PT+mutation維持（BE 拡大は未決/費用評価） | GJ-P06、RJ-P07 | 1 byte corruption の非検証は PT+mutation killed が必須証拠。小 stream 変異 BE は費用評価対象であり、現行 close blocking の代表 proof には含めない |
| Required候補・PT現行 | RJ-P04 | recording 側 nonzero seq gap。gateway 側 K-GJ-03 の Passを録音側へ転用できず、録音側小 harness 追加可否は未評価 |

## Authorization（GW/GP）の残り分類

### Required formal proof が Pass した行

| Property群 | proof / lane | verdict | 保証の内側 |
| --- | --- | --- | --- |
| GW-P01/P04/P05/P06 | `wire::proofs::top_level_authorization_scan_bounded` + 公開 parse PT | Pass* | 独立 13+5 リテラルの全 `2^18` 部分集合における分類・クラス優先順位・先頭一致キー。raw JSON、duplicate key、深さ、allocation、serde internally tagged enum、nested allow-list、args 意味論は除外 |
| GP-P01 | `task_permit_activation_bounded` / `grant_binding_bounded` + 公開 PT | Pass* | activation 48・grant binding 30 の借用比較。lookup 合成全体、公開 reason、消費なし接続は PT |
| GP-P02/P03 | `descriptor_gate_bounded` + 公開 PT | Pass* | caller/ID/version の有限関係、descriptor mismatch first。trusted caller 発行と descriptor registry は除外 |
| GP-P04/P05 | `stage_consumption_request_bounded` / `apply_budget_state_machine_bounded` + 公開 PT/conformance | Pass* | 8 stage×3 approval×preflight の消費要求、finite budget state machine。crash/並行 commit、durable ordering、`None` budget 全 `u64` 飽和、project fence は除外 |
| GP-P12 | capability/permissions/data-access/order 4 harness + 公開 PT | Pass* | capability 4、permissions/data-access 各 16、ordering 256 の有限射影。capability は typed membership core の finite iterator 射影で、BTreeSet internals/iterator completion は対象外 |

### representative bounded proof が Pass した Required候補行

| Property | verdict | 保証の内側と残留リスク |
| --- | --- | --- |
| GP-P08 | Pass*（typed finite projection） | Exact membership/coverage。BTreeSet internals、iterator completeness、Dynamic/Snapshot、related graph closure は未証明 |
| GP-P09 | Pass*（create axis finite truth table） | no-placement 射影、親/kind finite projection、公開 target/effects 接続。placement 全形態、range 端点・型不一致、args-derived/typed placement 全接続、実 project 作成後状態は未証明 |
| GP-P10 | Pass*（scoped representative truth table） | unsupported/read/write/delete/create/disclosure/provider transfer の代表 ordering。effected 導出全域、実 executor、unsupported/disclosure/provider transfer の real prepared-effects 全到達は未証明。provider transfer real effects は Unsupported |

### PT十分 / BE Deferred の行

| 分類 | 行 | 理由と残留リスク |
| --- | --- | --- |
| PT十分 | GW-P07、GW-P09、GP-P06、GP-P07 | 位置対照、required 欠落、entrypoint 同値、closed decision/reason は生成検査・literal pin・mutation・レビューで必要保証を満たすと判断。入力全宇宙、並行 store、生成されない分岐は残る |
| BE Deferred・PT必須 | GW-P02、GW-P03、GW-P08、GP-P11 | serde/raw JSON/構造 model/集合代数を直接 proof する境界は保留。現行は PT・independent model・conformance が必須。深い/巨大 JSON、duplicate key、target/consistency 全形状、Dynamic/related traversal は残る |

### bind / external dependencies

`bind_operation` と `external_dependencies` は新しい Property ID ではなく connection profile である。slice 12 は公開 `parse_wire`→`Gateway::bind`、instrumented dependency trace、InMemory/File store equivalence、ProjectOracle/Clock conformance を Pass と記録した。ただしこれは serde/raw JSON 全域、transport 認証、実 executor、FS crash、append/fsync fault、並行 revoke/commit、durable ordering、Recovery model、時計源単調性の証明ではない。

## Recovery / 操作順序の分類

design §8 の必要性判定は変わっていない。次の 6 property は crash point を跨ぐ ordering property であり、Kani/proptest の局所 proof では表現できないため TLA+ または同等 model が必要とされている。

| ordering property | 現行 verdict | 理由 |
| --- | --- | --- |
| checkpoint は依存 media sync 後にのみ durable frontier へ入る | NotRun | model 未作成 |
| durable frontier は単調に進み corruption/torn tail を跨がない | NotRun | model 未作成 |
| replay intact prefix 以外を committed state の根拠にしない | NotRun | model 未作成。codec proof は ordering を表さない |
| commit idempotency key の二重適用防止 | NotRun | commit 副作用・manifest・applied_commits の原子性仮定が未確定 |
| close/finalize/session acceptance が合法遷移と矛盾しない | Pass*（finite session SM のみ）/ ordering は NotRun | K-RJ-04 は 4×4 SM を証明するが、永続化・操作列・crash ordering を証明しない |
| resume 後 appender seq が既存 prefix と衝突しない / fresh stream gap を明示 | NotRun | resumed appender の PT pin はあるが recovery ordering は未検証 |

対応する crash point CP1〜CP7 の inventory はあるが、atomic action、fdatasync/fsync/dir sync の抽象度、commit journal/manifest の原子的仮定、有限状態 bound、製品実装対応が未確定である。既存の RCD-02 durability/recovery evidence は製品挙動の重要な補強だが、#659 が Required と判定した ordering model の実行証跡ではない。

## cost / rerun / spec / skill / evidence / Sync Commit の同期状態

### 整備済み

- `docs/specs/formal-verification.md` は slice 7〜14 の selective Kani コマンド、bound、接続条件、転用禁止を記録している。
- `evidence/sv659/formal-proof-runs.jsonl` は 61 件の proof/mutation 関連 invocation を持つ。
- `evidence/sv659/mutation-runs.jsonl` は 12 件すべて `killed` を記録する。これは oracle の検出能力証拠であり assurance kind の引き上げではない。
- 代表的な pass cost は evidence に記録されている。例: K-RJ-04 VT 5.20s、K-RJ-02 shards VT 154.95s/211.01s、wire scan VT 79.09s、scoped effects VT 155.21s（初回）/177.73s（regression）、create target VT 2.46s（初回）/3.80s（post-merge final）。

### 不足・不整合

| 項目 | 観測 | closeout 上の扱い |
| --- | --- | --- |
| 統合 cost comparison | `cost-mutation-matrix.json` は slice 3 を中心とし、slice 10/GP-P12 追加分はあるが、slice 11〜14 の budget/conformance/scope/create proofを統合した比較表がない | B-04 |
| peak memory | runner は RSS/peak memory を計測せず、全般的に `unmeasured` | B-04。実行コスト比較が未完 |
| runner cause classifier | timeout/OOM/environment/compile/symex/solver/memory/parallelism/infrastructure/product failure を runner が機械分類する full cause classifier は未実装 | B-04 |
| inventory 同期 | `inventory.json` は `kani_proofs: 16` と記録するが、現行 source には 22 件の `#[kani::proof]` がある。budget/scope/create 系の grouped row も欠けている | B-04。既存 inventory は書き換えず不整合として記録 |
| authorization matrix rerun method | GP-P04/P05 は未定義の `selective_kani` を参照し、GP-P09 は create target selective Kani の rerun method を参照していない | B-04。matrix verdict は書き換えず同期不足として記録 |
| verify skill | `.agents/skills/verify-synvelis/SKILL.md` は journal と wire scan 中心で、GrantPolicy/budget/scope/create の selective harness 群を網羅していない。また「journal/authorization lanes remain unmigrated」という記述は slice 9〜14 後の状態に追従していない | B-04 |
| Sync Commit | slice 8〜14 の記録は「検証済み Sync Commit は更新しない」を繰り返し、最新の検証済み sync commit が一元化されていない | B-04 |

## 次に dispatch すべき concrete slice 候補

優先順位順。いずれも本 reassessment では実行していない。

| 優先度 | slice 候補 | lease 候補 | 検証 lane | 閉じる blocking row |
| --- | --- | --- | --- | --- |
| 1 | `sv659-recovery-ordering-model`: CP1〜CP7 の atomic action/仮定を確定し、TLA+ または同等 model・正規再実行入口・反例/証明証跡を作る | `docs/specs/formal-verification.md`、`docs/designs/issue-659-verification-redesign.md`、必要な model ファイル、`mise.toml` / runner、対象 conformance test、`evidence/sv659/` | TLA+ TLC/Apalache 等の model-check lane + 対象 package の `mise run test-formal` / package test。Runtime/Formal の verdict を分離 | B-03 |
| 2 | `sv659-recording-replay-proof-decomposition`: K-RJ-01 の replay/parse/CRC/allocation/prefix 再 replay を coverage-preserving に分解する | `crates/synvelis-recording/src/journal.rs`、`crates/synvelis-recording/tests/formal_journal.rs`、`docs/specs/formal-verification.md`、`evidence/sv659/` | `KANI_PACKAGE=synvelis-recording KANI_HARNESS=<decomposed harness> KANI_JOBS=1 mise run test-formal-kani`、300s VT budget、mutation/revert、package check/lint/test | B-01 |
| 3 | `sv659-gateway-replay-proof-decomposition`: K-GJ-01 の replay loop/allocation/prefix re-replay/parse loop を coverage-preserving に分解する | `crates/synvelis-gateway/src/journal.rs`、`crates/synvelis-gateway/tests/formal_journal/main.rs`、`docs/specs/formal-verification.md`、`evidence/sv659/` | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=<decomposed harness> KANI_JOBS=1 mise run test-formal-kani`、300s VT budget、mutation/revert、package check/lint/test | B-02 |
| 4 | `sv659-verification-sync-cleanup`: inventory/matrix/rerun method/skill/cost matrix/Sync Commit を現行 22 proof に同期する | `evidence/sv659/*.json`、`docs/specs/formal-verification.md`、`.agents/skills/verify-synvelis/SKILL.md`、必要な docs/test-spec、`evidence/sv659/` | docs/JSON schema 照合、link/path check、`mise run test-formal`。proof 実走は変更影響のある selective lane のみ | B-04 |
| 5 | `sv659-formal-runner-observability`: runner の full cause classifier と peak memory 計測を追加し、失敗分類を機械可読にする | `tools/run-formal-kani.mjs`、必要な runner test、`mise.toml`、`.agents/skills/verify-synvelis/SKILL.md`、`evidence/sv659/` | runner negative/positive tests、選択 Kani smoke、package/docs 衛生 lane。再利用可能になった差分は Ruviform 還元可否を判定 | B-04 |

slice 2/3 は独立 worktree で並行可能だが、どちらも `formal_journal` proof boundary と `docs/specs/formal-verification.md`・`evidence/sv659/` に触れるため、Coordinator がファイル lease を衝突しないよう分割する必要がある。slice 4 は proof 結果の正本を更新するため、B-01/B-02 の完了後に再評価した方が重複更新を避けられる。ただし rerun method/skill の明らかな stale 部分だけなら先行して切り出せる。

## 本 slice で実行した検証

| 検証 | 結果 | 説明 |
| --- | --- | --- |
| Issue #659 / docs / evidence / matrix / merged commit の照合 | Pass | 本書の表として記録 |
| `#[kani::proof]` 件数確認（補助） | Pass | `rg` で 22 件を確認。inventory `kani_proofs: 16` との差異を同期不足として記録 |
| Runtime Verification（`mise run test-formal` 等） | NotRun | docs/evidence-only reassessment。製品・proof/test code を変更しないため実施しない |
| Formal Verification（Kani/TLA+） | NotRun | 本 slice は再評価であり、proof/model の新規実走を scope に含めない |
| GUI-L2/EXT-L3 | Unsupported | 本 slice は GUI/外部 ABI/実機検証を必要としない |

## 参照

- `docs/designs/issue-659-verification-redesign.md`
- `docs/specs/formal-verification.md`
- `docs/test-specs/issue-659-verification-redesign.md`
- `evidence/sv659/verification.md`
- `evidence/sv659/authorization-boundary-matrix.json`
- `evidence/sv659/inventory.json`
- `evidence/sv659/formal-proof-runs.jsonl`
- `evidence/sv659/mutation-runs.jsonl`
- `evidence/sv659/cost-mutation-matrix.json`
- `.agents/skills/verify-synvelis/SKILL.md`
