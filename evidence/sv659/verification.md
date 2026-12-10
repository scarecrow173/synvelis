# sv659 — verification redesign verification record

Issue `scarecrow173/synvelis#659` の検証記録。slice 1 は ledger/matrix 設計、slice 2 は selective representative proof の最小 interface と `K-RJ-03`/`K-RJ-04` の実走を対象とする。ここに記録する pass は個々の実行レーンまたは bounded proof の結果であり、Issue #659 全体、製品全体、任意長ジャーナル、永続化 recovery の証明ではない。

- Date: 2026-11-26
- OS: Windows x64（Orca worktree）。Kani proof は WSL2 `Ubuntu` で実行
- ローカル検証は変更範囲の検証である。統合検証は merge 後の対象 SHA に対する必須 CI 結果が証拠であり、本記録はそれを代替しない

## slice 1 の識別情報

- Branch: `design/659-verification-design`
- Base/HEAD at start: `b9c331fd03bce0826d062d333cd70c8da57daa83`（当時の `origin/main` と一致）
- slice 1 は製品コード、proof harness、Property Test、runner、mise lane、CI/workflow を変更しなかった

## slice 2 の識別情報

- Branch: `test/659-formal-proof-impl`
- Base at branch creation (`origin/main`): `01c99ea213f5c98bfb307c35c5d98a389cfec34f`
- runner implementation SHA: `24d2e2a25291d4e8ec75c7f1ea41bad049421be5`
- slice 2 は `tools/run-formal-kani.mjs`、design/test-spec/spec/skill、`evidence/sv659/` だけを変更し、製品コード、proof harness、Property Test、bound、assume、unwind、`mise.toml` は変更しなかった

## 参照した正本

- `POLICIES.md` §6.1〜§6.6 — assurance kind、対象、同期状態、失敗原因、実行 verdict を独立軸として扱う規範
- `evidence/rf1014/verification.md` — 上記ポリシーを反映した証跡
- `docs/specs/formal-verification.md` — Issue #601 の lane、bound、tool-fit、mutation 手順
- `evidence/sv601/verification.md` / `runs.jsonl` — 2 pass・5 not_run の Kani verdict、OOM/WSL2 VM crash、mutation 証跡
- `crates/synvelis-gateway/tests/formal_journal/{main,wire,policy,strategies}.rs`
- `crates/synvelis-recording/tests/formal_journal.rs`
- `tools/run-formal-kani.mjs` と `.agents/skills/verify-synvelis/SKILL.md`

## inventory カバー範囲

inventory の正本は `docs/designs/issue-659-verification-redesign.md` §5、機械可読な補助は `inventory.json` である。対象 4 ファイルの test/proof 関数名を抽出し、matrix 上の harness/test 名がすべて実在することを確認した。

| 対象 | 件数 |
| --- | ---: |
| gateway journal Property/Example Test | 14 |
| gateway wire Property Test | 9 |
| gateway policy Property Test | 12 |
| recording journal/CRC32/session Property/Example Test | 15 |
| Property/Example Test 合計 | 50 |
| 既存 Kani proof | 7 |
| matrix rows 合計 | 57 |

確認結果: `inventory-check.txt` で `matrix_rows: 57`、`missing_names: 0`、`exit_equivalent: 0`。

## 設計判断の要約

1. Journal/CRC32/session の代表的重要 Property は `K-RJ-01`、`K-RJ-02`、`K-RJ-03`、`K-RJ-04`、`K-GJ-01` とする。`K-GJ-02`/`K-GJ-03` は pass 済みの回帰 proof として維持する。
2. 固定長 payload、固定 kind、`≤44 byte` stream、Chunk 除外、exact/over cap、session 4×4 全域を独立した保証制約として扱う。局所 proof の成功を任意長・永続化 recovery・製品全体へ転用しない。
3. Authorization は WireRequest 解釈、bind/Operation 解釈、純粋認可判定、外部 store/oracle/clock の 4 層に分離する。serde 結合部は Property Test、pure scan/decision core は後続 slice の bounded proof 候補とする。
4. Recovery/操作順序は crash point をまたぐため TLA+ または同等の ordering model が必要と判定した。model 本体と atomic action の仮定は後続 slice で確定する。
5. 失敗原因は `environment_absent`、`path_mapping`、`compile`、`symex`、`solver`、`memory`、`parallelism`、`infrastructure`、`product_oracle_failure` に分類する。full cause classifier は未実装であり、本 slice では証跡側で cause class を記録する。
6. Ruviform 還元は製品非依存の runner/evidence schema に限定される見込みだが、`rf#1015` との重複範囲が未確定なため本 slice では起票しない。

## slice 1 で実行した検証

| Command | OS | Exit | Verdict | 証跡/備考 |
| --- | --- | ---: | --- | --- |
| inventory name/count check（Python、補助） | Windows x64 | 0 | pass | `inventory-check.txt`。57/57 の matrix 名が対象 source に実在 |
| `mise run test-formal` | Windows x64 | 0 | pass | `test-formal.log`（local artifact）。gateway 35/35、recording 15/15、計 50/50 pass。既存 lane の回帰確認 |
| `mise run fmt-check` | Windows x64 | 1 | fail（環境/ツール起因） | `fmt-check.log`（local artifact）。`cargo fmt --all -- --check` が `os error 206` で起動失敗。rustfmt 差分の失敗ではない |
| `mise exec -- prek run --all-files` | Windows x64 | 0 | pass | `prek.log`（local artifact）。whitespace/EOF/YAML/TOML/line-ending/BOM/key/actionlint hooks pass |
| per-package `cargo fmt -p <package> -- --check`（補助証拠） | Windows x64 | 0 | pass | `fmt-check-aux.log`（local artifact）。workspace 15 package。canonical は失敗した `mise run fmt-check` であり、本行は代替ではない |
| `mise run test-formal-kani` / TLA+ | — | — | unsupported（slice 1 scope 外） | 実走しなかった。slice 1 で新たな証明証拠はない |

slice 1 の `*.log` はリポジトリの `.gitignore` で追跡されないため local artifact として扱い、コマンド・exit code・結果を本文書へ記録した。docs index（`docs/**/README.md`）は生成物であり、共通契約に従って編集・再生成していない。

## slice 2 — selective interface

`tools/run-formal-kani.mjs` に次の最小 env interface を実装した。

- `KANI_PACKAGE`: 指定時は `synvelis-gateway` または `synvelis-recording` の 1 件だけを対象にする。省略時は従来どおり両 package。
- `KANI_HARNESS`: 指定時は `cargo kani` へ `--harness <値>` を 1 回だけ渡す。省略時は従来どおり filter なし。
- 未知 package、空値、空白のみの harness は verification に入らず `configuration_error`・exit 2 で停止する。
- 複数 filter、glob、正規表現、exact 指定の独自文法は作らない。
- 既存 `KANI_JOBS` の既定 4 と正整数 validation、native cargo kani → WSL2 distro 検出、WSL native target dir、環境不在時 `not_run`/`environment_blocked` exit 0、真正 verification failure exit 1、1 行 JSON verdict 語彙 `pass`/`fail`/`not_run` を維持する。
- JSON verdict は lane/verdict/reason に加え、package/packages、harness、jobs、environment、elapsed seconds、exit code、matched harness count を出力する。
- stdout と stderr は別々に capture し、stdout 先・stderr 後で replay する。raw artifact は両 stream を保存するが、厳密な interleaving は保存しない。

negative case は `runner-negative-cases.txt` に記録した。

| case | command | exit | result |
| --- | --- | ---: | --- |
| unknown package | `KANI_PACKAGE=unknown mise exec -- node tools/run-formal-kani.mjs` | 2 | pass as a fail-closed test — `configuration_error`、verification 未開始 |
| whitespace harness | `KANI_PACKAGE=synvelis-recording KANI_HARNESS="   " mise exec -- node tools/run-formal-kani.mjs` | 2 | pass as a fail-closed test — `configuration_error`、verification 未開始 |

## slice 2 — invocation evidence

machine-readable invocation record の正本は `formal-proof-runs.jsonl`（`schema: syn.sv659.formal-proof-run/v1`）、raw output artifact は次の 3 件である。text artifact はリポジトリ hook により行末空白だけがトリムされるが、出力内容の省略や要約はしていない。

- `krj04-session-transitions-exhaustive.txt`
- `krj03-crc32-split-equivalence-bounded.txt`
- `kani-zero-match-probe.txt`

環境は WSL2 `Ubuntu` on Windows 11、cargo 1.99.0、Kani Rust Verifier 0.68.0、CBMC 6.11.0、solver minisat、`KANI_JOBS=1`。native Windows には `cargo kani` がなかった。

| proof | canonical invocation | proof budget | result | cost |
| --- | --- | ---: | --- | --- |
| K-RJ-04 `session_transitions_exhaustive` | `KANI_PACKAGE=synvelis-recording KANI_HARNESS=session_transitions_exhaustive KANI_JOBS=1 mise run test-formal-kani` | wall-clock 300s | **NotRun / cause class `solver`** | runner wall-clock 634.49s、invocation externally stopped、exit 15 |
| K-RJ-03 `crc32_split_equivalence_bounded` | `KANI_PACKAGE=synvelis-recording KANI_HARNESS=crc32_split_equivalence_bounded KANI_JOBS=1 mise run test-formal-kani` | wall-clock 300s | **Pass** | Kani Verification Time 282.0517s、runner wall-clock 310.115s、exit 0 |

K-RJ-04 は `VERIFICATION:- FAILED`、counterexample、unwinding assertion を出さなかった。したがって product_oracle_failure ではない。solver が設計予算 300s 内に確定せず、runner wall-clock 634.49s で invocation が外部停止されたため、proof verdict は Pass ではなく NotRun、cause class は `solver` とする。illegal-transition error path の `format!` が solver 入力を大きくしている可能性はあるが、完了ログがないため詳細原因は未確定である。peak memory は runner が RSS を計測しないため unmeasured とし、疎な `ps` sample を peak として扱わない。

K-RJ-03 は `VERIFICATION:- SUCCESSFUL`、`0 of 131 failed`（1 unreachable）で、harness は `session_journal::kani::tests::crc32_split_equivalence_bounded` であった。この結果は fixed 16 byte payload を split point `0..=16` で 2 分割した場合だけの Bounded Exhaustive である。任意長、3 以上の分割、永続化 recovery、暗号学的衝突耐性の証明ではない。

zero-match probe は `KANI_HARNESS=sv659_zero_match_probe` で実行した。Kani は `Please specify the fully-qualified name of a harness.` を出し、runner は `Checking harness` 行 0 件を検出して `harnesses_matched=0`・exit 1 で終了した。0 harness を pass と記録しないことを確認した。

## slice 2 — lane verification

| command | OS/environment | exit | result |
| --- | --- | ---: | --- |
| `mise exec -- node --check tools/run-formal-kani.mjs` | Windows 11 / mise node 24.13.0 | 0 | pass |
| `mise run test-formal` | Windows 11 | 0 | pass — gateway 35/35、recording 15/15 |
| `mise run fmt-check` | Windows 11 | 0 | pass |
| `mise exec -- prek run --all-files` | Windows 11 / prek 0.3.3 | 0 | pass |
| full Kani lane without `KANI_HARNESS` | — | — | NotRun — memory risk と slice scope のため未実施 |
| K-RJ-01/K-RJ-02/K-GJ-01 | — | — | NotRun — heavy replay/round-trip proof は後続 slice |

## slice 3 の識別情報

- sync SHA: `34e69fb27774f41f6aded1a24320be90ffd7477a`
- branch: `test/659-mutation-cost-matrix`
- Property mutation lane OS: Windows x64 native CLI、cargo 1.99.1
- selective proof OS: Windows x64 host 上の WSL2 Ubuntu、x86_64、16 logical CPUs、約 32056 MiB、cargo 1.99.0、Kani Rust Verifier 0.68.0、CBMC 6.11.0
- 実行順: baseline、K-GJ-02、K-GJ-03、K-RJ-03、M-GJ-CRC、M-RJ-SEQ、M-WIRE-TOKEN、M-POL-DENY-ORDER、M-POL-BUDGET、最終非回帰/衛生レーン

## slice 3 — baseline と selective proof cost

baseline は mutation 前の `mise run test-formal` で exit 0・wall-clock 47.560s、gateway 35/35・recording 15/15 pass だった（`slice3-baseline-test-formal.txt`）。これは proof pass ではなく、mutation の因果判断を可能にする property lane baseline である。

selective proof はすべて canonical な `mise run test-formal-kani` 入口に env selector を付けて `KANI_JOBS=1` で実行した。exit 0 だけでなく、raw output の `VERIFICATION:- SUCCESSFUL`、failed check 数、runner verdict、環境を確認した。

| proof | command selector | verdict | failed checks | Kani Verification Time | runner elapsed | shell wall-clock | raw output |
| --- | --- | --- | --- | --- | --- | --- | --- |
| K-GJ-02 | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=encode_replay_roundtrip_bounded KANI_JOBS=1` | Pass | 0/642 failed (6 unreachable) | 33.076668s | 104.125s | 105.486s | `slice3-kgj02-encode-replay-roundtrip-bounded.txt` |
| K-GJ-03 | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=nonzero_seq_is_gap_bounded KANI_JOBS=1` | Pass | 0/610 failed (10 unreachable) | 24.030256s | 67.862s | 69.082s | `slice3-kgj03-nonzero-seq-is-gap-bounded.txt` |
| K-RJ-03 | `KANI_PACKAGE=synvelis-recording KANI_HARNESS=crc32_split_equivalence_bounded KANI_JOBS=1` | Pass | 0/131 failed（1 unreachable） | 234.04366s | 288.605s | 289.802s | `slice3-krj03-crc32-split-equivalence-bounded.txt` |

3 件とも 300s の verification budget 内だが、runner elapsed/wall-clock には compile/loading が含まれるため Verification Time と混ぜない。K-GJ-02 はこの worktree で最初の gateway selective run、K-GJ-03 は直後の warm cache、K-RJ-03 は recording selective run として測定した。WSL load average sample は 1.24/0.72/0.32・cbmc 1 process だった。historical baseline は sv601 の K-GJ-02 45.5s・K-GJ-03 31.4s、slice2 の K-RJ-03 282.0517s/310.115s を `cost-mutation-matrix.json` に併記したが、sv601 値は現存 artifact から計測項目名を一意に復元できないため同指標比較の主証拠にはしない。slice2/slice3 の差分からも、環境差と cache 状態差があるため性能因果は断定しない。peak memory は runner が RSS を計測しないため `unmeasured` とし、疎な sample を peak と偽らない。

接続条件は限定的である。K-GJ-02 は固定 12 byte・seq0・単 record の GJ-P03 を補強するが、可変長、複数 record、full stream を証明しない。K-GJ-03 は固定 8 byte・単 record の任意非零 seq gap を示すが、複数 record 欠番や上位 resume を証明しない。K-RJ-03 は固定 16 byte・split ≤16 の RJ-P10 を示し、任意長、3 以上分割、暗号学的耐性を証明しない。上位 Journal/Recovery/製品全体契約を導くには、GJ-P05/RJ-P05 の stream roundtrip、resume/recovery ordering、Chunk/cap 境界、FS durability などの接続条件が残る。

## slice 3 — mutation matrix

各 mutation は 1 件ずつ適用し、canonical `mise run test-formal` の mutant run、完全 revert、revert 後の同 lane、production diff check の 3 点セットを記録した。複数 mutation を同時に重ねていない。最終的に生産 `src/` 4 件の diff はゼロである。

| mutation | 変異 | 検出 test | mutant | revert | verdict |
| --- | --- | --- | --- | --- | --- |
| M-GJ-CRC | gateway journal CRC mismatch 検査を `false &&` で無効化 | `single_byte_corruption_never_verifies_past_it`（GJ-P06）。shrink は payloads=[[]]・rec_pick 0・xor=1 | exit 101・49.787s・34/1 failed | exit 0・14.790s | killed |
| M-RJ-SEQ | recording journal seq 連続性検査を `false &&` で無効化 | `encode_record_nonzero_seq_is_gap`（RJ-P04）と `resumed_appender_frames_gap_as_fresh_stream`（RJ-P06）。最小値は seq=1/start=1 | exit 101・9.712s・13/2 failed | exit 0・6.130s | killed |
| M-WIRE-TOKEN | `FORBIDDEN_AUTHORITY_FIELDS` から `"token"` だけを除去 | `wire::documented_forbidden_lists_stay_in_product`（GW-P01）、`wire::authority_precedes_implicit_target`、`wire::authority_fields_rejected`（GW-P04）。shrink は field="token"・injected=Null | exit 101・10.408s・32/3 failed | exit 0・11.076s | killed |
| M-POL-DENY-ORDER | descriptor mismatch gate と trusted human short-circuit の順序を逆転 | `policy::descriptor_mismatch_denies_first`（GP-P03）。minimal input は human=true | exit 101・10.267s・34/1 failed | exit 0・10.037s | killed |
| M-POL-BUDGET | DelegatedApply Commit が `try_consume_apply` による 1 unit 消費を行わない | `policy::delegated_apply_commit_spend_is_monotone`（GP-P04）。shrink は budget=None・consumed 0/expected 1 | exit 101・10.226s・34/1 failed | exit 0・9.991s | killed |

survived/inconclusive はなかった。M-POL-BUDGET の直接検出は GP-P04 であり、GP-P05 は非消費側の接続 oracle として残るが、この mutant を検出した test として偽って記録しない。mutation killed は oracle の検出能力証拠であり、Property の assurance kind を引き上げない。oracle 強化や formal_journal test 変更は不要だった。proptest regression 出力はコミット対象に含めず、作業後に残っていないことを確認した。

machine-readable な正本は `formal-proof-runs.jsonl`、`mutation-runs.jsonl`、`cost-mutation-matrix.json`、raw output `slice3-*.txt`、mutation diff `slice3-*-mutation.diff` である。

## slice 3 — final non-regression and hygiene

| lane | command / OS | exit | wall-clock | 結果 |
| --- | --- | --- | --- | --- |
| final formal property lane | `mise run test-formal` / Windows x64 | 0 | 3.657s | Pass。gateway 35/35・recording 15/15。`slice3-final-test-formal.txt` |
| production diff hygiene | `git diff --exit-code -- crates/synvelis-gateway/src/journal.rs crates/synvelis-gateway/src/wire.rs crates/synvelis-gateway/src/policy.rs crates/synvelis-recording/src/journal.rs` / Windows x64 | 0 | — | 生産コード差分ゼロ。`slice3-final-production-diff-check.txt` |
| canonical fmt lane | `mise run fmt-check` / Windows x64 | 1 | 3.374s | 環境/工具制約で失敗。cargo fmt が workspace 全 target を 1 つの rustfmt 命令へ連結し、Windows で `ファイル名または拡張子が長すぎます。 (os error 206)` となった。`slice3-final-fmt-check.txt` |
| fmt auxiliary evidence | `mise exec -- cargo fmt -p synvelis-gateway -p synvelis-recording -- --check` / Windows x64 | 0 | 5.489s | 変更対象 crate 2 件の rustfmt check は pass。`slice3-final-fmt-aux.txt` |
| prek initial run | `mise exec -- prek run --all-files` / Windows x64 | 1 | 1.757s | 本 slice で追加した docs/test-spec の EOF newline だけを end-of-file-fixer が修正。コードや検証契約の失敗ではない。`slice3-final-prek.txt` |
| prek rerun | `mise exec -- prek run --all-files` / Windows x64 | 0 | 7.750s | Pass。`slice3-final-prek-rerun.txt` |

