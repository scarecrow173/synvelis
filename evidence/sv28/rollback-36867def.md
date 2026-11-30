# rollback memo — ruviform `36867def`

- before pin: `ef848f5c12a7b31a86c4c8a7196c22a1517a1f11`
- after pin: `36867defc8db395768ddf397bfe746466dcb8542`
- lock sources: 36 ruviform sources、単一 SHA

## preferred uncommitted rollback

1. `mise exec -- cargo update -p ruviform-media-core --precise ef848f5c12a7b31a86c4c8a7196c22a1517a1f11`
2. `mise run sync-ui-deps`
3. `mise run check-ruviform-rev`

未コミット作業に限り `git checkout -- Cargo.lock` を補助に使える。post-push rollback は force push/history rewrite をせず、revert PR または rollback PR にする。

## 本 slice での実行状況

NotRun。21/21 canonical lanes が exit 0 で、rollback を必要とする採用阻害は観測されなかった。詳細は `evidence/sv28/validation-summary-36867def.md` を参照。
