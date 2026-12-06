# lane 27 prek disposition

## 初回実行

`lane27-prek-all-files` の初回実行は exit 1 だった。失敗 hook は `end-of-file-fixer` のみで、product code や artifact JSONL の内容失敗ではない。生成直後の 58 個の `.exit` metadata file が末尾 newline を持たず、hook が newline を追加したため pre-commit 系実行として files-modified failure になった。raw log は `lane-logs/lane27-first-eof-fixer.log` に保存する。

他の hook は pass であり、`.log` / `.meta` / artifact JSONL / Rust source は変更されなかった。これは verification tooling の metadata 生成形式の問題であり、製品 failure ではない。

## 対応

- `end-of-file-fixer` が加えた `.exit` 末尾 newline は metadata 正規化として受け入れる。
- `run-lane.sh` は `.exit` を newline 付きで書くように修正した。
- 初回 log は `lane-logs/lane27-first-eof-fixer.log`、初回 lane27 `.exit` 自身の newline 正規化に伴う 2 回目の files-modified failure log は `lane-logs/lane27-second-eof-fixer.log` として保全する。最終 verdict は再実行 raw log `lane-logs/lane27-prek-all-files.log` で判定する。

初回 failure を削除せず、final Pass に上書きしない。

## round-3 prek

round-3 では `run-lane.sh` が `.exit` / `.meta` を newline 終端で書くため、end-of-file-fixer による files-modified failure は再現しなかった。`r3lane27-prek-all-files` は staged evidence tree に対して exit 0。ledger 更新後の final tree でも同じ lane を再実行し、最終 raw log を採用する。
