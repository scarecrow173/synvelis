# sv28 rollback memo

状態: NotRun（採用のため不要）。

preferred uncommitted rollback は scoped `cargo update` で `511e1a7944c35797942ba065c092b9263067c48a` へ戻し、`mise run sync-ui-deps` と `mise run check-ruviform-rev` を再実行する。未コミット作業に限り `git checkout -- Cargo.lock` を補助に使える。post-push rollback は force push/history rewrite をせず、revert PR または rollback PR にする。

失敗 lane、exit code、最初の失敗原因、採否判断、owner が必要になった場合はこのファイルへ追記する。
