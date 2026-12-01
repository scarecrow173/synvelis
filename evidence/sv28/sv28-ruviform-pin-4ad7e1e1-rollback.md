# Pin の切り戻し

未コミットで切り戻す場合は、`mise exec -- cargo update -p ruviform-media-core --precise f4d1334ef22af7b9781b27166c763512e8b1f44c` を使い、36 sources が単一の before SHA に戻ったことを確認する。旧 fixture に合わせて本 slice の件数差分だけを取り消す。`mise run sync-ui-deps`、`mise run build-ui`、`mise run check-ruviform-rev` の順に、vendor と frontend manifest を旧 pin に合わせる。

公開後の切り戻しは revert PR または rollback PR で行い、履歴は書き換えない。Pin の担当は SV#28 の owner。判断と実施有無は [検証結果](sv28-ruviform-pin-4ad7e1e1-validation-summary.md) に記録する。
