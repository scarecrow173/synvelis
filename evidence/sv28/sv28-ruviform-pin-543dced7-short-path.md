# Windows 短パス mirror worktree での verify-full 再現

指定の Orca worktree（`G:/orca/workspaces/synvelis/sv28-pin-543dced7`）での `mise run verify-full` は exit 1。最初の `cargo fmt --all -- --check` が `ファイル名または拡張子が長すぎます。 (os error 206)` で起動できなかった。これは InfrastructureFailure であり、Rust の fmt 差分や製品テストの Fail ではない。生ログは `sv28-ruviform-pin-543dced7-verify-full-orca-path-os-error-206.txt` に保存した。

`G:/sv28pin543` への junction でも同じ失敗を再確認した。cargo metadata が workspace path を canonicalize するため、junction 経由の短い入力 path は実体の長い Orca path へ正規化される。短縮が効かないのは引数リスト長だけの問題ではなく、canonical path 自体が長いまま残るためである。Coordinator 承認に従い、独立した検証専用 mirror worktree `G:/sv28v543` を作成した。この worktree は実体 path が短く、cargo metadata の canonical path も短い。

| 照合 | Dispatch worktree | 検証専用 `G:/sv28v543` |
| --- | --- | --- |
| `HEAD`（mirror 作成時） | `3c41380399a3da45545922b1289a42bc4c9c6722` | 同左（detached） |
| `HEAD`（最終検証） | `63f9cbaf078882c7d705339a3e479de6ddb96657` | 同左（detached。Dispatch と同じく `origin/main` へ fast-forward） |
| `git hash-object Cargo.lock` | `fec584b005377e499806aee363a77ff3e73214cb` | 同左 |
| `git diff --binary HEAD` の hash | `cf291fc50b5e22695d86d0a9176eabad01775e20`（`Cargo.lock` 指定） | `cf291fc50b5e22695d86d0a9176eabad01775e20`（全差分） |
| `git status --short` | `M Cargo.lock` ほか新規 docs/evidence | `M Cargo.lock` のみ |

mirror には Dispatch worktree の `git diff --binary HEAD -- Cargo.lock` を `git apply -` で適用した。docs/evidence、UI vendor、frontend dist は mirror へコピーしていない。`verify-full` は Rust fmt/check/lint/test lane であり、UI pin guard は Dispatch worktree の lane 01/02/10/11/12 で別途検証する。実装・コミット・push は Dispatch worktree に限定し、mirror は検証後に除去する。

検証中に `origin/main` が `3c41380399a3da45545922b1289a42bc4c9c6722` から `63f9cbaf078882c7d705339a3e479de6ddb96657` へ進んだため、Dispatch/mirror の両方を fast-forward し、旧 base で中断した `verify-full` ではなく最終 HEAD の `verify-full` を canonical evidence とする。mirror の `git status --short` は引き続き ` M Cargo.lock` のみであり、lock hash `fec584b005377e499806aee363a77ff3e73214cb` は Dispatch と一致した。
最終 HEAD `63f9cbaf078882c7d705339a3e479de6ddb96657` に対する mirror の `mise run verify-full` は 2026-12-05T16:04:34Z に exit 0 で完了した。log には fmt/check/lint/test の各 stage と Doc-tests 完了が記録され、cargo test 集計は 4,004 passed / 0 failed / 69 ignored だった。生ログは `sv28-ruviform-pin-543dced7-lane-03-verify-full.txt`。mirror 除去前の最終照合でも、両 tree の HEAD と `git hash-object Cargo.lock` は一致し、mirror の tracked diff は Cargo.lock のみだった。
`verify-full` 完了後、Coordinator 承認条件どおり `git worktree remove --force G:/sv28v543` で mirror を除去した。`git worktree list` には Dispatch worktreeと primary worktreeだけが残り、`G:/sv28v543` path は存在しない。mirror 内に commit や独自変更はなく、除去対象は検証用の Cargo.lock 再現 diff だけだった。
