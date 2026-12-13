---
id: "TSPEC-sv659VerificationRedesign01"
type: "test-spec"
status: "draft"
title: "Issue #659 Journal・Authorization 形式的検証再設計 検証仕様"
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
      - type: "file"
        path: "tools/run-formal-kani.mjs"
      - type: "file"
        path: ".agents/skills/verify-synvelis/SKILL.md"
    deleted: []
    renamed: []
    moved: []
    generated: []
  implements: []
  implemented-by: []
  depends-on:
    - "docs/designs/issue-659-verification-redesign.md"
    - "docs/specs/formal-verification.md"
  blocks: []
  supersedes: []
  superseded-by: []
  related:
    - "evidence/sv659/verification.md"
    - "evidence/sv659/inventory.json"
  refines: []
  refined-by: []
  derives-from:
    - "docs/designs/issue-659-verification-redesign.md"
  derived-by: []
  verifies:
    - "docs/specs/formal-verification.md"
  verified-by: []
  references:
    - "https://github.com/scarecrow173/synvelis/issues/601"
    - "https://github.com/scarecrow173/synvelis/issues/662"
  defers: []
  deferred-by: []
---

# Issue #659 Journal・Authorization 形式的検証再設計 検証仕様

## Purpose

本書は `docs/designs/issue-659-verification-redesign.md` で確定した ledger/matrix 設計を、slice 1 でどう検証したか、および slice 2 の selective representative proof をどう判定したかを定める。slice 1 は設計と inventory のみであり、新しい proof、Property Test、TLA+ model、mutation 実験はなかった。slice 2 は runner interface と `K-RJ-03`/`K-RJ-04` の実走に限定し、Authorization、Recovery ordering、mutation、重い replay/round-trip proof は対象外である。

## 検証対象のトレース

| 設計要素 | 設計正本 | slice 1 の検証 | 後続 slice の検証 |
| --- | --- | --- | --- |
| inventory 全件性 | design §5、`evidence/sv659/inventory.json` | 対象4ファイルの test/proof 名から 50+7 件へ数え上げ、JSON count を 14/9/12/15/7 と照合 | 新規 proof/test 追加時に同じ ID 規則で更新し、欠番・重複を機械検査する |
| Journal codec/CRC32/session | design §6 | 代表 proof と bound を文書で確認。実行はしない | K-RJ-01/02・K-GJ-01 の選択実行、K-RJ-04 solver cost の原因調査、wall-clock/memory/cause 記録、既存 pass 2 件の回帰 |
| Authorization 分離 | design §7 | 4層分離と Required/Deferred/PT 分類を文書で確認。実装しない | pure scan/decision core の抽出可否、抽出後の BE、PT oracle の mutation 検証 |
| Recovery/ordering | design §8 | crash point/ordering inventory の有無を確認。model 実装しない | atomic action と sync 仮定を固定し、TLA+ 等の最小 model と反例/証明証跡を作る |
| 失敗分類/再実行 | design §9 | runner 出力語彙と矛盾しない分類があることを確認。slice 1 では runner 変更なし | raw log、cause class、KANI_JOBS、選択実行コマンドを evidence schema へ落とし、peak memory 計測と full cause classifier を実装する |
| Ruviform 還元 | design §10 | 起票しない判断と `rf#1015` 確認方針を記録 | runner差分が確定したら重複確認のうえ起票/相互リンク |

## slice 1 の検証 matrix

| ID | 対象 | 方法 | Expected | 判定語彙 |
| --- | --- | --- | --- | --- |
| SV659-D1 | inventory 件数 | `inventory.json` の count を確認 | gateway journal 14、wire 9、policy 12、recording 15、Kani 7、総計 57 | Pass/Fail。未実施なら NotRun |
| SV659-D2 | matrix 必須列 | design §5 の各行を確認 | Property ID、旧契約、現行検証、必要保証、risk、assurance、subject/境界、領域/assume/bound/除外/未証明、verdict/cost、新検証案が読み取れる | Pass/Fail |
| SV659-D3 | 制約引き継ぎ | design §6/§11 を確認 | 固定長、payload cap、span count、Chunk除外、局所証明転用禁止が明示される | Pass/Fail |
| SV659-D4 | Authorization分類 | design §7 を確認 | Required/Deferred/PT十分と理由・残留リスクが Property 単位で示される | Pass/Fail |
| SV659-D5 | Recovery判定 | design §8 を確認 | 状態、crash point、ordering property、TLA+ 等の必要性判定と不足情報が示される | Pass/Fail |
| SV659-D6 | 失敗分類 | design §9 を確認 | OOM/WSL/並列/compile/symex/solver/memory と再実行方法が分類される | Pass/Fail |
| SV659-V1 | 既存 Property lane | `mise run test-formal` | 現行 lane を非破壊で実行し、exit codeと失敗有無を記録する。既存/環境起因は切り分ける | Pass/Fail/NotRun |
| SV659-V2 | format lane | `mise run fmt-check` | exit 0。文書のみ変更でも正規 lane を記録する | Pass/Fail |
| SV659-V3 | hooks | `mise exec -- prek run --all-files` | exit 0。生成 docs index を触らない | Pass/Fail |
| SV659-V4 | Kani/TLA+ | 実行しない | slice scope 外。実行しないことを evidence に書く | NotRun/Unsupported |

## Oracle detail

- inventory の oracle は単なる件数一致ではない。各 ID が実在する test/proof 名に対応し、現行 verdict・cost・未証明領域を `evidence/sv601` と現行 harness の事実へ引けることが条件である。
- Authorization oracle は製品の forbidden key 表や deny reason 表をそのまま正本にしない。`wire.rs` が採用した test-local literal list と subset pin の独立性を維持する。
- mutation は slice 1/2 で実施しない。後続 slice の mutation 計画は、CRC除去、seq検査除去、wire forbidden token削除、descriptor先攻順序、budget消費条件を含み、各 mutation が期待どおり Fail し、revert 後に緑へ戻るまでを証跡とする。
- `mise run test-formal` の Pass は既存 Property lane の回帰証拠であり、#659 で要求する representative proof の完了証拠ではない。

## Fail-closed vocabulary

- `pass`: コマンドまたは文書照合が実際に実行され、期待を満たした。
- `fail`: 実行され、期待に反した。timeout/OOM/環境不足は product failure と区別する。
- `not_run`: 実行していない、または環境不足で検証に入れなかった。exit 0 でも pass にしない。
- `unsupported`: slice の scope 上、実行対象ではない。slice 1 の Kani/TLA+ 実走はこれに相当した。slice 2 の full lane と heavy replay/round-trip proof は scope 外の NotRun である。

## 後続 slice への必須トレース

後続 slice は少なくとも次の証跡を `evidence/sv659/` 配下へ追加する。各 proof について harness ID、sync SHA、環境、tool version、選択コマンド、`KANI_JOBS`、wall-clock、peak memory（取得可能なら）、exit code、runner verdict、cause class、反例有無、mutation結果、未証明領域を記録する。成功した proof が bound の内側だけを保証することを、PR と evidence の両方へ明記する。


## slice 2 selective representative proof の検証 matrix

slice 2 は `K-RJ-03` と `K-RJ-04` だけを実走する。full lane、全 7 proof 一括実行、`K-RJ-01`/`K-RJ-02`/`K-GJ-01` は対象外である。ここでの `Pass` は個々の検証が実行され期待どおり判定されたことを示し、Issue #659 全体の完了を示さない。

| ID | 対象 | 方法 | Expected | 結果 |
| --- | --- | --- | --- | --- |
| SV659-S2-R1 | selective interface | `KANI_PACKAGE=synvelis-recording KANI_HARNESS=<harness> KANI_JOBS=1 mise run test-formal-kani` | 1 package と 1 harness filter だけが cargo kani へ渡り、JSON verdict に lane/verdict/reason/package/packages/harness/jobs/environment/elapsed/exit code/harness 件数が出る | Pass。2 件の proof invocation と zero-match probe で確認 |
| SV659-S2-R2 | 設定エラー fail-closed | `KANI_PACKAGE=unknown mise exec -- node tools/run-formal-kani.mjs` | verification に入らず `configuration_error`・nonzero | Pass。exit 2、runner JSON verdict `fail` |
| SV659-S2-R3 | zero match fail-closed | `KANI_HARNESS=sv659_zero_match_probe` で selective lane | 0 harness を pass にしない。raw output から Kani の zero-match 挙動を引用できる | Pass。exit 1、`harnesses_matched=0`、raw output に `Please specify the fully-qualified name of a harness.` |
| SV659-S2-K3 | `K-RJ-03` CRC32 分割同値 | `KANI_PACKAGE=synvelis-recording KANI_HARNESS=crc32_split_equivalence_bounded KANI_JOBS=1 mise run test-formal-kani` | 固定 16 byte・split ≤16 で `VERIFICATION:- SUCCESSFUL` | Pass。0/131 failed（1 unreachable）、Verification Time 282.0517s、runner wall-clock 310.115s |
| SV659-S2-K4 | `K-RJ-04` session 4×4 exhaustive | `KANI_PACKAGE=synvelis-recording KANI_HARNESS=session_transitions_exhaustive KANI_JOBS=1 mise run test-formal-kani` | 300s proof budget 内に確定し、反例・unwinding assertion・resource 未完了を区別する | NotRun。solver が 300s を超えて確定せず、runner wall-clock 634.49s で外部停止。cause class `solver` |
| SV659-S2-N1 | 既存 Property lane 非回帰 | `mise run test-formal` | gateway 35/35・recording 15/15 | Pass。exit 0、50/50 pass |
| SV659-S2-N2 | 衛生レーン | `mise exec -- node --check tools/run-formal-kani.mjs`、`mise run fmt-check`、`mise exec -- prek run --all-files` | すべて exit 0 | Pass。いずれも exit 0 |
| SV659-S2-F1 | full lane | `KANI_HARNESS` なしの全 7 proof 一括実行 | slice 2 では実行しない | NotRun。メモリリスクと slice scope のため未実施 |

## slice 2 oracle detail

- `K-RJ-03` の oracle は製品実装 `crc32` と `Crc32::{new,update,finish}` の同値であり、test oracle の写しではない。Pass は固定 16 byte・任意 split ≤16 の Bounded Exhaustive に限る。16 byte 超、3 以上の分割、任意長の数学証明、暗号学的衝突耐性へ転用しない。
- `K-RJ-04` の oracle は `SessionState` 4×4 と acceptance gate の有限全域である。今回は solver 未完了なので、この oracle に対する保証は増えていない。将来 Pass しても、上位 recording workflow、crash recovery、永続化 ordering の証明ではない。
- `K-RJ-04` の exit 15 は外部停止を示す。`VERIFICATION:- FAILED` や反例がないため product_oracle_failure ではない。`format!` を含む illegal-transition error path が solver 入力を大きくしている可能性はあるが、完了ログがないため原因は未確定とする。
- runner JSON の `fail` は実行レーンの fail-closed 語彙である。外部停止や環境失敗を製品欠陥と混同しないよう、proof verdict と cause class は `evidence/sv659/formal-proof-runs.jsonl` で独立に記録する。
- peak memory は runner が RSS を計測しないため unmeasured とする。観測 sample は peak ではないので保証や比較に使わない。

## slice 2 結果の正本

machine-readable な invocation 証跡は `evidence/sv659/formal-proof-runs.jsonl`、raw output は `evidence/sv659/krj03-crc32-split-equivalence-bounded.txt`、`evidence/sv659/krj04-session-transitions-exhaustive.txt`、`evidence/sv659/kani-zero-match-probe.txt` とする。人間向けの要約は `evidence/sv659/verification.md` に記録する。

## slice 3 selective proof cost/mutation matrix の検証 matrix

slice 3 は baseline、低コスト selective proof 3 件、mutation 5 件、非回帰・衛生レーンを対象とする。full lane、heavy proof、Authorization pure core、Recovery ordering model は対象外である。

| ID | 対象 | 方法 | Expected | 結果 |
| --- | --- | --- | --- | --- |
| SV659-S3-B1 | baseline | `mise run test-formal` | gateway 35/35・recording 15/15 | Pass。exit 0、wall-clock 47.560s |
| SV659-S3-K2 | K-GJ-02 | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=encode_replay_roundtrip_bounded KANI_JOBS=1 mise run test-formal-kani` | `VERIFICATION:- SUCCESSFUL`、VT ≤300s | Pass。0/642 failed、VT 33.076668s、runner 104.125s |
| SV659-S3-K3 | K-GJ-03 | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=nonzero_seq_is_gap_bounded KANI_JOBS=1 mise run test-formal-kani` | 同上 | Pass。0/610 failed、VT 24.030256s、runner 67.862s |
| SV659-S3-K4 | K-RJ-03 | `KANI_PACKAGE=synvelis-recording KANI_HARNESS=crc32_split_equivalence_bounded KANI_JOBS=1 mise run test-formal-kani` | 同上 | Pass。0/131 failed、VT 234.04366s、runner 288.605s |
| SV659-S3-M1 | M-GJ-CRC | 一時変異後に `mise run test-formal`、完全 revert 後に再実行 | GJ-P06 が shrink つきで fail、revert 後 green | killed。mutant exit 101、revert exit 0 |
| SV659-S3-M2 | M-RJ-SEQ | 同上 | RJ-P04/RJ-P06 が fail、revert 後 green | killed。両 test が fail、mutant exit 101、revert exit 0 |
| SV659-S3-M3 | M-WIRE-TOKEN | 同上 | GW-P01/GW-P04 が fail、revert 後 green | killed。GW-P01/GW-P04 を含む 3 件が fail、mutant exit 101、revert exit 0 |
| SV659-S3-M4 | M-POL-DENY-ORDER | 同上 | GP-P03 が fail、revert 後 green | killed。mutant exit 101、revert exit 0 |
| SV659-S3-M5 | M-POL-BUDGET | 同上 | GP-P04/GP-P05 が fail、revert 後 green | killed。直接検出は GP-P04、mutant exit 101、revert exit 0 |
| SV659-S3-F1 | full lane・heavy proof | 実行しない | slice 3 scope 外 | NotRun。K-RJ-01/K-RJ-02/K-GJ-01/K-RJ-04 と full lane は未実施 |

## slice 3 mutation oracle detail

- `killed` は、1 件だけ適用した mutation に対し期待する Property Test が shrink つきで fail し、完全 revert 後の canonical lane が緑へ戻ったことを示す。
- `survived` は、canonical lane が exit 0、または期待する test が fail しなかったことを示す。`inconclusive` は、fail したが mutation との因果、revert 後の緑、oracle 独立性のいずれかを確定できないことを示す。slice 3 では survived/inconclusive はなかった。
- mutation killed は oracle の検出能力証拠であり、Property 自体の assurance kind を引き上げない。GW-P01 の test-local literal list は製品 const の写しではなく、M-WIRE-TOKEN で製品表からだけ token を削除した。
- M-POL-BUDGET の直接検出は GP-P04 だった。GP-P05 は非消費側の接続 oracle として残り、今回の mutant を検出した test として偽って記録しない。

## slice 3 結果の正本

selective proof invocation は `evidence/sv659/formal-proof-runs.jsonl`、mutation は `evidence/sv659/mutation-runs.jsonl`、cost 集約は `evidence/sv659/cost-mutation-matrix.json`、raw output は同じディレクトリの `slice3-*.txt` を正本とする。人間向けの完全な記録は `evidence/sv659/verification.md` に記録する。

## slice 4 session proof boundary の検証 matrix

slice 4 は K-RJ-04 `session_transitions_exhaustive` だけを対象に、solver cost の支配因切り分け、boundary 再設計、selective proof 実走、非回帰レーンを行った。Authorization、Recovery ordering、heavy replay/round-trip proof、full lane は対象外である。

| ID | 対象 | 方法 | Expected | 結果 |
| --- | --- | --- | --- | --- |
| SV659-S4-D1 | proptest-only boundary | proptest-only strategy/test を `cfg(not(kani))` から外し、selective proof を実行 | 通常 Property lane を失わず、boundary だけで Pass しなければ solver 支配因と断定しない | boundary だけでは NotRun。`mise run test-formal` は 50/50 Pass、proof は runner elapsed 336.099s・exit 15 で外部停止 |
| SV659-S4-D2 | solver input の切り分け | GOTO pretty-name map の補助抽出 | proptest-only code と illegal-transition error construction の有無を evidence 化する | cfg-only map は proptest 0・fmt 738・format 39・alloc 1109。再設計後は total 1603・fmt 42・format 0・alloc 618。補助証拠であり canonical = mise |
| SV659-S4-K4 | K-RJ-04 selective proof | `KANI_PACKAGE=synvelis-recording KANI_HARNESS=session_transitions_exhaustive KANI_JOBS=1 mise run test-formal-kani` | 4×4・3 forward edge・acceptance gate oracle を弱めず `VERIFICATION:- SUCCESSFUL` | Pass。0/269 failed（4 unreachable）、Verification Time 5.1956944s、runner 30.248s、shell 32s、harnesses_matched=1 |
| SV659-S4-O1 | oracle 非弱化 | diff と test/proof の確認 | 全 16 pair、`legal_transition`/`require_transition` 一致、3 edge、acceptance gate、製品実装呼出しを維持する | Pass。harness 名・4×4・acceptance gate・unwind(8)・製品実装呼出しを維持。error text は proptest で `format!("{from:?} -> {to:?}")` と一致確認 |
| SV659-S4-N1 | 非回帰レーン | `mise run test-formal`、`mise run check synvelis-recording`、`mise run lint synvelis-recording`、`mise run test synvelis-recording` | exit 0 | すべて Pass。exit 0 |
| SV659-S4-N2 | fmt lane | `mise run fmt-check` | exit 0 | Fail（環境/工具制約）。Windows 長パスで `os error 206`。補助 `mise exec -- cargo fmt -p synvelis-recording -- --check` は exit 0 |

## slice 4 oracle detail

- K-RJ-04 の Pass は `SessionState` 4×4 pair と acceptance gate の有限全域だけを示す。recording workflow、crash recovery、永続化 ordering、製品全体の証明ではない。
- `require_transition` の公開契約は変えていない。illegal pair の error payload は従来どおり `"{from:?} -> {to:?}"` の文字列であり、生成方法を finite static lookup に変えただけである。proptest はこの文字列一致を直接検査する。
- proptest-only code を `cfg(not(kani))` で外すのは test-only の codegen boundary である。通常 lane の 15 件の recording Property/Example Test は残り、最終 `mise run test-formal` は gateway 35/35・recording 15/15 で Pass した。
- peak memory は runner が RSS を計測しないため unmeasured とする。full cause classifier も未実装であり、cause class は raw output、GOTO symbol map、実行観測から evidence 側で記録する。

## slice 4 結果の正本

selective proof invocation は `evidence/sv659/formal-proof-runs.jsonl`、raw output は `evidence/sv659/slice4-krj04-session-transitions-exhaustive.txt`、cfg-only 対照は `evidence/sv659/slice4-krj04-cfg-only-experiment.txt`、GOTO symbol 補助抽出は `evidence/sv659/slice4-krj04-goto-symbols-cfg-only.txt` / `evidence/sv659/slice4-krj04-goto-symbols-redesigned.txt` とする。人間向けの完全な記録は `evidence/sv659/verification.md` に記録する。

## slice 5 K-RJ-01 replay classification boundary の検証 matrix

slice 5 は K-RJ-01 `replay_journal_contract_bounded` だけを対象に、現行 harness の baseline、cause 切り分け、proof boundary/製品内部構造の再設計、最終 selective proof、非回帰レーンを行った。K-RJ-02、K-GJ-01、Authorization、Recovery ordering、full lane は対象外である。

