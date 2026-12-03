# sv28 ruviform pin 29ee7958 rollback memo

- before pin: `c6d87d19167aa56f23d9eaa46f02e85f2faf1fa7`
- after pin: `29ee79587b4c80327e7a6532722a7a519a976c52`
- lock sources: 36 ruviform sources、単一 SHA

## preferred uncommitted rollback

1. `mise exec -- cargo update -p ruviform-media-core --precise c6d87d19167aa56f23d9eaa46f02e85f2faf1fa7`
2. `mise run sync-ui-deps`
3. `mise run check-ruviform-rev`

未コミット作業に限り `git checkout -- Cargo.lock` を補助に使える。post-push rollback は force push/history rewrite をせず、revert PR または rollback PR にする。

## 本 slice での実行状況

Rollback は NotRun（採用のため不要）。採否を確定する canonical lane の結果は `ruviform-29ee7958-validation-summary.md` に記録する。post-merge CI 失敗時は force push/history rewrite をせず、revert PR または rollback PR で対応する。
