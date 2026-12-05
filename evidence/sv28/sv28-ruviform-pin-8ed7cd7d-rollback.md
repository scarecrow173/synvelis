# sv28 ruviform pin 8ed7cd7d rollback memo

- before pin: `29ee79587b4c80327e7a6532722a7a519a976c52`
- after pin: `8ed7cd7dd8e5e42eb43fe9bc280ed77f1eabd677`
- lock sources: 36 ruviform sources、単一 SHA

## preferred uncommitted rollback

1. `mise exec -- cargo update -p ruviform-media-core --precise 29ee79587b4c80327e7a6532722a7a519a976c52`
2. `mise run sync-ui-deps`
3. `mise run build-ui`
4. `mise run check-ruviform-rev`

未コミット作業に限り `git checkout -- Cargo.lock` を補助に使える。post-push rollback は force push/history rewrite をせず、revert PR または rollback PR にする。

## 本 slice での実行状況

Rollback は NotRun。19/19 canonical lanes は short-path validation root `G:\sv28pin8e` で exit 0 となり、rollback が必要な compile/test failure は観測されなかった。post-merge CI 失敗時は force push/history rewrite をせず、revert PR または rollback PR で対応する。