| ID | 対象 | 方法 | Expected | 結果 |
| --- | --- | --- | --- | --- |
| SV659-S5-B1 | 現行 K-RJ-01 baseline | `KANI_PACKAGE=synvelis-recording KANI_HARNESS=replay_journal_contract_bounded KANI_JOBS=1 mise run test-formal-kani` を shell timeout wrapper 付きで実行 | raw output・matched harness・終了形を記録し、timeout を Pass と混同しない | NotRun/cause class `solver`。360s wrapper で runner 356.808s・exit 124、420s wrapper で runner 418.234s・exit 124。`VERIFICATION:- SUCCESSFUL` なし |
| SV659-S5-D1 | cost 切り分け | GOTO symbol map、trip-count cap、flat decode、valid-frame cap、CRC small-input path の段階的対照 | oracle・入力領域・製品 `replay_journal` 呼出しを弱めず支配因を絞る | open outer loop だけでは不足。固定 offset decode、最小 valid frame 45 byte に基づく short-input frontier、4-bit small CRC、`unwind(40)` まで絞ったが solver 未完了 |
| SV659-S5-K1 | 再設計後 K-RJ-01 selective proof | 同上 canonical invocation を最終 code head 相当で実行 | `VERIFICATION:- SUCCESSFUL`・runner pass・exit 0・matched=1 | NotRun/cause class `solver`。runner elapsed 354.804s、shell 364s、wrapper exit 124、cargo-kani exit 143、harnesses_matched=1。`VERIFICATION:- SUCCESSFUL` なし |
| SV659-S5-O1 | oracle 非弱化 | diff・proptest・canonical test の確認 | ≤44 byte 任意 byte、prefix/seq/CleanEnd/prefix 再 replay oracle、全 StopReason 到達可能性、unwinding assertion を維持 | Pass。入力長・byte 内容を絞らず、prefix 再 replay を残し、`cfg(kani)` 製品差し替えなし。`unwind(40)` は CRC 対象最大 38 byte の上界に対する余裕付き境界 |
| SV659-S5-N1 | 非回帰レーン | `mise run test-formal`、`mise run check synvelis-recording`、`mise run lint synvelis-recording`、`mise run test synvelis-recording` | exit 0 | すべて Pass。exit 0 |
| SV659-S5-N2 | fmt lane | `mise run fmt-check` | exit 0 | Fail（環境/工具制約）。Windows 長パスで `os error 206`。補助 `mise exec -- cargo fmt -p synvelis-recording -- --check` は exit 0 |

## slice 5 oracle detail

- K-RJ-01 は引き続き Required proof 未完了である。shell exit 124、runner verdict `fail`、cargo-kani exit 143 は外部 timeout 停止を示し、product oracle failure ではない。反例と unwinding assertion failure は出力されていない。
- 44 byte 以下では全 `StopReason` が到達可能だが、最小 valid frame は Finalize の 16+25+4=45 byte なので、valid record decode 成功、非空 verified records、Chunk allocation、cap、長大 stream、FS recovery はこの proof の保証外である。
- 再設計は製品 wire format、公開 `replay_journal` 契約、CRC32 の意味、分類優先順位を変えない。short-input frontier は 45 byte 未満で valid record が存在しない wire invariant の責務分離であり、45 byte 以上は general replay を使う。
- `crc32_small` は small input で同じ CRC32 を計算する 4-bit table 実装であり、`cfg(kani)` 限定の製品差し替えではない。大入力では従来の 256-entry table path を使う。
- peak memory は runner が計測しないため unmeasured。観測 sample では再設計後の CBMC RSS は baseline 対比で低下したが、疎な sample を peak とは記録しない。

## slice 5 結果の正本

selective proof invocation は `evidence/sv659/formal-proof-runs.jsonl`、baseline raw output は `evidence/sv659/slice5-krj01-baseline-replay-journal-contract-bounded.txt` / `slice5-krj01-baseline420-replay-journal-contract-bounded.txt`、最終 raw output は `evidence/sv659/slice5-krj01-replay-journal-contract-bounded-final.txt`、対照実験と canonical lane は同じディレクトリの `slice5-*.txt` を正本とする。人間向けの完全な記録は `evidence/sv659/verification.md` に記録する。

## slice 6 K-RJ-02 round-trip boundary の検証 matrix

slice 6 は K-RJ-02 recording encode/replay round-trip だけを対象にした。K-RJ-01、K-GJ-01、Authorization、Recovery ordering、full lane は対象外である。

| ID | 対象 | 方法 | Expected | 結果 |
| --- | --- | --- | --- | --- |
| SV659-S6-B1 | 現行 K-RJ-02 baseline | `KANI_PACKAGE=synvelis-recording KANI_HARNESS=encode_replay_roundtrip_bounded KANI_JOBS=1 mise run test-formal-kani` | 終了形を分類する | NotRun/cause class `infrastructure`。runner 575.481s・shell 577.190s。`CBMC failed with status 15`。反例なし |
| SV659-S6-D1 | boundary 再設計 | fixed-size frame の固定位置 write と kind 別 harness 分割 | wire format・全固定 field symbolic・seq0・oracle を維持 | Pass。製品 `encode_record`/`replay_journal` 直接呼出し、`cfg(kani)` 製品差し替えなし。2 shard は元の kind 選択を覆う |
| SV659-S6-K1 | Checkpoint shard | `KANI_PACKAGE=synvelis-recording KANI_HARNESS=encode_replay_roundtrip_checkpoint_bounded KANI_JOBS=1 mise run test-formal-kani` | SUCCESSFUL・runner pass・exit 0・matched=1・VT ≤300s | Pass。0/1521 failed（35 unreachable）、VT 154.95334s、runner 201.913s、shell 206.331s |
| SV659-S6-K2 | Finalize shard | `KANI_PACKAGE=synvelis-recording KANI_HARNESS=encode_replay_roundtrip_finalize_bounded KANI_JOBS=1 mise run test-formal-kani` | 同上 | Pass。0/1521 failed（34 unreachable）、VT 211.01071s、runner 258.253s、shell 263.744s |
| SV659-S6-N1 | 非回帰レーン | `mise run test-formal`、`check`、`lint`、`test`（いずれも synvelis-recording 対象） | exit 0 | すべて Pass |
| SV659-S6-N2 | fmt lane | `mise run fmt-check` | exit 0 | Fail（環境/工具制約）。`os error 206`。補助 `mise exec -- cargo fmt -p synvelis-recording -- --check` は exit 0 |

## slice 6 oracle detail

2 shard は Checkpoint/Finalize の bool 選択を分割したもので、一方の kind を落としていない。全固定 payload field は symbolic、seq0、CleanEnd、1 record、seq 0、exact payload equality を維持する。Pass は固定長 kind・seq0・単一 record の内側だけであり、Chunk、`Vec<JournalSpan>`、可変長、複数 record、cap、任意 corrupted stream、FS recovery へ転用しない。peak memory は unmeasured。

## slice 6 結果の正本

`evidence/sv659/formal-proof-runs.jsonl`、`slice6-krj02-baseline-encode-replay-roundtrip-bounded.txt`、`slice6-krj02-finalhead-checkpoint.txt`、`slice6-krj02-finalhead-finalize.txt`、`slice6-final-*.txt`、および `evidence/sv659/verification.md` を正本とする。

## slice 7 K-GJ-01 replay classification boundary の検証 matrix

slice 7 は K-GJ-01 `replay_contract_bounded` だけを対象に、現行 harness の baseline、cause 切り分け、coverage-preserving 再設計の可否判断、最終 selective proof、非回帰レーンを行った。K-RJ-01/K-RJ-02、Authorization、Recovery ordering、full lane は対象外である。

