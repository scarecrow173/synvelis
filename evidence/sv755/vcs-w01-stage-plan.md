# VCS-W01 Stage Plan 実行証拠

## 対象

- 開始 base: `afe8388dcc11d6b41068f7dbff7313780c5415ac`。最終検証前の `git fetch origin` でも同じ `origin/main` だった。
- 検証対象の実装 head: `52824b9ded47a15a8cc168125f784e77a047994b`。後続コミットは証拠ファイルのみを追加する。PR の最終 head は Git 履歴を参照（コミット自身の SHA はその内容に含められない）。
- 開始 base は VCS-03 `055a4466`、VCS-04 `6cfff066`、VCS-05 `b248100f` と `b70e3399` を含む。
- Ruviform 解決 rev: `4ad7e1e1bbadbac4c018fdd01689bf765eb5b491`。
- Windows x86_64 `10.0.26300.9974`、Git `2.54.0.windows.1`、Rust `1.99.1`、mise `2026.11.2`。

## 正規レーン

| コマンド | Exit | 判定 |
| --- | ---: | --- |
| `mise run fmt-check` | 1 | Fail（環境。`cargo fmt --all` が Windows OS error 206 で起動できない） |
| `mise run check synvelis-project` | 0 | Pass |
| `mise run lint synvelis-project` | 0 | Pass |
| `mise run test synvelis-project` | 0 | Pass |
| `mise run check synvelis-library` | 0 | Pass |
| `mise run lint synvelis-library` | 0 | Pass |
| `mise run test synvelis-library` | 0 | Pass |

補助証拠（canonical = mise）：`mise exec -- cargo fmt -p <package> -- --check` は両 crate で exit 0。workspace の fmt を合格扱いにはしない。`mise exec -- cargo test --locked -p synvelis-library --test vcs_w01_stage_plan -- --nocapture` で fixture の実測値を採取した。

## Fixture の結果

JSONL の `VCSW-STAGE-PLAN-*` 行に、各呼び出し前後の HEAD、index 世代、porcelain status を記録する。すべての Git case で生 index バイトも一致した。拒否や `Unsupported` を期待する case の Pass は、判定の成功であって適用の成功ではない。承認チケットとパスの合成秘密文字列は fixture の出力にも現れなかった。

## 保証しない事項

実 apply は `Unsupported`。`VCSW-STAGE-01`〜`VCSW-STAGE-06`、rollback、永続 ACK gap 再送、真の並行 writer との CAS、OS 権限・ignore・LFS・remote credential の matrix、形式証明、3 OS の OS-L1、GUI-L2/EXT-L3 および最終統合は `NotRun`。既存 read-only/restore gate の結果を stage の受入には使わない。ローカル検証は変更範囲に限り、統合検証は merge 後の対象 SHA の CI 証拠で行う。
