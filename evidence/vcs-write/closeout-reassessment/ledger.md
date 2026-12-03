# VCS-W06 closeout 再評価

**#760 は未受入。** Windows の対象テストは下記の実測範囲で判定する。三 OS の統合検証、Windows の実 GUI、製品 callback と同一 session の接続に Required の未実施が残る。

対象は `scarecrow173/synvelis` の main `6d9d22ecbc099b3a6e94bb153273e5ded1d500cd`。Ruviform 解決 SHA は `29ee79587b4c80327e7a6532722a7a519a976c52`。Windows 11 Pro 10.0.26300、x64、Rust 1.99.1 (`x86_64-pc-windows-msvc`)、Git 2.54.0.windows.1、mise 2026.11.2、既定 Cargo Feature。実 Git の一時 repo・bare remote、固定の Project bundle、合成 PCM と認証 canary を使用。保証種別は Example Tested。

## 上流証拠と再実行範囲

| 統合 PR | 一次証拠 | 対象と差分判断 |
| --- | --- | --- |
| [#821](https://github.com/scarecrow173/synvelis/pull/821) | [Push 中断・deadline](../ledger.md) | `f695e042`。公開前後の file transport 中断と 60 秒 deadline。 |
| [#823](https://github.com/scarecrow173/synvelis/pull/823) | [Commit hook 中断](../commit-cancel/ledger.md) | `1f5a2cd9`。SHA-1/SHA-256 の公開前後の cancel と再送。 |
| [#824](https://github.com/scarecrow173/synvelis/pull/824) | [同一 SHA 統合](../integration/ledger.md) | `f23208c2c17d52cae76306af390b1eb7a372ebb2` の Git/Stage/merge/composition。Apply の実 child kill と RT process はこの run の対象外。 |
| [#826](https://github.com/scarecrow173/synvelis/pull/826) | [RT process・Apply 実 child kill](../rt-process/ledger.md) | 実走対象は `c514c41b9af94857f7bec96a790bc6469fd7c94b`。現行 main で両 test target を再実行。 |

`git diff --name-only f23208c2 HEAD -- crates Cargo.toml Cargo.lock mise.toml .github/workflows` で確認したコード変更は、#826 の二つの追加 test target と、#825/#827 の recording/gateway journal replay およびその検証。Cargo の解決・mise・workflow と W01〜W05 の Git/Controlled Apply 実装は同一。workspace は gateway、player は recording に依存するため、現行 SHA で composition/RCP、RT process、RT 回帰を確認する。RCP の接続テスト自体のコード差分は空。新設の Apply 実 child kill も再実行する。

差分起因で Git/Stage/merge 全件を再検証する必要はない。今回は Windows の Case 判定を一つの SHA に揃えるため、既存の Git（専用 deadline を含む）・Stage・merge の対象テストも再実行した。Workspace 全体の check/lint/test はマージ後に Coordinator が対象 main SHA の CI で確認する。

## Windows OS-L1 の Case 台帳

Case ID と期待値は [W06 テスト仕様](../../../docs/test-specs/vcs-w06-integration.md) と [追加 fault matrix テスト仕様](../../../docs/test-specs/vcs-write-fault-matrix.md) に従う。両仕様は補助・部分 Case の合格を親 Case の未実施部分に昇格させない。旧 [W06 台帳](../../sv760/ledger.md) は別 SHA の write 証拠。#97 の VCS-06 と `evidence/sv7/` は read-only/restore の系統で、この判定の入力に含めていない。

以下の表は Required の実測部分。Target 記号、テスト名、exit code は [Windows 実走記録](windows-run.txt) と次節を参照。fixture の版は記載 SHA の各 test target。観測は同 SHA での外部状態と assertion の結果を記す。

| Case / target | 独立 Oracle と期待 | 観測 / verdict |
| --- | --- | --- |
| VCSW-E2E-01 / L | CLI の staged blob、選択外 status、Git branch/parent/tree/object と fresh History reader | 選択パスのみ Stage。Commit の親・内容・OID が CLI と History で一致。Pass |
| VCSW-E2E-02 / L | bare remote の ref/object が承認と一致し、local tracking/index を保持 | remote の発行内容が承認と一致。local tracking/index は変化なし。Pass |
| VCSW-E2E-03 / L | SHA-1/SHA-256 の primary/linked で共有 store、別 index、対向 HEAD/index/status/file を CLI 照合 | 両形式・両方向で対向 worktree の状態は不変。Pass |
| VCSW-E2E-04 headless / W | 二つの view が CLI の OID と期待する Live/Committed トラックを観測 | FakeWindowHost の二 view で一致。Pass。実 2Window は Required / NotRun |
| VCSW-E2E-05 / L | fetch/preview 後の別 writer の ref/store を保持。受信痕跡はなく、再承認で non-fast-forward を拒否 | `RemoteChanged`、再 preview は `Diverged`、再承認拒否。受信 hook は未実行。Pass |
| VCSW-E2E-06 headless / W | CLI の共通祖先と分岐、Undo 一回、保存・再読込の snapshot と commit blob の一致 | 競合解決を一回の Undo で戻せる。保存 bytes と Git blob は一致。Pass。保存 bytes はテスト内で Git 作業ファイルへ移す |
| VCSW-FAULT-01 / L | 非零 pre-commit の痕跡、HEAD/index/object 不変、lock/scratch なし | `HookFailed(PreCommit)`、commit OID なし、永続状態不変、残留物なし。Pass |
| VCSW-FAULT-02-A/B/C local / L・T | bare remote の ref/object と hook の受信回数。公開後は再送しても一度だけ、公開前は更新なし | A/C は `UnknownOutcome` → `RemoteAtTarget` → `UpToDate`、受信一度。B は `RemoteAtExpected`、ref/object 不変。C は取消しなしで本番 deadline を通過。Pass |
| VCSW-FAULT-03 Git / L・S | CLI の ref/index/object、作業ファイル、hook 回数と生 index。事前／事中取消後の永続状態、残留物と再送 | 三操作の事前取消を確認。Stage の index.lock 後は index を回復。Commit は公開前 6 入力で `Cancelled`、公開後 2 入力で `UnknownOutcome`、再公開・hook 再実行なし。Push 実行中は 02-A/B の公開前後を参照。Pass |
| VCSW-FAULT-03 Apply / P | Pending 後に取り消し、disk journal は failed/cancelled、Live/revision/ID/Undo 不変 | 終端 journal と不変条件を照合。Pass |
| VCSW-FAULT-04 Commit / L | 実 child kill 後の CLI の ref/index/object、lock/scratch、再送と foreign lock を検査 | kill 後に回復し単一 commit。foreign lock を保持。Pass |
| VCSW-FAULT-04 Apply 再開 / P | 保存済み pre/postimage と不一致 image の再読込。状態を推定できないときは二重適用を防ぐ | `Failed`、`Applied`、`JournalIndeterminate` を区別。Pass |
| VCSW-FAULT-04-process-pre / -post / K | disk journal JSON、bundle 全ファイルの bytes、snapshot revision/track、Live/ID/Undo と再送二回 | Pending 後の生存 child を実 kill。保存済み preimage は `Failed`・revision 0、postimage は `Applied`・revision 1。再送で永続 bytes/ID 不変、Undo 0。Pass |
| VCSW-FAULT-05 / P | missing asset・opaque state・schema mismatch を拒否。clean subset、Live/revision/Undo/journal に副作用なし | 3 入力とも競合を保持し、部分適用なし。Pass |
| VCSW-FAULT-06 ingress / W | 両操作の gate を閉じた状態で RT ingress が進み、allocator 差分 0、全イベント drain | gate 解放前に進行、warmup を含め全 65 件 drain、拒否と allocator 差分は 0。Pass |
| VCSW-FAULT-06-process / R | Pending の間に本番 `RtRuntime::process` が既知 PCM の安定区間に一致。allocator、処理 frame 数、入力異常、worker 未終了を照合 | 両 channel、64 ブロック／8192 frame の PCM と処理継続を照合。alloc/realloc/dealloc は 0。解除後 Apply と Undo は各一回。Pass。別所有者の headless 構成 |
| VCSW-FAULT-07 local / L・監査 | 合成 URL/ticket/hook canary が子プロセス stdout/stderr、Receipt の Debug、配布する新規証拠に出ない | 子プロセス出力に canary なし、remote ref 不変。新規証拠も定義済みの三 canary と照合。Pass |
| VCSW-RCP-01（Issue 表記 VCS-W-RCP-01）headless / W | CLI の SHA/commit bytes と固定 locator への attach、Commit 非対応時 job なし、Push と Render の失敗 Receipt を区別 | Git commit は不変。成功時のみ attach。OnCommit は Commit capability 不在時に `Unsupported(vcs-commit)`。Push の `CommitPushFailed` と Render の `WorkerFailure` は別 Receipt。Pass。test executor と test 内で接続した port を使用 |

## 実行コマンド

| Target | Windows x64 / 既定 Feature |
| --- | --- |
| L | `mise run test-vcs-write` |
| T | `mise run test-vcs-write-timeout`（通常実行で ignored の 02-C を実走） |
| S | `mise run test synvelis-library --test vcs_w01_stage_apply` |
| P | `mise run test synvelis-project --test vcs_w06_merge_faults` |
| W | `mise run test synvelis-workspace --test vcs_w06_composition` |
| K | `mise run test synvelis-project --test vcs_w06_process_recovery` |
| R | `mise run test synvelis-player --test vcs_w06_rt` |
| RT 回帰 | `mise run test-rt` |

8 コマンドとも exit 0。L の 02-C は T で実行し、69.37 秒でテストが終了した。RT 回帰は 189 passed、14 ignored。ignored の他 workstream の fixture は合格数に含めていない。

文書チェックは `mise exec -- prek run --files evidence/vcs-write/closeout-reassessment/` が対象ファイルを拾わなかったため、台帳と実走記録の 2 ファイルを引数に指定して実行した。両ファイルの相対リンク、三 canary と差分も確認した。

## close を止める行

| Gate | 要求 / verdict | Owner と完了に必要な証拠 |
| --- | --- | --- |
| Windows / macOS / Linux OS-L1 の統合と Issue の test/lint/check | Required / NotRun（統合 Gate）。Windows のローカル観測は上表、macOS/Linux のローカル W06 実走は NotRun | Coordinator / CI。既存 Daily Full または手動 Full CI で merge 後の main SHA の native build/test と Case ごとの実行を確認。workspace の一般 check/lint/test は現行 `check-full` / `lint-full` / `test-full` の実行範囲を照合する。通常の check/lint/test は対象 package が必須。 |
| Windows 実 2Window・conflict UI（E2E-04/06） | Required / NotRun | implementation / Coordinator。実 Window 上の入力、表示、両 Window が観測する commit OID と conflict 適用結果を検証する。 |
| 製品 audio callback と同一 ProjectSession の write/merge（FAULT-06） | Required / NotRun | implementation。実際の callback と同一 session の write/merge を接続し、継続と非干渉を測定する。使用する OS audio 接続は Windows EXT-L3 の実走も必要。 |

評価対象 main の [CI run](https://github.com/scarecrow173/synvelis/actions/runs/47202470048) は確認時に進行中。[Linux verify](https://github.com/scarecrow173/synvelis/actions/runs/47202470048/job/144597575443) の Ubuntu x64・Rust 1.99.0 では、`check-full`、`lint-full`、`test-full` の各 step が成功した。job ログで Stage 中断、Git、merge、Apply 実 kill、composition/RCP、RT process の個々の成功行と、02-C が ignored であることを確認した。Linux OS-L1 の 02-C は Required / NotRun。macOS/Linux の W06 Case はこのローカル実行では NotRun。

通常の workspace test は opt-in の 02-C を実行しない。統合 Gate には対象 main SHA での三 OS の `mise run test-vcs-write-timeout` の実行記録と再照合の観測が必要。

## 残る保証境界

| 経路 | 要求 / verdict | 後続と理由 |
| --- | --- | --- |
| Windows 実 HTTP/SSH、外部 network timeout/切断、credential 解決と診断（FAULT-02/07） | Deferred / NotRun | external gate。[W03 の提供範囲](../../../docs/specs/vcs-w03-sync.md) はローカル bare remote。[現行 Sync の URL 解決](../../../crates/synvelis-library/src/git/sync.rs) は HTTP/SSH を技術的に `Unsupported` とする。EXT-L3 実走は未実施。Windows で外部経路を提供する際は Required として制御可能な server と実 protocol/auth で測定する。 |
| macOS/Linux GUI-L2・EXT-L3 | Deferred / NotRun | Coordinator。対象 OS での利用要件が生じたときに実走する。 |
| 製品の自動 OnCommit → Render attach / Receipt | Deferred / NotRun（製品経路） | implementation。#760 の headless 契約は独立して判定。実経路を提供する際は自動 dispatch、元 SHA/bytes と Receipt を製品経路で確認する。capability 不在時の期待結果は技術的な `Unsupported`。 |
| Apply の電源断・torn write | Deferred / NotRun | implementation。Issue の process 終了回復は実 child kill で実測。電源断・途中書き込みの保証を対象化する場合は、永続化障害の独立 fixture と再開の oracle が必要。 |

Runtime Verification は上記の実 Git、永続 bytes、PCM と allocator の観測。Formal Verification は NotRun（今回の固定 fixture の契約試験の範囲外）。Test Behavior, Not Implementation 原則に沿って、Receipt と Git CLI、保存内容、独立 PCM の両方を確認した。単独 Dispatch のため独立 swarm / cross-model review は NotRun。docs index は Coordinator が統合時に整備する。