| ID | 対象 | 方法 | Expected | 結果 |
| --- | --- | --- | --- | --- |
| SV659-S7-B1 | 現行 K-GJ-01 baseline | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=replay_contract_bounded KANI_JOBS=1 mise run test-formal-kani` を shell timeout wrapper 付きで実行 | raw output・matched harness・終了形を記録し、timeout を Pass と混同しない | NotRun/cause class `solver`。runner 358.582s・shell 360s・wrapper exit 124・cargo-kani exit 143。`VERIFICATION:- SUCCESSFUL` なし |
| SV659-S7-D1 | cost 切り分け | 長さ帯/先頭 CRC 到達の input-domain partition 草案と、fixed-offset parse、short-input frontier、small CRC、proptest-only code 除外の対照を `len00_19` で実行 | oracle・入力領域・製品 `replay` 呼出しを弱めず支配因を絞る | 最も簡単な `len00_19` 域でも各対照が 180〜240s shell timeout。支配因は未確定だが input-domain partition だけでは不足。proof を通せない再設計は最終コードに残さない |
| SV659-S7-K1 | 最終 head 相当の K-GJ-01 selective proof | 同上 canonical invocation を実行 | `VERIFICATION:- SUCCESSFUL`・runner pass・exit 0・matched=1 | NotRun/cause class `solver`。runner 358.64s・shell 361s・wrapper exit 124・cargo-kani exit 143・harnesses_matched=1。`VERIFICATION:- SUCCESSFUL` なし |
| SV659-S7-O1 | oracle 非弱化 | diff と対照実験の coverage map を確認 | ≤44 byte 任意 byte、prefix/seq/CleanEnd/prefix 再 replay oracle、zero-length valid frame、非空 valid records、製品 `replay` 呼出し、unwinding assertion を維持 | Pass（設計判断）。shard 草案は元領域を覆う分割だったが、完走しないため採用せず、最終製品/harness は baseline と同一。oracle weakening は導入していない |
| SV659-S7-N1 | 非回帰レーン | `mise run test-formal`、`mise run check synvelis-gateway`、`mise run lint synvelis-gateway`、`mise run test synvelis-gateway` | exit 0 | すべて Pass。exit 0。`mise run test-formal` は gateway 35/35・recording 15/15 |
| SV659-S7-N2 | fmt lane | `mise run fmt-check` | exit 0 | Pass。exit 0 |

## slice 7 oracle detail

K-GJ-01 は引き続き Required proof 未完了である。shell exit 124、runner verdict `fail`、cargo-kani exit 143 は外部 timeout 停止を示し、product oracle failure ではない。反例と unwinding assertion failure は出力されていない。gateway の最小 valid frame は 20 byte（16 byte header + 0 byte payload + 4 byte crc）なので、≤44 byte proof が Pass した場合でもその保証は zero-length valid frame と一部の非空 valid records を含む ≤44 byte stream の内側だけである。44 byte 超、`MAX_PAYLOAD`/cap、可変長大 payload、file journal、FS recovery、Authorization、製品全体へ転用しない。

`len00_19` が完走しなかったことは、CRC、replay loop、dynamic `Vec<JournalRecord>` allocation/copy、prefix 再 replay のどれが支配因かを確定しない。CBMC は symbolic branch を単純に全除去しないためである。次の coverage-preserving 分解は input-domain partition だけでなく、replay/parse/allocation/prefix 再 replay の責務分離を検討する必要がある。製品 CRC32 は最終的に変更していないため、M-GJ-CRC の既存 mutation 証拠は現行実装に対して有効である。

## slice 7 結果の正本

selective proof invocation は `evidence/sv659/formal-proof-runs.jsonl`、baseline raw output は `evidence/sv659/kgj01-baseline-replay-contract-bounded.txt`、最終 raw output は `evidence/sv659/kgj01-final-replay-contract-bounded.txt`、対照実験は `evidence/sv659/kgj01-exp-*.txt`、非回帰レーンは `evidence/sv659/kgj01-canonical-nonproof.txt` を正本とする。人間向けの完全な記録は `evidence/sv659/verification.md` に記録する。

## slice 8 Authorization boundary の検証 matrix

| ID | 検証 | 判定条件 | 結果 |
| --- | --- | --- | --- |
| SV659-S8-D1 | JSON 構造と参照（補助） | 21 ID が inventory と一対一で対応し、必須列・9 領域・四層・参照先が揃う | Pass |
| SV659-S8-D2 | 対象ファイル（補助） | lease 内の 5 ファイルのみが変更対象。別作業の untracked ファイルを含めない | Pass |
| SV659-S8-V1 | 既存 Property/Example lane | `mise run test-formal` が exit 0。Authorization proof とは別判定 | Pass（35 + 15 件） |
| SV659-S8-V2 | workspace fmt | `mise run fmt-check` が exit 0 | Fail（Windows `os error 206`） |
| SV659-S8-V3 | hooks | `mise exec -- prek run --all-files` が exit 0 | Pass |
| SV659-S8-F1 | Authorization Required BE・新規 mutation | production seam に接続し、bound 内の成功側の到達と負例検出後の復元を記録 | NotRun（後続 slice） |
| SV659-S8-F2 | ordering model・既存 Kani 全件 | この slice の対象外 | Unsupported / NotRun |

コマンド・OS・exit の正本は [slice 8 の証跡](../../evidence/sv659/verification.md#slice-8--実行結果) とする。

## slice 8 Authorization boundary oracle

[機械可読 matrix](../../evidence/sv659/authorization-boundary-matrix.json) の schema は `syn.sv659.authorization-boundary-matrix/v1` である。`rows` の `property_id` は既存 inventory の 21 ID を一度ずつ含む。`existing_test` は inventory の test 名と実ファイルに一致する。`property_group` と `primary_layer` は主対象を示し、`connection_profiles` は同じ ID を層間接続から逆引きする。bind/Operation と外部依存に新しい Property ID は付けない。

各行には `property_id`、`property_group`、`primary_layer`、`subject`、`input_state_domain`、`included_dependencies`、`excluded_dependencies`、`assumptions`、`bounds`、`abstractions`、`required_assurance_kind`、`classification`、`classification_reason`、`residual_risks`、`independent_oracle`、`production_connection_conditions`、`execution_budget`、`execution_trigger`、`rerun_method`、`pure_extraction`、`docs_refs`、`test_spec_refs` を置く。`pure_extraction` は `target`、`status`、`seam`、`production_connection`、`blockers`、`fallback_method` を区別する。`extractable` は実装済みを意味しない。`blocked` は subject 全体の直接抽出が不可、`not_required` は当該 Property 専用の抽出を要求しない。予算と再実行入口はトップレベル定義を ID で参照する。文書参照はリポジトリ相対パスと Markdown 見出しの完全一致で照合する。

Wire の期待値は製品の forbidden 表を読み取って作らない。独立した契約 literal を製品表の subset として pin し、製品側の追加は許す。受理 model も test-local であり、受理から model 適合への片方向だけを主張する。認可結果は独立した契約 reason、stage・approval・欠陥 fixture の期待値、および消費の前後差分を比較する。公開 API 同値性には独立した twin rig を使うが、同じ誤りを共有する可能性は独立期待値を持つ GP-P04/P05 で補う。

後続の接続検証は `parse`、`Gateway::bind` と adapter metadata、`GrantPolicy` の公開 decision、store/oracle/clock の順に対象を区別する。`try_consume_apply` の呼出し有無とカウンタ差分は別々に観測する。局所 proof に接続できない serde・adapter・外部依存は PT/conformance に残す。既存の M-WIRE-TOKEN、M-POL-DENY-ORDER、M-POL-BUDGET は historical PT mutation であり、新しい proof の検出能力には転用しない。

`Required` / `Required候補` / `Deferred BE` / `PT十分` は保証要求の分類で、`Pass` / `Fail` / `NotRun` / `Unsupported` は実行結果である。予算は事前制約であり実績ではない。production helper、同一実装への接続、独立 oracle、到達する正例、mutation/revert/post-revert が揃わなければ、局所 BE が通っても上位契約は証明済みとしない。

## slice 9 Authorization wire scan oracle

| Property | 独立 oracle | 公開 `parse` の接続 |
| --- | --- | --- |
| GW-P01 | 独立リテラル 13 + 5 キーの全 singleton を含む。製品表との完全一致は要求しない | `documented_forbidden_lists_stay_in_product` が subset を確認 |
| GW-P04 | authority ビットがあれば `Authority` と先頭の一致キー | `authority_fields_rejected` が生成した JSON 値で分類と field echo を確認 |
| GW-P05 | authority がなく implicit ビットがあれば `ImplicitTarget` と先頭の一致キー | `implicit_target_fields_rejected` が生成した JSON 値で分類と field echo を確認 |
| GW-P06 | 両ビット集合が非空なら authority が優先。両方空なら `None`。四つの分類入力の到達も確認 | `authority_precedes_implicit_target` が両方の値を生成して分類と field echo を確認 |

harness は独立リテラルに対する完全一致でキーの有無を production `scan_top_level_keys` に返す。期待キーは該当 mask の最下位 set bit から求める。両 mask は上位ビットを切り落とし、仮定で入力を除外せず `2^18` 部分集合を扱う。値は helper に渡さない。実 `Map` との接続では、`valid_request_with_forbidden_keys_in_args_is_accepted` が有効な公開入力の受理と `args` の保持を確認する（GW-P07 の接続回帰であり、この BE の保証外）。

対象外は任意キー集合、raw JSON の重複キーと深さ、allocation、internally tagged enum 変換、nested allow-list、`args` の意味論である。再実行・結果・変異の判定は [slice 9 の証跡](../../evidence/sv659/verification.md#slice-9-authorization-wire-scan) を参照する。

`M-WIRE-SCAN-ORDER` は production helper の二つの走査順だけを逆転する。両クラスが存在する場合も拒否するが、誤った分類と field を返す。変異時は選択 Kani の期待値比較が Fail（exit 1）、公開 PT `wire::authority_precedes_implicit_target` も Fail（exit 101）。変異の復元は code head との diff が空であることと同じ選択レーンの再実行で判定する。この負例は oracle の検出能力を示すが、保証範囲は広げない。

| 検証 | 結果 |
| --- | --- |
| GW-P01/P04/P05/P06 の Required BE | Pass。復元後 1 harness、0/271 failed、4/4 到達、79.09208 秒 |
| 公開 `parse` と独立 subset PT | `mise run test-formal` Pass（gateway 36 件・recording 15 件）。選択 PT は復元後も Pass |
| GW-P06 の変異対照 | Killed。二つの選択レーンが変異時に Fail し、復元後に Pass |

## slice 10 GrantPolicy の検証

| Property | 局所判定で比較する独立 oracle | 公開入口への接続 |
| --- | --- | --- |
| GP-P01 | 取得済み task/permit の 48 入力と grant binding の 30 入力を、principal・project・期限または binding の関係表で照合する。別 allocation の同値入力を含む。 | 16 欠陥を各生成 spine で全 8 stage の `decide` と `evaluate_commit` に渡す。`no applicable authorization`、消費呼出し 0、存在する grant の消費差 0 を照合。 |
| GP-P02/P03 | caller、ID、版の 8 関係を真理値表で分類する。descriptor が一致した human と agent の継続先を区別。 | `decide` / `evaluate_effects` で全 8 stage と effects なし/空/unsupported を照合し、`evaluate_commit` でも分類と消費呼出し 0 を確認。 |
| GP-P12 | permissions/data-access の型付き集合述語を独立な 2-bit 集合モデルと照合する。capability は production shell が呼ぶ typed membership core を、同一 ID の要求版・異版を持つ有限 iterator 射影の全 4 subset で照合する。順序判定は期限・epoch の境界表と三つの述語の全結果を入力とし、契約順で最初の理由と短絡を照合する。 | `decide(RequestApply)` と `evaluate_commit` で六つの単独欠陥と後続欠陥が重なる五つのケースを各生成 spine で照合し、契約 reason、消費呼出し 0、消費差 0 を確認。capability の実 `BTreeSet` shell は全 4 行の deterministic test で接続する。 |

集合 harness は実 `CapabilityRef`、`PermissionSet`、`DataAccessSet` を production の述語または production shell が呼ぶ typed core に渡す。mask は入力の構成と独立 oracle にだけ使う。順序 harness は三つの述語の結果を全組合せで渡し、集合判定自体は各集合 harness が検査する。capability proof が検査するのは有限 iterator 射影の membership core であり、`BTreeSet` 構築・node 探索・iterator 完走は対象外、実 shell 接続は deterministic test とする。各 harness は拒否と継続の両方を cover する。

GP-P01 の lookup 合成と一律拒否、および GP-P12 の集合述語から公開拒否・非消費までの合成は Kani では証明せず、公開 PT で検査する。`M-GP-DESCRIPTOR-HUMAN-ORDER` は descriptor 照合より前に human を受理させる。`M-GP-DIMENSION-ORDER` は permissions より先に data-access を評価する。`M-GP-CAPABILITY-VERSION-BLIND` は capability membership を ID のみ比較へ変える。いずれも局所 Kani と公開/接続 test で検出し、復元後に再実行する。再実行コマンドは [形式検証仕様](../specs/formal-verification.md#6-execution-and-budget) を参照する。

## slice 11 GrantPolicy の budget 消費

| Property | 局所判定で比較する独立 oracle | 公開入口への接続 |
| --- | --- | --- |
| GP-P04 | 8 stage × 3 approval × preflight 枯渇 bool の全 48 入力で、`DelegatedApply` の `Commit` だけが対象 grant の `ConsumeApplyUnit` になることを真理値表で照合する。store 遷移は revoked・期限境界・epoch 境界・budget `None/0..=6`・consumed `0..=7` の有限射影で、成功なら次値が現在値 + 1、拒否なら遷移なしと照合する。`None` と finite budget を 4 回試行する列で、finite budget が exact に飽和し、`None` が bounded 末尾まで進むことを照合する。 | `evaluate_commit` が成功した場合だけ観測 store で消費呼出し 1・counter +1 を照合する。budget 枯渇は Deny `apply budget exhausted`、呼出し 1・counter 差 0 とする。再試行が無限に通らないことを有限 budget で確認する。 |
| GP-P05 | 同じ 48 入力で、`RequestApply` の preflight Deny/Permit、approval-required、Suggest Deny、非 commit stage の Permit がいずれも `ConsumeApplyUnit` でないことを照合する。 | 全 stage の `decide` / `evaluate_effects`、preflight、commit の Deny 経路で消費呼出し 0 または counter 差 0 を spy store で照合する。 |

消費失敗時の理由は、最初の decision 読取りに残った古い record ではなく、`try_consume_apply` が false を返した後の fresh read から選ぶ。接続 test は atomic spend 直前に revoke・epoch advance・budget exhaustion を注入し、revoked → expired → superseded → budget-exhausted fallback の優先順位を照合する。期限は dimension check では inclusive-live、spend 時点では expired になる clock を使い、stale snapshot では検出できない fresh read を区別する。

`M-GP-STAGE-NONCOMMIT-SPEND` は、preflight `RequestApply` の `DelegatedApply` 成功分岐を消費要求へ変える。選択 Kani harness `policy::proofs::stage_consumption_request_bounded` と公開 PT `preflight_and_deny_never_spend` が Fail になることを確認し、完全 revert 後に同じ選択レーンと PT を再 Pass させる。この負例は GP-P05 の oracle が非 commit 消費を検出できることを示すが、認可全体や durable ordering の保証には拡大しない。

対象外は `None` budget の全 `u64` 飽和加算、durable 記録との順序、project commit/revoke fence、crash・並行 commit、Recovery model、bind/serde/外部依存 conformance である。これらは別境界に残し、本 slice の bounded Pass で代替しない。

## slice 12 Authorization bind / external dependency conformance

本 slice は新規 Kani proof を追加せず、公開 PT/conformance と selective regression を同期する。verdict は Required/Deferred/PT十分 の assurance 分類と独立に実行結果 Pass/Fail/NotRun/Unsupported で記録し、timeout を Pass にしない。

| 対象 | 独立 oracle | 公開入口への接続 |
| --- | --- | --- |
| bind positive | fixture 3 件（transport/add-note/create-source）について、principal・origin・adapter、descriptor 由来 domain、typed target、consistency、input schema、task/grant ref を handwritten literal table で照合する。wire の task/grant 文字列は lookup key であり authority ではない。 | 実 `Gateway::parse_wire` → `Gateway::bind` に trusted `FixtureAdapter` identity を渡し、`OperationRequest` getter の観測だけを比較する。 |
| bind negative/fail-closed | wrong resource kind、target shape mismatch、domain 不適合 consistency、schema violation、empty lookup key を independent expectation table で typed error へ対応付ける。 | 実 parse→bind が対応する `GatewayError` で拒否し、partial OperationRequest を作らないことを確認する。negative-only verdict にはしない。 |
| dependency trace | user/proactive 正例、missing task、dead permit、revoked grant、spend failure、preflight の script ごとに store/oracle/clock event の完全列を handwritten で定義する。`try_consume_apply` 呼出しと counter 差分は別々に観測する。 | `GrantPolicy::evaluate_commit` / `decide` を instrumented production seam で実行し、短絡、lazy epoch、exact resource lookup、atomic spend、失敗時 fresh re-read、preflight 非消費を照合する。 |
| store equivalence | miss/hit、issue/revoke task/permit/grant、epoch advance、consume success、revoked/expired/superseded/budget-exhausted failure の小さい順次 script と観測 state を store 実装に依存しない文字列表で定義する。 | `InMemoryPolicyStore` と `FilePolicyStore` の trace/state を比較し、file store は reopen 後にも同じ observable state を返すことを確認する。 |
| project oracle / clock | 小さい project fixture の project/source/clip facts、owner/range/related、unknown/project mismatch を handwritten expectation と独立 twin `StaticOracle` で定義する。`ManualClock` は script 位置完全一致、`SystemClock` は型統合 smoke のみ。 | `ProjectOracle::facts` と `PolicyClock::now` の public seam で照合する。時計源の単調性は主張しない。 |

mutation は `M-SV659-FILE-CONSUME-SKIP` とし、`FilePolicyStore::try_consume_apply` が durable `Consume` append をスキップする。conformance lane が observable state/trace の不一致または reopen 後の消費欠落を検出することを確認し、完全 revert・diff zero・post-revert Pass を残す。この mutation は oracle の検出能力証拠であり、assurance kind を引き上げない。

対象外は FS crash、append/fsync fault、並行 revoke/commit、project fence、durable ordering、Recovery model、scope/effects exact bounded proof、Dynamic/Snapshot scope 全域、transport 認証、実 executor、時計源の単調性である。selective regression 3 件は既存 proof の再実行証拠であり、本 slice の conformance を新しい形式証明へ拡大しない。


## slice 13 Exact scope/effects proof

| ID | 対象 | 入力境界 | 独立 oracle / 接続 | 判定 |
| --- | --- | --- | --- | --- |
| S13-P08-MEMBER | Exact membership | 2 resource の空/member/non-member/both subset | `exact_resource_membership` の handwritten truth table | member のみ true |
| S13-P08-FACT | Known/Unresolved coverage | Known flag × membership boolean の 4 行 | `exact_fact_coverage` truth table | Known member のみ coverage |
| S13-P10-EFFECTS | scoped effects ordering | resource 最大2、transfer 0/1、正例＋unsupported/read/write/delete/create/disclosure/transfer 欠陥 | coverage/create/class closure の呼出し回数を含む handwritten truth table | unsupported → resource → create → class/transfer、lazy short-circuit |
| S13-CONTAINER | production `BTreeSet` shell | membership 4 行＋Known/Unresolved 合成 | `exact_resource_btree_shell_matches_bounded_truth_table` | shell が射影と一致 |
| S13-PUBLIC | 公開 `evaluate_effects` | covered read + Exact 外 write、RequestApply/Commit | `effects_uncovered_write_denies_exact_scope` | `target outside grant scope` |
| S13-PREPARED | 実 prepared effects metadata |公開 `synvelis.operation.prepare` の clip mute | recording authorizer に実 `PreparedEffects`/facts oracle、retained record と独立期待表 | provisional/derived 2 回、write metadata と emission が一致 |

unsupported effect は prepare が derivation completeness を先に拒否するため authorizer 経由の real prepared effects では到達しない。disclosure は `authorize_emission` の実呼出しで接続し、provider transfer は現行 derivation が emit しないため Unsupported とする。`BTreeSet` internals/iterator completeness、Dynamic/Snapshot、related closure、GP-P09、effects 導出全域は対象外である。


## slice 14 create target defects proof

| ID | 対象 | 入力境界 | 独立 oracle / 接続 | 判定 |
| --- | --- | --- | --- | --- |
| S14-P09-AXIS | pure create axis ordering | `create_within` 有無 × 親 Known × 親許可 × kind 許可。親集合は空/対象/別/両方、kind 集合は空/Source/Clip/両方の有限射影。placement は proof では required=false に固定 | `create_axis_denial` の handwritten truth table と closure probe 順 | missing → unresolved → parent → kind、lazy short-circuit、正例到達 |
| S14-KIND-CONTAINER | production `BTreeSet<ResourceKind>` shell | 空/Source/Clip/両方 | `resource_kind_btree_shell_matches_bounded_truth_table` | shell が typed iterator 射影と一致 |
| S14-PUBLIC-TARGET | 公開 `evaluate_commit` create target | 4 defect＋正例、budget 1 | `create_target_public_matrix_fail_closed_without_budget` / `create_target_positive_consumes_commit_budget` | defect は opaque reason・budget 非消費、正例は 1 unit 消費 |
| S14-PUBLIC-EFFECT | 公開 `evaluate_effects` typed `CreateEffect` | 有効 target preflight 後の Source/Clip 2 行 | `create_effect_public_path_matches_target_axis_contract` | effect-based create が同じ production axis を通る |
| S14-PLACEMENT-MISSING | placement required の missing range | public fixture create source（placement args なし） | `create_target_missing_required_placement_denies_without_budget` | fail-closed・budget 非消費 |

mutation は `M-SV659-CREATE-KIND-SKIP` とし、production `create_axis_denial` の kind 欠陥分岐を除去する。選択 Kani harness `policy::proofs::create_target_defects_bounded` と公開 conformance `create_target_public_matrix_fail_closed_without_budget` が Fail になること、完全 revert 後に両方が Pass になることを確認する。負例は oracle の検出能力証拠であり、保証範囲を拡大しない。

対象外は `BTreeSet` internals/iterator completion、Dynamic/Snapshot scope、related closure、placement 全形態、range 端点・型不一致、args-derived/typed placement の全データ接続、実 project 作成後状態、executor、Recovery ordering である。現行 public fixture は placement args を持たず unknown field を拒否するため、malformed placement args の public bind 注入は Unsupported とする。

## slice 15 K-RJ-01 exact-length decomposition の検証 matrix

slice 15 は K-RJ-01 の coverage-preserving 分解だけを対象にする。K-GJ-01、Recovery ordering、gateway proof、full lane は対象外である。

| ID | 対象 | 方法 | Expected | 結果 |
| --- | --- | --- | --- | --- |
| SV659-S15-D1 | 動的 slice 長の cost 切り分け | monolithic、dynamic complete-frame、exact len/payload、symbolic trailing の selective probe | timeout を Pass にせず最小未完走境界を記録する | monolithic/dynamic len は NotRun/cause class `solver`、exact len44 は Pass。symbolic trailing len40..44 は NotRun |
| SV659-S15-K1 | exact-length matrix | `KANI_PACKAGE=synvelis-recording KANI_HARNESS=replay_exact_len KANI_JOBS=1 mise run test-formal-kani` | len00..44 の 45 harness が全て `VERIFICATION:- SUCCESSFUL`・failed checks 0・VT≤300s | 実施結果は evidence/sv659/verification.md |
| SV659-S15-K2 | class 別 StopReason oracle | `KANI_PACKAGE=synvelis-recording KANI_HARNESS=replay_len KANI_JOBS=1 mise run test-formal-kani` | 空/header/bad magic/bad version/cap/torn/complete/zero-length/max payload shardが Pass | 実施結果は evidence/sv659/verification.md |
| SV659-S15-O1 | oracle 非弱化 | diff・proptest・concrete branch test | byte 内容を任意に保ち、prefix 再 replay を残し、zero-length frame の CRC→seq→shape 分類を pin する | Pass。`short_complete_frame_classification_branches` を追加 |
| SV659-S15-M1 | mutation/負例 | short replay の seq 分類変異を適用し、公開 test / selective Kani で検出後 byte-for-byte revert | mutant は Fail、復元後は Pass、revert diff zero | 実施結果は evidence/sv659/verification.md |
| SV659-S15-N1 | 非回帰レーン | `mise run test-formal`、`mise run check synvelis-recording`、`mise run lint synvelis-recording`、`mise run test synvelis-recording` | exit 0 | 実施結果は evidence/sv659/verification.md |

zero-length payload frame は valid record ではない。payload 0 byte の frame は wire 上 complete になり得るが、どの kind の payload shape でもないため、CRC が正しく seq 0 でも `BadLength` でなければならない。非空 verified records に対する prefix 再 replay、Chunk allocation、複数 record、44 byte 超はこの slice の保証外に残す。

## slice 16 K-GJ-01 gateway replay decomposition の検証 matrix

gateway の zero-length payload frame は、CRC と seq が正しければ valid record である。最小 frame は20 byteで、recording の slice15 のように records を常に空と仮定しない。全45 shard の Pass を取得していないため K-GJ-01 は Required / NotRun とする。

| ID | 対象 | 方法 | Expected | 結果の正本 |
| --- | --- | --- | --- | --- |
| SV659-S16-D1 | 未完走境界 | fixed44全契約、初回 replay 単独、進行上限、固定 prefix の selective probe | 外部停止と反例/内部停止/OOMを区別し、VT未取得を成功にしない | slice16-cost-mutation-matrix.json。各 probe は300秒外部停止で NotRun、CBMC内部段階は未確定 |
| SV659-S16-K1 | 長さ45分割 | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=replay_exact_len KANI_JOBS=1 mise run test-formal-kani`。部分選択は `replay_exact_len0`、`replay_exact_len1`、`replay_exact_len20_bounded` 等 | 各 shard で元の oracle・records 同一性、failed=0、SUCCESSFUL、VT≤300s | slice16 matrix の45行。定義上の coverage と実証済み領域を分離する |
| SV659-S16-O1 | class / payload00 oracle | `KANI_HARNESS=replay_class_`、必要に応じ個別選択 | malformed header、cap超過 length、torn payload、payload00/payload24/最小frame2件の独立分類を pin | raw output と各 harness の個別 verdict。classを全域 proof に転用しない |
| SV659-S16-P1 | production progress | 最小 frame 0/1/2/3/32件の独立 fixture、末尾0/1/15/16 byte | 最大受理件数の後にも CleanEnd/TornTail/BadMagic を分類する。seq/payload/prefixを保持 | `minimum_frames_leave_a_terminal_classification_attempt` と `payload00_classification_and_nonempty_prefix` |
| SV659-S16-R1 | K-GJ-02/03 回帰 | 個別 `KANI_HARNESS=encode_replay_roundtrip_bounded` / `nonzero_seq_is_gap_bounded`、package gateway・jobs1 | 既存 bound のまま SUCCESSFUL、failed=0、VT≤300s | slice16 raw output / ledger |
| SV659-S16-M1 | mutation / revert | production seq 判定反転。native oracle と payload00 Kani を実行し、byte-for-byte復元、post-revert再検証 | mutant は Fail、復元 hash 一致、post-revert は Pass。未完走なら killed としない | mutation-runs.jsonl と slice16 evidence |
| SV659-S16-N1 | 正規 native lane | fmt-check、check/lint/test gateway、test-formal、prek | 各 exit/verdict を記録する。fmt-check の Windows os error206 は package fmt で補足 | slice16 final receipts。GUI/外部接続はこの変更では NotApplicable |

wall-clock は compile/loading を含み、Verification Time と分ける。memory は1秒採取 RSS tree sumで、正確な peak と偽らない。局所 Pass の対象 SHA/source hash を残し、K-GJ-01 全域の Sync Commit は更新しない。44 byte超・cap近傍の有効 payload・file/FS/recovery・Authorization は保証外で、他の blocking row は本 slice の結果で完了にしない。ローカル検証は変更範囲の証拠で、統合受入は merge 後 main SHA の CI 証拠を別途必要とする。

## slice 17 K-GJ-01 先頭フレーム分割の検証 matrix