fmt の補助確認として短い subst alias から canonical lane を試したが、cargo metadata が canonical path を使うため同じ os error 206 だった（`slice3-final-fmt-check-subst-attempt.txt`）。この失敗は本 slice の Rust 差分に由来しない。本 slice の最終 diff は docs/evidence/skill のみで、生産 Rust コード差分はゼロである。変更対象 crate に対する rustfmt check は補助証拠として Pass したが、canonical fmt lane 自体は Windows x64 環境で Fail として正直に記録する。

full lane（全 7 proof 一括実行）、K-RJ-01/K-RJ-02/K-GJ-01/K-RJ-04、heavy replay/round-trip proof、Authorization pure core、Recovery ordering model は本 slice でも実行していない。

## slice 4 の識別情報

- branch: `test/659-session-proof-boundary`
- base/`origin/main` at start: `a5e29228e6a08940e7396325daab138295a5e894`
- code/proof sync SHA: `dbddb52f20d8a98e9f5a9d6e1a6571307cfb7659`
- OS: Windows x64。Kani proof は WSL2 Ubuntu（x86_64、16 logical CPUs、約 32056 MiB、cargo 1.99.0、Kani 0.68.0、CBMC 6.11.0）で実行
- scope: K-RJ-04 `session_transitions_exhaustive` の solver boundary 再設計と selective proof 実走のみ

## slice 4 — solver cost の切り分け

slice 2 baseline では K-RJ-04 は反例や unwinding assertion を出さず、solver が予算内に完了しない NotRun だった。slice 4 では proptest-only test code と illegal-transition error construction を分けて確認した。

まず proptest-only strategy/test を `cfg(not(kani))` で Kani codegen 対象から外した。この変更だけの selective proof は Pass せず、runner elapsed 336.099s・exit 15 で外部停止した。GOTO pretty-name map の補助抽出では proptest entry は 0 だったが、`fmt` 738、`format` 39、`alloc` 1109 entry が残っていた。したがって proptest-only test code は compile/codegen 上の無関係境界ではあるが、支配的な solver cost ではなかったと記録する。

次に `require_transition` の externally visible error text を保ったまま、16 pair の finite static lookup から同じ message を構成する実装へ変更した。再設計後の GOTO symbol map は total 1603、`fmt` 42、`format` 0、`alloc` 618 entry になり、proof は Verification Time 5.1956944s で完走した。この対照から、支配要因は `format!` 経由の illegal-transition error construction が solver 入力へ入ることだったと記録する。memory は unmeasured であり、OOM killer や WSL VM crash は観測していない。補助抽出は canonical ではなく、canonical proof は mise task である。

## slice 4 — selective proof result

| proof | canonical invocation | verdict | failed checks | Kani Verification Time | runner elapsed | shell wall-clock | raw output |
| --- | --- | --- | --- | --- | --- | --- | --- |
| K-RJ-04 | `KANI_PACKAGE=synvelis-recording KANI_HARNESS=session_transitions_exhaustive KANI_JOBS=1 mise run test-formal-kani` | Pass | 0/269 failed (4 unreachable) | 5.1956944s | 30.248s | 32s | `slice4-krj04-session-transitions-exhaustive.txt` |

raw output に `VERIFICATION:- SUCCESSFUL` があり、runner verdict は `pass`、exit code は 0、runner JSON の `harnesses_matched` は 1、`harnesses` は `proofs::session_transitions_exhaustive` のみだった。実行は外部 timeout wrapper つきで行ったが、wrapper は発火せず自然終了した。Kani Verification Time、runner elapsed、shell wall-clock は区別する。

この Pass は `SessionState` 4×4 pair、`Created→Open`・`Open→Closed`・`Closed→Finalized` の 3 edge、`accepts_registration` iff `Open`、`accepts_take_verification` iff `Open|Closed` の有限全域だけを示す。recording workflow、crash recovery、永続化 ordering、製品全体へ転用しない。

## slice 4 — canonical verification

| command | OS/environment | exit | result |
| --- | --- | ---: | --- |
| `mise run test-formal` | Windows x64 | 0 | Pass。gateway 35/35・recording 15/15。`slice4-redesigned-test-formal.txt` |
| `KANI_PACKAGE=synvelis-recording KANI_HARNESS=session_transitions_exhaustive KANI_JOBS=1 mise run test-formal-kani` | Windows x64 host / WSL2 Ubuntu | 0 | Pass。上記 selective proof |
| `mise run check synvelis-recording` | Windows x64 | 0 | Pass。`slice4-canonical-verification.txt` |
| `mise run lint synvelis-recording` | Windows x64 | 0 | Pass。`slice4-canonical-verification.txt` |
| `mise run test synvelis-recording` | Windows x64 | 0 | Pass。`slice4-canonical-verification.txt` |
| `mise run fmt-check` | Windows x64 | 1 | Fail（環境/工具制約）。`os error 206`。コード差分由来の rustfmt 差ではない |
| `mise exec -- cargo fmt -p synvelis-recording -- --check`（補助証拠、canonical = mise） | Windows x64 | 0 | Pass。canonical fmt lane の失敗を代替しない |

full lane（全 7 proof 一括実行）、K-RJ-01/K-RJ-02/K-GJ-01、Authorization pure core、Recovery ordering model は slice 4 の対象外であり、実行していない。


## slice 5 の識別情報

- branch: `test/659-krj01-replay-boundary`
- base/`origin/main` at final verification: `240aaf0f262b13c27d62030f82a3843412f0cc37`
- proof/product sync commit: `3a7c7c973704b7d3c1cabc3041d5686735cebb81`
- proof worktree diff hash（`journal.rs`/`crc32.rs`/`formal_journal.rs`）: `80c014a6f475369c9f463172df1e8727f4b39cdb3f8c556bfea99c1efbdbbb2d`（commit `3a7c7c973704b7d3c1cabc3041d5686735cebb81` と一致）
- OS: Windows x64。Kani proof は WSL2 Ubuntu（cargo 1.99.0、Kani 0.68.0、CBMC 6.11.0）で実行
- scope: K-RJ-01 `replay_journal_contract_bounded` の baseline、boundary 再設計、selective proof 実走のみ

## slice 5 — baseline と cause 切り分け

現行 harness の baseline は 2 回実行した。360s wrapper では runner elapsed 356.808s・shell 361s・wrapper exit 124、420s wrapper では runner elapsed 418.234s・shell 420s・wrapper exit 124 だった。いずれも `VERIFICATION:- SUCCESSFUL`、反例、unwinding assertion failure はなく、cargo-kani exit 143 は外部 timeout 停止である。cause class は `solver` と記録し、product oracle failure とはしない。baseline raw output は `slice5-krj01-baseline-replay-journal-contract-bounded.txt` と `slice5-krj01-baseline420-replay-journal-contract-bounded.txt` である。

GOTO 補助抽出では、open-ended replay loop、dynamic decode/crc、prefix 再 replay が solver 入力を大きくしている仮説を立てた。段階的対照では、wire 最小 frame 20 byte に基づく trip-count cap 単独でも runner 388.784s で外部停止した。次に fixed-offset decode/header read、最小 valid frame 45 byte に基づく cap、short-input frontier、4-bit small-input CRC、`unwind(40)` へ再設計した。CBMC RSS の疎な観測 sample は低下したが、runner は peak memory を計測しないため memory は `unmeasured` とし、sample を peak としない。

## slice 5 — 再設計内容と非弱化条件

- 入力領域は長さ ≤44 byte の任意 byte 列のままである。byte 内容、`StopReason`、prefix 再 replay、製品 `replay_journal` 呼出しを除外していない。
- `parse_frame_prefix` に wire field の direct little-endian read を集約し、従来の分類優先順位（header/magic/version/length/torn/crc/seq/decode）を維持した。
- valid record の最小 wire 長は Finalize の 16+25+4=45 byte なので、45 byte 未満では valid record が存在しない。`replay_short_journal` はこの invariant に基づく zero-record frontier であり、45 byte 以上は `replay_general_journal` を使う。wire format・公開契約は変えない。
- CRC32 は大入力で従来の 256-entry table、64 byte 以下で同じ CRC を計算する 4-bit table small path を使う hybrid とした。`crc32_small` は `cfg(kani)` 限定の差し替えではない。
- `#[kani::unwind(40)]` は、≤44 byte stream で CRC 対象が最大 14+24=38 byte という上界に余裕を加えた coverage-preserving な境界である。bound 超過は unwinding assertion として検出される。
- 通常 Property lane は最終的に gateway 35/35・recording 15/15 で Pass した。

## slice 5 — selective proof result

| proof | canonical invocation | verdict | failed checks | Kani Verification Time | runner elapsed | shell wall-clock | raw output |
| --- | --- | --- | --- | --- | --- | --- | --- |
| K-RJ-01 baseline | `KANI_PACKAGE=synvelis-recording KANI_HARNESS=replay_journal_contract_bounded KANI_JOBS=1 mise run test-formal-kani` | NotRun/cause class `solver` | 未到達 | null | 418.234s | 420s | `slice5-krj01-baseline420-replay-journal-contract-bounded.txt` |
| K-RJ-01 redesigned final | 同上 | NotRun/cause class `solver` | 未到達 | null | 354.804s | 364s | `slice5-krj01-replay-journal-contract-bounded-final.txt` |

final raw output に `VERIFICATION:- SUCCESSFUL` はなく、runner verdict は `fail`、wrapper exit code は 124、cargo-kani exit code は 143、runner JSON の `harnesses_matched` は 1 で `proofs::replay_journal_contract_bounded` のみだった。timeout・外部停止を Pass としない。Required proof は未完了である。

## slice 5 — canonical verification

| command | OS/environment | exit | result |
| --- | --- | ---: | --- |
| `mise run test-formal` | Windows x64 | 0 | Pass。gateway 35/35・recording 15/15。`slice5-final-canonical-verification.txt` |
| `KANI_PACKAGE=synvelis-recording KANI_HARNESS=replay_journal_contract_bounded KANI_JOBS=1 mise run test-formal-kani` | Windows x64 host / WSL2 Ubuntu | 124（shell wrapper） | NotRun/cause class `solver`。proof Pass ではない |
| `mise run check synvelis-recording` | Windows x64 | 0 | Pass。`slice5-final-canonical-verification.txt` |
| `mise run lint synvelis-recording` | Windows x64 | 0 | Pass。`slice5-final-canonical-verification.txt` |
| `mise run test synvelis-recording` | Windows x64 | 0 | Pass。`slice5-final-canonical-verification.txt` |
| `mise run fmt-check` | Windows x64 | 1 | Fail（環境/工具制約）。`os error 206`。コード差分由来の rustfmt 差ではない |
| `mise exec -- cargo fmt -p synvelis-recording -- --check`（補助証拠、canonical = mise） | Windows x64 | 0 | Pass。`slice5-final-fmt-aux.txt`。canonical fmt lane の失敗を代替しない |

full lane（全 7 proof 一括実行）、K-RJ-02/K-GJ-01、Authorization pure core、Recovery ordering model は slice 5 の対象外であり、実行していない。


## slice 6 の識別情報

- branch: `test/659-krj02-roundtrip-boundary`
- base/`origin/main` at branch creation: `9ead7011fb4cfcd74092dc8c04d16668174b66b8`
- proof execution branch head: `e68b3668ed86d05ec5467be6867c2e578861bd15`（PR head はこの head の docs/evidence/skill-only descendant。初回 evidence sync head `aac1cff2c0f06c15206f289cf4d93cc3282f51c1`）（`origin/main` `37b3b4c58a1c0431c3e32c6ad72d9e23c8bf2cb8` を merge 済み。proof/product code commit は `077932d782274a62ea737953ffb3145840bd9749`）
- OS: Windows x64。Kani proof は WSL2 Ubuntu（cargo 1.99.0、Kani 0.68.0、CBMC 6.11.0）で実行
- scope: K-RJ-02 recording encode/replay round-trip のみ

## slice 6 — baseline と cause 分類

現行単一 harness の baseline は runner elapsed 575.481s・shell 577.190s の後、`CBMC failed with status 15` / `VERIFICATION:- FAILED` で終了した。反例、refuted assertion、unwinding assertion failure は出ていないため product oracle failure ではない。無関係な al-media Kani/CBMC sibling load と WSL memory pressure を観測したが因果は未証明なので cause class は `infrastructure` と記録する。raw output は `slice6-krj02-baseline-encode-replay-roundtrip-bounded.txt` である。

## slice 6 — 再設計内容と非弱化条件

製品 `encode_record`/`replay_journal` 直接呼出し、Checkpoint/Finalize 両 kind、全固定 payload field symbolic、seq0、CleanEnd/1 record/payload equality oracle、`kani::unwind(64)` を維持した。fixed-size frame を固定位置 write で一度だけ構成し、CRC を exact header+payload slice から計算する。wire format、公開 API、payload layout、CRC coverage、cap 判定を変えない。harness は Checkpoint/Finalize の 2 shard に分割し、元の bool による kind 選択を覆う。`cfg(kani)` で製品実装を置き換えていない。Chunk/`Vec<JournalSpan>`/可変長/複数 record/FS recovery は対象外のままである。

## slice 6 — selective proof result

| proof | verdict | failed checks | Kani Verification Time | runner elapsed | shell wall-clock | raw output |
| --- | --- | --- | --- | --- | --- | --- |
| K-RJ-02 baseline | NotRun/cause class `infrastructure` | 未到達 | null | 575.481s | 577.190s | `slice6-krj02-baseline-encode-replay-roundtrip-bounded.txt` |
| K-RJ-02 Checkpoint final | Pass | 0/1521 failed (35 unreachable) | 154.95334s | 201.913s | 206.331s | `slice6-krj02-finalhead-checkpoint.txt` |
| K-RJ-02 Finalize final | Pass | 0/1521 failed (34 unreachable) | 211.01071s | 258.253s | 263.744s | `slice6-krj02-finalhead-finalize.txt` |

両 shard の raw output に `VERIFICATION:- SUCCESSFUL` があり、runner verdict は `pass`、exit code は 0、`harnesses_matched` は 1 だった。この Pass は Checkpoint/Finalize 固定長 kind・seq0・単一 record の内側だけの保証であり、Chunk・可変長・複数 record・任意 corrupted stream・FS recovery・製品全体へ転用しない。

## slice 6 — canonical verification

| command | OS/environment | exit | result |
| --- | --- | ---: | --- |
| `mise run test-formal` | Windows x64 | 0 | Pass。gateway 35/35・recording 15/15。`slice6-final-test-formal.txt` |
| `KANI_PACKAGE=synvelis-recording KANI_HARNESS=encode_replay_roundtrip_checkpoint_bounded KANI_JOBS=1 mise run test-formal-kani` | Windows x64 host / WSL2 Ubuntu | 0 | Pass。上記 selective proof |
| `KANI_PACKAGE=synvelis-recording KANI_HARNESS=encode_replay_roundtrip_finalize_bounded KANI_JOBS=1 mise run test-formal-kani` | Windows x64 host / WSL2 Ubuntu | 0 | Pass。上記 selective proof |
| `mise run check synvelis-recording` | Windows x64 | 0 | Pass。`slice6-final-check-recording.txt` |
| `mise run lint synvelis-recording` | Windows x64 | 0 | Pass。`slice6-final-lint-recording.txt` |
| `mise run test synvelis-recording` | Windows x64 | 0 | Pass。`slice6-final-test-recording.txt` |
| `mise run fmt-check` | Windows x64 | 1 | Fail（環境/工具制約）。`os error 206`。`slice6-final-fmt-check.txt` |
| `mise exec -- cargo fmt -p synvelis-recording -- --check`（補助証拠、canonical = mise） | Windows x64 | 0 | Pass。canonical fmt lane の失敗を代替しない |

full lane、K-RJ-01/K-GJ-01、Authorization pure core、Recovery ordering model は slice 6 の対象外であり、実行していない。


## slice 7 の識別情報

- run id: `run_e9e66b833704`
- branch: `test/659-kgj01-replay-boundary`
- base/`origin/main` at final verification: `5f8e6a271870344f186e9b0de958c035f6a8b3eb`（fetch 後も drift なし）
- proof execution head: `5f8e6a271870344f186e9b0de958c035f6a8b3eb`。製品 `journal.rs` と `replay_contract_bounded` harness は最終的に変更せず、PR head は docs/evidence/skill-only descendant である
- OS: Windows x64。Kani proof は WSL2 Ubuntu（cargo 1.99.0、Kani 0.68.0、CBMC 6.11.0）で実行
- scope: K-GJ-01 `replay_contract_bounded` の baseline、cause 切り分け、coverage-preserving 再設計の可否判断、selective proof 実走のみ

## slice 7 — baseline と cause 分類

現行 harness の baseline は shell timeout wrapper 360s で外部停止した。runner elapsed 358.582s、shell wall-clock 360s、wrapper exit 124、runner verdict `fail`、cargo-kani exit 143、`harnesses_matched=1` だった。raw output に `VERIFICATION:- SUCCESSFUL`、反例、unwinding assertion failure はない。cause class は `solver` であり、product oracle failure ではない。raw output は `kgj01-baseline-replay-contract-bounded.txt` である。実行中の疎な `ps` sample では CBMC RSS 約 3.75GB を観測したが、runner は peak memory を計測しないため memory は `unmeasured` とし、sample を peak とは記録しない。

## slice 7 — 再設計対照と採否

`len` 帯と先頭 frame の CRC 到達/一致で ≤44 byte arbitrary byte stream を分割する input-domain shard 草案を試した。分割自体は元の入力領域を覆う設計だったが、最も簡単な `len00_19` 域でも次の対照は shell timeout で外部停止した。

| experiment | artifact | shell timeout | runner elapsed | runner/cargo-kani exit |
| --- | --- | ---: | ---: | --- |
| input partition only、`unwind(64)` | `kgj01-exp-len00-19.txt` | 240s | 239.217s | 124/143 |
| fixed-offset parse/start-attempt cap/short-input frontier、`unwind(40)` | `kgj01-exp-redesigned-len00-19.txt` | 240s | 238.29s | 124/143 |
| small replay 責務分離、`unwind(40)` | `kgj01-exp-smallreplay-len00-19.txt` | 240s | 238.973s | 124/143 |
| 4-bit small CRC/8 byte batching、`unwind(8)` | `kgj01-exp-batchedcrc-len00-19.txt` | 240s | 238.321s | 124/143 |
| proptest-only code を `cfg(not(kani))` から外した対照、`unwind(8)` | `kgj01-exp-cfg-len00-19.txt` | 180s | 178.251s | 124/143 |

