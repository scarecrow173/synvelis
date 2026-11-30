# sv28 ruviform pin f4d1334e rollback memo

- before pin: `36867defc8db395768ddf397bfe746466dcb8542`
- after pin: `f4d1334ef22af7b9781b27166c763512e8b1f44c`
- lock sources: 36 ruviform sources、単一 SHA

## preferred uncommitted rollback

1. `mise exec -- cargo update -p ruviform-media-core --precise 36867defc8db395768ddf397bfe746466dcb8542`
2. `mise run sync-ui-deps`
3. `mise run check-ruviform-rev`

未コミット作業に限り `git checkout -- Cargo.lock` を補助に使える。post-push rollback は force push/history rewrite をせず、revert PR または rollback PR にする。

## 本 slice での実行状況

Rollback は NotRun。21/21 canonical lanes は short-path validation root `G:\sv28pinf4d` で exit 0 となり、rollback が必要な compile/test failure は観測されなかった。post-merge CI 失敗時は force push/history rewrite をせず、revert PR または rollback PR で対応する。