選択 proof は `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=<filter> KANI_JOBS=1 mise run test-formal-kani` で実行する。shard ごとに SUCCESSFUL、failed checks 0、300秒以内の実走を確認する。具体的な verdict と実行条件は [slice17 evidence](../../evidence/sv659/verification.md#slice-17-gateway-replay-decomposition) に記録する。

| ID | 対象 | 検証 |
| --- | --- | --- |
| SV659-S17-D1 | len20..44 の未完走境界 | 借用版と本番復元版の CBMC elapsed、RSS、外側停止理由を照合する。`replay_len43_payload23_bounded` で同じ固定フレーム形状を比較する |
| SV659-S17-K1 | 入力分割と公開 replay | `replay_partition_` を選択する。ヘッダー/長さの条件が排他的かつ完全であり、元の oracle と全 record 同一性を維持することを確認する |
| SV659-S17-R1 | 既存の回帰 | `replay_exact_len0` / `replay_exact_len1`、`replay_class_`（payload00 を含む）、`encode_replay_roundtrip_bounded`、`nonzero_seq_is_gap_bounded` を選択する |
| SV659-S17-M1 | Mutation / revert | 分類を変異させ、対象分類 oracle の失敗と復元後の再実行を記録する。復元前後の source hash を照合する |
| SV659-S17-N1 | Windows OS-L1 | fmt-check、check/lint/test gateway、test-formal、prek。fmt-check が os error 206 の場合は package fmt で補足する |

K-GJ-01 全域の Pass には 0..=44 の全入力を覆う成功結果が必要である。実走対象、完走、外側 timeout、反例、OOM および未実行を別々に記録する。

## slice 18 K-GJ-01 末尾長分割の検証 matrix

既存の正規入口は `KANI_PACKAGE=synvelis-gateway KANI_JOBS=1 KANI_HARNESS=<filter> mise run test-formal-kani`。完全な先頭フレームの filter は `trailing::pXX::tYY`。末尾が20 byte以上なら `::bad_header`、`::incomplete`、または固定第2 payload 長の `::qZZ` まで指定すると1件を選択できる。harness ごとに failed checks 0 と `VERIFICATION:- SUCCESSFUL` を確認し、CBMC の外側300秒予算を適用する。

| ID | 検証 |
| --- | --- |
| SV659-S18-D1 | `replay_len43_payload23_bounded` と `replay_len44_payload23_bounded` を選択し、固定23 byte payload で残量0と1を比較する |
| SV659-S18-K1 | 397件の [matrix](../../evidence/sv659/slice18-matrix.tsv) を照合する。各 shard の実行結果と coverage を検査する |
| SV659-S18-R1 | len00〜19、先頭拒否2件、既存 class 8件、K-GJ-02/03、Windows の正規 package/native lane と prek を記録する |
| SV659-S18-M1 | 本番 replay の短い末尾の分類を変異させる。native と固定末尾の oracle で検出を確認し、変異除去後に同じ検証を再実行する |

固定 P23 診断と class proof は補助証拠として扱う。可変長の親 shard や未実走の子 shard への Pass の転用を認めない。

## slice 19 K-GJ-01 完全フレームの結果による分割

| ID | 検証 |
| --- | --- |
| SV659-S19-K1 | [置換 matrix](../../evidence/sv659/slice19-matrix.tsv) の親2件が slice 18 で Required / NotRun であること、子の条件が親内で互いに排他的かつ網羅的であること、合計403件になることを確認する |
| SV659-S19-K2 | 正規 Kani 入口で `outcomes::p24_t00` と `outcomes::p01_t23_q03` 配下を選ぶ。各子の failed checks、成功文字列、実行時間および外側300秒予算を確認し、未完走時は観測できた原因と次の分解を記録する |
| SV659-S19-R1 | len00〜19、先頭拒否2件、既存 class 8件、K-GJ-02/03、slice 18 の代表 Pass と、Windows の package/native lane・prek の証跡を記録する |
| SV659-S19-M1 | CRC より seq を先に検査する変異に対し、同時不一致を含む新規 CRC 不一致 shard と native oracle が検出するか確認する。変異を戻し、同じ oracle の再実行と source hash を記録する |

Pass は実走した対象 SHA・入力領域の成功だけに対応する。全域が完走するまで全域 Sync Commit は更新しない。

## slice 20 K-GJ-01 outcome 分割の一般化

| ID | 検証 |
| --- | --- |
| SV659-S20-D1 | slice 19 の個別 module が共有 helper と harness 生成 macro へ移され、production seam や oracle の弱化がないことを diff で確認する |
| SV659-S20-K1 | [置換 matrix](../../evidence/sv659/slice20-matrix.tsv) の親2件が slice 19 の coverage 上 Required / NotRun であること、子の条件が親内で排他的かつ網羅的であること、合計409件になることを確認する |
| SV659-S20-K2 | 正規 Kani 入口で `outcomes::p20_t04` と `outcomes::p00_t21_q00` 配下を選ぶ。各子の failed checks、成功文字列、300秒以内の Verification Time、timeout、unwinding failure、OOM、内部停滞の区別を記録する |
| SV659-S20-R1 | len00〜19、先頭拒否2件、既存 class、K-GJ-02/03、slice 19 新規8件の代表、Windows の package/native lane・prek を記録する |
| SV659-S20-M1 | 新規 outcome shard が検出できる mutation を一つ選び、native/Kani の検出、byte-for-byte revert、post-revert の再検証を記録する |

Pass は実走した対象 SHA・入力領域の成功だけに対応する。親行と diagnostic run は coverage に二重計上せず、全域が完走するまで全域 Sync Commit は更新しない。

## slice 21 K-GJ-01 header-only terminal 分割

| ID | 検証 |
| --- | --- |
| SV659-S21-D1 | `T = 16..=19` の terminal が第2ヘッダー検査順と宣言長だけで決まり、第2 CRC/seq へ到達しないことを wire layout と production 検査順から確認する。production seam を変えず、oracle と unwinding assertion を弱めないことを diff で確認する |
| SV659-S21-K1 | [置換 matrix](../../evidence/sv659/slice21-matrix.tsv) の親2件が slice 20 の coverage 上 Required / NotRun であること、先頭3結果と受理後5 terminal が親内で排他的かつ網羅的であること、合計421件になることを確認する |
| SV659-S21-K2 | 正規 Kani 入口で `outcomes::p00_t16` と `outcomes::p04_t19` 配下を選ぶ。各子の failed checks、成功文字列、300秒以内の Verification Time、timeout、unwinding failure、OOM、内部停滞の区別を記録する |
| SV659-S21-R1 | len00〜19、先頭拒否2件、既存 class、K-GJ-02/03、slice 20 新規8件の代表、Windows の package/native lane・prek を記録する |
| SV659-S21-M1 | declared length を torn tail へ誤分類する mutation を native と新規 child shard で検出し、byte-for-byte revert、post-revert の再検証を記録する |

Pass は実走した対象 SHA・入力領域の成功だけに対応する。親行と diagnostic run は coverage に二重計上せず、未完走は Required / NotRun のまま原因分類と次分解を持つ。全域が完走するまで全域 Sync Commit は更新しない。

## slice 22 K-GJ-01 header-only terminal の parent 一般化

| ID | 検証 |
| --- | --- |
| SV659-S22-D1 | 対象 parent が slice 21 後の coverage 上 Required / NotRun で、同じ helper が先頭3結果と受理後5 terminal を落とさず適用できることを [target audit](../../evidence/sv659/slice22-target-audit.json) で確認する。compile-time 制約が `16 <= T <= 19` と `P + T <= 24` へ共用化され、production seam、wire 検査順、oracle、unwinding assertion が変わらないことを diff で確認する |
| SV659-S22-K1 | [置換 matrix](../../evidence/sv659/slice22-matrix.tsv) の親2件が Required / NotRun であること、先頭3結果と受理後5 terminal が親内で排他的かつ網羅的であること、合計433件になることを [coverage audit](../../evidence/sv659/slice22-coverage-audit.json) で確認する |
| SV659-S22-K2 | 正規 Kani 入口で `outcomes::p01_t17` と `outcomes::p02_t18` 配下を選ぶ。各子の failed checks、成功文字列、300秒以内の Verification Time、timeout、unwinding failure、OOM、内部停滞の区別を記録する |
| SV659-S22-R1 | len00〜19、先頭拒否2件、既存 class、K-GJ-02/03、slice 20/21 の代表、Windows の package/native lane・prek を記録する |
| SV659-S22-M1 | declared length を torn tail へ誤分類する mutation を native と今回追加した child shard で検出し、byte-for-byte revert、post-revert の再検証を記録する |

Pass は実走した対象 SHA・入力領域の成功だけに対応する。親行と diagnostic run は coverage に二重計上せず、未完走は Required / NotRun のまま原因分類と次分解を持つ。全域が完走するまで全域 Sync Commit は更新しない。

## slice 23 K-GJ-01 short-tail の parent 一般化

| ID | 検証 |
| --- | --- |
| SV659-S23-D1 | 対象 parent が slice 22 後の coverage 上 Required / NotRun で、同じ short-tail helper が先頭3結果を落とさず適用できることを [target audit](../../evidence/sv659/slice23-target-audit.json) で確認する。選定が短いもの・中間・境界に近いものを含み、`(P,T)` と `n` の根拠を持つこと、production seam、wire 検査順、oracle、unwinding assertion が変わらないことを確認する |
| SV659-S23-K1 | [置換 matrix](../../evidence/sv659/slice23-matrix.tsv) の親3件が Required / NotRun であること、先頭の CRC 不一致・seq 不一致・受理が親内で排他的かつ網羅的であること、合計439件になることを [coverage audit](../../evidence/sv659/slice23-coverage-audit.json) で確認する |
| SV659-S23-K2 | 正規 Kani 入口で `outcomes::p00_t00`、`outcomes::p05_t07`、`outcomes::p09_t15` 配下を選ぶ。各子の failed checks、成功文字列、300秒以内の Verification Time、timeout、unwinding failure、OOM、内部停滞の区別を記録する |
| SV659-S23-R1 | len00〜19、先頭拒否2件、既存 class、K-GJ-02/03、slice 20〜22 の代表、Windows の package/native lane・prek を記録する |
| SV659-S23-M1 | short-tail 分類を変える mutation を native と今回追加した child shard で検出し、byte-for-byte revert、post-revert の再検証を記録する |

Pass は実走した対象 SHA・入力領域の成功だけに対応する。親行と diagnostic run は coverage に二重計上せず、未完走は Required / NotRun のまま原因分類と次分解を持つ。全域が完走するまで全域 Sync Commit は更新しない。

## slice 24 K-GJ-01 short-tail の追加 parent 一般化

| ID | 検証 |
| --- | --- |
| SV659-S24-D1 | 対象 parent が slice 23 後の coverage 上 Required / NotRun で、同じ short-tail helper が先頭3結果を落とさず適用できることを [target audit](../../evidence/sv659/slice24-target-audit.json) で確認する。選定が入力長の下端・中間・`P+T=24` の最大入力境界を含み、`(P,T)` と `n` の根拠を持つこと、production seam、wire 検査順、oracle、unwinding assertion が変わらないことを確認する |
| SV659-S24-K1 | [置換 matrix](../../evidence/sv659/slice24-matrix.tsv) の親3件が Required / NotRun であること、先頭の CRC 不一致・seq 不一致・受理が親内で排他的かつ網羅的であること、合計445件になることを [coverage audit](../../evidence/sv659/slice24-coverage-audit.json) で確認する |
| SV659-S24-K2 | 正規 Kani 入口で `outcomes::p01_t00`、`outcomes::p06_t08`、`outcomes::p10_t14` 配下を選ぶ。各子の failed checks、成功文字列、300秒以内の Verification Time、timeout、unwinding failure、OOM、内部停滞の区別を記録する |
| SV659-S24-R1 | len00〜19、先頭拒否2件、既存 class、K-GJ-02/03、slice 20〜23 の代表、Windows の package/native lane・prek を記録する |
| SV659-S24-M1 | first outcome の CRC/seq 優先順位を変える mutation を native と今回追加した child shard で検出し、byte-for-byte revert、post-revert の再検証を記録する |

Pass は実走した対象 SHA・入力領域の成功だけに対応する。親行と diagnostic run は coverage に二重計上せず、未完走は Required / NotRun のまま原因分類と次分解を持つ。全域が完走するまで全域 Sync Commit は更新しない。

## slice 25 K-GJ-01 short-tail の追加 parent 一般化

| ID | 検証 |
| --- | --- |
| SV659-S25-D1 | 対象 parent が slice 24 後の coverage 上 Required / NotRun で、同じ short-tail helper が先頭3結果を落とさず適用できることを [target audit](../../evidence/sv659/slice25-target-audit.json) で確認する。選定が入力長の下端・中間・`T=15` の short-tail 上限境界を含み、`(P,T)` と `n` の根拠を持つこと、production seam、wire 検査順、oracle、unwinding assertion が変わらないことを確認する |
| SV659-S25-K1 | [置換 matrix](../../evidence/sv659/slice25-matrix.tsv) の親3件が Required / NotRun であること、先頭の CRC 不一致・seq 不一致・受理が親内で排他的かつ網羅的であること、合計451件になることを [coverage audit](../../evidence/sv659/slice25-coverage-audit.json) で確認する |
| SV659-S25-K2 | 正規 Kani 入口で `outcomes::p02_t00`、`outcomes::p07_t08`、`outcomes::p08_t15` 配下を選ぶ。各子の failed checks、成功文字列、300秒以内の Verification Time、timeout、unwinding failure、OOM、内部停滞の区別を記録する |
| SV659-S25-R1 | len00〜19、先頭拒否2件、既存 class、K-GJ-02/03、slice 20〜23 の代表、Windows の package/native lane・prek を記録する |
| SV659-S25-M1 | short-tail 分類を変える mutation を native と今回追加した child shard で検出し、byte-for-byte revert、post-revert の再検証を記録する |

Pass は実走した対象 SHA・入力領域の成功だけに対応する。親行と diagnostic run は coverage に二重計上せず、未完走は Required / NotRun のまま原因分類と次分解を持つ。全域が完走するまで全域 Sync Commit は更新しない。

## slice 26 K-GJ-01 class oracle timeout decomposition

| ID | 検証 |
| --- | --- |
| SV659-S26-D1 | payload00/payload24/two minimum frames の monolithic parent が削除され、子行と二重計上しないことを [coverage audit](../../evidence/sv659/slice26-coverage-audit.json) で確認する。単一 frame の CRC 不一致・seq 不一致・受理、two minimum frames の第1 CRC 不一致・第2 CRC 不一致・両方受理が、親内で排他的かつ網羅的であることを確認する。production seam、wire 検査順、oracle、unwinding assertion が変わらないことを diff で確認する |
| SV659-S26-K1 | 正規 Kani 入口で `replay_class_payload00_outcomes`、`replay_class_payload24_outcomes`、`replay_class_two_minimum_frames_outcomes` を選ぶ。各子の failed checks、成功文字列、300秒以内の Verification Time、timeout、unwinding failure、OOM、内部停滞の区別を記録する |
| SV659-S26-C1 | 入力幅、CRC、sequence 分岐、Vec/prefix model、unwind 単位の cost driver を、baseline parent、子 shard、既存 slice18〜25 の測定と区別して記録する。単発計測を性能因果と読み替えない |
| SV659-S26-R1 | len00〜19、先頭拒否2件、K-GJ-02/03、slice 20〜25 の代表、Windows の package/native lane・prek を記録する |
| SV659-S26-M1 | class 分類または first outcome 優先順位に効く mutation を native と今回の child shard で検出し、byte-for-byte revert、post-revert の再検証を記録する |

Pass は実走した対象 SHA・入力領域の成功だけに対応する。親行と diagnostic run は coverage に二重計上せず、未完走は Required / NotRun のまま原因分類と次分解を持つ。全域が完走するまで全域 Sync Commit は更新しない。

## slice 27 K-GJ-01 short-tail の追加 parent 一般化

| ID | 検証 |
| --- | --- |
| SV659-S27-D1 | 対象 parent が slice 25 後の coverage 上 Required / NotRun で、同じ short-tail helper が先頭3結果を落とさず適用できることを [target audit](../../evidence/sv659/slice27-target-audit.json) で確認する。選定が `T=0` の下端、非零 payload と short tail の中間、`T=15` の short-tail 上限境界を含み、`(P,T)` と `n` の根拠を持つこと、production seam、wire 検査順、oracle、unwinding assertion が変わらないことを確認する |
| SV659-S27-K1 | [置換 matrix](../../evidence/sv659/slice27-matrix.tsv) の親3件が Required / NotRun であること、先頭の CRC 不一致・seq 不一致・受理が親内で排他的かつ網羅的であること、合計457件になることを [coverage audit](../../evidence/sv659/slice27-coverage-audit.json) で確認する |
| SV659-S27-K2 | 正規 Kani 入口で `outcomes::p03_t00`、`outcomes::p08_t08`、`outcomes::p07_t15` 配下を選ぶ。各子の failed checks、成功文字列、300秒以内の Verification Time、timeout、unwinding failure、OOM、内部停滞の区別を記録する |
| SV659-S27-R1 | len00〜19、先頭拒否2件、class outcome 代表、K-GJ-02/03、slice 20〜25 の代表、Windows の package/native lane・prek を記録する |
| SV659-S27-M1 | short-tail 分類または first outcome 優先順位に効く mutation を native と今回追加した child shard で検出し、byte-for-byte revert、post-revert の再検証を記録する |

Pass は実走した対象 SHA・入力領域の成功だけに対応する。親行と diagnostic run は coverage に二重計上せず、未完走は Required / NotRun のまま原因分類と次分解を持つ。全域が完走するまで全域 Sync Commit は更新しない。

## slice 28 K-GJ-01 short-tail の追加 parent 一般化

| ID | 検証 |
| --- | --- |
| SV659-S28-D1 | 対象 parent が slice 27 後の coverage 上 Required / NotRun で、同じ short-tail helper が先頭3結果を落とさず適用できることを [target audit](../../evidence/sv659/slice28-target-audit.json) で確認する。選定が `T=0` の下端に続く最短形状、非零 payload と short tail の中間、`T=15` の short-tail 上限境界を含み、`(P,T)` と `n` の根拠を持つこと、production seam、wire 検査順、oracle、unwinding assertion が変わらないことを確認する |
| SV659-S28-K1 | [置換 matrix](../../evidence/sv659/slice28-matrix.tsv) の親3件が Required / NotRun であること、先頭の CRC 不一致・seq 不一致・受理が親内で排他的かつ網羅的であること、合計463件になることを [coverage audit](../../evidence/sv659/slice28-coverage-audit.json) で確認する |
| SV659-S28-K2 | 正規 Kani 入口で `outcomes::p04_t00`、`outcomes::p09_t08`、`outcomes::p06_t15` 配下を選ぶ。各子の failed checks、成功文字列、300秒以内の Verification Time、timeout、unwinding failure、OOM、内部停滞の区別を記録する |
| SV659-S28-R1 | len00〜19、先頭拒否2件、class outcome 代表、K-GJ-02/03、slice 20〜27 の代表、Windows の package/native lane・prek を記録する |
| SV659-S28-M1 | short-tail 分類または first outcome 優先順位に効く mutation を native と今回追加した child shard で検出し、byte-for-byte revert、post-revert の再検証を記録する |

Pass は実走した対象 SHA・入力領域の成功だけに対応する。親行と diagnostic run は coverage に二重計上せず、未完走は Required / NotRun のまま原因分類と次分解を持つ。全域が完走するまで全域 Sync Commit は更新しない。

## slice 29 K-GJ-01 short-tail の追加 parent 一般化

| ID | 検証 |
| --- | --- |
| SV659-S29-D1 | 対象 parent が slice 28 後の coverage 上 Required / NotRun で、同じ short-tail helper が先頭3結果を落とさず適用できることを [target audit](../../evidence/sv659/slice29-target-audit.json) で確認する。選定が `T=0` 下端の次、`T=8` 中間、`T=15` 上限境界を含み、`(P,T)` と `n` の根拠を持つこと、3件とも trailing parent に存在し outcomes macro 一覧になかったこと、production seam、wire 検査順、oracle、unwinding assertion が変わらないことを確認する |
| SV659-S29-K1 | [置換 matrix](../../evidence/sv659/slice29-matrix.tsv) の親3件が Required / NotRun であること、先頭の CRC 不一致・seq 不一致・受理が親内で排他的かつ網羅的であること、合計469件になることを [coverage audit](../../evidence/sv659/slice29-coverage-audit.json) で確認する |
| SV659-S29-K2 | 正規 Kani 入口で `outcomes::p05_t00`、`outcomes::p10_t08`、`outcomes::p05_t15` 配下を選ぶ。各子の failed checks、成功文字列、300秒以内の Verification Time、timeout、unwinding failure、OOM、内部停滞の区別を記録する |
| SV659-S29-R1 | len00〜19、先頭拒否2件、class outcome 代表、K-GJ-02/03、slice 20〜28 の代表、Windows の package/native lane・prek を記録する |
| SV659-S29-M1 | short-tail 分類または first outcome 優先順位に効く mutation を native と今回追加した child shard で検出し、byte-for-byte revert、post-revert の再検証を記録する |

Pass は実走した対象 SHA・入力領域の成功だけに対応する。親行と diagnostic run は coverage に二重計上せず、未完走は Required / NotRun のまま原因分類と次分解を持つ。全域が完走するまで全域 Sync Commit は更新しない。

## slice 30 K-GJ-01 short-tail の追加 parent 一般化

| ID | 検証 |
| --- | --- |
| SV659-S30-D1 | 対象 parent が slice 29 後の coverage 上 Required / NotRun で、同じ short-tail helper が先頭3結果を落とさず適用できることを [target audit](../../evidence/sv659/slice30-target-audit.json) で確認する。選定が `T=0` 下端の次、`T=8` 中間、`T=15` 上限境界を含み、`(P,T)` と `n` の根拠を持つこと、3件とも trailing parent に存在し outcomes macro 一覧になかったこと、production seam、wire 検査順、oracle、unwinding assertion が変わらないことを確認する |
| SV659-S30-K1 | [置換 matrix](../../evidence/sv659/slice30-matrix.tsv) の親3件が Required / NotRun であること、先頭の CRC 不一致・seq 不一致・受理が親内で排他的かつ網羅的であること、合計475件になることを [coverage audit](../../evidence/sv659/slice30-coverage-audit.json) で確認する |
| SV659-S30-K2 | 正規 Kani 入口で `outcomes::p06_t00`、`outcomes::p11_t08`、`outcomes::p04_t15` 配下を選ぶ。各子の failed checks、成功文字列、300秒以内の Verification Time、timeout、unwinding failure、OOM、内部停滞の区別を記録する |
| SV659-S30-R1 | len00〜19、先頭拒否2件、class outcome 代表、K-GJ-02/03、slice 20〜29 の代表、Windows の package/native lane・prek を記録する |
| SV659-S30-M1 | short-tail 分類または first outcome 優先順位に効く mutation を native と今回追加した child shard で検出し、byte-for-byte revert、post-revert の再検証を記録する |

Pass は実走した対象 SHA・入力領域の成功だけに対応する。親行と diagnostic run は coverage に二重計上せず、未完走は Required / NotRun のまま原因分類と次分解を持つ。全域が完走するまで全域 Sync Commit は更新しない。

## slice 31 K-GJ-01 short-tail の追加 parent 一般化

| ID | 検証 |
| --- | --- |
| SV659-S31-D1 | 対象 parent が slice 30 後の coverage 上 Required / NotRun で、同じ short-tail helper が先頭3結果を落とさず適用できることを [target audit](../../evidence/sv659/slice31-target-audit.json) で確認する。選定が `T=0` 下端の次、`T=8` 中間、`T=15` 上限境界を含み、`(P,T)` と `n` の根拠を持つこと、3件とも trailing parent に存在し outcomes macro 一覧になかったこと、production seam、wire 検査順、oracle、unwinding assertion が変わらないことを確認する |
| SV659-S31-K1 | [置換 matrix](../../evidence/sv659/slice31-matrix.tsv) の親3件が Required / NotRun であること、先頭の CRC 不一致・seq 不一致・受理が親内で排他的かつ網羅的であること、合計481件になることを [coverage audit](../../evidence/sv659/slice31-coverage-audit.json) で確認する |
| SV659-S31-K2 | 正規 Kani 入口で `trailing::outcomes::p07_t00`、`trailing::outcomes::p12_t08`、`trailing::outcomes::p03_t15` 配下を選ぶ。各子の failed checks、成功文字列、300秒以内の Verification Time、timeout、unwinding failure、OOM、内部停滞の区別を記録する |
| SV659-S31-R1 | len00〜19、先頭拒否2件、class outcome 代表、K-GJ-02/03、slice 20〜30 の代表、Windows の package/native lane・prek を記録する |
| SV659-S31-M1 | first outcome 優先順位に効く mutation を native と今回追加した child shard で検出し、byte-for-byte revert、post-revert の再検証を記録する |

Pass は実走した対象 SHA・入力領域の成功だけに対応する。親行と diagnostic run は coverage に二重計上せず、未完走は Required / NotRun のまま原因分類と次分解を持つ。全域が完走するまで全域 Sync Commit は更新しない。

## slice 32 K-GJ-01 short-tail の追加 parent 一般化

| ID | 検証 |
| --- | --- |
| SV659-S32-D1 | 対象 parent が slice 31 後の coverage 上 Required / NotRun で、同じ short-tail helper が先頭3結果を落とさず適用できることを [target audit](../../evidence/sv659/slice32-target-audit.json) で確認する。選定が `T=0` 下端の次、`T=8` 中間、`T=15` 上限境界を含み、`(P,T)` と `n` の根拠を持つこと、3件とも trailing parent に存在し outcomes macro 一覧になかったこと、production seam、wire 検査順、oracle、unwinding assertion が変わらないことを確認する |
| SV659-S32-K1 | [置換 matrix](../../evidence/sv659/slice32-matrix.tsv) の親3件が Required / NotRun であること、先頭の CRC 不一致・seq 不一致・受理が親内で排他的かつ網羅的であること、合計487件になることを [coverage audit](../../evidence/sv659/slice32-coverage-audit.json) で確認する |
| SV659-S32-K2 | 正規 Kani 入口で `trailing::outcomes::p08_t00`、`trailing::outcomes::p13_t08`、`trailing::outcomes::p02_t15` 配下を選ぶ。各子の failed checks、成功文字列、300秒以内の Verification Time、timeout、unwinding failure、OOM、内部停滞の区別を記録する |
| SV659-S32-R1 | len00〜19、先頭拒否2件、class outcome 代表、K-GJ-02/03、slice 20〜31 の代表、Windows の package/native lane・prek を記録する |
| SV659-S32-M1 | first outcome 優先順位に効く mutation を native と今回追加した child shard で検出し、byte-for-byte revert、post-revert の再検証を記録する |

Pass は実走した対象 SHA・入力領域の成功だけに対応する。親行と diagnostic run は coverage に二重計上せず、未完走は Required / NotRun のまま原因分類と次分解を持つ。全域が完走するまで全域 Sync Commit は更新しない。

## slice 33 K-GJ-01 short-tail の追加 parent 一般化

| ID | 検証 |
| --- | --- |
| SV659-S33-D1 | 対象 parent が slice 32 後の coverage 上 Required / NotRun で、同じ short-tail helper が先頭3結果を落とさず適用できることを [target audit](../../evidence/sv659/slice33-target-audit.json) で確認する。選定が `T=0` 下端の次、`T=8` 中間、`T=15` 上限境界を含み、`(P,T)` と `n` の根拠を持つこと、3件とも trailing parent に存在し outcomes macro 一覧になかったこと、production seam、wire 検査順、oracle、unwinding assertion が変わらないことを確認する |
| SV659-S33-K1 | [置換 matrix](../../evidence/sv659/slice33-matrix.tsv) の親3件が Required / NotRun であること、先頭の CRC 不一致・seq 不一致・受理が親内で排他的かつ網羅的であること、合計493件になることを [coverage audit](../../evidence/sv659/slice33-coverage-audit.json) で確認する |
| SV659-S33-K2 | 正規 Kani 入口で `trailing::outcomes::p09_t00`、`trailing::outcomes::p14_t08`、`trailing::outcomes::p01_t15` 配下を選ぶ。各子の failed checks、成功文字列、300秒以内の Verification Time、timeout、unwinding failure、OOM、内部停滞の区別を記録する |
| SV659-S33-R1 | len00〜19、先頭拒否2件、class outcome 代表、K-GJ-02/03、slice 20〜32 の代表、Windows の package/native lane・prek を記録する |
| SV659-S33-M1 | first outcome 優先順位に効く mutation を native と今回追加した child shard で検出し、byte-for-byte revert、post-revert の再検証を記録する |

Pass は実走した対象 SHA・入力領域の成功だけに対応する。親行と diagnostic run は coverage に二重計上せず、未完走は Required / NotRun のまま原因分類と次分解を持つ。全域が完走するまで全域 Sync Commit は更新しない。

## slice 34 K-GJ-01 short-tail の追加 parent 一般化

| ID | 検証 |
| --- | --- |
| SV659-S34-D1 | 対象 parent が slice 33 後の coverage 上 Required / NotRun で、同じ short-tail helper が先頭3結果を落とさず適用できることを [target audit](../../evidence/sv659/slice34-target-audit.json) で確認する。選定が `T=0` 下端の次、`T=8` 中間、`T=15` 上限境界を含み、`trailing::p00::t15` が T=15 系列（P00〜P09）最後の未分解 parent であること、3件とも trailing parent に存在し outcomes macro 一覧になかったこと、production seam、wire 検査順、oracle、unwinding assertion が変わらないことを確認する |
| SV659-S34-K1 | [置換 matrix](../../evidence/sv659/slice34-matrix.tsv) の親3件が Required / NotRun であること、先頭の CRC 不一致・seq 不一致・受理が親内で排他的かつ網羅的であること、合計499件になることを [coverage audit](../../evidence/sv659/slice34-coverage-audit.json) で確認する。`trailing::p00::t15` の3 child がすべて Pass の場合だけ、T=15 系列完了が matrix、coverage audit、proof ledger、report に記録されていることを確認する |
| SV659-S34-K2 | 正規 Kani 入口で `trailing::outcomes::p10_t00`、`trailing::outcomes::p15_t08`、`trailing::outcomes::p00_t15` 配下を選ぶ。各子の failed checks、成功文字列、300秒以内の Verification Time、timeout、unwinding failure、OOM、内部停滞の区別を記録する |
| SV659-S34-R1 | len00〜19、先頭拒否2件、class outcome 代表、K-GJ-02/03、slice 20〜33 の代表、Windows の package/native lane・prek を記録する |
| SV659-S34-M1 | first outcome 優先順位に効く mutation を native と今回追加した child shard で検出し、byte-for-byte revert、post-revert の再検証を記録する |

Pass は実走した対象 SHA・入力領域の成功だけに対応する。親行と diagnostic run は coverage に二重計上せず、未完走は Required / NotRun のまま原因分類と次分解を持つ。全域が完走するまで全域 Sync Commit は更新しない。

## slice 35 K-GJ-01 short-tail の追加 parent 一般化

| ID | 検証 |
| --- | --- |
| SV659-S35-D1 | 対象 parent が slice 34 後の coverage 上 Required / NotRun で、同じ short-tail helper が先頭3結果を落とさず適用できることを [target audit](../../evidence/sv659/slice35-target-audit.json) で確認する。選定が `T=0` 下端の次、`T=8` 中間帯の上端 residual、T=15 完了で解放された第3枠としての `T=14` 上限境界降順を含み、3件とも trailing parent に存在し outcomes macro 一覧になかったこと、production seam、wire 検査順、oracle、unwinding assertion が変わらないことを確認する |
| SV659-S35-K1 | [置換 matrix](../../evidence/sv659/slice35-matrix.tsv) の親3件が Required / NotRun であること、先頭の CRC 不一致・seq 不一致・受理が親内で排他的かつ網羅的であること、全件 Pass 時に合計505件・183 Pass / 322 Required or NotRun になることを [coverage audit](../../evidence/sv659/slice35-coverage-audit.json) で確認する。T=15 系列が slice34 で完結した事実、T=8 と T=14 を完了宣言しないこと、残り系列 inventory が matrix、coverage audit、proof ledger、report に記録されていることを確認する |
| SV659-S35-K2 | 正規 Kani 入口で `trailing::outcomes::p11_t00`、`trailing::outcomes::p16_t08`、`trailing::outcomes::p09_t14` 配下を選ぶ。各子の failed checks、成功文字列、300秒以内の Verification Time、timeout、unwinding failure、OOM、内部停滞の区別を記録する |
| SV659-S35-R1 | len00〜19、先頭拒否2件、class outcome 代表、K-GJ-02/03、slice 20〜34 の代表、Windows の package/native lane・prek を記録する |
| SV659-S35-M1 | first outcome 優先順位に効く mutation を native と今回追加した child shard で検出し、byte-for-byte revert、post-revert の再検証を記録する |

Pass は実走した対象 SHA・入力領域の成功だけに対応する。親行と diagnostic run は coverage に二重計上せず、未完走は Required / NotRun のまま原因分類と次分解を持つ。全域が完走するまで全域 Sync Commit は更新しない。

## slice 36 K-GJ-01 short-tail の追加 parent 一般化

| ID | 検証 |
| --- | --- |
| SV659-S36-D1 | 対象 parent が slice 35 後の coverage 上 Required / NotRun で、同じ short-tail helper が先頭3結果を落とさず適用できることを [target audit](../../evidence/sv659/slice36-target-audit.json) で確認する。選定が `T=0` 下端の次、`T=8` 上端 residual 完了後の下側 island を降順に閉じる次、`T=14` 上限境界からの降順継続を含み、3件とも trailing parent に存在し outcomes macro 一覧になかったこと、production seam、wire 検査順、oracle、unwinding assertion が変わらないことを確認する |
| SV659-S36-K1 | [置換 matrix](../../evidence/sv659/slice36-matrix.tsv) の親3件が Required / NotRun であること、先頭の CRC 不一致・seq 不一致・受理が親内で排他的かつ網羅的であること、全件 Pass 時に合計511件・192 Pass / 319 Required or NotRun になること、および実走では1 child timeout のため511件・191 Pass / 320 Required or NotRun / 0 Fail になることを [coverage audit](../../evidence/sv659/slice36-coverage-audit.json) で確認する。T=15 系列が slice34 で完結した事実、T=0・T=8・T=14 を完了宣言しないこと、残り系列 inventory が matrix、coverage audit、proof ledger、report に記録されていることを確認する |
| SV659-S36-K2 | 正規 Kani 入口で `trailing::outcomes::p12_t00`、`trailing::outcomes::p05_t08`、`trailing::outcomes::p08_t14` 配下を選ぶ。各子の failed checks、成功文字列、300秒以内の Verification Time、timeout、unwinding failure、OOM、内部停滞の区別を記録する |
| SV659-S36-R1 | len00〜19、先頭拒否2件、class outcome 代表、K-GJ-02/03、slice 20〜35 の代表、Windows の package/native lane・prek を記録する |
| SV659-S36-M1 | first outcome 優先順位に効く mutation を native と今回追加した child shard で検出し、byte-for-byte revert、post-revert の再検証を記録する |

Pass は実走した対象 SHA・入力領域の成功だけに対応する。親行と diagnostic run は coverage に二重計上せず、未完走は Required / NotRun のまま原因分類と次分解を持つ。全域が完走するまで全域 Sync Commit は更新しない。

## slice 37 K-GJ-01 accepted-outcome solver-cost boundary

| ID | 検証 |
| --- | --- |
| SV659-S37-D1 | [target audit](../../evidence/sv659/slice37-target-audit.json) が base SHA、drift 無し、`trailing::outcomes::p12_t00::first_accepted`、live workload precheck、canonical/auxiliary 境界、regression filter、cost budget を freeze していることを確認する。対象が Pass 済み・削除済み・意味変更済みでないこと、production seam と oracle を変えないことを確認する |
| SV659-S37-K1 | solo rerun、Pass control、p12 negative sibling、採用後 target canonical selective Kani を `KANI_JOBS=1` 直列で記録する。Pass は exit 0、runner verdict pass、harnesses_matched=1、failed checks 0、`VERIFICATION:- SUCCESSFUL`、Verification Time 300秒以内をすべて満たす場合だけとする |
| SV659-S37-K2 | cost 切り分けを [slice37-cost-isolation.md](../../evidence/sv659/slice37-cost-isolation.md) で確認する。CRC/seq constraint、production record allocation/copy、payload equality、prefix re-replay、record-by-record comparison の支配因を断定できない場合は未確定のまま記録し、GOTO symbol map 比較と否定した仮説を残す |
| SV659-S37-K3 | direct `--solver kissat` probe を auxiliary と canonical verdict に分けて記録する。`#[kani::solver(kissat)]` 採用後は mise runner 経由の canonical selective Kani Pass を確認し、solver-specific cost への依存と probe との差を report に記録する |
| SV659-S37-K4 | [coverage audit](../../evidence/sv659/slice37-coverage-audit.json) で、finer split がないこと、既存 child 1件の Pass として 511件・192 Pass / 319 Required or NotRun / 0 Fail の arithmetic を actual verdict と照合することを確認する。parent、diagnostic run、auxiliary probe を二重計上しない |
| SV659-S37-R1 | len00/len01、先頭拒否、先頭 incomplete、K-GJ-02/03、class outcome 代表、accepted 代表（p11_t00/p05_t08/p08_t14）、p12 negative sibling、採用後 target、Windows package/native lane、prek を記録する。filter が0件または複数件へ解決した場合は Pass にせず cause を記録する |
| SV659-S37-M1 | accepted payload copy に効く mutation を native `mise run test-formal` と target selective Kani の両方が検出し、byte-for-byte revert、post-revert の両 lane 再 Pass を `mutation-runs.jsonl` と diff/hash evidence で確認する |

Pass は実走した対象 SHA・入力領域の成功だけに対応する。timeout、external stop、OOM、inconclusive、solver crash、infrastructure failure、zero-match、unwinding assertion failure は Pass にしない。coverage accounting は actual verdict に従い、全域が完走するまで全域 Sync Commit は更新しない。

## slice 38 K-GJ-01 short-tail の追加 parent 一般化

| ID | 検証 |
| --- | --- |
| SV659-S38-D1 | 対象 parent が slice 37 後の coverage 上 Required / NotRun で、同じ short-tail helper が先頭3結果を落とさず適用できることを [target audit](../../evidence/sv659/slice38-target-audit.json) で確認する。選定が `T=0` 昇順の次、`T=8` 下側 residual の降順次、`T=14` 上限境界からの降順次を含み、3件とも trailing parent に存在し outcomes macro 一覧になかったこと、production seam、wire 検査順、oracle、unwinding assertion が変わらないことを確認する |
| SV659-S38-K1 | [置換 matrix](../../evidence/sv659/slice38-matrix.tsv) の親3件が Required / NotRun であること、先頭の CRC 不一致・seq 不一致・受理が親内で排他的かつ網羅的であること、corrected baseline 511件・192 Pass / 319 Required or NotRun / 0 Fail から actual verdict に従って517件・201 Pass / 316 Required or NotRun / 0 Fail になることを [coverage audit](../../evidence/sv659/slice38-coverage-audit.json) で確認する。slice37 audit の short-tail 235・T00=9 を historical artifact として引き継がず、baseline short-tail 236・T00=10 の訂正が target audit、coverage audit、report に記録されていることを確認する |
| SV659-S38-K2 | 正規 Kani 入口で `trailing::outcomes::p13_t00`、`trailing::outcomes::p04_t08`、`trailing::outcomes::p07_t14` 配下の9 child を exact harness filter・`KANI_JOBS=1`・直列で選ぶ。各子の failed checks、成功文字列、300秒以内の Verification Time、timeout、unwinding failure、OOM、内部停滞の区別を記録する |
| SV659-S38-R1 | len00/len01 single-harness、先頭拒否、先頭 incomplete、K-GJ-02/03、class outcome 代表、accepted 代表（p11_t00/p05_t08/p08_t14）、p12_t00 solver-boundary regression、slice 20〜37 の代表、Windows の package/native lane・prek を記録する。filter が0件または複数件へ解決した場合は Pass にせず cause を記録する |
| SV659-S38-M1 | accepted payload copy に効く mutation を native `mise run test-formal` と少なくとも1 child の selective Kani の両方が検出し、byte-for-byte revert、post-revert の両 lane 再 Pass を `mutation-runs.jsonl` と diff/hash evidence で確認する |

Pass は実走した対象 SHA・入力領域の成功だけに対応する。timeout、external stop、OOM、inconclusive、solver crash、infrastructure failure、zero-match、unwinding assertion failure は Pass にしない。coverage accounting は actual verdict に従い、親行と diagnostic run、solo rerun、control、solver probe、mutation run を二重計上しない。全域が完走するまで全域 Sync Commit は更新しない。

## slice 39 K-GJ-01 short-tail の追加 parent 一般化

| ID | 検証 |
| --- | --- |
| SV659-S39-D1 | 対象 parent が slice 38 後の coverage 上 Required / NotRun で、同じ short-tail helper が先頭3結果を落とさず適用できることを [target audit](../../evidence/sv659/slice39-target-audit.json) で確認する。選定が `T=0` 昇順の次、`T=8` 下側 residual の降順次、`T=14` 上限境界からの降順次を含み、3件とも trailing parent に存在し outcomes macro 一覧になかったこと、production seam、wire 検査順、oracle、unwinding assertion が変わらないことを確認する |
| SV659-S39-K1 | [置換 matrix](../../evidence/sv659/slice39-matrix.tsv) の親3件が Required / NotRun であること、先頭の CRC 不一致・seq 不一致・受理が親内で排他的かつ網羅的であること、baseline 517件・201 Pass / 316 Required or NotRun / 0 Fail から actual verdict に従って523件・210 Pass / 313 Required or NotRun / 0 Fail になることを [coverage audit](../../evidence/sv659/slice39-coverage-audit.json) で確認する。slice38 baseline を直接使い、新たな historical artifact correction を引き継がないことを target audit、coverage audit、report で確認する |
| SV659-S39-K2 | 正規 Kani 入口で `trailing::outcomes::p14_t00`、`trailing::outcomes::p03_t08`、`trailing::outcomes::p06_t14` 配下の9 child を exact harness filter・`KANI_JOBS=1`・直列で選ぶ。各子の failed checks、成功文字列、300秒以内の Verification Time、timeout、unwinding failure、OOM、内部停滞の区別を記録する |
| SV659-S39-R1 | len00/len01 single-harness、先頭拒否、先頭 incomplete、K-GJ-02/03、class outcome 代表、accepted 代表（p11_t00/p05_t08/p08_t14）、p12_t00 solver-boundary regression、slice 20〜38 の代表を含む32 exact filter、Windows の package/native lane・prek を記録する。filter が0件または複数件へ解決した場合は Pass にせず cause を記録する |
| SV659-S39-M1 | accepted payload copy に効く mutation を native `mise run test-formal` と少なくとも1 child の selective Kani の両方が検出し、byte-for-byte revert、post-revert の両 lane 再 Pass を `mutation-runs.jsonl` と diff/hash evidence で確認する |
| SV659-S39-L1 | [lane ledger](../../evidence/sv659/slice39-lane-ledger.md) と [lane audit](../../evidence/sv659/slice39-lane-audit.json) で、全 lane 個別の verdict・exit・raw artifact digest・開始/終了 HEAD・dirty-worktree measurement の有無を照合し、mismatch 0であることを確認する |

Pass は実走した対象 SHA・入力領域の成功だけに対応する。timeout、external stop、OOM、inconclusive、solver crash、infrastructure failure、zero-match、unwinding assertion failure は Pass にしない。coverage accounting は actual verdict に従い、親行と diagnostic run、solo rerun、control、solver probe、mutation run を二重計上しない。全域が完走するまで全域 Sync Commit は更新しない。

## slice 40 Recovery/ordering explicit-state model

slice 40 は design §8 の Recovery/ordering necessity に対し、TLA+ の代わりとなる有限 explicit-state model を導入する。K-GJ-01 の残余 parent、Authorization の Deferred BE、runner full cause classifier、peak memory 計測基盤、全件 cost comparison は対象外である。

| ID | 検証 |
| --- | --- |
| SV659-S40-D1 | `docs/designs/issue-659-verification-redesign.md` §8.5 が CP1〜CP7 の atomic action 写像、media/journal sync の喪失分岐、atomic publication、session 遷移、commit の live mutation/durable save 区別と `applied_commits` 原子性、除外領域を明示していることを確認する。CP4 が namespace loss model へ拡大されていない理由が、製品実装で directory sync が frontier 条件ではなく evidence であることと矛盾なく書かれていることを確認する |
| SV659-S40-M1 | `mise run test-formal-recovery-model` が exit 0 で、recording checkpoint/recovery model と recording commit idempotency model の両方が `pass`、状態数・遷移数・elapsed・sampled RSS を JSON verdict へ出力することを確認する。正規入口以外の直接 node 実行は補助証拠にとどめる |
| SV659-S40-M2 | 同一 lane の negative control 6件がすべて `killed` であることを確認する。対応は media sync 前 checkpoint→ROP-1、resume seq 衝突→ROP-6、scan が durable prefix を落とす操作→ROP-2、違法 session finalize→ROP-5、registry 無視 retry→ROP-4、registry entry を伴わない commit 適用→ROP-4 とする。1件でも `survived` なら lane Fail とする |
| SV659-S40-B1 | [model evidence](../../evidence/sv659/slice40-recovery-ordering-model.json) が media 2 chunk・commit 2 attempt・run あたり高々 1 crash・crash loss の有限境界、sampled RSS が OS-level peak でないこと、byte codec・複数 stream・並行 writer・gateway commit journal・Authorization budget/revoke を保証外とすることを記録していることを確認する |
| SV659-S40-R1 | 独立 oracle 回帰として `mise run test-formal`、影響 package の `mise run check synvelis-recording`、`mise run lint synvelis-recording`、`mise run test synvelis-recording`、および gateway 側の境界変更がないことの確認として必要な package lane を記録する。未実行・環境失敗は Pass にしない |
| SV659-S40-S1 | `docs/specs/formal-verification.md`、`.agents/skills/verify-synvelis/SKILL.md`、[slice40 report](../../evidence/sv659/slice40-report.md)、`evidence/sv659/verification.md` の再実行方法・ verdict・境界・残留リスクが一致することを確認する。本 slice の model pass を全域 Sync Commit へ転用しない |

Pass は finite model の安全性 invariant が探索済み状態空間で成立したことだけを示す。TLA+/TLC そのものの実行ではなく、byte-level codec、実ファイルシステムの全挙動、製品全体、Authorization 全体、K-GJ-01/K-RJ-01 の残余 proof を保証しない。timeout や環境不足が生じた場合は NotRun とし、negative control が検出できない checker は oracle 不十分として Fail とする。

## slice 41 Authorization explicit-state/property oracle

slice 41 は GP-P08/GP-P10 の公開合成を deterministic finite explicit-state oracle で検証し、Authorization Required/Deferred の残り property について atomic action・有限境界・除外領域を固定する。K-GJ-01 の残余 parent、Recovery ordering、budget/revoke 並行性、liveness は対象外である。

| ID | 検証 |
| --- | --- |
| SV659-S41-D1 | [slice 41 boundary](../../evidence/sv659/slice41-authorization-explicit-state-boundary.md) が GP-P08/GP-P10/GP-P11/GW-P02/GW-P03/GW-P08 の必要保証、atomic action、有限境界、除外領域を示し、Authorization budget/revoke 並行性と製品全体保証を除外していることを確認する |
| SV659-S41-O1 | `mise run test synvelis-gateway scoped_effects_public_explicit_state_oracle` が exit 0 で、64,000 row、正例・unsupported・scope denial（target preflight 優先を含む）・data-access denial の到達、RequestApply 非消費を確認する。直接 cargo 実行は補助証拠にとどめる |
| SV659-S41-M1 | write effects を coverage chain から外す mutation を同 oracle が検出し、production file を byte exact revert した後に同 oracle が再 Pass することを diff/hash/exit evidence で確認する。Kani mutant rerun は必須としないが、非変異 head の selective Kani regression を記録する |
| SV659-S41-R1 | `mise run fmt-check`、`mise run check/lint/test synvelis-gateway`、`mise run test-formal`、および `policy::proofs::scoped_effects_denial_bounded` の正規選択 Kani を実走し、exit code・時間・peak memory または `unmeasured`・NotRun cause を記録する |
| SV659-S41-S1 | design/test-spec/formal spec/boundary matrix/evidence の再実行方法、verdict、境界、残留リスクが一致し、slice 41 Pass を GP-P08/GP-P10 全域や製品全体保証へ転用しないことを確認する |

Pass は 64,000 row の finite explicit-state oracle と mutation negative control が実 head で成立したことだけを示す。Dynamic/Snapshot、複数 resource cardinality/dedup、create/placement、effect 導出、real prepared effects、serde/Value internals、並行 revoke/budget、liveness を保証しない。

## slice 42 GP-P11 repeat/dedup explicit-state oracle

slice 42 は GP-P11（`coverage_stable_under_repeat_and_dedup`）の公開合成を deterministic finite explicit-state oracle で検証する。K-GJ-01 の残余 parent、Recovery ordering、budget/revoke 並行性、liveness、Dynamic `max_members` 以外の scope 次元、Snapshot、related graph traversal、creates/placement、effect 導出は対象外である。

| ID | 検証 |
| --- | --- |
| SV659-S42-D1 | [slice 42 boundary](../../evidence/sv659/slice42-coverage-dedup-explicit-state-boundary.md) が GP-P11 の必要保証、atomic action、有限境界、除外領域を示し、Authorization budget/revoke 並行性と製品全体保証を除外していることを確認する |
| SV659-S42-O1 | `mise run test synvelis-gateway coverage_repeat_dedup_public_explicit_state_oracle` が exit 0 で、17,952 row × 3 evaluation × 8 stage = 430,848 evaluations、repeat stability・dedup invariance（target 側 `ResourceSet` と effects 側 read/write/delete）・handwritten expectation 一致・Commit stage の正確な 1 unit 消費・permit/uncovered/over_cap 各 row 到達を確認する。直接 cargo 実行は補助証拠にとどめる |
| SV659-S42-M1 | `ScopeCounters::counted` の dedup guard を外す mutation を同 oracle が検出し（`max_members: Some(1)` の重複 member row で偽 `Deny`）、production file を byte exact revert した後に同 oracle が再 Pass することを diff/hash/exit evidence で確認する。Kani mutant rerun は必須としないが、非変異 head の選択 Kani regression（`scoped_effects_denial_bounded`、`stage_consumption_request_bounded`）を記録する |
| SV659-S42-R1 | `mise run fmt-check`、`mise run check/lint/test synvelis-gateway`、`mise run test-formal`、および上記 2 harness の正規選択 Kani を実走し、exit code・時間・peak memory または `unmeasured`・NotRun cause を記録する |
| SV659-S42-S1 | design/test-spec/formal spec/boundary matrix/evidence の再実行方法、verdict、境界、残留リスクが一致し、slice 42 Pass を GP-P11 全域（Dynamic 他次元・Snapshot・related traversal）や製品全体保証へ転用しないことを確認する |

Pass は 17,952 row の finite explicit-state oracle と mutation negative control が実 head で成立したことだけを示す。Dynamic `max_members` 以外の次元、Snapshot、related graph traversal、複数 resource cardinality の全域、creates/placement、effect 導出、real prepared effects、serde/Value internals、並行 revoke/budget、liveness、製品全体の authorization 保証を対象としない。

## slice 43 GW-P02/GW-P03/GW-P08 serde parse explicit-state oracle

slice 43 は GW-P02（`parse_never_panics_and_errors_are_closed`）、GW-P03（`accepted_values_satisfy_allowlist_model`）、GW-P08（`unknown_nested_keys_are_malformed`）の serde parse residual を deterministic finite explicit-state oracle で検証する。K-GJ-01 の残余 parent、Recovery ordering、budget/revoke 並行性、liveness、args semantics、serde internals、製品全体保証は対象外である。

| ID | 検証 |
| --- | --- |
| SV659-S43-D1 | [slice 43 boundary](../../evidence/sv659/slice43-wire-parse-explicit-state-boundary.md) が GW-P02/GW-P03/GW-P08 の必要保証、atomic action、有限境界（524,397 row の内訳）、除外領域を示し、serde internals・args semantics・製品全体保証を除外していることを確認する |
| SV659-S43-O1 | `mise run test synvelis-gateway wire_parse_public_explicit_state_oracle` が exit 0 で、非 object top 12・forbidden-key 2^18 subset × 2 base = 524,288・構造射影 97 の合計 524,397 row が handwritten expectation と一致し、閉じた 3 variant 以外の `Err` 不発・受理 23 row の `model_allows` 適合・13 nested site 全到達を確認する。直接 cargo 実行は補助証拠にとどめる |
| SV659-S43-M1 | 3 つの一時 mutant（top-level scan bypass・nested scan bypass・`deny_unknown_fields` 除去）を同 oracle がそれぞれ検出し（GW-P02 分類不一致・GW-P03 model 違反・GW-P03 top-level allow-list 違反）、production file を byte exact revert した後に同 oracle が再 Pass することを diff/hash/exit evidence で確認する。Kani mutant rerun は必須としないが、非変異 head の選択 Kani regression（`wire::proofs::top_level_authorization_scan_bounded`）を記録する |
| SV659-S43-R1 | `mise run fmt-check`、`mise run check/lint/test synvelis-gateway`、`mise run test-formal`、および上記 harness の正規選択 Kani を実走し、exit code・時間・peak memory または `unmeasured`・NotRun cause を記録する |
| SV659-S43-S1 | design/test-spec/formal spec/boundary matrix/evidence の再実行方法、verdict、境界、残留リスクが一致し、slice 43 Pass を serde internals 全域・args semantics・受理 model の逆向き・製品全体保証へ転用しないことを確認する |

Pass は 524,397 row の finite explicit-state oracle と 3 mutation negative control が実 head で成立したことだけを示す。raw JSON bytes、duplicate keys、深い/巨大 JSON、serde/Value internals、allocation failure、args semantics（presence 以外）、serde 変換の双方向等価、受理 model の逆向き含意、budget/revoke 並行性、liveness、製品全体の parse/authorization 保証を対象としない。

## slice 44 GW-P07 forbidden-key position explicit-state oracle

slice 44 は GW-P07（`forbidden_keys_nested_under_args_not_rejected`）の残存領域「任意深さ」と top-level 限定分類契約の補完境界を deterministic finite explicit-state oracle で検証する。K-GJ-01 の残余 parent、Recovery ordering、budget/revoke 並行性、liveness、args schema 意味論、serde internals、製品全体保証は対象外である。

| ID | 検証 |
| --- | --- |
| SV659-S44-D1 | [slice 44 boundary](../../evidence/sv659/slice44-forbidden-position-explicit-state-boundary.md) が GW-P07 の必要保証、atomic action、有限境界（518 row の内訳）、除外領域を示し、args schema 意味論・任意深さ・製品全体保証を除外していることを確認する |
| SV659-S44-O1 | `mise run test synvelis-gateway wire_forbidden_position_explicit_state_oracle` が exit 0 で、args subtree 90・owned nested 216・文字列値 leaf 198・優先順位/合成 14 の合計 518 row が handwritten expectation と一致し、nested 216 row が `Authority`/`ImplicitTarget` variant を返さないこと・受理行の `model_allows` 適合・34 position site 完全一致を確認する。直接 cargo 実行は補助証拠にとどめる |
| SV659-S44-M1 | 3 つの一時 mutant（nested authority 分類漏洩・args 再帰 scan・nested scan bypass）を同 oracle がそれぞれ検出し、production file を byte exact revert した後に同 oracle が再 Pass することを diff/hash/exit evidence で確認する。Kani mutant rerun は必須としないが、非変異 head の選択 Kani regression（`wire::proofs::top_level_authorization_scan_bounded`）を記録する |
| SV659-S44-R1 | `mise run fmt-check`、`mise run check/lint/test synvelis-gateway`、`mise run test-formal`、および上記 harness の正規選択 Kani を実走し、exit code・時間・peak memory または `unmeasured`・NotRun cause を記録する |
| SV659-S44-S1 | design/test-spec/formal spec/boundary matrix/evidence の再実行方法、verdict、境界、残留リスクが一致し、slice 44 Pass を args schema 意味論・任意深さ・製品全体保証へ転用しないことを確認する |

Pass は 518 row の finite explicit-state oracle と 3 mutation negative control が実 head で成立したことだけを示す。任意深さ・任意形状の args、`Gateway::bind` の args schema 解釈、raw JSON bytes、duplicate keys、深い/巨大 JSON、serde/Value internals、allocation failure、受理 model の逆向き含意、budget/revoke 並行性、liveness、製品全体の parse/authorization 保証を対象としない。

## slice 45 args schema semantics explicit-state oracle

slice 45 は slice 44 GW-P07 row が名指した残存「`Gateway::bind` での args schema semantics」を deterministic finite explicit-state oracle で検証する。K-GJ-01 の残余 parent、Recovery ordering、budget/revoke 並行性、liveness、args の業務意味、invoke/authorization、serde internals、製品全体保証は対象外である。

| ID | 検証 |
| --- | --- |
| SV659-S45-D1 | [slice 45 boundary](../../evidence/sv659/slice45-args-schema-explicit-state-boundary.md) が args schema semantics の必要保証、2 つの atomic action、有限境界（221 + 130 = 351 row の内訳）、除外領域を示し、任意深さの args・invoke/authorization・製品全体保証を除外していることを確認する |
| SV659-S45-O1 | `mise run test synvelis-gateway bind_args` が exit 0 で、oracle 1 が 221 row（全 10 `ValueSchema` variant + bounded composition）を `Result<(), GatewayError>` 完全一致（`SchemaViolation` の `path`/`reason` 文字列・typed error の閉じた集合）で、oracle 2 が 130 row（schema selection 12・fixture Ok 5・pipeline ordering 21・args presence/shape 11・fixture semantics 37・test-local variant matrix 40・disabled 1・dedicated Ok fields 3）を `Err` code 閉じた集合で照合し、variant/stage/case/code の BTreeSet 完全一致と row 数 pin を確認する。直接 cargo 実行は補助証拠にとどめる |
| SV659-S45-M1 | 3 つの一時 mutant（`Array` の `max_len` 事前検査除去・`Object` の `deny_unknown` 無効化・`Gateway::bind` の args validate skip）を同 oracle がそれぞれ検出し（validate oracle の `array-bounded`/`array-of-object` 行・bind oracle の `off_velocity`/args 段行で `Ok` 観測）、production file を byte exact revert した後に同 oracle が再 Pass することを diff/hash/exit evidence で確認する。Kani mutant rerun は必須としないが、非変異 head の選択 Kani regression（`bind_args::proofs` の 2 harness）を記録する |
| SV659-S45-R1 | `mise run fmt-check`、`mise run check/lint/test synvelis-gateway`、`mise run test-formal`、および上記 harness の正規選択 Kani を実走し、exit code・時間・peak memory または `unmeasured`・NotRun cause を記録する |
| SV659-S45-S1 | design/test-spec/formal spec/boundary matrix/evidence の再実行方法、verdict、境界、残留リスクが一致し、slice 45 Pass を任意深さの args・args の業務意味・invoke/authorization・製品全体保証へ転用しないことを確認する |

Pass は 351 row の finite explicit-state oracle と 3 mutation negative control が実 head で成立したことだけを示す。任意深さ・任意形状の args、args の業務意味、`invoke`/authorization/executor、budget/revoke 並行性、liveness、serde internals、製品全体の parse/bind/authorization 保証を対象としない。

## slice 46 args depth bounded projection explicit-state oracle

slice 46 は slice 44/45 が名指した残存「任意深さの args」を両公開 seam の深い有限射影で検証する。K-GJ-01 の残余 parent、Recovery ordering、budget/revoke 並行性、liveness、無制限の深さ・形状の args、args の業務意味、invoke/authorization、serde internals、製品全体保証は対象外である。

| ID | 検証 |
| --- | --- |
| SV659-S46-D1 | [slice 46 boundary](../../evidence/sv659/slice46-args-depth-explicit-state-boundary.md) が深い有限射影の必要保証、3 つの atomic action、有限境界（wire 148 + validate 45 + bind 11 = 204 row の内訳）、除外領域を示し、無制限の深さの args・invoke/authorization・製品全体保証を除外していることを確認する |
| SV659-S46-O1 | `mise run test synvelis-gateway args_depth` が exit 0 で、wire oracle が 148 row（18 契約 key × 深部 7 site = 126 受理 + 深い値位置 18 + 優先順位/合成 4）を `Expected` variant + field echo で、bind_args oracle が validate 45 row（受理 8・deep schema 違反 26・first-error ordering 6・pure chain 違反 5）を `SchemaViolation` の `path`/`reason` 完全一致で、bind 11 row（受理 3・args 段違反 8）を `ErrorEnvelope.code` で照合し、`position_sites` 11 site・row 数 pin・BTreeSet 到達を確認する。直接 cargo 実行は補助証拠にとどめる |
| SV659-S46-M1 | 3 つの一時 mutant（`Array` 要素 path の index 除去・`Optional` の null 委譲・`Object` field 反復逆転）を同 oracle がそれぞれ検出し（`element-non-object`・`deep-valid-full` の `opt:null`・`deep-flag-missing` 行で path/結果の不一致を観測）、production file を byte exact revert した後に同 oracle が再 Pass することを diff/hash/exit evidence で確認する。Kani mutant rerun は必須としないが、非変異 head の選択 Kani regression（`bind_args::proofs` 2 harness + `wire::proofs` 1 harness）を記録する |
| SV659-S46-R1 | `mise run fmt-check`、`mise run check/lint/test synvelis-gateway`、`mise run test-formal`、および上記 harness の正規選択 Kani を実走し、exit code・時間・peak memory または `unmeasured`・NotRun cause を記録する |
| SV659-S46-S1 | design/test-spec/formal spec/boundary matrix/evidence の再実行方法、verdict、境界、残留リスクが一致し、slice 46 Pass を無制限の深さの args・args の業務意味・invoke/authorization・製品全体保証へ転用しないことを確認する |

Pass は 204 row の finite explicit-state oracle と 3 mutation negative control が実 head で成立したことだけを示す。無制限の深さ・形状の args、args の業務意味、`invoke`/authorization/executor、budget/revoke 並行性、liveness、serde internals、製品全体の parse/bind/authorization 保証を対象としない。

## slice 47 K-GJ-01 short-tail の追加 parent 一般化

| ID | 検証 |
| --- | --- |
| SV659-S47-D1 | 対象 parent が slice 39 後の coverage 上 Required / NotRun で、同じ short-tail helper が先頭3結果を落とさず適用できることを [target audit](../../evidence/sv659/slice47-target-audit.json) で確認する。選定が `T=0` 昇順の次、`T=8` 下側 residual の降順次、`T=14` 上限境界からの降順次を含み、3件とも trailing parent に存在し outcomes macro 一覧になかったこと、production seam、wire 検査順、oracle、unwinding assertion が変わらないことを確認する |
| SV659-S47-K1 | [置換 matrix](../../evidence/sv659/slice47-matrix.tsv) の親3件が Required / NotRun であること、先頭の CRC 不一致・seq 不一致・受理が親内で排他的かつ網羅的であること、baseline 523件・210 Pass / 313 Required or NotRun / 0 Fail から actual verdict に従って529件・219 Pass / 310 Required or NotRun / 0 Fail になることを [coverage audit](../../evidence/sv659/slice47-coverage-audit.json) で確認する。slice39 baseline を直接使い、新たな historical artifact correction を引き継がないことを target audit、coverage audit、report で確認する |
| SV659-S47-K2 | 正規 Kani 入口で `trailing::outcomes::p15_t00`、`trailing::outcomes::p02_t08`、`trailing::outcomes::p05_t14` 配下の9 child を exact harness filter・`KANI_JOBS=1`・直列で選ぶ。各子の failed checks、成功文字列、300秒以内の Verification Time、timeout、unwinding failure、OOM、内部停滞の区別を記録する |
| SV659-S47-R1 | len00/len01 single-harness、先頭拒否、先頭 incomplete、K-GJ-02/03、class outcome 代表、accepted 代表（p11_t00/p05_t08/p08_t14）、p12_t00 solver-boundary regression、slice 20〜39 の代表を含む33 exact filter、Windows の package/native lane・prek を記録する。filter が0件または複数件へ解決した場合は Pass にせず cause を記録する |
| SV659-S47-M1 | accepted payload copy に効く mutation を native `mise run test-formal` と少なくとも1 child の selective Kani の両方が検出し、byte-for-byte revert、post-revert の両 lane 再 Pass を `mutation-runs.jsonl` と diff/hash evidence で確認する |
| SV659-S47-L1 | [lane ledger](../../evidence/sv659/slice47-lane-ledger.md) と [lane audit](../../evidence/sv659/slice47-lane-audit.json) で、全 lane 個別の verdict・exit・raw artifact digest・開始/終了 HEAD・dirty-worktree measurement の有無を照合し、mismatch 0であることを確認する |

Pass は実走した対象 SHA・入力領域の成功だけに対応する。timeout、external stop、OOM、inconclusive、solver crash、infrastructure failure、zero-match、unwinding assertion failure は Pass にしない。coverage accounting は actual verdict に従い、親行と diagnostic run、solo rerun、control、solver probe、mutation run を二重計上しない。全域が完走するまで全域 Sync Commit は更新しない。

## slice 48 K-GJ-01 short-tail T=8 系列の完結

| ID | 検証 |
| --- | --- |
| SV659-S48-D1 | 対象 parent が slice 47 後の coverage 上 Required / NotRun で、同じ short-tail helper が先頭3結果を落とさず適用できることを [target audit](../../evidence/sv659/slice48-target-audit.json) で確認する。選定が T=8 系列の残り2 parent（P01→P00 降順）を含み、2件とも trailing parent に存在し outcomes macro 一覧になかったこと、production seam、wire 検査順、oracle、unwinding assertion が変わらないことを確認する |
| SV659-S48-K1 | [置換 matrix](../../evidence/sv659/slice48-matrix.tsv) の親2件が Required / NotRun であること、先頭の CRC 不一致・seq 不一致・受理が親内で排他的かつ網羅的であること、baseline 529件・219 Pass / 310 Required or NotRun / 0 Fail から actual verdict に従って533件・225 Pass / 308 Required or NotRun / 0 Fail になることを [coverage audit](../../evidence/sv659/slice48-coverage-audit.json) で確認する。slice47 baseline を直接使い、新たな historical artifact correction を引き継がないことを target audit、coverage audit、report で確認する |
| SV659-S48-K2 | 正規 Kani 入口で `trailing::outcomes::p01_t08`、`trailing::outcomes::p00_t08` 配下の6 child を exact harness filter・`KANI_JOBS=1`・直列で選ぶ。各子の failed checks、成功文字列、300秒以内の Verification Time、timeout、unwinding failure、OOM、内部停滞の区別を記録する |
| SV659-S48-R1 | len00/len01 single-harness、先頭拒否、先頭 incomplete、K-GJ-02/03、class outcome 代表、accepted 代表（p11_t00/p05_t08/p08_t14）、p12_t00 solver-boundary regression、slice 20〜39 の代表、slice47 代表（p15_t00 first_bad_checksum）を含む34 exact filter、Windows の package/native lane・prek を記録する。filter が0件または複数件へ解決した場合は Pass にせず cause を記録する |
| SV659-S48-M1 | accepted payload copy に効く mutation を native `mise run test-formal` と少なくとも1 child の selective Kani の両方が検出し、byte-for-byte revert、post-revert の両 lane 再 Pass を `mutation-runs.jsonl` と diff/hash evidence で確認する |
| SV659-S48-L1 | [lane ledger](../../evidence/sv659/slice48-lane-ledger.md) と [lane audit](../../evidence/sv659/slice48-lane-audit.json) で、全 lane 個別の verdict・exit・raw artifact digest・開始/終了 HEAD・dirty-worktree measurement の有無を照合し、mismatch 0であることを確認する |

## slice 49 K-GJ-01 short-tail T=14 系列の完結

| ID | 検証 |
| --- | --- |
| SV659-S49-D1 | 対象 parent が slice 47 後の coverage 上 Required / NotRun で、同じ short-tail helper が先頭3結果を落とさず適用できることを [target audit](../../evidence/sv659/slice49-target-audit.json) で確認する。選定が T=14 系列の残り5 parent（P04→P00 降順）を含み、5件とも trailing parent に存在し outcomes macro 一覧になかったこと、production seam、wire 検査順、oracle、unwinding assertion が変わらないことを確認する |
| SV659-S49-K1 | [置換 matrix](../../evidence/sv659/slice49-matrix.tsv) の親5件が Required / NotRun であること、先頭の CRC 不一致・seq 不一致・受理が親内で排他的かつ網羅的であること、baseline 533件・225 Pass / 308 Required or NotRun / 0 Fail（slice48 merged coverage）から actual verdict に従って543件・240 Pass / 303 Required or NotRun / 0 Fail になることを [coverage audit](../../evidence/sv659/slice49-coverage-audit.json) で確認する。slice48（PR #979）merge 後の main coverage を baseline に使い、旧 539件・234 Pass / 305 Required or NotRun / 0 Fail が pre-#979 基準の値であることを target audit、coverage audit、report で確認する |
| SV659-S49-K2 | 正規 Kani 入口で `trailing::outcomes::p04_t14`、`trailing::outcomes::p03_t14`、`trailing::outcomes::p02_t14`、`trailing::outcomes::p01_t14`、`trailing::outcomes::p00_t14` 配下の15 child を exact harness filter・`KANI_JOBS=1`・直列で選ぶ。各子の failed checks、成功文字列、300秒以内の Verification Time、timeout、unwinding failure、OOM、内部停滞の区別を記録する |
| SV659-S49-R1 | len00/len01 single-harness、先頭拒否、先頭 incomplete、K-GJ-02/03、class outcome 代表、accepted 代表（p11_t00/p05_t08/p08_t14）、p12_t00 solver-boundary regression、slice 20〜39 の代表、slice47 代表（p15_t00 first_bad_checksum）を含む34 exact filter、Windows の package/native lane・prek を記録する。filter が0件または複数件へ解決した場合は Pass にせず cause を記録する |
| SV659-S49-M1 | accepted payload copy に効く mutation を native `mise run test-formal` と少なくとも1 child の selective Kani の両方が検出し、byte-for-byte revert、post-revert の両 lane 再 Pass を `mutation-runs.jsonl` と diff/hash evidence で確認する |
| SV659-S49-L1 | [lane ledger](../../evidence/sv659/slice49-lane-ledger.md) と [lane audit](../../evidence/sv659/slice49-lane-audit.json) で、全 lane 個別の verdict・exit・raw artifact digest・開始/終了 HEAD・dirty-worktree measurement の有無を照合し、mismatch 0であることを確認する |

## slice 50 K-GJ-01 short-tail T=0 系列の完結

| ID | 検証 |
| --- | --- |
| SV659-S50-D1 | 対象 parent が slice 49 merge 後の coverage 上 Required / NotRun で、同じ short-tail helper が先頭3結果を落とさず適用できることを [target audit](../../evidence/sv659/slice50-target-audit.json) で確認する。選定が T=0 系列の残り7 parent（P22→P16 降順）を含み、7件とも trailing parent に存在し outcomes macro 一覧になかったこと、production seam、wire 検査順、oracle、unwinding assertion が変わらないことを確認する |
| SV659-S50-K1 | [置換 matrix](../../evidence/sv659/slice50-matrix.tsv) の親7件が Required / NotRun であること、先頭の CRC 不一致・seq 不一致・受理が親内で排他的かつ網羅的であること、baseline 543件・240 Pass / 303 Required or NotRun / 0 Fail（slice49 merged coverage）から actual verdict に従って557件・261 Pass / 296 Required or NotRun / 0 Fail になることを [coverage audit](../../evidence/sv659/slice50-coverage-audit.json) で確認する。slice49（PR #980）merge 後の main coverage を baseline に使い、旧 539件・234 Pass / 305 Required or NotRun / 0 Fail が pre-#979 基準の値であることを target audit、coverage audit、report で確認する |
| SV659-S50-K2 | 正規 Kani 入口で `trailing::outcomes::p22_t00`、`trailing::outcomes::p21_t00`、`trailing::outcomes::p20_t00`、`trailing::outcomes::p19_t00`、`trailing::outcomes::p18_t00`、`trailing::outcomes::p17_t00`、`trailing::outcomes::p16_t00` 配下の21 child を exact harness filter・`KANI_JOBS=1`・直列で選ぶ。各子の failed checks、成功文字列、300秒以内の Verification Time、timeout、unwinding failure、OOM、内部停滞の区別を記録する |
| SV659-S50-R1 | len00/len01 single-harness、先頭拒否、先頭 incomplete、K-GJ-02/03、class outcome 代表、accepted 代表（p11_t00/p05_t08/p08_t14）、p12_t00 solver-boundary regression、slice 20〜39 の代表、slice47 代表（p15_t00 first_bad_checksum）、slice48 代表（p01_t08 first_bad_checksum）、slice49 代表（p04_t14 first_bad_checksum）を含む36 exact filter、Windows の package/native lane・prek を記録する。filter が0件または複数件へ解決した場合は Pass にせず cause を記録する |
| SV659-S50-M1 | accepted payload copy に効く mutation を native `mise run test-formal` と少なくとも1 child の selective Kani の両方が検出し、byte-for-byte revert、post-revert の両 lane 再 Pass を `mutation-runs.jsonl` と diff/hash evidence で確認する |
| SV659-S50-L1 | [lane ledger](../../evidence/sv659/slice50-lane-ledger.md) と [lane audit](../../evidence/sv659/slice50-lane-audit.json) で、全 lane 個別の verdict・exit・raw artifact digest・開始/終了 HEAD・dirty-worktree measurement の有無を照合し、mismatch 0であることを確認する |

Pass は実走した対象 SHA・入力領域の成功だけに対応する。timeout、external stop、OOM、inconclusive、solver crash、infrastructure failure、zero-match、unwinding assertion failure は Pass にしない。coverage accounting は actual verdict に従い、親行と diagnostic run、solo rerun、control、solver probe、mutation run を二重計上しない。全域が完走するまで全域 Sync Commit は更新しない。

## slice 51 K-GJ-01 header-only T=19 系列の完結

| ID | 検証 |
| --- | --- |
| SV659-S51-D1 | 対象 parent が slice 50 merge 後の coverage 上 Required / NotRun で、同じ header-without-crc helper が先頭3結果と第2ヘッダー終端5結果を落とさず適用できることを [target audit](../../evidence/sv659/slice51-target-audit.json) で確認する。選定が T=19 系列の残り4 parent（P00〜P03）を含み、4件とも trailing parent に存在し outcomes macro 一覧になかったこと、production seam、wire 検査順、oracle、unwinding assertion が変わらないことを確認する |
| SV659-S51-K1 | [置換 matrix](../../evidence/sv659/slice51-matrix.tsv) の親4件が Required / NotRun であること、先頭の CRC 不一致・seq 不一致・受理と第2ヘッダー終端5結果が親内で排他的かつ網羅的であること、baseline 557件・261 Pass / 296 Required or NotRun / 0 Fail（slice50 merged coverage）から actual verdict に従って581件・289 Pass / 292 Required or NotRun / 0 Fail になることを [coverage audit](../../evidence/sv659/slice51-coverage-audit.json) で確認する。slice50（PR #981）merge 後の main coverage を baseline に使う |
| SV659-S51-K2 | 正規 Kani 入口で `trailing::outcomes::p00_t19`、`trailing::outcomes::p01_t19`、`trailing::outcomes::p02_t19`、`trailing::outcomes::p03_t19` 配下の28 child を exact harness filter・`KANI_JOBS=1`・直列で選ぶ。各子の failed checks、成功文字列、300秒以内の Verification Time、timeout、unwinding failure、OOM、内部停滞の区別を記録する |
| SV659-S51-R1 | len00/len01 single-harness、先頭拒否、先頭 incomplete、K-GJ-02/03、class outcome 代表、accepted 代表（p11_t00/p05_t08/p08_t14）、p12_t00 solver-boundary regression、slice 20〜39 の代表、slice47 代表（p15_t00 first_bad_checksum）、slice48 代表（p01_t08 first_bad_checksum）、slice49 代表（p04_t14 first_bad_checksum）、slice50 代表（p22_t00 first_accepted）を含む37 exact filter、Windows の package/native lane・prek を記録する。filter が0件または複数件へ解決した場合は Pass にせず cause を記録する |
| SV659-S51-M1 | accepted payload copy に効く mutation を native `mise run test-formal` と少なくとも1 child の selective Kani の両方が検出し、byte-for-byte revert、post-revert の両 lane 再 Pass を `mutation-runs.jsonl` と diff/hash evidence で確認する |
| SV659-S51-L1 | [lane ledger](../../evidence/sv659/slice51-lane-ledger.md) と [lane audit](../../evidence/sv659/slice51-lane-audit.json) で、全 lane 個別の verdict・exit・raw artifact digest・開始/終了 HEAD・dirty-worktree measurement の有無を照合し、mismatch 0であることを確認する |

## slice 52 K-GJ-01 short-tail T=13 系列の完結

| ID | 確認内容 |
| --- | --- |
| SV659-S52-D1 | 対象 parent が slice 51 merge 後の coverage 上 Required / NotRun で、同じ short-tail helper が先頭3結果を落とさず適用できることを [target audit](../../evidence/sv659/slice52-target-audit.json) で確認する。選定が T=13 系列の12 parent（P00〜P11）を含み、12件とも trailing parent に存在し outcomes macro 一覧になかったこと、production seam、wire 検査順、oracle、unwinding assertion が変わらないことを確認する |
| SV659-S52-K1 | [置換 matrix](../../evidence/sv659/slice52-matrix.tsv) の親12件が Required / NotRun であること、先頭の CRC 不一致・seq 不一致・受理が親内で排他的かつ網羅的であること、baseline 581件・289 Pass / 292 Required or NotRun / 0 Fail（slice51 merged coverage）から actual verdict に従って605件・325 Pass / 280 Required or NotRun / 0 Fail になることを [coverage audit](../../evidence/sv659/slice52-coverage-audit.json) で確認する。slice51（PR #984）merge 後の main coverage を baseline に使う |
| SV659-S52-K2 | 新規36 child が default CaDiCaL で `VERIFICATION:- SUCCESSFUL`・failed checks 0・harnesses_matched=1・Verification Time 300秒以内で Pass し、accepted expectation が prefix=20+P・records=1・stop=TornTail と一致することを [slice52-report.md](../../evidence/sv659/slice52-report.md) の Kani lane 表で確認する。38 regression exact filter も Pass であることを確認する |
| SV659-S52-M1 | `M-SV659-GATEWAY-PAYLOAD-COPY-SLICE52` で accepted record payload copy を empty slice へ変えた mutant が native `mise run test-formal` と `trailing::outcomes::p11_t13::first_accepted` selective Kani の両方で検出され、byte-exact revert 後に両 lane が再 Pass することを [mutation-runs.jsonl](../../evidence/sv659/mutation-runs.jsonl) と [slice52-mutation artifacts](../../evidence/sv659/slice52-payload-copy-mutation.diff) で確認する |
| SV659-S52-L1 | [lane ledger](../../evidence/sv659/slice52-lane-ledger.md) と [lane audit](../../evidence/sv659/slice52-lane-audit.json) で、全 lane 個別の verdict・exit・raw artifact digest・開始/終了 HEAD・dirty-worktree measurement の有無を照合し、mismatch 0であることを確認する |
| SV659-S52-F1 | Kani/native lane が measurement surface を commit 済み HEAD に固定して実行され、lane head から final PR head までの measurement surface diff が empty であることを [measurement surface](../../evidence/sv659/slice52-measurement-surface.md) と PR 本文の Fixed-point 節で確認する。mutation mutant だけが意図的な dirty-worktree measurement であることも確認する |

## slice 53 K-GJ-01 short-tail T=12 系列の完結

| ID | 確認内容 |
| --- | --- |
| SV659-S53-D1 | 対象 parent が slice 52 merge 後の coverage 上 Required / NotRun で、同じ short-tail helper が先頭3結果を落とさず適用できることを [target audit](../../evidence/sv659/slice53-target-audit.json) で確認する。選定が T=12 系列の13 parent（P00〜P12）を含み、13件とも trailing parent に存在し outcomes macro 一覧になかったこと、production seam、wire 検査順、oracle、unwinding assertion が変わらないことを確認する |
| SV659-S53-K1 | [置換 matrix](../../evidence/sv659/slice53-matrix.tsv) の親13件が Required / NotRun であること、先頭の CRC 不一致・seq 不一致・受理が親内で排他的かつ網羅的であること、baseline 605件・325 Pass / 280 Required or NotRun / 0 Fail（slice52 merged coverage）から actual verdict に従って631件・364 Pass / 267 Required or NotRun / 0 Fail になることを [coverage audit](../../evidence/sv659/slice53-coverage-audit.json) で確認する。slice52（PR #985）merge 後の main coverage を baseline に使う |
| SV659-S53-K2 | 新規39 child が default CaDiCaL で `VERIFICATION:- SUCCESSFUL`・failed checks 0・harnesses_matched=1・Verification Time 300秒以内で Pass し、accepted expectation が prefix=20+P・records=1・stop=TornTail と一致することを [slice53-report.md](../../evidence/sv659/slice53-report.md) の Kani lane 表で確認する。39 regression exact filter も Pass であることを確認する |
| SV659-S53-M1 | `M-SV659-GATEWAY-PAYLOAD-COPY-SLICE53` で accepted record payload copy を empty slice へ変えた mutant が native `mise run test-formal` と `trailing::outcomes::p12_t12::first_accepted` selective Kani の両方で検出され、byte-exact revert 後に両 lane が再 Pass することを [mutation-runs.jsonl](../../evidence/sv659/mutation-runs.jsonl) と [slice53-mutation artifacts](../../evidence/sv659/slice53-payload-copy-mutation.diff) で確認する |
| SV659-S53-L1 | [lane ledger](../../evidence/sv659/slice53-lane-ledger.md) と [lane audit](../../evidence/sv659/slice53-lane-audit.json) で、全 lane 個別の verdict・exit・raw artifact digest・開始/終了 HEAD・dirty-worktree measurement の有無を照合し、mismatch 0であることを確認する |
| SV659-S53-F1 | Kani/native lane が measurement surface を commit 済み HEAD に固定して実行され、lane head から final PR head までの measurement surface diff が empty であることを [measurement surface](../../evidence/sv659/slice53-measurement-surface.md) と PR 本文の Fixed-point 節で確認する。mutation mutant だけが意図的な dirty-worktree measurement であることも確認する |

## slice 54 K-GJ-01 short-tail T=11 系列の完結

| ID | 確認内容 |
| --- | --- |
| SV659-S54-D1 | 対象 parent が slice 53 coverage accounting 時点で Required / NotRun で、同じ short-tail helper が先頭3結果を落とさず適用できることを [target audit](../../evidence/sv659/slice54-target-audit.json) で確認する。選定が T=11 系列の14 parent（P00〜P13）を含み、14件とも trailing parent に存在し outcomes macro 一覧になかったこと、production seam、wire 検査順、oracle、unwinding assertion が変わらないことを確認する |
| SV659-S54-K1 | [置換 matrix](../../evidence/sv659/slice54-matrix.tsv) の親14件が Required / NotRun であること、先頭の CRC 不一致・seq 不一致・受理が親内で排他的かつ網羅的であること、baseline 631件・364 Pass / 267 Required or NotRun / 0 Fail（slice53 coverage audit の merged coverage、PR #987 時点）から actual verdict に従って659件・406 Pass / 253 Required or NotRun / 0 Fail になることを [coverage audit](../../evidence/sv659/slice54-coverage-audit.json) で確認する。slice53（PR #987、merge 済み）の coverage accounting を baseline に使う |
| SV659-S54-K2 | 新規42 child が default CaDiCaL で `VERIFICATION:- SUCCESSFUL`・failed checks 0・harnesses_matched=1・Verification Time 300秒以内で Pass し、accepted expectation が prefix=20+P・records=1・stop=TornTail と一致することを [slice54-report.md](../../evidence/sv659/slice54-report.md) の Kani lane 表で確認する。40 regression exact filter も Pass であることを確認する |
| SV659-S54-M1 | `M-SV659-GATEWAY-PAYLOAD-COPY-SLICE54` で accepted record payload copy を empty slice へ変えた mutant が native `mise run test-formal` と `trailing::outcomes::p13_t11::first_accepted` selective Kani の両方で検出され、byte-exact revert 後に両 lane が再 Pass することを [mutation-runs.jsonl](../../evidence/sv659/mutation-runs.jsonl) と [slice54-mutation artifacts](../../evidence/sv659/slice54-payload-copy-mutation.diff) で確認する |
| SV659-S54-L1 | [lane ledger](../../evidence/sv659/slice54-lane-ledger.md) と [lane audit](../../evidence/sv659/slice54-lane-audit.json) で、全 lane 個別の verdict・exit・raw artifact digest・開始/終了 HEAD・dirty-worktree measurement の有無を照合し、mismatch 0であることを確認する |
| SV659-S54-F1 | Kani/native lane が measurement surface を commit 済み HEAD に固定して実行され、lane head から final PR head までの measurement surface diff が empty であることを [measurement surface](../../evidence/sv659/slice54-measurement-surface.md) と PR 本文の Fixed-point 節で確認する。mutation mutant だけが意図的な dirty-worktree measurement であることも確認する |
## slice 55 K-GJ-01 short-tail T=10 系列の完結

| ID | 確認内容 |
| --- | --- |
| SV659-S55-D1 | 対象 parent が slice 54 coverage accounting 時点で Required / NotRun で、同じ short-tail helper が先頭3結果を落とさず適用できることを [target audit](../../evidence/sv659/slice55-target-audit.json) で確認する。選定が T=10 系列の15 parent（P00〜P14）を含み、15件とも trailing parent に存在し outcomes macro 一覧になかったこと、production seam、wire 検査順、oracle、unwinding assertion が変わらないことを確認する |
| SV659-S55-K1 | [置換 matrix](../../evidence/sv659/slice55-matrix.tsv) の親15件が Required / NotRun であること、先頭の CRC 不一致・seq 不一致・受理が親内で排他的かつ網羅的であること、baseline 659件・406 Pass / 253 Required or NotRun / 0 Fail（slice54 coverage audit の merged coverage、PR #988 時点）から actual verdict に従って689件・451 Pass / 238 Required or NotRun / 0 Fail になることを [coverage audit](../../evidence/sv659/slice55-coverage-audit.json) で確認する。slice54（PR #988、merge 済み）の coverage accounting を baseline に使う |
| SV659-S55-K2 | 新規45 child が default CaDiCaL で `VERIFICATION:- SUCCESSFUL`・failed checks 0・harnesses_matched=1・Verification Time 300秒以内で Pass し、accepted expectation が prefix=20+P・records=1・stop=TornTail と一致することを [slice55-report.md](../../evidence/sv659/slice55-report.md) の Kani lane 表で確認する。41 regression exact filter も Pass であることを確認する |
| SV659-S55-M1 | `M-SV659-GATEWAY-PAYLOAD-COPY-SLICE55` で accepted record payload copy を empty slice へ変えた mutant が native `mise run test-formal` と `trailing::outcomes::p14_t10::first_accepted` selective Kani の両方で検出され、byte-exact revert 後に両 lane が再 Pass することを [mutation-runs.jsonl](../../evidence/sv659/mutation-runs.jsonl) と [slice55-mutation artifacts](../../evidence/sv659/slice55-payload-copy-mutation.diff) で確認する |
| SV659-S55-L1 | [lane ledger](../../evidence/sv659/slice55-lane-ledger.md) と [lane audit](../../evidence/sv659/slice55-lane-audit.json) で、全 lane 個別の verdict・exit・raw artifact digest・開始/終了 HEAD・dirty-worktree measurement の有無を照合し、mismatch 0であることを確認する |
| SV659-S55-F1 | Kani/native lane が measurement surface を commit 済み HEAD に固定して実行され、lane head から final PR head までの measurement surface diff が empty であることを [measurement surface](../../evidence/sv659/slice55-measurement-surface.md) と PR 本文の Fixed-point 節で確認する。mutation mutant だけが意図的な dirty-worktree measurement であることも確認する |
## slice 56 K-GJ-01 short-tail T=9 系列の完結

| ID | 確認内容 |
| --- | --- |
| SV659-S56-D1 | 対象 parent が slice 55 coverage accounting 時点で Required / NotRun で、同じ short-tail helper が先頭3結果を落とさず適用できることを [target audit](../../evidence/sv659/slice56-target-audit.json) で確認する。選定が T=9 系列の16 parent（P00〜P15）を含み、16件とも trailing parent に存在し outcomes macro 一覧になかったこと、production seam、wire 検査順、oracle、unwinding assertion が変わらないことを確認する |
| SV659-S56-K1 | [置換 matrix](../../evidence/sv659/slice56-matrix.tsv) の親16件が Required / NotRun であること、先頭の CRC 不一致・seq 不一致・受理が親内で排他的かつ網羅的であること、baseline 689件・451 Pass / 238 Required or NotRun / 0 Fail（slice55 coverage audit の merged coverage、PR #989 時点）から actual verdict に従って721件・499 Pass / 222 Required or NotRun / 0 Fail になることを [coverage audit](../../evidence/sv659/slice56-coverage-audit.json) で確認する。slice55（PR #989、merge 済み）の coverage accounting を baseline に使う |
| SV659-S56-K2 | 新規48 child が default CaDiCaL で `VERIFICATION:- SUCCESSFUL`・failed checks 0・harnesses_matched=1・Verification Time 300秒以内で Pass し、accepted expectation が prefix=20+P・records=1・stop=TornTail と一致することを [slice56-report.md](../../evidence/sv659/slice56-report.md) の Kani lane 表で確認する。42 regression exact filter も Pass であることを確認する |
| SV659-S56-M1 | `M-SV659-GATEWAY-PAYLOAD-COPY-SLICE56` で accepted record payload copy を empty slice へ変えた mutant が native `mise run test-formal` と `trailing::outcomes::p15_t09::first_accepted` selective Kani の両方で検出され、byte-exact revert 後に両 lane が再 Pass することを [mutation-runs.jsonl](../../evidence/sv659/mutation-runs.jsonl) と [slice56-mutation artifacts](../../evidence/sv659/slice56-payload-copy-mutation.diff) で確認する |
| SV659-S56-L1 | [lane ledger](../../evidence/sv659/slice56-lane-ledger.md) と [lane audit](../../evidence/sv659/slice56-lane-audit.json) で、全 lane 個別の verdict・exit・raw artifact digest・開始/終了 HEAD・dirty-worktree measurement の有無を照合し、mismatch 0であることを確認する |
| SV659-S56-F1 | Kani/native lane が measurement surface を commit 済み HEAD に固定して実行され、lane head から final PR head までの measurement surface diff が empty であることを [measurement surface](../../evidence/sv659/slice56-measurement-surface.md) と PR 本文の Fixed-point 節で確認する。mutation mutant だけが意図的な dirty-worktree measurement であることも確認する |
## slice 57 K-GJ-01 short-tail T=7 系列の完結

| ID | 確認内容 |
| --- | --- |
| SV659-S57-D1 | 対象 parent が slice 56 coverage accounting 時点で Required / NotRun で、同じ short-tail helper が先頭3結果を落とさず適用できることを [target audit](../../evidence/sv659/slice57-target-audit.json) で確認する。選定が T=7 系列の残り17 parent（P00〜P17 のうち P05 を除く）を含み、17件とも trailing parent に存在し outcomes macro 一覧になかったこと、production seam、wire 検査順、oracle、unwinding assertion が変わらないことを確認する |
| SV659-S57-K1 | [置換 matrix](../../evidence/sv659/slice57-matrix.tsv) の親17件が Required / NotRun であること、先頭の CRC 不一致・seq 不一致・受理が親内で排他的かつ網羅的であること、baseline 721件・499 Pass / 222 Required or NotRun / 0 Fail（slice56 coverage audit の merged coverage、PR #990 時点）から actual verdict に従って755件・550 Pass / 205 Required or NotRun / 0 Fail になることを [coverage audit](../../evidence/sv659/slice57-coverage-audit.json) で確認する。slice56（PR #990、merge 済み）の coverage accounting を baseline に使う |
| SV659-S57-K2 | 新規51 child が default CaDiCaL で `VERIFICATION:- SUCCESSFUL`・failed checks 0・harnesses_matched=1・Verification Time 300秒以内で Pass し、accepted expectation が prefix=20+P・records=1・stop=TornTail と一致することを [slice57-report.md](../../evidence/sv659/slice57-report.md) の Kani lane 表で確認する。43 regression exact filter も Pass であることを確認する |
| SV659-S57-M1 | `M-SV659-GATEWAY-PAYLOAD-COPY-SLICE57` で accepted record payload copy を empty slice へ変えた mutant が native `mise run test-formal` と `trailing::outcomes::p17_t07::first_accepted` selective Kani の両方で検出され、byte-exact revert 後に両 lane が再 Pass することを [mutation-runs.jsonl](../../evidence/sv659/mutation-runs.jsonl) と [slice57-mutation artifacts](../../evidence/sv659/slice57-payload-copy-mutation.diff) で確認する |
| SV659-S57-L1 | [lane ledger](../../evidence/sv659/slice57-lane-ledger.md) と [lane audit](../../evidence/sv659/slice57-lane-audit.json) で、全 lane 個別の verdict・exit・raw artifact digest・開始/終了 HEAD・dirty-worktree measurement の有無を照合し、mismatch 0であることを確認する |
| SV659-S57-F1 | Kani/native lane が measurement surface を commit 済み HEAD に固定して実行され、lane head から final PR head までの measurement surface diff が empty であることを [measurement surface](../../evidence/sv659/slice57-measurement-surface.md) と PR 本文の Fixed-point 節で確認する。mutation mutant だけが意図的な dirty-worktree measurement であることも確認する |
## slice 58 K-GJ-01 short-tail T=6 系列の完結

| ID | 確認内容 |
| --- | --- |
| SV659-S58-D1 | 対象 parent が slice 57 coverage accounting 時点で Required / NotRun で、同じ short-tail helper が先頭3結果を落とさず適用できることを [target audit](../../evidence/sv659/slice58-target-audit.json) で確認する。選定が T=6 系列の残り19 parent（P00〜P18 全件、事前分解済みなし）を含み、19件とも trailing parent に存在し outcomes macro 一覧になかったこと、production seam、wire 検査順、oracle、unwinding assertion が変わらないことを確認する |
| SV659-S58-K1 | [置換 matrix](../../evidence/sv659/slice58-matrix.tsv) の親19件が Required / NotRun であること、先頭の CRC 不一致・seq 不一致・受理が親内で排他的かつ網羅的であること、baseline 755件・550 Pass / 205 Required or NotRun / 0 Fail（slice57 coverage audit の merged coverage、PR #991 時点）から actual verdict に従って793件・607 Pass / 186 Required or NotRun / 0 Fail になることを [coverage audit](../../evidence/sv659/slice58-coverage-audit.json) で確認する。slice57（PR #991、merge 済み）の coverage accounting を baseline に使う |
| SV659-S58-K2 | 新規57 child が default CaDiCaL で `VERIFICATION:- SUCCESSFUL`・failed checks 0・harnesses_matched=1・Verification Time 300秒以内で Pass し、accepted expectation が prefix=20+P・records=1・stop=TornTail と一致することを [slice58-report.md](../../evidence/sv659/slice58-report.md) の Kani lane 表で確認する。44 regression exact filter も Pass であることを確認する。`p04_t06::first_accepted` の初回 Verification Time 283.4秒の境界近傍観測は [slice58-cost-isolation.md](../../evidence/sv659/slice58-cost-isolation.md) で solo rerun（77.6秒 Pass）と Pass control を比較して instance-specific variance として記録することを確認する |
| SV659-S58-M1 | `M-SV659-GATEWAY-PAYLOAD-COPY-SLICE58` で accepted record payload copy を empty slice へ変えた mutant が native `mise run test-formal` と `trailing::outcomes::p18_t06::first_accepted` selective Kani の両方で検出され、byte-exact revert 後に両 lane が再 Pass することを [mutation-runs.jsonl](../../evidence/sv659/mutation-runs.jsonl) と [slice58-mutation artifacts](../../evidence/sv659/slice58-payload-copy-mutation.diff) で確認する |
| SV659-S58-L1 | [lane ledger](../../evidence/sv659/slice58-lane-ledger.md) と [lane audit](../../evidence/sv659/slice58-lane-audit.json) で、全 lane 個別の verdict・exit・raw artifact digest・開始/終了 HEAD・dirty-worktree measurement の有無を照合し、mismatch 0であることを確認する |
| SV659-S58-F1 | Kani/native lane が measurement surface を commit 済み HEAD に固定して実行され、lane head から final PR head までの measurement surface diff が empty であることを [measurement surface](../../evidence/sv659/slice58-measurement-surface.md) と PR 本文の Fixed-point 節で確認する。mutation mutant だけが意図的な dirty-worktree measurement であることも確認する |

## slice 59 K-GJ-01 short-tail T=5 系列の完結

| ID | 確認内容 |
| --- | --- |
| SV659-S59-D1 | 対象 parent が slice 58 coverage accounting 時点で Required / NotRun で、同じ short-tail helper が先頭3結果を落とさず適用できることを [target audit](../../evidence/sv659/slice59-target-audit.json) で確認する。選定が T=5 系列の残り20 parent（P00〜P19 全件、事前分解済みなし）を含み、20件とも trailing parent に存在し outcomes macro 一覧になかったこと、production seam、wire 検査順、oracle、unwinding assertion が変わらないことを確認する |
| SV659-S59-K1 | [置換 matrix](../../evidence/sv659/slice59-matrix.tsv) の親20件が Required / NotRun であること、先頭の CRC 不一致・seq 不一致・受理が親内で排他的かつ網羅的であること、baseline 793件・607 Pass / 186 Required or NotRun / 0 Fail（slice58 coverage audit の merged coverage、PR #1010 時点）から actual verdict に従って833件・667 Pass / 166 Required or NotRun / 0 Fail になることを [coverage audit](../../evidence/sv659/slice59-coverage-audit.json) で確認する。slice58（PR #1010、merge 済み）の coverage accounting を baseline に使う |
| SV659-S59-K2 | 新規60 child が default CaDiCaL で `VERIFICATION:- SUCCESSFUL`・failed checks 0・harnesses_matched=1・Verification Time 300秒以内で Pass し、accepted expectation が prefix=20+P・records=1・stop=TornTail と一致することを [slice59-report.md](../../evidence/sv659/slice59-report.md) の Kani lane 表で確認する。45 regression exact filter も Pass であることを確認する。初回 external timeout または cost 境界の観測があれば artifact 保存と solo rerun 結果を report で確認する |
| SV659-S59-M1 | `M-SV659-GATEWAY-PAYLOAD-COPY-SLICE59` で accepted record payload copy を empty slice へ変えた mutant が native `mise run test-formal` と `trailing::outcomes::p19_t05::first_accepted` selective Kani の両方で検出され、byte-exact revert 後に両 lane が再 Pass することを [mutation-runs.jsonl](../../evidence/sv659/mutation-runs.jsonl) と [slice59-mutation artifacts](../../evidence/sv659/slice59-payload-copy-mutation.diff) で確認する |
| SV659-S59-L1 | [lane ledger](../../evidence/sv659/slice59-lane-ledger.md) と [lane audit](../../evidence/sv659/slice59-lane-audit.json) で、全 lane 個別の verdict・exit・raw artifact digest・開始/終了 HEAD・dirty-worktree measurement の有無を照合し、mismatch 0であることを確認する |
| SV659-S59-F1 | Kani/native lane が measurement surface を commit 済み HEAD に固定して実行され、lane head から final PR head までの measurement surface diff が empty であることを [measurement surface](../../evidence/sv659/slice59-measurement-surface.md) と PR 本文の Fixed-point 節で確認する。mutation mutant だけが意図的な dirty-worktree measurement であることも確認する |
