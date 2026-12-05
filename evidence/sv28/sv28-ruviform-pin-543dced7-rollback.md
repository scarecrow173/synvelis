# sv28 ruviform pin 543dced7 rollback memo

- before pin: `8ed7cd7dd8e5e42eb43fe9bc280ed77f1eabd677`
- after pin: `543dced72218c93df510896a618024fe4eb80748`
- lock sources: 36 ruviform sources、単一 SHA

## preferred uncommitted rollback

1. `mise exec -- cargo update -p ruviform-media-core --precise 8ed7cd7dd8e5e42eb43fe9bc280ed77f1eabd677`
2. `mise run sync-ui-deps`
3. `mise run build-ui`
4. `mise run check-ruviform-rev`

未コミット作業に限り `git checkout -- Cargo.lock` を補助に使える。post-push rollback は force push/history rewrite をせず、revert PR または rollback PR にする。

## 本 slice での実行状況

Rollback は NotRun。19/19 canonical lanes は exit 0 で、rollback が必要な compile/test failure は観測されなかった。`verify-full` だけは Windows path canonicalization の os error 206 を回避するため検証専用 mirror worktree `G:\sv28v543` で実行し、残りの lane は Dispatch worktreeで実行した。post-merge CI 失敗時は force push/history rewrite をせず、revert PR または rollback PR で対応する。
