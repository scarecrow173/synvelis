# Issue 778 — FAULT-04 中断回復

- Synvelis の起点 (`origin/main`): `49bc41f83b29a215928a600900221a2c08b2e78d`
- 検証対象のコード HEAD: `235db5b21b041a87dac2fcf6c8d7977143c0b504`。後続の証跡コミットは文書のみ。
- Ruviform の `Cargo.lock` 解決 SHA: `c6d87d19167aa56f23d9eaa46f02e85f2faf1fa7`
- ローカル: Windows 11 Pro `10.0.26300` x64 / Rust `1.99.1` (`x86_64-pc-windows-msvc`) / Git `2.54.0.windows.1` / mise `2026.11.2`。
- mbx が管理する worktree の `target` を使用。Git の `init`、`add`、初期 Commit、intent 用 `write-tree` は fixture の準備のみ。回復は製品 provider または `apply_resolution` を通す。

## OS-L1 — Windows / ローカル

| Case | 要求・環境 | 独立 Oracle・期待 | 観測・判定 | Test |
| --- | --- | --- | --- | --- |
| 04-A-RECOVER | Required / 実 Git・子プロセス kill | 公開前後の branch ref/HEAD、index bytes、status、作業ファイル、全 object inventory、lock/scratch を比較。再試行が承認 tree/parent の Commit を公開 | kill 直後は ref、index、作業ファイル、status、inventory が基準値と同一。lock 1、scratch 1。再試行で lock 0、scratch 0、index と作業ファイルは不変、status は clean。Pass | `vcsw_fault_04_commit_process_interruption` |
| 04-A-LIVE | Required / 実 Git・生存する子プロセス | pre-commit に到達した子プロセスを維持し、別 provider を実行 | `try_wait` が終了なし。`IndexLocked`、lock bytes 一致、scratch 1 → 1。Pass | 同上 |
| 04-A-UNKNOWN | Required / 空と外部 Git 形式の fixture | lock bytes と HEAD/index/status/objects が変わらない | いずれも `IndexLocked`、全観測値は不変。scratch 0。Pass | `vcsw_fault_04_foreign_index_lock_is_not_recovered` |
| 04-A-ONCE | Required / 実 Git | CLI の親・tree・object type。2 回目の再試行後に inventory と HEAD などが変わらない | inventory 8 → 9（増分は `commit` 1 件のみ）、再送後の増分なし。Pass | `vcsw_fault_04_commit_process_interruption` |
| 04-B-APPLIED | Required / ファイル journal、bundle、実 Git | terminal write 障害から再オープンし、journal bytes、全 Live、revision、Undo、bundle HEAD、Git HEAD/ref/index/status/作業ファイルを比較 | `Pending` → `Applied`。最初の適用後の Live は Theirs、revision 1、Undo 1 回。開き直した Live は同じ、revision 1、Undo 0 回。Saved HEAD は `r1.json` のまま、Git の観測値は全て不変。Pass | `vcsw_fault_04_reopened_apply_with_pending_but_no_history` |
| 04-B-FAILED | Required / ファイル journal、bundle | `Pending` 後のキャンセルで mutation 前に停止。terminal write 拒否時も不変。再試行で `Failed` のみ記録 | 書込拒否中は `JournalUnavailable` かつ journal bytes 不変。書込復旧で `Pending` → `Failed`。Live は Ours、revision 0、Undo 0、ID watermark と Saved HEAD `r0.json` は不変。Pass | `vcsw_fault_04_reopened_preimage_is_terminal_without_applying` |
| 04-B-ONCE | Required / ファイル journal | 同一 intent の再送でも journal bytes、全 Live、revision、Undo は不変 | `Applied` と `Failed` の両方で不変。Pass | 04-B-APPLIED / 04-B-FAILED と同じ |
| 04-B-AMBIGUOUS | Required / ファイル journal | 対象フィールドだけの一致を適用済みと判定しない | `JournalIndeterminate`、journal bytes、Live、revision 1、Undo 0 は不変。Pass | `vcsw_fault_04_matching_target_is_not_a_whole_postimage` |