いずれも `VERIFICATION:- SUCCESSFUL`、反例、unwinding assertion failure はなかった。この結果は支配因を一意に確定しない。CBMC は symbolic branch を単純に全除去しないため、`len00_19` が止まっても CRC だけが原因とは言えない。ただし input-domain partition だけでは実用予算内の完走に十分でないことは分かった。proof を通せない再設計を製品コードや harness に残す根拠がないため、実験 diff は revert し、最終 head の `journal.rs` と `replay_contract_bounded` は baseline と同一に戻した。CRC 実装を最終的に変更していないため、M-GJ-CRC の既存 mutation 証拠は現行 CRC 実装に対するものとして有効であり、追加の negative control 再実行は行っていない。

## slice 7 — selective proof result

| proof | canonical invocation | verdict | failed checks | Kani Verification Time | runner elapsed | shell wall-clock | raw output |
| --- | --- | --- | --- | --- | --- | --- | --- |
| K-GJ-01 baseline | `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=replay_contract_bounded KANI_JOBS=1 mise run test-formal-kani` | NotRun/cause class `solver` | 未到達 | null | 358.582s | 360s | `kgj01-baseline-replay-contract-bounded.txt` |
| K-GJ-01 final head 相当 | 同上 | NotRun/cause class `solver` | 未到達 | null | 358.64s | 361s | `kgj01-final-replay-contract-bounded.txt` |

final raw output に `VERIFICATION:- SUCCESSFUL` はなく、runner verdict は `fail`、wrapper exit code は 124、cargo-kani exit code は 143、runner JSON の `harnesses_matched` は 1 で `proofs::replay_contract_bounded` のみだった。timeout・外部停止を Pass としない。Required proof は未完了である。

## slice 7 — canonical verification

| command | OS/environment | exit | result |
| --- | --- | ---: | --- |
| `mise run test-formal` | Windows x64 | 0 | Pass。gateway 35/35・recording 15/15。`kgj01-canonical-nonproof.txt` |
| `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=replay_contract_bounded KANI_JOBS=1 mise run test-formal-kani` | Windows x64 host / WSL2 Ubuntu | 124（shell wrapper） | NotRun/cause class `solver`。proof Pass ではない |
| `mise run check synvelis-gateway` | Windows x64 | 0 | Pass。`kgj01-canonical-nonproof.txt` |
| `mise run lint synvelis-gateway` | Windows x64 | 0 | Pass。`kgj01-canonical-nonproof.txt` |
| `mise run test synvelis-gateway` | Windows x64 | 0 | Pass。`kgj01-canonical-nonproof.txt` |
| `mise run fmt-check` | Windows x64 | 0 | Pass。`kgj01-canonical-nonproof.txt` |

full lane（全 7 proof 一括実行）、K-RJ-01/K-RJ-02、Authorization pure core、Recovery ordering model は slice 7 の対象外であり、実行していない。

## slice 7 — 保証範囲と次分解

K-GJ-01 は Pass していないため、≤44 byte stream に対する新しい形式的保証は追加されていない。仮に将来 Pass しても、その保証は ≤44 byte arbitrary byte stream の gateway replay 分類契約の内側だけであり、44 byte 超、`MAX_PAYLOAD`/cap、可変長大 payload、file journal、FS recovery、Authorization、製品全体へ転用しない。次の coverage-preserving 分解は replay loop、dynamic `Vec<JournalRecord>` allocation/copy、prefix 再 replay、parse loop の責務を分離し、zero-length valid frame と非空 verified records を coverage から落とさない必要がある。input-domain partition だけでは不足だった。


## slice 8 — 識別情報と設計判断

