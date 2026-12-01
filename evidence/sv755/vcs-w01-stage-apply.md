# VCS-W01 Stage Apply 実行証拠

## 検証対象

- 開始 base: `472bae9db2ba671966b16746a6c1da3a546c7035`。最終検証前の `git fetch origin` でも `origin/main` は同じ SHA。
- 検証した実装 head: `0f0b8b9a22ee515e0e1e6a5f7270ae515cae94da`。PR の最終 head は、この実装に証拠とテスト仕様の結果列を加えたコミット（自己参照できないため Git 履歴を参照）。
- Ruviform 解決 rev: `c6d87d19167aa56f23d9eaa46f02e85f2faf1fa7`。依存の変更なし。
- Windows x86_64 `10.0.26300`、Git `2.54.0.windows.1`、Rust `1.99.1`、mise `2026.11.2`。

## 正規レーン

| コマンド | Exit | Windows |
| --- | ---: | --- |
| `mise run fmt-check` | 1 | Fail（環境。`cargo fmt --all` の子プロセスが OS error 206 で起動しない） |
| `mise run check synvelis-project` | 0 | Pass |
| `mise run lint synvelis-project` | 0 | Pass |
| `mise run test synvelis-project` | 0 | Pass |
| `mise run check synvelis-library` | 0 | Pass |
| `mise run lint synvelis-library` | 0 | Pass |
| `mise run test synvelis-library` | 0 | Pass |

補助証拠（canonical = mise）：`mise exec -- cargo fmt -p synvelis-project -- --check` と `mise exec -- cargo fmt -p synvelis-library -- --check` は両方 exit 0。workspace 全体の正規 fmt は Pass にしない。fixture の観測出力は `RUST_TEST_NOCAPTURE=1 mise run test synvelis-library` で採取した。

## 実 Git fixture

| Case | Windows | 観測 |
| --- | --- | --- |
| `VCSW-STAGE-01` | Pass | 更新・削除・明示未追跡を公開。`[` を含む名前は literal。HEAD と worktree は不変 |
| `VCSW-STAGE-02` | Pass | `PartiallyStaged` / `Restored`。組み込みエンコード変換の失敗を記録し、実 index と status は不変 |
| `VCSW-STAGE-03` | Pass（負の oracle） | 承認・revision・traversal・scope・ignored・欠落・LFS・gitlink・unmerged・読み取り専用 index を検査。合成秘密文字列は出力に含まれない |
| `VCSW-STAGE-04` | Pass（負の oracle） | 外部 lock、並行 worktree 編集、scoped 世代に出ない他 writer の index flags を検出。外部の成果を保持 |
| `VCSW-STAGE-05` | Pass（負の oracle） | `PrepareIndex` で取消。実 index は不変で lock と private index を除去 |
| `VCSW-STAGE-06` | Pass | 同じ provider の ACK gap 再送で receipt が一致し、変更後の worktree を再 stage しない。再作成済み provider は stale intent を拒否 |

JSONL は `STAGE_APPLY` の実測を整形し、HEAD、index 世代、porcelain status、listing と生 index の比較、パス結果、復旧結果を保持する。`Rejected` と `Unsupported` を期待する case の Pass は拒否・未対応の検知を示し、stage の成功を示さない。`VCSW-STAGE-04-FULL-INDEX` で生 index が変わったのは fixture の外部 writer によるもので、apply はそのバイト列を保持した。

## 残件と保証範囲

- macOS/Linux の OS-L1 は Windows host のため `NotRun`。Unix の symlink と `*`/`?` を含む名前、Windows の特権依存 reparse point/ACL matrix もローカルでは `NotRun`。読み取り専用 index の fixture を ACL 検証に代用しない。
- 応答再送は provider 内の最新成功に限る。再起動、電源断、敵対的な Git 設定・ファイルシステムの並行変更を隔離する sandbox、remote credential matrix、GUI-L2/EXT-L3、形式証明は対象外。
- Ruviform へ移せる候補は Git index lock、private index と原子的公開の組。Project scope / asset・role を含めず、本 slice では共通基盤を変更しない。
- ローカル検証は変更範囲に限る。既存 read-only/restore oracle を Stage Apply の受入に転用しない。統合検証は merge 後の対象 SHA の CI 証拠で行う。