再現は下記の W06 対象コマンドを実行する。実プロセス kill の run では、kill 前後で HEAD/ref は `deda1ebbdad608fa753026b2d8a8a46f823d73f2`。回復後の Commit は `f227705aa357a819ccd9a747cf021972b505fee3`、parent は同じ `deda1ebb…`、tree は `de1680bb5e798503e7180c3e3da69d72dfc81ce0`。index SHA-256 は比較した全時点で `6ed7170c4e6f2530d5ca556646e7f5ddff7ea38bf4d3b0e1d802f35e554b479b`。Apply の journal bytes はテスト内で読み取り、状態と SHA-256 を照合した。公開するのは fixture の digest のみ。

| Apply journal | Pending SHA-256 | Terminal SHA-256 |
| --- | --- | --- |
| Applied | `184ddc4516393a32ce8b5917801d4cd6b848e7d5bd897c3f4ca8222c391e5581` | `506d3b2f7347c91a9d9e3d192e2fb4a98753041817667569a2796b038843c6cc` |
| Failed | `184ddc4516393a32ce8b5917801d4cd6b848e7d5bd897c3f4ca8222c391e5581` | `2b8451b6f6a14aba7e19dfd943aa6658826373dc6bc70b5545776287d92f02e3` |

## 正規コマンド

すべて Windows。コマンド exit と OS-L1 の観測判定を分ける。

| コマンド | Exit | Verdict |
| --- | ---: | --- |
| `mise run fmt-check` | 1 | Fail — Windows のコマンド長制限 (`os error 206`) |
| `mise run check synvelis-library` | 0 | Pass |
| `mise run lint synvelis-library` | 0 | Pass |
| `mise run test synvelis-library` | 0 | Pass |
| `mise run check synvelis-project` | 0 | Pass |
| `mise run lint synvelis-project` | 0 | Pass |
| `mise run test synvelis-project` | 0 | Pass |
| `mise run check synvelis-workspace` | 0 | Pass |
| `mise run lint synvelis-workspace` | 0 | Pass |
| `mise run test synvelis-workspace` | 0 | Pass |
| `mise run test synvelis-library --test vcs_w06_git -- -- --nocapture` | 0 | Pass — 10 件 |
| `mise run test synvelis-project --test vcs_w06_merge_faults` | 0 | Pass — 5 件 |
| `mise run test synvelis-project --test vcs_w06_merge_faults -- -- --nocapture` | 0 | Pass — 5 件 |

補助証拠 (canonical = mise): `mise exec -- cargo fmt -p synvelis-library -- --check`、`mise exec -- cargo fmt -p synvelis-project -- --check`、`mise exec -- cargo fmt -p synvelis-workspace -- --check` はいずれも exit 0。これは `fmt-check` の Fail を上書きしない。Rust `1.89.0` の `mise exec rust@1.89.0 -- rustc --edition=2024 --emit=metadata -o <temp> -` で `File::try_lock` と `TryLockError` を使う最小コードのコンパイルは exit 0。全 workspace の MSRV 検証ではない。

開発途中の失敗: W06 library のコンパイル中に編集が重なり一度 exit 101、W06 project のテスト内クロージャの型解決が一度 exit 101、library の lint は初回 exit 101（テストの行数と assertion 形式）。いずれも修正後に再走した。MSRV の補助試験では `-o NUL` が Windows の出力置換で失敗 (exit 1) したため一時ファイルへの出力で再走した。

## 未実施と統合受入

| OS・レベル | 要求 | Verdict / 後続 |
| --- | --- | --- |
| macOS / OS-L1 | Required | NotRun — ローカル Windows のみ。merge 後の対象 SHA の必須 CI 証拠を Coordinator が確認 |
| Linux / OS-L1 | Required | NotRun — 同上 |
| Apply の実プロセス kill / OS-L1 | Deferred | NotRun — terminal write 障害と実ファイル再オープンで検証。実 kill と同一視しない |
| 回復 UI / GUI-L2 | NotApplicable | NotRun — UI 変更なし |
| 実 remote / network / EXT-L3 | Deferred | NotRun — ローカル実 Git の結果を転用しない |

Runtime Verification は実 Git と bundle の OS-L1 統合テスト。Formal Verification は NotRun（この変更に専用の形式モデルは追加せず、実プロセスと実 journal の不変条件を例示テストで検証）。統合受入はローカル結果と別判定とし、merge 後の CI は Coordinator が確認する。

`git diff --exit-code origin/main -- <対象>` で Stage、Sync、Merge engine、read-only provider、共通 Apply journal、`Cargo.lock` に差分がないことを確認した（exit 0、`vcs/commit.rs` の承認済み列挙値追加を除外）。新規文書のローカル Markdown リンク検査も Pass。