- ブランチ: `design/659-authorization-boundary`。開始 base / `origin/main`: `6fe19b057cd3c45dfa1169a4a3b3d38ccb9f4e74`。`git fetch origin` 後、PR `#745` は open、merge commit なし。
- 最終 head はこの記録を含むコミットのため SHA の自己参照ができない。公開 PR の `headRefOid` と `git rev-parse HEAD` を照合し、実値は PR 本文へ記録する。検証済み Sync Commit は更新しない。
- 正本: [design §7](../../docs/designs/issue-659-verification-redesign.md#7-authorization-の分離案と-property-分類)、[検証仕様](../../docs/test-specs/issue-659-verification-redesign.md#slice-8-authorization-boundary-oracle)、[製品仕様の同期点](../../docs/specs/formal-verification.md#synvelis659-slice-8-の同期点2026-12-01)、[inventory](inventory.json)。`wire.rs`、`authorization.rs`、`policy.rs`、bind/adapter、store/oracle/clock と wire/policy の既存 harness を読み取り専用で照合した。
- [matrix](authorization-boundary-matrix.json) は 21 Property と 9 領域を対応付ける。構造 scan は `Value` のキー view から局所抽出できるが、serde 変換は PT に残す。判定 core は依存を読み取った時点の値で局所抽出できるが、評価全体の単一 snapshot 化はしない。Commit は消費要求と store 内の原子的な遷移を区別する。
- 次は production helper と公開 API の接続、Required BE と mutation/revert/post-revert、bind と実依存の conformance の順で検証する。serde 深部、adapter 認証、Dynamic/Snapshot の全域、並行失効、durable store と project fence は局所保証から除く。

## slice 8 — 実行結果

| 種別 | コマンド | OS | exit | 結果 |
| --- | --- | --- | ---: | --- |
| 正規 | `mise run test-formal` | Windows 11 Pro x64 | 0 | Pass。gateway 35/35、recording 15/15。既存 Property/Example の回帰証拠のみ |
| 正規 | `mise run fmt-check` | Windows 11 Pro x64 | 1 | Fail（環境・工具制約）。workspace の `cargo fmt --all -- --check` 起動時に Windows `os error 206`。既存 slice 1/3/4/5/6 と同じ現象であり、Rust 差分はない |
| 正規 | `mise exec -- prek run --all-files` | Windows 11 Pro x64 | 0 | Pass。設定済み hook が成功。Windows 名の hook は対象なしで Skip |
| 補助 | matrix 整合検査（下記） | Windows 11 Pro x64 | 0 | Pass。JSON parse・schema・必須列・21 unique ID・9 領域/四層・実 test 名・docs/test-spec 見出しを照合 |
| 補助 | `git diff --name-only`; `git status --short`; `git diff --cached --name-only`; `git diff --check` | Windows 11 Pro x64 | 0（各） | Pass。stage 前は tracked 4 件と新規 matrix 1 件、stage 後は lease 内 5 パスのみ |

Kani proof、spike、新規 mutation、TLA+/Recovery model、full lane、K-RJ-01/K-GJ-01 solver 分解は実行していない（対象外 / NotRun）。peak memory は未計測。上記のローカル実行は、統合後の対象 main SHA に対する CI 証拠ではない。

### slice 8 — matrix 整合検査コマンド

下記の Python 本体は確認用であり、正規 lane を代替しない。Windows PowerShell で次の抽出コマンドを実行する。

```powershell
$OutputEncoding = [Text.UTF8Encoding]::new($false)
$record = Get-Content -Encoding UTF8 evidence/sv659/verification.md -Raw
[regex]::Match($record, '(?s)```python\r?\n(.*?)\r?\n```').Groups[1].Value | mise exec -- python -X utf8 -
```

```python
import json
import re
from collections import Counter
from pathlib import Path

def read(path):
    return Path(path).read_text(encoding="utf-8")

def unique_keys(pairs):
    result = {}
    for key, value in pairs:
        assert key not in result, key
        result[key] = value
    return result

matrix = json.loads(read("evidence/sv659/authorization-boundary-matrix.json"),
                    object_pairs_hook=unique_keys)
assert matrix["schema"] == "syn.sv659.authorization-boundary-matrix/v1"
assert matrix["issue"] == "https://github.com/scarecrow173/synvelis/issues/659"
assert matrix["metadata"]["slice"] == 8
inventory = {row["id"]: row["harness_or_test"] for row in json.loads(
    read(matrix["metadata"]["source_inventory"]))["rows"]
    if re.fullmatch(r"(?:GW|GP)-P\d+", row["id"])}
expected = {f"GW-P{i:02d}" for i in range(1, 10)} | {f"GP-P{i:02d}" for i in range(1, 13)}
assert set(inventory) == expected
assert Counter(row["property_id"] for row in matrix["rows"]) == Counter(expected)

required = """property_group primary_layer subject input_state_domain included_dependencies
excluded_dependencies assumptions bounds abstractions required_assurance_kind classification
classification_reason residual_risks independent_oracle production_connection_conditions
execution_budget execution_trigger rerun_method pure_extraction docs_refs test_spec_refs source_refs""".split()
extraction = "target status seam production_connection blockers fallback_method".split()
profiles = matrix["connection_profiles"]
sections = {
    "docs/designs/issue-659-verification-redesign.md": "7.3 slice 8 Authorization boundary",
    "docs/specs/formal-verification.md": "synvelis#659 slice 8 の同期点（2026-12-01）",
    "docs/test-specs/issue-659-verification-redesign.md": "slice 8 Authorization boundary oracle",
}

for row in [*matrix["rows"], *profiles.values()]:
    assert all(row.get(key) for key in required), row.get("property_id", row["subject"])
    assert all(row["pure_extraction"].get(key) for key in extraction)
    assert row["pure_extraction"]["target"] in {"structural_scan", "decision_core", "not_applicable"}
    assert row["pure_extraction"]["status"] in {"extractable", "blocked", "not_required"}
    assert set(row["execution_budget"]) <= matrix["execution_budgets"].keys()
    assert set(row["rerun_method"]) <= matrix["rerun_methods"].keys()
    assert len(row["docs_refs"]) == 2 and len(row["test_spec_refs"]) == 1
    refs = {ref["path"]: ref["heading"] for ref in row["docs_refs"] + row["test_spec_refs"]}
    assert refs == sections
    for path, heading in refs.items():
        assert re.search(r"^#{1,6} " + re.escape(heading) + "$", read(path), re.M), path

for row in matrix["rows"]:
    prop = row["property_id"]
    test = row["existing_test"]
    assert test["symbol"] == inventory[prop]
    assert re.search(r"\bfn " + re.escape(test["symbol"]) + r"\(", read(test["path"]))
    assert row["proof_verdict"] == "NotRun"
    assert row["classification"] in {"Required", "Required候補", "Deferred BE", "PT十分"}
    assert set(row["connection_profiles"]) <= profiles.keys()

for key, profile in profiles.items():
    assert profile["property_ids"]
    assert Counter(profile["property_ids"]) == Counter(
        row["property_id"] for row in matrix["rows"] if key in row["connection_profiles"])

all_subjects = [*matrix["rows"], *profiles.values()]
assert {row["property_group"] for row in all_subjects} == {
    "wire_authority_implicit_scan", "existence_hiding", "descriptor_gate",
    "budget_consumption", "grant_dimension_denial", "scope_effects_matching",
    "parse_closedness_acceptance", "bind_operation_interpretation", "external_store_oracle_clock",
}
assert {row["primary_layer"] for row in all_subjects} == {
    "wire_request", "bind_operation", "decision_core", "external_dependencies",
}
print("21 unique Properties, 9 groups, 4 layers; schema, inventory, tests and headings OK")
```

## slice 9 Authorization wire scan

- ブランチ: `feature/659-authorization-proof`。開始時と最終検証前の `git fetch origin` で `origin/main` は `825e64b59a3eef242c01c496aa5ff9c7271fb0d4`。前提 SHA と一致。
- 最終 code head: `1f5c44711bde191f0c31d0da97e022155dcb36df`。証跡を含む PR head は自己参照できないため、PR 本文と `headRefOid` で識別する。検証済み Sync Commit は更新しない。
- 準拠先: `POLICIES.md` §6、設計 §7.3/§7.4、検証仕様の slice 8/9、`docs/specs/formal-verification.md`、`authorization-boundary-matrix.json`、`formal-proof-runs.jsonl`。
- `WireRequest::parse` は top-level `Map::contains_key` を production `scan_top_level_keys` に接続する。helper は値を受け取らず、分類と最初の一致キーを返す。公開エラー、nested allow-list、serde、`args` の非再走査は維持する。公開 PT は独立 subset、分類、field echo、競合時の優先順位、有効リクエストの受理と `args` の保持を照合する。
- Required BE は独立 13 + 5 リテラルの全 `2^18` 部分集合（GW-P01/P04/P05/P06）。production 表の走査と優先順位を含むが、任意文字列集合、raw JSON の重複キーと深さ、allocation、internally tagged enum 変換、nested allow-list、`args` の意味論、`parse` 全体と製品全体の認可は含まない。

### slice 9 正規レーン

ホストは Windows x64（build 26300）。Kani は Ubuntu 24.04.4 / WSL2 x86_64、Cargo 1.99.0、Kani 0.68.0、CBMC 6.11.0。Windows 側 Cargo は 1.99.1。Windows 実行ログは [canonical raw output](slice9-canonical.txt)。

| コマンド | OS | exit | 判定 |
| --- | --- | --- | --- |
| `mise run test-formal` | Windows | 0 | Pass。gateway 36 件・recording 15 件 |
| `mise run check synvelis-gateway` | Windows | 0 | Pass |
| `mise run lint synvelis-gateway` | Windows | 0 | Pass |
| `mise run test synvelis-gateway` | Windows | 0 | Pass。548 件 |
| `mise run fmt-check` | Windows | 1 | Fail / InfrastructureFailure。`os error 206` |
| `mise exec -- prek run --all-files` | Windows | 0 | Pass（[raw output](slice9-prek.txt)） |
| `mise exec -- cargo fmt -p synvelis-gateway -- --check` | Windows | 0 | 補助証拠は Pass。正規の workspace fmt の代替ではない |

Kani は `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=wire::proofs::top_level_authorization_scan_bounded KANI_JOBS=1 mise run test-formal-kani` を使用した。起動・コンパイル込みの監視は Windows Git Bash の `timeout --kill-after=10s 360s`（TERM、10 秒の猶予後 KILL）、合否判定に使う Kani Verification Time の予算は 300 秒。runner は出力を実行終了時に返すため、両タイマーは別に扱う。peak memory は `unmeasured`。

| Kani 実走 | exit / runner / proof | 一致・check・到達 | Kani / runner / shell（秒） | raw output |
| --- | --- | --- | --- | --- |
| baseline | `0` / `pass` / Pass | 1 harness、0/271 failed、4/4 到達 | 149.46413 / 273.311 / 276 | [baseline](slice9-wire-scan-baseline.txt.gz) |
| 変異 | `1` / `fail` / Fail | 1 harness、期待値比較のみ 1/271 failed、3/4 到達 | 58.928825 / 97.812 / 100 | [mutant](slice9-wire-scan-mutant.txt.gz) |
| 復元後の最終 code head | `0` / `pass` / Pass | 1 harness、0/271 failed、4/4 到達 | 79.09208 / 124.449 / 127 | [final](slice9-wire-scan-final.txt.gz) |

Kani の raw output は空白と警告を含む stdout/stderr をそのまま gzip 化した。`gzip -cd` で元のログを読める。実走の機械可読記録は `formal-proof-runs.jsonl`。

### slice 9 変異検出

`M-WIRE-SCAN-ORDER` は `scan_top_level_keys` の `authority → implicit` を `implicit → authority` に入れ替え、表・照合・戻り値の組み立ては変えなかった。一時 diff の Git blob ID は `bd1839ce61142b268275cfd482fa9b2f645cce5d`。変異差分そのものはコミットせず、完全復元の `git diff --exit-code HEAD` は exit 0（[diff check](slice9-wire-scan-revert-diff-check.txt)）。

同じ選択 Kani の `actual == expected` が失敗した。Windows の選択 PT `mise run test synvelis-gateway --test formal_journal wire::authority_precedes_implicit_target` は、[baseline](slice9-wire-pt-baseline.txt) が exit 0、[変異](slice9-wire-pt-mutant.txt) が exit 101、[復元後](slice9-wire-pt-revert.txt) が exit 0。変異 PT の縮小例は `principal=null` と `selection=null` を持ち、authority ではなく `ImplicitTargetRejected { field: "selection" }` になった。変異・復元後の PT は `PROPTEST_DISABLE_FAILURE_PERSISTENCE=1` で一時回帰ファイル出力だけを抑止した。変異検出は局所 BE の保証範囲を広げない。

差分確認は `git diff --check` と `git diff --cached --check` が exit 0。独立 JSON 検査で 21 件の Property ID、slice 9 の 4 件の Pass 行、3 件の proof ledger と raw output、変異 ledger を照合した。開始 base からの変更は lease 内のみ。UI・実機・外部サービスを使用しない headless slice のため、GUI/EXT 検証は対象外とした。

残件: GrantPolicy の Required 局所 proof、bind と外部依存の conformance、Recovery ordering、K-RJ-01/K-GJ-01 の分解、全件コスト比較、full cause classifier、peak memory、検証済み Sync Commit。docs index は Coordinator が統合時に整備する。ローカル実走は変更範囲の証拠であり、統合は merge 後の対象 SHA の CI 証拠で判定する。

## slice 10 GrantPolicy の局所判定

開始時の `origin/main` は `87c30d8fab4dbcb927c26e299bf0abdd5762b226`、`afe8388d` の祖先確認は exit 0。最終検証前に `41688c02129fb578395f9868bfffbb286befb661` を取り込んだ。最終検証対象は `96d4b5bff7017a505136d180babf96aad7a86f1a`。`e2978e1b` との gateway、`Cargo.lock`、runner の差分はない。対象は `feature/659-grant-policy-proof`。境界・有限入力・oracle は [境界定義](slice10-grant-policy-boundary.md)、再実行は [形式検証仕様](../../docs/specs/formal-verification.md#synvelis659-slice-10-grantpolicy) を参照。作業中の失敗と変更は [action ledger](slice10-actions.jsonl) に残した。

環境は Windows x64 10.0.26300.9974、native Cargo 1.99.1。Kani は Ubuntu 24.04.4 LTS / WSL2 6.6.87.2 x86_64、Cargo 1.99.0、Kani 0.68.0、CBMC 6.11.0。provisioning は不要だった（[環境ログ](slice10-environment.txt.gz)）。raw log は `gzip -cd` で読める。peak memory は `unmeasured`。

### slice 10 Runtime Verification

| コマンド | OS | exit | 判定 |
| --- | --- | --- | --- |
| `mise run test-formal` | Windows | 0 | Pass。gateway 36 件・recording 15 件 |
| `mise run check synvelis-gateway` | Windows | 0 | Pass |
| `mise run lint synvelis-gateway` | Windows | 0 | Pass |
| `mise run test synvelis-gateway` | Windows | 0 | Pass。548 件 |
| `mise run fmt-check` | Windows | 1 | Fail / InfrastructureFailure。rustfmt 起動前の `os error 206` |
| `mise exec -- cargo fmt -p synvelis-gateway -- --check` | Windows | 0 | 補助証拠は Pass（canonical = mise task） |
| `mise exec -- prek run --all-files` | Windows | 0 | Pass（[raw output](slice10-prek.txt)） |

時刻・exit・raw output は [runtime](slice10-runtime-refreshed.txt.gz)。GP-P01 の 16 欠陥すべてについて生成した各 identity spine で 8 stage と明示 Commit 入口を検査する。human/descriptor/grant 次元 PT では store spy で消費呼出しが 0 回であることを確認する。budget を消費する正常経路は既存回帰を維持した。

### slice 10 Formal Verification

Kani の判定は `VERIFICATION:- SUCCESSFUL`、該当 1 harness、失敗 0、成功側 cover 到達、Verification Time 300 秒以内で行う。外部監視には `timeout --kill-after=10s 360s` を使う。初回の binding 一括・grant 次元はそれぞれ shell exit 124 / runner 観測 exit 143 で NotRun。Verification Time は未取得であり、360 秒を proof 完了コストとはみなさない。全実走の時刻・exit・runner JSON は [proof ledger](formal-proof-runs.jsonl) に記録する。

GP-P01 は取得済み task/permit の activation 判定（48 入力）と grant binding 判定（30 入力）について、局所 Kani が Pass。lookup の合成全体・公開理由・消費なしは Kani で証明しておらず、公開 PT の結果で区別する。一括 proof と 6/4/6 の試行は外部監視で停止し、採用境界の証拠に含めない。

| 局所 harness | exit / runner | failed / unreachable / cover | Kani / runner / shell（秒） |
| --- | --- | --- | --- |
| `task_permit_activation_bounded` | 0 / pass | 0/3863 / 451 / 3/3 | 8.680201 / 121.276 / 123 |
| `grant_binding_bounded` | 0 / pass | 0/3875 / 451 / 4/4 | 11.18118 / 63.799 / 66 |
| `descriptor_gate_bounded` | 0 / pass | 0/423 / 9 / 4/4 | 3.4663548 / 35.089 / 37 |

上の二つは借用比較のコストであり、lookup 合成の timeout と同じ対象の速度比較ではない。unreachable 件数は Kani の内部チェック集計であり、いずれも指定した cover はすべて到達した。

`M-GP-DESCRIPTOR-HUMAN-ORDER` は human の短絡を descriptor 照合より前に移した。選択 proof は `actual == expected` だけが失敗し、exit 1 / runner `fail`、1/423 failed、9 unreachable、3/4 cover、Kani 3.2394264 秒 / runner 48.815 秒 / shell 51 秒だった。公開 PT の同名選択は exit 101（不一致時の `PermitForStage`）。復元後のファイル blob は `fcc644e92ef6c167490786f115a1ad01d588ca13`、変異 blob は `849678d38427df02c96f33b8292c8556a82d3999`、変異 diff blob は `86e871f106ebbee840f10f67f427d1110fe716f9`。`git diff --exit-code HEAD -- crates/synvelis-gateway` は 0。復元後は選択 PT と `mise run test-formal` が exit 0、選択 Kani も exit 0 / runner `pass`、0/423 failed、9 unreachable、4/4 cover、Kani 3.1622372 秒 / runner 45.098 秒 / shell 47 秒。変異 lane の Fail は最終ローカル検証と区別する。

この時点の GP-P12 は **Required / NotRun**。typed set の事前構築で 32,768 入力と oracle を維持したが、`e2978e1b` では shell 361 秒 / exit 124、runner 357.237 秒 / 観測 exit 143。PR `768` の最終 base での再実行も shell 360 秒 / exit 124、runner 358.716 秒 / 観測 exit 143。Kani Verification Time、check と cover は未取得。局所境界を分けた後の結果は [GP-P12 集合述語と順序判定](#gp-p12-集合述語と順序判定) を参照する。

局所結果と公開 PT は認可全体、bind/serde、実 store/oracle/clock の conformance、永続化、並行 revoke、scope/effects exact BE、budget store transition、Recovery ordering を証明しない。K-RJ-01/K-GJ-01 の再設計、runner full cause classifier、peak memory 計測基盤、全件コスト比較、Sync Commit は残件とする。docs index は Coordinator が統合時に整備する。Synvelis 固有の規則を抽出したため Ruviform 還元候補はなく、Issue は起票しない。ローカル結果と統合受入は別であり、後者は merge 後の対象 SHA の CI 証拠で判定する。

PR `768` 作成直後の head `b343943b52e6c4d2ec87a467a0b45f9e528268a6` に対し、`gh pr view` の `statusCheckRollup` と `gh run list --branch feature/659-grant-policy-proof` はともに空だった。CI workflow は `workflow_dispatch` 専用で branch 自動起動がなく、manual dispatch は行っていない。

## GP-P12 集合述語と順序判定

PR `768` の merge commit `e1e6d18e77ad19c5a61c40a7c0eed07f25c1d007` を base とした。Windows x64 の `mise` から Ubuntu 24.04.4 LTS / WSL2 6.6.87.2 x86_64 の Cargo 1.99.0、Kani 0.68.0、CBMC 6.11.0 を使用した。Windows の runtime 検証は Cargo 1.99.1。peak memory は `unmeasured` とした。

旧単一 harness の 32,768 入力を狭める代わりに、permissions/data-access の集合 harness は各入力の全射影、capability は typed membership core の有限 iterator 射影の全 4 subset、順序 harness は述語結果の全組合せを対象とする。production ではこれらの述語を順序判定から遅延評価する。条件と保証範囲は [境界定義](slice10-grant-policy-boundary.md#gp-p12-の境界分離) を参照する。

公開入口の PT は、各生成 spine で六つの単独欠陥と五つの重複欠陥を `decide(RequestApply)` と `evaluate_commit` に与えた。両方の契約 reason、消費呼出し 0、有限 budget の消費差 0 を確認した。

| 局所 harness | checks failed / cover | Kani / shell 秒 | exit |
| --- | --- | --- | ---: |
| [`grant_capability_set_bounded`（復元後）](gpp12-capability-projection-final.txt.gz) | 0/569 / 2/2 | 3.2149532 / 49 | 0 |
| [`grant_permission_set_bounded`](gpp12-final-grant_permission_set_bounded.txt.gz) | 0/2684 / 2/2 | 148.28676 / 255 | 0 |
| [`grant_data_access_set_bounded`](gpp12-final-grant_data_access_set_bounded.txt.gz) | 0/2684 / 2/2 | 108.043106 / 204 | 0 |
| [`grant_dimension_order_bounded`（復元後）](gpp12-order-revert.txt.gz) | 0/306 / 8/8 | 5.888836 / 92 | 0 |

capability の全 4 subset を実 `BTreeSet` として直接検証する試行は、所有値の選択と全 fixture の借用列挙でそれぞれ [360 秒停止](gpp12-capability-owned-timeout.txt.gz)・[360 秒停止](gpp12-capability-table-timeout.txt.gz) し、各分岐で比較する試行はメモリ枯渇を避けるため [CBMC を停止](gpp12-capability-branch-memory-stop.txt.gz) した。最終設計では production `grant_allows_capability` が呼ぶ typed membership core `capability_ref_membership` を抽出し、Kani は同一 ID の要求版・異版を持つ有限 iterator 射影の全 4 subset を実 `CapabilityRef` 値等価で検証する。`BTreeSet` 構築・node 探索・iterator 完走自体は proof の対象外であり、実 container shell は `grant_capability_btree_shell_matches_bounded_truth_table` で全 4 行を接続する。復元後の選択 Kani は 0/569 failed、2/2 cover、Kani 3.2149532 秒、shell 49 秒、exit 0。接続 test は exit 0、shell 14 秒。

permissions・data-access・順序判定の既存計測は維持し、今回の変更は capability membership core の抽出、proof fixture、container shell 接続 test に限定した。各試行の対象と終了状態は [proof ledger](formal-proof-runs.jsonl) に記録した。

`M-GP-DIMENSION-ORDER` は [production の二つの条件](gpp12-priority-mutation.diff) を入れ替え、data-access を permissions より先に評価させた。[変異 Kani](gpp12-order-mutant.txt.gz) は reason と短絡の計 3 assertion が失敗し、exit 1、Kani 6.811411 秒、shell 82 秒、cover 6/8。公開 PT も、欠陥 mask `0b110000` で permissions の代わりに data-access の理由を観測し、[exit 101](gpp12-pt-mutant.txt.gz) だった。復元後は選択 Kani、[選択 PT](gpp12-pt-revert.txt)、[全 formal PT](gpp12-post-revert-test-formal.txt) が Pass した。

`M-GP-CAPABILITY-VERSION-BLIND` は `capability_ref_membership` を ID のみ比較へ変えた。変異 Kani は 1/533 failed、cover 0/2（2 unreachable）、Kani 18.588509 秒、runner 278.83 秒、shell 284 秒、exit 1。接続 test も `left: true / right: false` で exit 101、shell 144 秒。完全復元後は選択 Kani が Pass、接続 test が exit 0 へ戻った。変異 diff とログは [diff](gpp12-capability-version-mutation.diff.gz)、[変異 Kani](gpp12-capability-version-mutant-kani.txt.gz)、[変異 PT](gpp12-capability-version-mutant-pt.txt.gz)、[復元後 Kani](gpp12-capability-projection-final.txt.gz)、[復元後 PT](gpp12-capability-projection-pt-final.txt.gz) を参照する。

| Windows の実行入口 | exit | 結果 |
| --- | ---: | --- |
| `mise run test-formal` | 0 | Pass |
| `mise run check synvelis-gateway` | 0 | Pass |
| `mise run lint synvelis-gateway` | 0 | Pass |
| `mise run test synvelis-gateway` | 0 | Pass |
| `mise run fmt-check` | 1 | Windows のコマンド長制限（os error 206） |
| `mise exec -- cargo fmt -p synvelis-gateway -- --check` | 0 | 対象 package の整形 Pass |
| `mise exec -- prek run --all-files` | 0 | Pass。初回は jsonl の mixed line ending を hook が修正し、再実行で Pass |

実行ログは [runtime](gpp12-runtime.txt.gz)、[最終非回帰レーン](gpp12-capability-final-verification.txt.gz)、[prek 最終](gpp12-capability-prek-final.txt.gz)、[proof ledger](formal-proof-runs.jsonl) を参照する。上位の GP-P12 は bounded representative domain では **Pass** とするが、旧入力の直積を単一 harness で検証したわけではなく、局所結果を公開 reason と非消費に接続する production 配線も形式証明していない。capability の Pass は有限 iterator 射影の membership core に限り、`BTreeSet` 内部構造と iterator 完走は対象外である。任意長・任意構成の集合、連続時刻・全 epoch、実 store の並行更新、消費失敗時の再読取は対象外であり、Sync Commit は更新しない。

## 保証範囲と残件

K-RJ-03 は製品実装 `crc32` と incremental `Crc32` API の局所的な bounded proof であり、全体ジャーナル形式・任意長入力・製品全体へ転用しない。K-RJ-04 は slice 4 で Pass しており（sync `dbddb52f20d8a98e9f5a9d6e1a6571307cfb7659`、`formal-proof-runs.jsonl` の最終 record）、`SessionState` 4×4 と acceptance gate の有限全域の内側で新しい保証が追加された。ただしこの保証は有限全域の内側だけであり、recording workflow、crash recovery、永続化 ordering の証明ではない。slice 2 時点の solver 未完了（NotRun・cause class `solver`）は歴史的記録であり、現行 verdict は slice 4 の Pass である。

残件は K-RJ-01 の solver 完走、K-GJ-01 の coverage-preserving な次分解（slice7 は NotRun/cause class solver）、Authorization pure-core verification、Recovery ordering model、full cause classifier、peak memory 計測基盤、全件 cost comparison の残り、Sync Commit 整備である。slice 3 の 5 件 mutation matrix は完了し、いずれも killed だったが、これは oracle 検出能力の証拠であって assurance kind の引き上げではない。docs index は Coordinator が統合時に整備する。

## Conclusion

slice 1 は scope 内で完了した。slice 2 は selective interface、fail-closed configuration、zero-match fail-closed を実装・確認し、K-RJ-03 を記録された bound 内で完了した。K-RJ-04 は証明を弱めず NotRun/solver と正直に分類した。slice 3 は低コスト selective proof 3 件を再実行して cost を記録し、5 件の mutation matrix を killed として記録した。slice 4 は K-RJ-04 を有限全域の内側で Pass させた。slice 5 は K-RJ-01 の baseline と再設計後 final を実走したが、いずれも solver 未完了の NotRun であり、Required proof 完了とは記録しない。slice 6 は K-RJ-02 を Checkpoint/Finalize の kind 分割 2 shard で Pass させたが、この保証は固定長 kind・seq0・単一 record の内側に限る。slice 7 は K-GJ-01 の baseline/final selective proof を実走したが、いずれも solver 未完了の NotRun であり、Required proof 完了とは記録しない。Issue #659 全体は未完了であり、この記録は partial slice の証拠である。

## slice 11 GrantPolicy の budget 消費

| 検証 | 結果 |
| --- | --- |
| `policy::proofs::stage_consumption_request_bounded` | Pass。1 harness、0/774 failed、4/4 cover、Kani Verification Time 11.627008 秒、runner 46.220 秒。`evidence/sv659/slice11-stage-consumption-request.kani.txt.gz` |
| `policy::proofs::apply_budget_state_machine_bounded` | Pass。1 harness、0/199 failed、4/4 cover、Kani Verification Time 1.403998 秒、runner 43.178 秒。`evidence/sv659/slice11-apply-budget-state-machine.kani.txt.gz` |
| 公開 API 接続 | `mise run test-formal` Pass（gateway 38 件、recording 15 件）。`commit_spend_failure_uses_fresh_read_reason_order` が fresh read と revoked → expired → superseded → budget fallback を確認。 |
| M-GP-STAGE-NONCOMMIT-SPEND | Killed。変異時 Kani exit 1・公開 PT exit 101。復元は `slice11-mgp-stage-noncommit-spend-revert-check.txt.gz` で確認し、復元後 Kani exit 0・PT exit 0。peak memory は全件 `unmeasured`。 |

初回の budget harness 実装は concrete 全件展開で外部 360 秒監視に達し、配列 index 境界の harness 誤りもあった。いずれも製品反証ではなく、symbolic な有限射影と 4 回の逐次 machine へ境界を修正した後の結果だけを上表の verdict とする。対象外は durable ordering、crash/並行 commit、Recovery、`None` budget の全 `u64` 飽和責務である。

## slice 12 Authorization bind / external dependency conformance

base `744a852844db047e6bbc50cf37f26a505903aa03`、branch `feature/659-authorization-conformance`。本 slice は新規 Kani proof を追加せず、bind/store/oracle/clock の公開 conformance と既存 selective regression を検証した。peak memory は計測手段がないため全件 `unmeasured`。

### slice 12 Runtime Verification

| Windows x64 の実行入口 | exit | 結果 |
| --- | ---: | --- |
| `mise run fmt-check` | 1 | 環境依存の Windows コマンド長制限 `os error 206`（[log](slice12-fmt-check.txt)）。workspace 全体の Pass ではない。 |
| `mise exec -- cargo fmt -p synvelis-gateway -- --check` | 0 | 対象 package の整形 Pass（補助証拠、canonical = mise）。 |
| `mise run check synvelis-gateway` | 0 | Pass（[log](slice12-check.txt)）。 |
| `mise run lint synvelis-gateway` | 0 | Pass（[log](slice12-lint.txt)）。 |
| `mise run test synvelis-gateway` | 0 | Pass（[log](slice12-test.txt)）。 |
| `mise run test-formal` | 0 | Pass。gateway 51/51、recording 15/15（[log](slice12-test-formal.txt)）。 |
| `mise exec -- prek run --all-files` | 0 | Pass（[final log](slice12-prek-final.txt)）。 |

`formal_journal::conformance` の 13 test が bind positive/negative、dependency trace、store reopen equivalence、project oracle、clock smoke をカバーする。`memory_and_file_stores_are_observably_equivalent_across_reopen` は memory/file の同一 script trace と file reopen 後 state を照合した。

### slice 12 Formal Verification（selective regression）

| harness | exit / runner | failed / cover | Kani / runner / shell（秒） | artifact |
| --- | --- | --- | --- | --- |
| `policy::proofs::stage_consumption_request_bounded` | 0 / pass | 0 of 774 failed（29 unreachable）/ 4 of 4 | 12.221252 / 87.757 / 89 | [kani](slice12-stage-consumption-request.kani.txt.gz) |
| `policy::proofs::apply_budget_state_machine_bounded` | 0 / pass | 0 of 199 failed（1 unreachable）/ 4 of 4 | 1.7465048 / 45.8 / 47 | [kani](slice12-apply-budget-state-machine.kani.txt.gz) |
| `policy::proofs::grant_dimension_order_bounded` | 0 / pass | 0 of 306 failed（1 unreachable）/ 8 of 8 | 4.76491 / 49.921 / 51 | [kani](slice12-grant-dimension-order.kani.txt.gz) |

実行環境は Windows x64 上の `mise` から WSL2 Ubuntu 24.04.4 LTS x86_64、Kani 0.68.0、CBMC 6.11.0。成功側 cover はいずれも到達した。これらは既存局所 proof の regression であり、外部依存 shell・認可全体・Recovery ordering を新たに証明しない。run ledger は [formal-proof-runs.jsonl](formal-proof-runs.jsonl) に記録した。

### slice 12 mutation / revert

`M-SV659-FILE-CONSUME-SKIP` は `FilePolicyStore::try_consume_apply` が durable `Consume` append をスキップする変異（[diff](slice12-msv659-file-consume-skip-mutation.diff)）。変異時 `mise run test-formal` は exit 101、`conformance::memory_and_file_stores_are_observably_equivalent_across_reopen` が reopen 後の `consumed_applies` 欠落を検出した（[mutant](slice12-msv659-file-consume-skip-mutant-test-formal.txt.gz)、shell 33 秒）。`git apply -R` で完全 revert し、`git diff --exit-code -- crates/synvelis-gateway/src/durable_policy.rs` は exit 0（[check](slice12-msv659-file-consume-skip-revert-diff-check.txt.gz)）。post-revert `mise run test-formal` は exit 0（[log](slice12-msv659-file-consume-skip-post-revert-test-formal.txt.gz)、shell 10 秒）。mutation ledger は [mutation-runs.jsonl](mutation-runs.jsonl) に記録した。

### slice 12 の保証範囲と残件

bind/store/oracle/clock の positive conformance と negative/fail-closed case は公開入口で Pass。ただしこの結果は serde/raw JSON 全域、transport 認証、実 executor、scope/effects exact bounded proof、FS crash、append/fsync fault、並行 revoke/commit、project fence、durable ordering、Recovery model、時計源の単調性を証明しない。ordering model、K-RJ-01/K-GJ-01、runner full cause classifier、peak memory 計測基盤、Sync Commit は残件。docs index は Coordinator が統合時に整備する。ローカル実走は変更範囲の証拠であり、統合受入は merge 後の対象 SHA の CI 証拠で判定する。

## slice 13 Exact scope/effects bounded proof

branch 作成時 base `a4b58bedc36b97e9b26cfd0a12f9f3d3bba4c7d1`、最終検証前に `origin/main` `c626f757a7715e8f06eb6fdf078e838ede97d4f6` を merge した。branch `feature/659-scope-effects-proof`。merge は `crates/synvelis-gateway` を変更しなかった。対象は GP-P08/GP-P10 の Exact scope/effects 判定で、production seam、bounded representative proof、公開接続 conformance、mutation/revert を記録する。peak memory は計測手段がないため全件 `unmeasured`。

### slice 13 Runtime Verification

| Windows x64 の実行入口 | exit | 結果 |
| --- | ---: | --- |
| `mise run fmt-check` | 1 | 環境依存の Windows コマンド長制限 `os error 206`（[統合 log](slice13-postmerge-runtime-lanes.txt)）。workspace 全体の Pass ではない。 |
| `mise exec -- cargo fmt -p synvelis-gateway -- --check` | 0 | 対象 package の整形 Pass（補助証拠、canonical = mise）（[統合 log](slice13-postmerge-runtime-lanes.txt)）。 |
| `mise run check synvelis-gateway` | 0 | Pass（[統合 log](slice13-postmerge-runtime-lanes.txt)）。 |
| `mise run lint synvelis-gateway` | 0 | Pass（[統合 log](slice13-postmerge-runtime-lanes.txt)）。 |
| `mise run test synvelis-gateway` | 0 | Pass（[統合 log](slice13-postmerge-runtime-lanes.txt)）。 |
| `mise run test-formal` | 0 | Pass。gateway formal 54/54、recording formal 15/15（[統合 log](slice13-postmerge-runtime-lanes.txt)）。 |
| `mise exec -- prek run --all-files` | 0 | Pass（[統合 log](slice13-postmerge-runtime-lanes.txt)）。 |

公開接続は `policy::exact_resource_btree_shell_matches_bounded_truth_table`、`policy::effects_uncovered_write_denies_exact_scope`、`conformance::prepared_effects_metadata_feeds_public_authorization_path` が `mise run test-formal` で Pass した。prepared-effects conformance は実 `synvelis.operation.prepare` が導出した `PreparedEffects` を recording `PrepareAuthorizer` 経由で実 `PreparePolicy` に渡し、provisional/derived authorization の metadata、retained record、pinned oracle、emission boundary を独立期待表で照合する。provider transfer の real prepared-effects emission は現行 derivation が生成しないため Unsupported として昇格しない。

### slice 13 Formal Verification

実行環境は Windows x64 上の `mise` から WSL2 Ubuntu x86_64、Kani 0.68.0、CBMC 6.11.0。コマンドは各行とも `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=<harness> KANI_JOBS=1 mise run test-formal-kani`。

| harness | exit / verdict | failed / cover | Kani Verification Time / runner elapsed（秒） | artifact |
| --- | --- | --- | --- | --- |
| `policy::proofs::exact_resource_membership_bounded` | 0 / Pass | 0 of 729 failed（1 unreachable） / 2 of 2 | 0.96037215 / 44.465 | [kani](slice13-kani-policy--proofs--exact_resource_membership_bounded.txt.gz) |
| `policy::proofs::exact_resource_coverage_bounded` | 0 / Pass | 0 of 94 failed（1 unreachable） / 3 of 3 | 1.3690155 / 61.241 | [kani](slice13-kani-policy--proofs--exact_resource_coverage_bounded.txt.gz) |
| `policy::proofs::scoped_effects_denial_bounded` | 0 / Pass | 0 of 986 failed（1 unreachable） / 4 of 4 | 155.21233 / 205.237 | [kani](slice13-kani-policy--proofs--scoped_effects_denial_bounded.txt.gz) |
| `policy::proofs::stage_consumption_request_bounded`（regression） | 0 / Pass | 0 of 774 failed（29 unreachable） / 4 of 4 | 17.463331 / 67.445 | [kani](slice13-kani-policy--proofs--stage_consumption_request_bounded.txt.gz) |
| `policy::proofs::apply_budget_state_machine_bounded`（regression） | 0 / Pass | 0 of 199 failed（1 unreachable） / 4 of 4 | 1.5745571 / 44.285 | [kani](slice13-kani-policy--proofs--apply_budget_state_machine_bounded.txt.gz) |
| `policy::proofs::grant_dimension_order_bounded`（regression） | 0 / Pass | 0 of 306 failed（1 unreachable） / 8 of 8 | 5.4770617 / 58.258 | [kani](slice13-kani-policy--proofs--grant_dimension_order_bounded.txt.gz) |

成功側到達は新規 3 harness の cover で確認できた。run ledger は [formal-proof-runs.jsonl](formal-proof-runs.jsonl) に記録した。`scoped_effects_denial_bounded` は代表 truth table であり、unsupported 支配、read/write/delete の Exact scope fail-closed、create、disclosure、provider transfer の順序と lazy short-circuit を検証する。Kani 0.68.0 が実 `BTreeSet` 構築で compiler ICE になったため、typed finite projection proof と実 container shell の deterministic connection に分離した。ICE/timeout/external stop は Pass にしていない。

### slice 13 mutation / revert

`M-SV659-SCOPED-WRITE-CHAIN-SKIP` は `scoped_effects_denial` が `writes` を coverage chain へ連結しない変異（[diff](slice13-write-chain-mutation.diff)）。変異時 `mise run test synvelis-gateway effects_uncovered_write_denies_exact_scope` は exit 101 で、`expected deny, got PermitForStage` を観測した（[mutant](slice13-mutation-write-chain-mutant.txt)）。完全 revert 後、`crates/synvelis-gateway/src/policy.rs` の sha256 が pre-mutation snapshot `1c59b6fbe1fa3a39f97325f40a60c2f0185afb10c734c5d5002113b5ccd0ddf9` と一致し、同じ選択 test は exit 0 だった（[post-revert](slice13-mutation-write-chain-postrevert.txt)）。mutation ledger は [mutation-runs.jsonl](mutation-runs.jsonl) に記録した。Kani mutant run は NotRun。理由は、変異した chain を直接カバーする deterministic public authorization oracle が検出済みであり、限られた実行 budget を post-revert regression に使ったためである。

### slice 13 の保証範囲と残件

GP-P08/GP-P10 は bounded representative domain で **Pass** とする。ただし保証は typed finite projection と代表 truth table に限る。`BTreeSet` 内部構造、node 探索、iterator completeness、任意長/任意構成の集合、Dynamic/Snapshot scope、related graph closure、create/placement の GP-P09 全域、effects 導出全域、実 project executor、transport 認証、Recovery ordering、並行 revoke/commit、unsupported/disclosure/provider transfer の real prepared-effects 全到達は保証しない。docs index は Coordinator が統合時に整備する。ローカル実走は変更範囲の証拠であり、統合受入は merge 後の対象 SHA の CI 証拠で判定する。


## slice 14 create target defects bounded proof

base `e7096a1001be4aba5f900f9aba2e0551d4223303`、branch `feature/659-create-target-proof`。対象は GP-P09 の create axis で、production seam、bounded representative proof、公開接続 conformance、mutation/revert を記録する。peak memory は計測手段がないため全件 `unmeasured`。

最終検証前に `origin/main` `fac3472f86c5b731878933a7643e16f4a6ef4452` を merge した（merge commit `c5cda64ce684814f2d0602f7fcf2cbe9ca417fe7`）。merge は `crates/synvelis-gateway` を変更しなかったが、依存する `synvelis-project` が更新されたため runtime lanes と新規 harness を再実行した。post-merge は package fmt exit 0・check exit 0・lint exit 0・test exit 0・test-formal exit 0（gateway 60/60、recording 15/15）・prek exit 0。新規 harness は exit 0、0/740 failed、cover 8/8、VT 3.8019104 秒、runner 36.714 秒、shell 38 秒だった（[final kani](slice14-final-create-target-defects.kani.txt.gz)）。selective regression は merge が gateway を変更しないため直前の Pass を regression 証拠として用いる。

### slice 14 Runtime Verification

| Windows x64 の実行入口 | exit | 結果 |
| --- | ---: | --- |
| `mise run fmt-check` | 1 | 環境依存の Windows コマンド長制限 `os error 206`（[log](slice14-fmt-check.txt)）。workspace 全体の Pass ではない。 |
| `mise exec -- cargo fmt -p synvelis-gateway -- --check` | 0 | 対象 package の整形 Pass（補助証拠、canonical = mise）（[log](slice14-cargo-fmt-package.txt)）。 |
| `mise run check synvelis-gateway` | 0 | Pass（[log](slice14-check.txt)、15 秒）。 |
| `mise run lint synvelis-gateway` | 0 | Pass（[log](slice14-lint.txt)、17 秒）。 |
| `mise run test synvelis-gateway` | 0 | Pass（[log](slice14-test.txt)、90 秒）。 |
| `mise run test-formal` | 0 | Pass。gateway formal 60/60、recording formal 15/15（[log](slice14-test-formal.txt)、29 秒）。 |
| `mise exec -- prek run --all-files` | 0 | Pass（[log](slice14-prek.txt)、18 秒）。 |

公開接続は `create_target_public_matrix_fail_closed_without_budget` が 4 欠陥の opaque reason・oracle probe 有無・apply budget 非消費を、`create_target_positive_consumes_commit_budget` が正例 commit の 1 unit 消費を、`create_effect_public_path_matches_target_axis_contract` が typed `CreateEffect` でも同じ production create axis を使うことを、`create_target_missing_required_placement_denies_without_budget` が placement required の missing range を fail-closed で拒否することを確認した。

### slice 14 Formal Verification

実行環境は Windows x64 上の `mise` から WSL2 Ubuntu x86_64、Kani 0.68.0、CBMC 6.11.0。コマンドは各行とも `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=<harness> KANI_JOBS=1 mise run test-formal-kani`。

| harness | exit / verdict | failed / cover | Kani Verification Time / runner elapsed / shell（秒） | artifact |
| --- | --- | --- | --- | --- |
| `policy::proofs::create_target_defects_bounded` | 0 / Pass | 0 of 740 failed（1 unreachable） / 8 of 8 | 2.456504 / 76.133 / 78 | [kani](slice14-create-target-defects.kani.txt.gz) |
| `policy::proofs::exact_resource_membership_bounded`（regression） | 0 / Pass | 0 of 729 failed（1 unreachable） / 2 of 2 | 1.0033811 / 47.337 / 49 | [kani](slice14-kani-policy--proofs--exact_resource_membership_bounded.txt.gz) |
| `policy::proofs::exact_resource_coverage_bounded`（regression） | 0 / Pass | 0 of 94 failed（1 unreachable） / 3 of 3 | 0.32470962 / 44.667 / 46 | [kani](slice14-kani-policy--proofs--exact_resource_coverage_bounded.txt.gz) |
| `policy::proofs::grant_dimension_order_bounded`（regression） | 0 / Pass | 0 of 306 failed（1 unreachable） / 8 of 8 | 5.3176217 / 50.153 / 51 | [kani](slice14-kani-policy--proofs--grant_dimension_order_bounded.txt.gz) |
| `policy::proofs::scoped_effects_denial_bounded`（regression） | 0 / Pass | 0 of 986 failed（1 unreachable） / 4 of 4 | 177.7267 / 223.352 / 225 | [kani](slice14-kani-policy--proofs--scoped_effects_denial_bounded.txt.gz) |

成功側到達は `create admitted` を含む 8/8 cover で確認できた。run ledger は [formal-proof-runs.jsonl](formal-proof-runs.jsonl) に記録した。`1 unreachable` は既存 harness と同じ Kani 内部の到達不能 check 表記であり、cover 到達を代替しない。timeout/external stop は Pass にしていない。

### slice 14 mutation / revert

`M-SV659-CREATE-KIND-SKIP` は production `create_axis_denial` から kind 欠陥分岐を除去する変異（[diff](slice14-create-kind-skip-mutation.diff)）。baseline の公開 conformance は exit 0（shell 6 秒）、baseline Kani は exit 0・VT 2.456504 秒だった。変異時、公開 conformance は exit 101 で kind 不許可行が `PermitForStage` になり（[mutant test](slice14-create-kind-skip-mutant-test.txt.gz)、shell 14 秒）、Kani は exit 1・2/652 failed・cover 6/8 だった（[mutant kani](slice14-create-kind-skip-mutant.kani.txt.gz)、VT 2.2728782 秒、runner 66.703 秒、shell 68 秒）。

復元後は `crates/synvelis-gateway/src/policy.rs` の sha256 が pre-mutation snapshot `c47dec19bd1ebbdc5997cb65162beb53111b56afa61abad711bc714dd472b41d` と一致した（[check](slice14-create-kind-skip-revert-check.txt)）。post-revert の公開 conformance は exit 0（shell 107 秒、[log](slice14-create-kind-skip-postrevert-test.txt)）、post-revert Kani は exit 0・0/740 failed・cover 8/8・VT 9.618241 秒・runner 217.458 秒・shell 223 秒だった（[kani](slice14-create-kind-skip-postrevert.kani.txt.gz)）。mutation ledger は [mutation-runs.jsonl](mutation-runs.jsonl) に記録した。

### slice 14 の保証範囲と残件

GP-P09 は bounded representative domain で **Pass** とする。ただし保証は no-placement 射影における create axis の有限 truth table、親/kind の typed finite projection、公開 target/effects 接続に限る。`BTreeSet` 内部構造、node 探索、iterator completeness、任意長/任意構成の集合、Dynamic/Snapshot scope、related graph closure、placement 全形態、range 端点・型不一致、args-derived/typed placement の全データ接続、実 project 作成後状態、実 executor、transport 認証、Recovery ordering は保証しない。現行 fixture capability は placement args を持たず schema が unknown field を拒否するため、malformed placement args の public bind 注入は Unsupported とする。docs index は Coordinator が統合時に整備する。ローカル実走は変更範囲の証拠であり、統合受入は merge 後の対象 SHA の CI 証拠で判定する。

## slice 15 K-RJ-01 exact-length decomposition proof

最終検証前に `origin/main` `30af84f53669c4099fab789998d17f22b592f950` を取り込んだ。merge は `crates/synvelis-recording` と本 slice の検証文書に触れず、主に vcs-write fault matrix と docs index だった。branch `proof/659-recording-replay-decomposition`。対象は RJ-P01/K-RJ-01 の ≤44 byte replay 分類契約だけで、K-GJ-01、Recovery ordering、gateway proof は対象外。peak memory は計測手段がないため `unmeasured`。

### slice 15 Runtime Verification

| Windows x64 の実行入口 | exit | 結果 |
| --- | ---: | --- |
| `mise run fmt-check` | 1 | 環境依存の Windows コマンド長制限 `os error 206`（[log](slice15-postmerge-runtime-lanes.txt)）。workspace 全体の Pass ではない。 |
| `mise exec -- cargo fmt -p synvelis-recording -- --check` | 0 | 対象 package の整形 Pass（補助証拠、canonical = mise）（[log](slice15-postmerge-runtime-lanes.txt)）。 |
| `mise run check synvelis-recording` | 0 | Pass（[log](slice15-postmerge-runtime-lanes.txt)）。 |
| `mise run lint synvelis-recording` | 0 | Pass（[log](slice15-postmerge-runtime-lanes.txt)）。 |
| `mise run test synvelis-recording` | 0 | Pass。unit/integration test は全件 Pass（[log](slice15-postmerge-runtime-lanes.txt)）。 |
| `mise run test-formal` | 0 | Pass。gateway 60/60、recording 16/16（[log](slice15-postmerge-runtime-lanes.txt)）。 |

追加した deterministic oracle `short_complete_frame_classification_branches` は、zero-length payload frame について valid CRC + seq0 が `BadLength`、valid CRC + seq1 が `SequenceGap`、CRC 不一致が `BadChecksum` になることを固定する。zero-length payload frame は valid record ではない。

### slice 15 solver-bound の実測分類

失敗は timeout/external termination であり Pass ではない。正規 lane は `mise run test-formal-kani`、probe も同じ lane から実行した。

| probe | verdict / exit | 計測 | artifact |
| --- | --- | --- | --- |
| 旧 monolithic `replay_journal_contract_bounded`（short parser 適用後） | NotRun/cause class `solver`、runner exit 143・wrapper exit 124 | runner 358.564 秒、`VERIFICATION:- SUCCESSFUL` なし | [probe](slice15-probe-shortparse-original.txt) |
| dynamic-length complete-frame shard | NotRun/cause class `solver`、runner exit 143・wrapper exit 124 | runner 358.942 秒 | [probe](slice15-probe-complete-frame.txt) |
| dynamic-length header boundary shard | NotRun/cause class `solver`、runner exit 143・wrapper exit 124 | runner 178.458 秒 | [probe](slice15-probe-header-boundary.txt) |
| payload24 固定・trailing length symbolic | NotRun/cause class `solver`、runner exit 143・wrapper exit 124 | runner 234.381 秒 | [probe](slice15-probe-complete-p24-trailing.txt) |
| len44 固定・payload length symbolic | Pass | VT 16.594875 秒、runner 48.257 秒 | [probe](slice15-probe-complete-len44-anypayload.txt) |
| len44 固定・全 byte 完全任意 | Pass | VT 6.481427 秒、runner 34.838 秒 | [probe](slice15-probe-exact-len44-unconstrained.txt) |

したがって支配的な未完走境界は CRC 単独ではなく、動的 slice 長を solver 入力に含む形である。coverage を落とさないため、最終 proof は入力長を harness 境界で 0..=44 に分割し、各 shard 内の byte 内容を完全に任意とする。

### slice 15 Formal Verification

実行環境は Windows x64 上の `mise` から WSL2 Ubuntu x86_64、Kani 0.68.0、CBMC 6.11.0、`KANI_JOBS=1`。

| harness / 実行 | exit / verdict | failed | Kani Verification Time / runner elapsed（秒） | artifact |
| --- | --- | --- | --- | --- |
| `replay_exact_len00_bounded` … `replay_exact_len44_bounded`（45 harness） | 0 / Pass | 各 harness 0 failed | max 17.80634（`replay_exact_len36_bounded`）・sum 230.89725592 / runner 379.508 | [kani](slice15-krj01-exact-length-matrix-postmerge.txt) |
| `replay_len*` classification shards（15 harness） | 0 / Pass | 各 harness 0 failed | max 10.663963（`replay_len44_complete_frame_bounded`）・sum 49.69999255 / runner 109.241 | [kani](slice15-krj01-replay-len-shards.txt) |
| `replay_len44_complete_payload00_bounded` | 0 / Pass | 0 of 997 failed（42 unreachable） | 16.946337 / 43.323 | [kani](slice15-krj01-payload00-exact-oracle.txt) |
| `encode_replay_roundtrip_checkpoint_bounded` / `encode_replay_roundtrip_finalize_bounded`（regression） | 0 / Pass | 各 harness 0 of 1568 failed | finalize 140.46748・checkpoint 222.40695 / runner 405.626（直列 2 件） | [kani](slice15-krj02-roundtrip-regression.txt) |

exact-length matrix は入力長以外の assume を置かない。45 shard の union は旧 `len <= 44` 任意入力領域を重複なく覆う。class 別 shardは coverage の代替ではなく、magic/version/cap/torn boundary/complete frame/zero-length/max payload の `StopReason` を pin する補助 oracle である。zero-length payload harness は独立に CRC を再計算し、CRC 不一致 → seq 非零 → payload shape 不正の分類順を検査する。run ledger は [formal-proof-runs.jsonl](formal-proof-runs.jsonl) に記録した。

### slice 15 mutation / revert

`M-SV659-SHORT-SEQ-CLASSIFICATION-FLIP` は short replay の seq 分類を `seq != 0` から `seq == 0` へ反転する変異（[diff](slice15-seq-classification-mutation.diff)）。変異時 `mise run test-formal` は exit 101 で、`short_complete_frame_classification_branches` が失敗した（[mutant test](slice15-seq-mutant-test-formal.txt)）。選択 Kani harness `replay_len44_complete_payload00_bounded` も exit 1・2/997 failed・`VERIFICATION:- FAILED` だった（[mutant kani](slice15-seq-mutant-payload00.kani.txt)、VT 43.038605 秒、runner 69.278 秒）。

復元後は `crates/synvelis-recording/src/journal.rs` の sha256 が pre-mutation snapshot `1242e10db48a41e7aad6353a4a472b5da5cb1e472b1075c663615a894fbf31d5` と一致し、pre-mutation copy との `cmp` は exit 0 だった（[check](slice15-seq-revert-check.txt)）。post-revert `mise run test-formal` は exit 0（[runtime log](slice15-postmerge-runtime-lanes.txt)）、post-revert Kani は exit 0・0/997 failed・VT 19.726189 秒・runner 58.509 秒だった（[kani](slice15-seq-postrevert-payload00.kani.txt)）。mutation ledger は [mutation-runs.jsonl](mutation-runs.jsonl) に記録した。

### slice 15 の保証範囲と残件

RJ-P01/K-RJ-01 は ≤44 byte 任意入力について **Pass** とする。保証するのは panic なし、closed `StopReason`、prefix/seq/last_seq 整合、`CleanEnd` iff 全 byte 検証、verified prefix 再 replay である。この領域では最小 valid frame が 45 byte なので valid record は存在せず、verified records は常に空である。したがって valid record decode 成功、非空 verified records に対する prefix 再 replay、Chunk allocation、複数 record stream、44 byte 超入力、`MAX_PAYLOAD` 近傍の大 frame、FS recovery は保証しない。valid decode 成功は K-RJ-02 の Checkpoint/Finalize round-trip proof が固定長 kind・seq0・単一 recordに限って補うが、Chunk や複数 record へ転用しない。cap 超過 length は ≤44 byte 入力でも header 内に表現できるため class shardで `BadLength` を証明した。

ローカル実走は変更範囲の証拠であり、統合受入は merge 後の対象 SHA の CI 証拠で判定する。docs index は Coordinator が統合時に整備する。K-GJ-01、Recovery ordering、runner full cause classifier、peak memory 計測基盤、Sync Commit 整備は残件である。

## slice 16 gateway replay decomposition

K-GJ-01 は **Required / NotRun**。目標の全45 shard Pass は未達であり、#659 を close しない。詳細な command・OS・exit・cost・harness別結果は [slice16 report](slice16-report.md)、[45行の matrix](slice16-cost-mutation-matrix.json)、[proof ledger](formal-proof-runs.jsonl) を参照する。

- 入力長 0..=44 の45 shardを定義し、byte 内容は完全に任意のまま維持した。最終コード `8b6e63f2cd631c9c00f43672cfd2c8df2046c8ae` の len00..19 は20/45件 Pass。残る行は NotRun。最新の全 matrix 実行は最初の len43 が CBMC 300秒の外側予算で停止したため、残りを実施済みとしない。
- class oracle 8件は全て Pass、0 failed、VT最大174.44226秒・合計1054.014726秒、runner1146.078秒。payload00単独は VT65.344734秒・runner114.979秒で Pass。classは固定header/length等の限定領域で、任意byte matrixの代替ではない。
- K-GJ-02/03回帰は Pass。VT36.805035秒/24.104198秒、runner82.35秒/69.63秒、対象コードは各 metadata/ledger に記録する。固定payload長・単一frameの保証を可変長streamへ転用しない。
- Windows の canonical check/lint/test gateway と test-formal は exit0 / Pass。test-formal は gateway62件・recording16件 Pass。fmt-check は os error206、exit1 / verification NotRun。package fmtは exit0 / Passの補助証拠で、canonical成功へ読み替えない。

productionでは受理frameが最低20byte進む条件を明示した有限走査へ変更した。oracleでは record数とpayload長の上限を assert した上で全field・全byteを比較し、元のseq/prefix/CleanEnd oracleとrecords同一性を維持した。parser/CRC/allocationのproof-only置換、unwinding assertions無効化、出力状態へのassumeはない。class/最小frameでは期待prefixをassertしてから固定長でproduction replayを呼ぶ。

`M-SV659-GATEWAY-SEQ-CLASSIFICATION-FLIP` は production seq guard を反転する変異である（[diff](slice16-seq-mutation.diff)）。native oracleは exit101 / Fail、Kaniは exit1 / Fail、2/678 failedでstop分類とseq連番のassertionを検出した。byte-for-byte revert後のSHA256は `199FED50FEC4AD41B92D9246F4C04ECF95F35AD3F66FDE260C54F0A34D1EF0AC` と一致し、test-formal exit0、Kani exit0 / Pass（VT65.13415秒・runner110.855秒）だった。[mutation receipt](slice16-mutation.json) と [revert check](slice16-revert-check.json) に記録する。

全域 Sync Commit は更新しない。frozen shard/class と既存回帰の局所対象SHAを全域の証明済みSHAと混同しない。開始HEADのみの候補snapshotにはverified Sync Commitを付けない。最新code/hashと各実走の対応はmetadata/ledgerに分離した。

Kani関連22 receiptのcanonical invocation stopwatch合計は5800.4871079秒で、compile/loadingと失敗probe・mutation/revertも含む。単発の計測値で性能改善の因果は主張しない。memoryは約1秒採取のprocess tree RSSで正確なpeakではなく、外側停止はResource Limit、CBMC内部のSymex/Solver段階は未確定である。監視側のSIGTERM/SIGKILLをOOM・反例・内部deadlockと混同しない。

残るのは任意入力20..44byteの全域証明、必要なparse/CRC/allocation接続の次分解、Authorization/Recovery等の別blocking rowである。class正例でallocation/非空prefix/2recordへ到達しても、それを44byte全域・cap近傍の有効payload・file/FS/recovery・製品全体へ転用しない。独立レビューはtaskのsubagent禁止指定によりNotRun。docs indexはCoordinatorが統合時に整備し、統合受入はmerge後main SHAのCI証拠で別途判定する。

## slice 17 gateway replay decomposition

[実行報告](slice17-report.md)、[shard 別 matrix](slice17-matrix.json)、[proof ledger](formal-proof-runs.jsonl) を参照する。長さ 20〜44 byte の入力を、先頭ヘッダー不正、先頭フレーム不足、完全な先頭フレームの payload 長ごとに分割した。公開 replay と prefix 再 replay の oracle を共有し、CRC・seq・payload・末尾 byte の任意性を保っている。

K-GJ-01 は **Required / NotRun**。最終コードでは既存 len00〜19 の20件、拒否領域の2件、および固定 len43/P23 が Pass。可変末尾を含む payload 長別 matrix は最初の P23 が CBMC の外側300秒で停止し、残り24件には到達しなかった。全域 Sync Commit は未更新である。

既存 class 8件（payload00 を含む）、K-GJ-02/03 は最終コードで Pass。CRC 不一致の分類変異を native と Kani の両方で検出し、byte-for-byte 復元後の test-formal と payload00 を再実行して Pass を確認した。借用 parser の比較結果は [実行報告](slice17-report.md) に残し、production の `journal.rs` は main と同じ実装に復元した。

部分 proof の保証は実走した入力領域に限る。44 byte 超、cap 近傍の有効 payload、実行時 allocation failure、file/FS/recovery、Authorization、製品全体は保証外である。Recovery と Authorization の blocking row は別途追跡する。

## Slice 18 gateway replay の末尾長分割

先頭フレームが収まる入力を固定の入力長、先頭 payload 長、末尾長で分けた。末尾20 byte以上では第2ヘッダー拒否、フレーム不足、収まる第2 payload 各長を個別に検証できる。短い入力と先頭拒否の既存 shard を含めた397件で、0〜44 byte の入力領域を覆う。[入力分割 matrix](slice18-matrix.tsv)。

K-GJ-01 は **Required / NotRun**。部分 proof、固定 P23 の比較、回帰、mutation と復元、コスト、実行対象の SHA は [実行報告](slice18-report.md) を参照する。全域の Sync Commit は未更新である。

## Slice 20 gateway replay の outcome 分割一般化

[実行報告](slice20-report.md)、[置換 matrix](slice20-matrix.tsv)、[coverage audit](slice20-coverage-audit.json)、[proof ledger](formal-proof-runs.jsonl) を参照する。slice 19 の outcome proof を共有 helper と harness 生成 macro へ一般化し、`P20/T04` を3件、`P00/T21/Q00` を5件に coverage-preserving に分割した。親2行は Required / NotRun のまま残し、全域は401+8=409行である。

K-GJ-01 は **Required / NotRun**。最終 code target `99d44de264d1ad8dbf57acb39c558ae86a4852f1` で新規8件はすべて300秒以内に Pass し、VT 最大は110.977秒だった。len00〜19、先頭拒否2件、既存 class、K-GJ-02/03、slice 19 の代表2件も Pass。CRC優先順位を逆転する mutation は native と新規 child shard の両方で検出し、byte-for-byte revert 後の再実行は Pass だった。全域 Sync Commit は未更新である。

## Slice 21 gateway replay の header-only terminal 分割

[実行報告](slice21-report.md)、[置換 matrix](slice21-matrix.tsv)、[coverage audit](slice21-coverage-audit.json)、[proof ledger](formal-proof-runs.jsonl) を参照する。`T = 16..=19` の代表 parent `P00/T16` と `P04/T19` を、先頭フレームの3結果と受理後の第2ヘッダー terminal 5種別に coverage-preserving に分割した。親2行は Required / NotRun のまま残し、全域は407+14=421行である。

K-GJ-01 は **Required / NotRun**。子14件はすべて300秒以内に Pass し、VT 最大は140.403秒だった。len00〜19、先頭拒否2件、既存 class、K-GJ-02/03、slice 20 の代表2件も Pass。cap超過長を torn tail へ誤分類する mutation は native と新規 child shard の両方で検出し、byte-for-byte revert 後の再実行は Pass だった。全域 Sync Commit は未更新である。

## Slice 22 gateway replay の header-only terminal parent 一般化

[実行報告](slice22-report.md)、[置換 matrix](slice22-matrix.tsv)、[coverage audit](slice22-coverage-audit.json)、[proof ledger](formal-proof-runs.jsonl) を参照する。slice 21 の header-only terminal 分割を `P01/T17` と `P02/T18` へ coverage-preserving に適用し、compile-time 形状を `16 <= T <= 19` かつ `P + T <= 24` へ一般化した。親2行は Required / NotRun のまま残し、全域は419+14=433行、75 Pass・358 Required / NotRunである。

K-GJ-01 は **Required / NotRun**。parent proof の target `48f9c8968c1ddc2e3c3150a7ec53a414323b30bd` で子14件はすべて300秒以内に Pass し、VT 最大は145.646秒だった。len00〜19、先頭拒否2件、既存 class、K-GJ-02/03、slice 20/21 の代表も target `8315dcaabe765b5361f691113ce2fde7f3a9886b` で Pass。cap超過長を torn tail へ誤分類する mutation は native と新規 child shard の両方で検出し、byte-for-byte revert 後の再実行は Pass だった。全域 Sync Commit は未更新である。

## Slice 23 gateway replay の short-tail parent 一般化

[実行報告](slice23-report.md)、[置換 matrix](slice23-matrix.tsv)、[coverage audit](slice23-coverage-audit.json)、[proof ledger](formal-proof-runs.jsonl) を参照する。slice 20 の short-tail outcome 分割を `P00/T00`、`P05/T07`、`P09/T15` へ coverage-preserving に適用した。親3行は Required / NotRun のまま残し、全域は430+9=439行、84 Pass・355 Required / NotRunである。

K-GJ-01 は **Required / NotRun**。parent proof の target `7d8a943eb53f15bb7d09337ea85f6a8bbb805f7c` で子9件はすべて300秒以内に Pass し、VT 最大は93.767秒だった。len00〜19、先頭拒否2件、既存 class、K-GJ-02/03、slice 20〜22 の代表も target `be8938e6188b9af0217f258e56a1c466519d5dcf` で Pass。ヘッダー未満の trailing bytes を BadMagic へ誤分類する mutation は native と新規 child shard の両方で検出し、byte-for-byte revert 後の再実行は Pass だった。全域 Sync Commit は未更新である。
## Slice 24 gateway replay の short-tail parent 一般化

[実行報告](slice24-report.md)、[置換 matrix](slice24-matrix.tsv)、[coverage audit](slice24-coverage-audit.json)、[proof ledger](formal-proof-runs.jsonl) を参照する。slice 20 の short-tail outcome 分割を `P01/T00`、`P06/T08`、`P10/T14` へ coverage-preserving に適用した。親3行は Required / NotRun のまま残し、全域は436+9=445行、93 Pass・352 Required / NotRunである。

K-GJ-01 は **Required / NotRun**。parent proof と回帰の target `10f2ec5e3ccc70356b03db4b54f8f86877eb83de` で子9件はすべて300秒以内に Pass し、VT 最大は124.923秒だった。len00〜19、先頭拒否2件、K-GJ-02/03、slice 20〜23 の代表も Pass。既存 class の初回実行は外側 CBMC timeout で NotRun となったが、再実行では8/8件が300秒以内に Pass し、VT 最大は263.995秒だった。

先頭フレームで seq 不一致を CRC 不一致より先に返す mutation は、native oracle と `outcomes::p01_t00::first_bad_checksum` の両方で検出した。byte-for-byte revert 後の native と Kani 再実行は target `61924d926ac718b9a6dd0aace32f9496e07d2485` で Pass だった。全域 Sync Commit は未更新である。

## Slice 25 gateway replay の short-tail parent 一般化

[実行報告](slice25-report.md)、[置換 matrix](slice25-matrix.tsv)、[coverage audit](slice25-coverage-audit.json)、[proof ledger](formal-proof-runs.jsonl) を参照する。slice 20 の short-tail outcome 分割を `P02/T00`、`P07/T08`、`P08/T15` へ coverage-preserving に適用した。親3行は Required / NotRun のまま残し、全域は442+9=451行、102 Pass・349 Required / NotRunである。

K-GJ-01 は **Required / NotRun**。parent proof と回帰の target `3382e78b9deedb77b13cc0e4a7b62a6a04108396` で子9件はすべて300秒以内に Pass し、VT 最大は85.594秒だった。len00〜19、先頭拒否2件、K-GJ-02/03、slice 20〜23 の代表も Pass。既存 class は `payload00` の外側 CBMC timeout で Required / NotRun とし、反例や oracle 失敗とは区別した。

ヘッダー未満の trailing bytes を BadMagic へ誤分類する mutation は、native oracle と `outcomes::p07_t08::first_accepted` の両方で検出した。byte-for-byte revert 後の native と Kani 再実行は target `e8ec58c0b5d24dc7df9ebf6533670afe738548f1` で Pass だった。全域 Sync Commit は未更新である。

## Slice 27 gateway replay の short-tail parent 一般化

[実行報告](slice27-report.md)、[置換 matrix](slice27-matrix.tsv)、[coverage audit](slice27-coverage-audit.json)、[proof ledger](formal-proof-runs.jsonl) を参照する。slice 20 の short-tail outcome 分割を `P03/T00`、`P08/T08`、`P07/T15` へ coverage-preserving に適用した。親3行は Required / NotRun のまま残し、全域は448+9=457行、111 Pass・346 Required / NotRunである。

K-GJ-01 は **Required / NotRun**。parent proof の target `015a64ff5ae86430c4471dab7b1566747b53b40a` で子9件はすべて300秒以内に Pass し、VT 最大は94.364秒だった。len00〜19、先頭拒否2件、class outcome 代表、K-GJ-02/03、slice 20〜25 の代表も Pass。回帰 target は evidence script 追加前後の `d2dcdbdfda972d695cec1c040d566db27d55e27f` と `765b7be20c78a930fbf3666501d6423ed18b8ac4` に分かれるが、source/harness hash は同一である。

CRC より seq を先に検査する mutation は、native oracle exit 101 と `outcomes::p03_t00::first_bad_checksum` exit 1 で検出した。byte-for-byte revert 後の native と Kani は merge `6f72c5eb2050bc2c80487b6c6582e9a6c8e89de0` の target で Pass だった。origin/main `69513284` の取込み後、fmt package、check、lint、test、test-formal は Pass、`mise run fmt-check` は Windows OS error 206 の NotRun である。全域 Sync Commit は未更新である。

## slice 40 Recovery/ordering explicit-state model

[実行報告](slice40-report.md)、[model evidence](slice40-recovery-ordering-model.json)、[lane logs](slice40-lanes/)、[consistency audit](slice40-audit.txt) を参照する。slice 40 は Recovery/操作順序について、TLA+/TLC の代わりとなる有限 explicit-state checker `tools/check-recovery-ordering-model.mjs` を追加し、`mise run test-formal-recovery-model` を正規入口にした。対象は recording checkpoint/recovery ordering と recording commit idempotency ordering、media 2 chunk・commit 2 attempt・run あたり高々 1 crash（recording terminal finalized state 前の atomic action boundary）の安全性 invariant である。

最終 canonical 実行は exit 0 / Pass。`recording-checkpoint-recovery` は 1393 states / 1540 transitions、`recording-commit-idempotency` は 326 states / 461 transitions で、wall-clock 0.057764 秒、最大 sampled RSS 57,507,840 byte だった。negative control 6件は media sync 前 checkpoint→ROP-1、resume seq 衝突→ROP-6、scan が durable prefix を落とす操作→ROP-2、違法 session finalize→ROP-5、registry 無視 retry→ROP-4、registry entry を伴わない commit 適用→ROP-4 に対応し、すべて killed だった。sampled RSS は OS-level peak ではなく、exact peak memory は未計測である。

最終実行前に `origin/main` `bd25f04f30086cfae774fc2e066b70d7d3c8e306`（ruviform pin 更新による `Cargo.lock` 差分のみ）を fast-forward で取り込み、merge 後 HEAD で以下を実行した。

独立 oracle 回帰は `mise run test-formal` exit 0。Windows の `mise run fmt-check`、`mise run check/lint/test synvelis-recording`、`mise run check/lint/test synvelis-gateway` も exit 0。選択 Kani regression は `KANI_PACKAGE=synvelis-recording KANI_HARNESS=session_transitions_exhaustive KANI_JOBS=1` で exit 0 / runner verdict pass、0/269 failed（4 unreachable）、Verification Time 5.1481223 秒、runner elapsed 58.579 秒、shell wall-clock 61 秒だった。外側 `timeout 360` は発火していない。`mise exec -- prek run --all-files` も exit 0。

この Pass を製品全体、実 filesystem 全域、byte codec、複数 stream、並行 writer、gateway commit journal、Authorization budget/revoke 並行性、liveness、K-GJ-01 残余 proof へ転用しない。commit 成功は live mutation と durable marker を意味し、project save を意味しない。AC7 の根拠は増えたが、AC3/AC6/AC12/AC13 が残るため Issue #659 は close せず、全域 Sync Commit も更新しない。

## slice 41 Authorization public explicit-state oracle

[boundary](slice41-authorization-explicit-state-boundary.md)、[lane logs](slice41-lanes/)、[final lane table](slice41-lane-results-final.tsv)、[mutation ledger](mutation-runs.jsonl)、[proof ledger](formal-proof-runs.jsonl) を参照する。slice 41 は GP-P08/GP-P10 の公開合成を deterministic finite explicit-state oracle `policy::scoped_effects_public_explicit_state_oracle` で接続し、残り Deferred property（GP-P11/GW-P02/GW-P03/GW-P08）の atomic action・有限境界・除外領域を boundary matrix へ固定した。対象外は Authorization budget/revoke 並行性、liveness、Dynamic/Snapshot、related graph closure、複数 resource cardinality/dedup、create/placement、effect 導出、real prepared effects、serde/Value internals、製品全体保証である。

atomic action は immutable な store/oracle/clock snapshot に対する 1 回の完全な `GrantPolicy::evaluate_effects` とした。oracle は Exact scope mask 2 resource、target resource 4 値（member A/member B/known outside/unresolved）、read/write/delete 各 position 5 値（absent/member A/member B/known outside/unresolved）、unsupported、ExternalDisclosure presence × allowance、ProviderTransfer presence × allowance の 64,000 row を、production helper を呼ばない handwritten truth table と照合する。target preflight の scope denial は effects 欠陥に優先し、effects 内では unsupported が支配する。`test-formal` では gateway 64件・recording 16件が Passし、この oracle も Passした。正例・unsupported・scope denial・data-access denial の各 row へ到達し、RequestApply evaluation は `try_consume_apply` を呼ばなかった。

mutation `M-SV41-PUBLIC-EFFECTS-WRITE-CHAIN-SKIP` は write effects を coverage chain から外す変異で、同 oracle は exit 101・`scope=01 target=1 read=0 write=2 delete=0` row（target は scope 内・write のみ uncovered）で expected `target outside grant scope` に対し `PermitForStage` を観測して検出した（[mutant](slice41-mutation-write-chain-mutant.txt)、199秒、peak memory `unmeasured`）。revert 後の `crates/synvelis-gateway/src/policy.rs` sha256 は pre-mutation と同じ `c47dec19bd1ebbdc5997cb65162beb53111b56afa61abad711bc714dd472b41d` で、同 oracle は exit 0 だった（[post-revert](slice41-mutation-write-chain-postrevert.txt)、125秒、peak memory `unmeasured`）。いずれの秒数も mutant/revert それぞれの再コンパイルを含む wall-clock である。

最終 canonical lane は次のとおり。peak memory は全件 `unmeasured`。

| lane | exit / verdict | wall-clock seconds | artifact |
| --- | --- | ---: | --- |
| `mise run fmt-check` | 0 / Pass | 9 | [log](slice41-lanes/fmt-check-final.txt) |
| `mise run check synvelis-gateway` | 0 / Pass | 3 | [log](slice41-lanes/check-gateway-final.txt) |
| `mise run lint synvelis-gateway` | 0 / Pass | 6 | [log](slice41-lanes/lint-gateway-final.txt) |
| `mise run test synvelis-gateway` | 0 / Pass | 7 | [log](slice41-lanes/test-gateway-final.txt) |
| `mise run test-formal` | 0 / Pass | 17 | [log](slice41-lanes/test-formal-final.txt) |
| `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=policy::proofs::scoped_effects_denial_bounded KANI_JOBS=1 mise run test-formal-kani` | 0 / Pass | 217 | [log](slice41-lanes/kani-scoped-effects.txt) |

selective Kani は WSL2 Ubuntu・Kani 0.68.0・CBMC 6.11.0・`KANI_JOBS=1` で、0/986 failed（1 unreachable）、4/4 cover、Verification Time 151.21004 秒、runner elapsed 213.829 秒だった。これは既存局所 ordering proof の regression であり、public explicit-state oracle そのものの solver proof ではない。timeout/external stop/OOM は発生しなかった。

検証開始時の worktree HEAD は `533b2225bb95efcaff9c85f9682bcb6081554113`（origin/main と同一）だった。証跡ファイル自身を含む commit の full head SHA はその commit 内容から自己参照できないため、本ファイルには base SHA を記録し、実際の PR head SHA は PR body と worker report に full length で記録する。全域 Sync Commit は更新しない。AC6 の Authorization 境界定義と AC9/AC12 の一部は前進したが、AC3/AC6/AC12/AC13 が残るため Issue #659 は close しない。

## slice 42 GP-P11 repeat/dedup public explicit-state oracle

[boundary](slice42-coverage-dedup-explicit-state-boundary.md)、[lane logs](slice42-lanes/)、[final lane table](slice42-lane-results-final.tsv)、[mutation ledger](mutation-runs.jsonl)、[proof ledger](formal-proof-runs.jsonl) を参照する。slice 42 は GP-P11（`coverage_stable_under_repeat_and_dedup`）の公開合成を deterministic finite explicit-state oracle `policy::coverage_repeat_dedup_public_explicit_state_oracle` で接続した。対象外は Authorization budget/revoke 並行性、liveness、Dynamic `max_members` 以外の scope 次元、Snapshot、related graph traversal、複数 resource cardinality の全域、creates/placement、effect 導出、real prepared effects、serde/Value internals、製品全体保証である。

atomic action は immutable な store/oracle/clock snapshot に対する 1 回の完全な `GrantPolicy::evaluate_effects` とした。fixture capability に `ResourceSet` target が無いため、公開 `schemas_mut`/`register_capability` seam で test-only capability `synvelis.test.bulk-note` v1.0 を登録し、real `parse_wire` + `bind` で重複を保持した `OperationTarget::ResourceSet.resources` を作った。oracle は scope 11 行（Exact mask 8 + Dynamic `max_members` ∈ {None, 1, 2}）× target 17 行（`ResourceSet` id 列 16 + None-target runtime control 1）× effect 96 行（read 6 × write 4 × delete 4）の 17,952 row を対象に、各 row で dedup 済み・重複 1 回目・重複 2 回目の 3 evaluation を 8 stage で行う。合計 430,848 evaluations を、production の coverage helper を呼ばない handwritten expectation と照合し、repeat stability・dedup invariance（target 側・effects 側）・decision 一致を確認した。Dynamic counter は 1 evaluation 内で target と effects に共有されるため、合算 cap 超過 row が counter 合成を証明する。Commit stage の permit は evaluation あたり正確に 1 budget unit を消費し、他 stage は 0 だった。

mutation `M-SV42-GPP11-DEDUP-COUNT-SKIP` は `GrantPolicy::coverage` の `if counters.counted.insert(*resource)` dedup guard を外し、Dynamic `dynamic_members` が遭遇ごとに加算される変異である。同 oracle は exit 101・`scope=Dynamic { max_members: Some(1) } touched={Source(SourceId(9))}`（`member_a` 重複）で expected `PermitForStage` に対し `Deny { reason: "target outside grant scope" }` を観測して `DiscoverCapability` stage で検出した（[mutant](slice42-mutation-dedup-count-mutant.txt)、60秒、peak memory `unmeasured`）。revert 後の `crates/synvelis-gateway/src/policy.rs` sha256 は pre-mutation と同じ `c47dec19bd1ebbdc5997cb65162beb53111b56afa61abad711bc714dd472b41d` で、同 oracle は exit 0 だった（[post-revert](slice42-mutation-dedup-count-postrevert.txt)、85秒、peak memory `unmeasured`）。いずれの秒数も mutant/revert それぞれの再コンパイルを含む wall-clock である。

最終 canonical lane は次のとおり。peak memory は全件 `unmeasured`。

| lane | exit / verdict | wall-clock seconds | artifact |
| --- | --- | ---: | --- |
| `mise run fmt-check` | 0 / Pass | 9 | [log](slice42-lanes/fmt-check-final.txt) |
| `mise run check synvelis-gateway` | 0 / Pass | 5 | [log](slice42-lanes/check-gateway-final.txt) |
| `mise run lint synvelis-gateway` | 0 / Pass | 2 | [log](slice42-lanes/lint-gateway-final.txt) |
| `mise run test synvelis-gateway` | 0 / Pass | 73 | [log](slice42-lanes/test-gateway-final.txt) |
| `mise run test-formal` | 0 / Pass | 8 | [log](slice42-lanes/test-formal-final.txt) |
| `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=policy::proofs::scoped_effects_denial_bounded KANI_JOBS=1 mise run test-formal-kani` | 0 / Pass | 370 | [log](slice42-lanes/kani-scoped-effects.txt) |
| `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=policy::proofs::stage_consumption_request_bounded KANI_JOBS=1 mise run test-formal-kani` | 0 / Pass | 63 | [log](slice42-lanes/kani-stage-consumption.txt) |

選択 Kani は WSL2 Ubuntu・Kani 0.68.0・CBMC 6.11.0・`KANI_JOBS=1` で、`scoped_effects_denial_bounded` は 0/986 failed（1 unreachable）・4/4 cover・Verification Time 130.18466 秒・runner elapsed 348.999 秒、`stage_consumption_request_bounded` は 0/774 failed（29 unreachable）・4/4 cover・Verification Time 11.792517 秒・runner elapsed 61.634 秒だった。これらは既存局所 proof の regression であり、public explicit-state oracle そのものの solver proof ではない。timeout/external stop/OOM は発生しなかった。

検証開始時の worktree HEAD は `82754f9561262285c888b6357f926693b726c621`（PR #951 merge、origin/main と同一）だった。証跡ファイル自身を含む commit の full head SHA はその commit 内容から自己参照できないため、本ファイルには base SHA を記録し、実際の PR head SHA は PR body と worker report に full length で記録する。全域 Sync Commit は更新しない。GP-P11 の repeat/dedup 有限射影は前進したが、GW-P02/GW-P03/GW-P08 の serde parse 系と AC3/AC6/AC12/AC13 が残るため Issue #659 は close しない。

## slice 43 GW-P02/GW-P03/GW-P08 serde parse public explicit-state oracle

[boundary](slice43-wire-parse-explicit-state-boundary.md)、[lane logs](slice43-lanes/)、[final lane table](slice43-lane-results-final.tsv)、[mutation ledger](mutation-runs.jsonl)、[proof ledger](formal-proof-runs.jsonl) を参照する。slice 43 は GW-P02（`parse_never_panics_and_errors_are_closed`）、GW-P03（`accepted_values_satisfy_allowlist_model`）、GW-P08（`unknown_nested_keys_are_malformed`）の serde parse residual を deterministic finite explicit-state oracle `wire::wire_parse_public_explicit_state_oracle` で接続した。対象外は raw JSON bytes、duplicate keys、深い/巨大 JSON、serde/Value internals、allocation failure、args semantics（presence 以外）、serde 変換の双方向等価、受理 model の逆向き含意、budget/revoke 並行性、liveness、製品全体保証である。

atomic action は immutable な `serde_json::Value` 1 個に対する 1 回の完全な `WireRequest::parse` とし、GW-P03 は受理行に test-local 独立 `model_allows` を 1 回照合した。有限状態は非 object トップレベル 12 row、forbidden-key 2^18 subset × 2 base（適合 request と required `project` 欠落の serde 不通過 base）= 524,288 row、構造射影 97 row（required 除去・leaf 型・optional presence・consistency 5 kind・target 3 shape・serde#2123 wrong-position key・未知キー注入 13 site・最小 forbidden object 6）の合計 524,397 row である。handwritten expectation は `Ok`/`Malformed`/`Authority(field)`/`ImplicitTarget(field)` の閉じた 4 分類で、`Err` が契約 3 variant 以外なら即座に失敗する。未知キー注入は `top-level`/`capability`/`capability.version`/`schema`/`schema.version`/`target`×3 shape/`consistency`×5 kind の 13 site を全て `MalformedRequest` と確認した。

oracle は初回実行で `model_allows` の `target` null 取り扱いの潜在的精度不足を GW-P03 違反として検出し、serde の `Option` absent 意味論に合わせて test-local model のみを修正した（production `src/` 変更なし）。これは Able-to-Fail が mutation 以外でも機能した実例である。`capability`/`schema`/両 version は serde `deny_unknown_fields` が通常 struct に効くため scan なしでも Malformed になるが、`target`/`consistency` は internally tagged enum で serde#2123 により明示 scan が唯一の強制点であり、wrong-position key 行がその穴を直接検査する。

3 つの一時 mutant を `crates/synvelis-gateway/src/wire.rs` に入れ、いずれも同 oracle が exit 101 で検出した。`M-SV43-GW-TOP-SCAN-BYPASS`（`scan_top_level_keys` の `contains_key` を常に false 化）は mask=1 行で expected `Authority("principal")` に対し `Malformed` を観測し GW-P02 分類・scan 先行性を検出した（[mutant](slice43-mutation-top-scan-bypass-mutant.txt)、exit 101、peak memory `unmeasured`）。`M-SV43-GW-NESTED-SCAN-BYPASS`（`parse` 内 4 系統 `deny_extra_keys` 除去）は `consistency-latest-foreign-revision` 行で serde が `{"kind":"latest","revision":5}` を黙って受理し、`model_allows` 違反として GW-P03 を検出した（[mutant](slice43-mutation-nested-scan-bypass-mutant.txt)、exit 101）。`M-SV43-GW-DENY-UNKNOWN-REMOVAL`（`WireRequest` の `deny_unknown_fields` 除去）は `unknown-top-level` 行で `zz-unknown` が受理され、top-level allow-list 違反として GW-P03 を検出した（[mutant](slice43-mutation-deny-unknown-removal-mutant.txt)、exit 101）。各 mutant の diff と sha256 を [top-scan](slice43-top-scan-bypass-mutation.diff)/[nested-scan](slice43-nested-scan-bypass-mutation.diff)/[deny-unknown](slice43-deny-unknown-removal-mutation.diff) に記録した。revert 後の `src/wire.rs` sha256 は pre-mutation と同じ `3eaf03d43a3342749858e83a7c2343fa24c3cdac962b86230a0565d941b135f4` で、同 oracle は exit 0 だった（[post-revert](slice43-mutation-postrevert.txt)、peak memory `unmeasured`）。いずれの秒数も mutant/revert それぞれの再コンパイルを含む wall-clock である。

最終 canonical lane は次のとおり。peak memory は全件 `unmeasured`。

| lane | exit / verdict | wall-clock seconds | artifact |
| --- | --- | ---: | --- |
| `mise run fmt-check` | 0 / Pass | 8 | [log](slice43-lanes/fmt-check-final.txt) |
| `mise run check synvelis-gateway` | 0 / Pass | 2 | [log](slice43-lanes/check-gateway-final.txt) |
| `mise run lint synvelis-gateway` | 0 / Pass | 2 | [log](slice43-lanes/lint-gateway-final.txt) |
| `mise run test synvelis-gateway` | 0 / Pass | 41 | [log](slice43-lanes/test-gateway-final.txt) |
| `mise run test-formal` | 0 / Pass | 9 | [log](slice43-lanes/test-formal-final.txt) |
| `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=wire::proofs::top_level_authorization_scan_bounded KANI_JOBS=1 mise run test-formal-kani` | 0 / Pass | 421 | [log](slice43-lanes/kani-top-scan.txt) |

選択 Kani は WSL2 Ubuntu・Kani 0.68.0・CBMC 6.11.0・`KANI_JOBS=1` で、`top_level_authorization_scan_bounded` は 0/271 failed（1 unreachable）・4/4 cover・Verification Time 253.94861 秒・runner elapsed 420.722 秒だった。これは既存局所 proof の regression であり、public explicit-state oracle そのものの solver proof ではない。timeout/external stop/OOM は発生しなかった。

検証開始時の worktree HEAD は `4d1d707c5278f6ad5ead4efb7f00d461f017616f`（PR #955 merge、slice 42 の PR #957 merge `7113d433` を含む）だった。証跡ファイル自身を含む commit の full head SHA はその commit 内容から自己参照できないため、本ファイルには base SHA を記録し、実際の PR head SHA は PR body と worker report に full length で記録する。全域 Sync Commit は更新しない。GW-P02/GW-P03/GW-P08 の serde parse 有限射影は前進したが、serde internals 全域・args semantics・受理 model の逆向き・AC3/AC6/AC12/AC13 が残るため Issue #659 は close しない。

## slice 44 GW-P07 forbidden-key position explicit-state oracle

[boundary](slice44-forbidden-position-explicit-state-boundary.md)、[lane logs](slice44-lanes/)、[final lane table](slice44-lane-results-final.tsv)、[mutation ledger](mutation-runs.jsonl)、[proof ledger](formal-proof-runs.jsonl) を参照する。slice 44 は GW-P07（`forbidden_keys_nested_under_args_not_rejected`）の残存領域「任意深さ」の有限射影と、top-level 限定分類契約の補完境界（管理対象 nested 位置・文字列値位置・優先順位）を deterministic finite explicit-state oracle `wire::wire_forbidden_position_explicit_state_oracle` で接続した。対象外は任意深さ・任意形状の args、`Gateway::bind` の args schema 解釈、raw JSON bytes、duplicate keys、深い/巨大 JSON、serde/Value internals、allocation failure、受理 model の逆向き、budget/revoke 並行性、liveness、製品全体保証である。

atomic action は slice 43 と同じく immutable な `serde_json::Value` 1 個に対する 1 回の完全な `WireRequest::parse` とし、GW-P03 は受理行に test-local 独立 `model_allows` を 1 回照合した。有限状態は契約キー全 18 件（authority 13 + implicit target 5 の test-local literal）の位置分割で、`args` subtree 5 代表位置 × 18 = 90 row（全て受理、payload 6 種を key index で回転）、製品管理 owned nested object 12 site × 18 = 216 row（全て `MalformedRequest`、`Err` variant が `Authority`/`ImplicitTarget` なら行 mismatch で即失敗）、文字列値 leaf 11 代表位置 × 18 = 198 row（契約はキー位置のみを対象として受理）、優先順位・合成 14 row（top-level singleton 分類、top-level が args/nested に優先、nested deny が args 不透明性と独立に発火、未知 tag 位置 5、args が malformed request を救済しないこと、非文字列 leaf、複数深さ同時 args）の合計 518 row である。`position_sites` BTreeSet で 34 site の完全一致到達を要求する。

3 つの一時 mutant を `crates/synvelis-gateway/src/wire.rs` に入れ、いずれも同 oracle が exit 101 で検出した。`M-SV44-GW-NESTED-AUTHORITY-LEAK`（`deny_extra_keys` が object キーを `scan_top_level_keys` にも掛ける変異）は `nested/capability/principal` 行で expected `Malformed` に対し `Authority("principal")` を観測し、nested 分類漏洩を検出した（[mutant](slice44-mutation-nested-authority-leak-mutant.txt)、exit 101、peak memory `unmeasured`）。`M-SV44-GW-ARGS-RECURSIVE-SCAN`（matrix が名指す再帰 scan 候補、`parse` が Value 全体を再帰 scan する変異）は `args/principal` 行で expected `Ok` に対し `Authority("principal")` を観測し、args 不透明性違反を検出した（[mutant](slice44-mutation-args-recursive-scan-mutant.txt)、exit 101）。`M-SV44-GW-NESTED-SCAN-BYPASS`（`parse` 内 4 系統 `deny_extra_keys` 除去、slice43 M2 と同型で diff blob sha も同一）は `nested/consistency.latest/principal` 行で serde が `{"kind":"latest","principal":null}` を黙って受理し、`model_allows` 違反として GW-P03 を検出した（[mutant](slice44-mutation-nested-scan-bypass-mutant.txt)、exit 101）。各 mutant の diff と sha256 を [nested-authority-leak](slice44-nested-authority-leak-mutation.diff)/[args-recursive-scan](slice44-args-recursive-scan-mutation.diff)/[nested-scan-bypass](slice44-nested-scan-bypass-mutation.diff) に記録した。revert 後の `src/wire.rs` sha256 は pre-mutation と同じ `3eaf03d43a3342749858e83a7c2343fa24c3cdac962b86230a0565d941b135f4` で、同 oracle は exit 0 だった（[post-revert](slice44-mutation-postrevert.txt)、peak memory `unmeasured`）。秒数は artifact mtime から復元した近似 wall-clock であり、いずれも mutant/revert それぞれの再コンパイルを含む。

最終 canonical lane は次のとおり。peak memory は全件 `unmeasured`。

| lane | exit / verdict | wall-clock seconds | artifact |
| --- | --- | ---: | --- |
| `mise run fmt-check` | 0 / Pass | 7 | [log](slice44-lanes/fmt-check-final.txt) |
| `mise run check synvelis-gateway` | 0 / Pass | 2 | [log](slice44-lanes/check-gateway-final.txt) |
| `mise run lint synvelis-gateway` | 0 / Pass | 2 | [log](slice44-lanes/lint-gateway-final.txt) |
| `mise run test synvelis-gateway` | 0 / Pass | 12 | [log](slice44-lanes/test-gateway-final.txt) |
| `mise run test-formal` | 0 / Pass | 8 | [log](slice44-lanes/test-formal-final.txt) |
| `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=wire::proofs::top_level_authorization_scan_bounded KANI_JOBS=1 mise run test-formal-kani` | 0 / Pass | 134 | [log](slice44-lanes/kani-top-scan.txt) |

選択 Kani は WSL2 Ubuntu・Kani 0.68.0・CBMC 6.11.0・`KANI_JOBS=1` で、`top_level_authorization_scan_bounded` は 0/271 failed（1 unreachable）・4/4 cover・Verification Time 57.377525 秒・runner elapsed 132.531 秒だった。これは既存局所 proof の regression であり、position explicit-state oracle そのものの solver proof ではない。timeout/external stop/OOM は発生しなかった。

検証開始時の worktree HEAD は `d39e78ba248a98ef77bae24708f3de1e409cc20c`（PR #962 merge）だった。証跡ファイル自身を含む commit の full head SHA はその commit 内容から自己参照できないため、本ファイルには base SHA を記録し、実際の PR head SHA は PR body と worker report に full length で記録する。全域 Sync Commit は更新しない。GW-P07 の位置有限射影は前進したが、任意深さの args・args schema 意味論・AC3/AC6/AC12/AC13 が残るため Issue #659 は close しない。

## slice 45 args schema semantics explicit-state oracle

[boundary](slice45-args-schema-explicit-state-boundary.md)、[lane logs](slice45-lanes/)、[final lane table](slice45-lane-results-final.tsv)、[mutation ledger](mutation-runs.jsonl)、[proof ledger](formal-proof-runs.jsonl) を参照する。slice 45 は slice 44 GW-P07 row が名指した残存「`Gateway::bind` での args schema semantics」を deterministic finite explicit-state oracle で接続した。2 つの公開 seam を対象とし、`bind_args::args_schema_validate_explicit_state_oracle` は `ValueSchema::validate(path, &Value)` を、`bind_args::bind_args_schema_explicit_state_oracle` は `Gateway::parse_wire` + `Gateway::bind` を atomic action とする。対象外は任意深さ・任意形状の args、args の業務意味、`invoke`/authorization/executor、budget/revoke 並行性、liveness、製品全体保証である。

oracle 1 の有限状態は全 10 `ValueSchema` variant（Bool・Integer{min,max}・Number・String{max_len}・Id・Enum・Array{item,max_len}・Object{fields,deny_unknown}・Optional・TimeRange{domain}）の代表 bounds と bounded composition で、221 row。各行は `Result<(), GatewayError>` を `SchemaViolation` の `path`/`reason` 文字列と typed error（`WrongResourceKind`/`WrongTimeDomain`/`InvalidId`/`UnknownResourceKind`）まで完全一致で照合し、閉じた error 集合以外の variant は行 mismatch で即失敗する。全 variant の受理側・拒否側到達を BTreeSet で要求する。`Array` の `max_len` が item 検査に先行する ordering、`String` の char 数長さ、`Optional` の null=absence、`TimeRange` の domain tag 必須と余剰 member 無視、`Object` の fields sorted 順 first-error を含む。

oracle 2 の有限状態は 130 row で、schema selection 12（requested version 駆動の validate — v1.1-only field が 1.0 では `unknown field`・1.1 では受理 — と Incompatible/Unsupported/Unknown の各失敗）、fixture Ok 5、pipeline ordering 21（capability→availability→schema resolve→compat→project→target→consistency→args validate→task/grant/idempotency の各前段が args 段に先行し args 段が参照構築に先行）、args presence/shape 11、fixture semantics 37（add-note 17・transport 10・create-source 4・source-notes 3・render-export 3）、test-local variant matrix 40（全 variant が bind 経路で到達）、disabled control 1、dedicated Ok field assertion 3 である。`Err` code は bind 到達可能な閉じた集合に `BTreeSet` 完全一致で pin し `"unlisted"` を禁止し、`stages`/`cases`/`codes` の完全一致が ordering・schema-selection case・error code の到達を証明する。Ok 行では args verbatim・requested schema/capability ref echo（declared ではない）・trusted caller/ref pass-through を確認する。

3 つの一時 mutant を production source に入れ、いずれも oracle が exit 101 で検出した。`M-SV45-GW-ARGS-MAXLEN-DROPPED`（`schema.rs` Array 分岐の `max_len` 事前検査除去）は `array-bounded` の `[1,2,3,4]` 行で expected `SchemaViolation` に対し `Ok` を観測した（[mutant](slice45-mutation-args-maxlen-dropped-mutant.txt)、exit 101、peak memory `unmeasured`）。`M-SV45-GW-ARGS-DENY-UNKNOWN-OFF`（`schema.rs` Object 分岐の `deny_unknown` を `if false` 化）は `array-of-object` の `args[0].zz` 行と bind 側 `off_velocity` 行で unknown field 期待に対し `Ok` を観測した（[mutant](slice45-mutation-args-deny-unknown-off-mutant.txt)、exit 101）。`M-SV45-GW-BIND-ARGS-VALIDATE-SKIP`（`gateway.rs` の `schema.validate("args", …)` 除去）は bind oracle の args 段行で `Ok` を観測し、validate oracle は `validate` 直接呼出のため無影響だった — 両 oracle の守備範囲の分離を示す（[mutant](slice45-mutation-bind-args-validate-skip-mutant.txt)、exit 101）。各 mutant の diff と sha256 を [maxlen](slice45-args-maxlen-dropped-mutation.diff)/[deny-unknown](slice45-args-deny-unknown-off-mutation.diff)/[validate-skip](slice45-bind-args-validate-skip-mutation.diff) に記録した。revert 後の `src/schema.rs` sha256 は pre-mutation と同じ `fb7cde6e697fcbfe7986e066318959987aa9d325b214e87b836dfab3c8cfcefc`、`src/gateway.rs` は `137269e5590237709a288cf9525daf7e16b0ee6271f9bea8b49d16e34f27b02c` で、同 oracle は exit 0 だった（[post-revert](slice45-mutation-bind-args-validate-skip-postrevert.txt) 他、peak memory `unmeasured`）。秒数は artifact mtime から復元した近似 wall-clock であり、いずれも mutant/revert それぞれの再コンパイルを含む。

最終 canonical lane は次のとおり。peak memory は全件 `unmeasured`。

| lane | exit / verdict | wall-clock seconds | artifact |
| --- | --- | ---: | --- |
| `mise run fmt-check` | 0 / Pass | 8 | [log](slice45-lanes/fmt-check-final.txt) |
| `mise run check synvelis-gateway` | 0 / Pass | 11 | [log](slice45-lanes/check-gateway-final.txt) |
| `mise run lint synvelis-gateway` | 0 / Pass | 3 | [log](slice45-lanes/lint-gateway-final.txt) |
| `mise run test synvelis-gateway` | 0 / Pass | 26 | [log](slice45-lanes/test-gateway-final.txt) |
| `mise run test-formal` | 0 / Pass | 20 | [log](slice45-lanes/test-formal-final.txt) |
| `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=bind_args::proofs KANI_JOBS=1 mise run test-formal-kani` | 0 / Pass | 82 | [log](slice45-lanes/kani-bind-args-proof.txt) |

選択 Kani は WSL2 Ubuntu・Kani 0.68.0・CBMC 6.11.0・`KANI_JOBS=1` で、`bind_args::proofs` filter が 2 harness を match し、`schema_ref_compatibility_bounded` は 0/210 failed（4 unreachable）・4/4 cover・Verification Time 0.744 秒、`consistency_domain_legality_bounded` は 0/729 failed（29 unreachable）・4/4 cover・Verification Time 4.631 秒、runner elapsed 82.311 秒だった。これらは bind pipeline の局所 pure decision（schema compat・consistency legality）の新規 bounded proof であり、args-schema explicit-state oracle そのものの solver proof ではない。timeout/external stop/OOM は発生しなかった。

検証開始時の worktree HEAD は `d2ec45da3fd7cf38d55d311358d1d15263ceb5a6`（PR #965 merge、slice 44）だった。証跡ファイル自身を含む commit の full head SHA はその commit 内容から自己参照できないため、本ファイルには base SHA を記録し、実際の PR head SHA は PR body と worker report に full length で記録する。全域 Sync Commit は更新しない。GW-P07 の args schema 有限射影は前進したが、任意深さの args・AC3/AC6/AC12/AC13 が残るため Issue #659 は close しない。

## slice 46 args depth bounded projection explicit-state oracle

[boundary](slice46-args-depth-explicit-state-boundary.md)、[lane logs](slice46-lanes/)、[final lane table](slice46-lane-results-final.tsv)、[mutation ledger](mutation-runs.jsonl)、[proof ledger](formal-proof-runs.jsonl) を参照する。slice 46 は slice 44/45 が名指した残存「任意深さの args」を、両方の公開 seam にわたる深い有限射影の deterministic explicit-state oracle で固定した。`wire::wire_args_depth_explicit_state_oracle` は `WireRequest::parse(&serde_json::Value)` を、`bind_args::args_depth_explicit_state_oracle` は section A が `ValueSchema::validate(path, &Value)`、section B が `Gateway::parse_wire` + `Gateway::bind` を atomic action とする。対象外は無制限の深さ・形状の args（wire 側は深さ ≤8 edge・schema 側は 7 segment/6 edge の有限射影のみ）、args の業務意味、`invoke`/authorization/executor、budget/revoke 並行性、liveness、製品全体保証である。

wire oracle の有限状態は 148 row で、18 契約 key（authority 13 + implicit-target 5 の test-local literal）を `args` 以下の深部 7 site に KEY として置いた 126 row（純粋 object chain 4/6/8 edge・object↔array 混在 2 種・`args` root からの 4 段 array・幅 8 sibling + 深い chain。全受理・payload 6 種回転）、契約 key 文字列の深い値位置 18 row（契約は top-level KEY のみ対象として受理）、優先順位/合成 4 row（top-level 分類が深い args に優先・nested deny の独立発火・serde 妥当性の維持）である。`position_sites` BTreeSet で 11 site の完全一致到達を要求する。

bind_args oracle の有限状態は 56 row で、validate 45 row は深い合成 schema `args.env.items[i].opt.deep[j].{flag,leaf}`（最深 path は `args` 以下 7 segment）と純粋 object 6 edge chain `args.a.b.c.d.e.f` に対し、受理 8（full/minimal/opt null/opt absent/items 上限/open object の 7 段 extra/leaf multibyte 上限/chain valid）・deep schema 違反 26（`args.env`・`args.env.items[i]`・`args.env.items[i].opt.deep[j]` 各段の型・範囲・unknown・missing の exact path）・first-error ordering 6（flag<leaf・items<mode・n<opt・配列 index 順・declared fields が unknown scan に先行・missing required が unknown scan に先行）・pure chain 違反 5 で、各行は `SchemaViolation` の `path`/`reason` 文字列まで完全一致で照合する。bind 11 row は test-local `synvelis.test.args-deep` capability 経由で公開 pipeline に同じ深い args を通し、受理 3（deep args の verbatim echo を `check_ok_fields` で確認）・args 段違反 8（deep leaf の deep-input 拒否・leaf 長・mode enum・deep unknown・args 直下 unknown・env missing・args 非 object・args null）で、`ErrorEnvelope.code` を閉じた集合で照合する。row 数は全 oracle で `assert_eq!` pin。

3 つの一時 mutant を production source（`crates/synvelis-gateway/src/schema.rs`）に入れ、いずれも depth oracle が exit 101 で検出した。`M-SV46-GW-ARGS-ELEM-INDEX-DROPPED`（`Array` 分岐の要素 path から index 除去）は `element-non-object` 行で expected `args.env.items[0]` に対し `args.env.items` を観測した（[mutant](slice46-mutation-args-elem-index-dropped-mutant.txt)、exit 101、25 秒、peak memory `unmeasured`）。`M-SV46-GW-ARGS-OPTIONAL-NULL-DELEGATES`（`Optional` 分岐が null を inner へ委譲）は `deep-valid-full` 行の `opt:null` で expected `Ok(())` に対し `args.env.items[2].opt` の `expected an object` を観測した（[mutant](slice46-mutation-args-optional-null-delegates-mutant.txt)、exit 101、13 秒）。`M-SV46-GW-ARGS-FIELD-ORDER-REVERSED`（`Object` 分岐の field 反復を `fields.iter().rev()` 化）は `deep-flag-missing` 行で expected `...deep[0].flag` に対し `...deep[0].leaf` の missing-required を観測した（[mutant](slice46-mutation-args-field-order-reversed-mutant.txt)、exit 101、16 秒）。各 mutant の diff と sha256 を [elem-index](slice46-args-elem-index-dropped-mutation.diff)/[optional-null](slice46-args-optional-null-delegates-mutation.diff)/[field-order](slice46-args-field-order-reversed-mutation.diff) に記録した。revert 後の `src/schema.rs` sha256 は pre-mutation と同じ `fb7cde6e697fcbfe7986e066318959987aa9d325b214e87b836dfab3c8cfcefc` で、同 oracle は exit 0 だった（[post-revert](slice46-mutation-args-field-order-reversed-postrevert.txt) 他、peak memory `unmeasured`）。秒数は各 mutant/post-revert 実行の実測 wall-clock であり、いずれも mutant/revert それぞれの再コンパイルを含む。wire 側 oracle は 3 mutant いずれでも Pass（schema.rs の変異は parse 位置契約に影響しない）であり、wire seam の mutation 補完は slice 44 `M-SV44-GW-ARGS-RECURSIVE-SCAN` が同一 code path を深さ非依存で既に証明する。

最終 canonical lane は次のとおり。peak memory は全件 `unmeasured`。

| lane | exit / verdict | wall-clock seconds | artifact |
| --- | --- | ---: | --- |
| `mise run fmt-check` | 0 / Pass | 8 | [log](slice46-lanes/fmt-check-final.txt) |
| `mise run check synvelis-gateway` | 0 / Pass | 3 | [log](slice46-lanes/check-gateway-final.txt) |
| `mise run lint synvelis-gateway` | 0 / Pass | 2 | [log](slice46-lanes/lint-gateway-final.txt) |
| `mise run test synvelis-gateway` | 0 / Pass | 63 | [log](slice46-lanes/test-gateway-final.txt) |
| `mise run test-formal` | 0 / Pass | 8 | [log](slice46-lanes/test-formal-final.txt) |
| `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=bind_args::proofs KANI_JOBS=1 mise run test-formal-kani` | 0 / Pass | 82 | [log](slice46-lanes/kani-bind-args-proof.txt) |
| `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=wire::proofs KANI_JOBS=1 mise run test-formal-kani` | 0 / Pass | 97 | [log](slice46-lanes/kani-wire-proof.txt) |

選択 Kani は WSL2 Ubuntu・Kani 0.68.0・CBMC 6.11.0・`KANI_JOBS=1` で、`bind_args::proofs` filter が 2 harness を match し、`schema_ref_compatibility_bounded` は 0/210 failed（4 unreachable）・4/4 cover・Verification Time 0.741 秒、`consistency_domain_legality_bounded` は 0/729 failed（29 unreachable）・4/4 cover・Verification Time 4.419 秒、runner elapsed 82.956 秒だった。`wire::proofs` filter は `top_level_authorization_scan_bounded` 1 harness を match し、0/271 failed（1 unreachable）・4/4 cover・Verification Time 52.546 秒、runner elapsed 97.871 秒だった。これらは既存 bounded proof の非変異 head での selective regression であり、depth explicit-state oracle そのものの solver proof ではない。timeout/external stop/OOM は発生しなかった。

検証開始時の worktree HEAD は `d7f22e01d553553cc6df0785fc454637762d57e1`（PR #971 merge、slice 45）だった。証跡ファイル自身を含む commit の full head SHA はその commit 内容から自己参照できないため、本ファイルには base SHA を記録し、実際の PR head SHA は PR body と worker report に full length で記録する。全域 Sync Commit は更新しない。GW-P07 の args 深さ有限射影は前進したが、無制限の深さの args・AC3/AC6/AC7/AC12/AC13 が残るため Issue #659 は close しない。
