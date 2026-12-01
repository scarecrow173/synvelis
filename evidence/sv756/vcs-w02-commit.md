# VCS-W02 Local Commit 実行証拠

## 対象

- リポジトリ: `scarecrow173/synvelis`。fetch 済み base `e1e6d18e77ad19c5a61c40a7c0eed07f25c1d007`、実装 `e946ad4b865eba1d114a73a11f19c4a65fc37238`。この証拠は後続の文書コミットに入れる。
- 解決済み Ruviform: `c6d87d19167aa56f23d9eaa46f02e85f2faf1fa7`。既定 feature。
- Windows 11 Pro x86_64 `10.0.26300.9974`、Git `2.54.0.windows.1`、Rust `1.99.1`、mise `2026.11.2`。ネットワークを使わない実 Git 一時 worktree、SHA-1 および SHA-256。

## 実行結果

| コマンド | Exit | 判定 |
| --- | ---: | --- |
| `mise run check synvelis-project` | 0 | Pass |
| `mise run lint synvelis-project` | 0 | Pass |
| `mise run test synvelis-project` | 0 | Pass。W02 契約テスト 3 件、skip なし |
| `mise run check synvelis-library` | 0 | Pass |
| `mise run lint synvelis-library` | 0 | Pass |
| `mise run test synvelis-library` | 0 | Pass。W02 実 Git テスト 11 件、skip なし |
| `mise run fmt-check` | 1 | Fail（既知の Windows OS error 206） |
| `mise exec -- cargo fmt -p synvelis-project -p synvelis-library -- --check` | 0 | Pass（対象 package の代替検証のみ） |

## 実 Git fixture

| Case | 要求 | 判定 | 観測 |
| --- | --- | --- | --- |
| `VCSW-COMMIT-01` | Required | Pass | 1 個の commit object を追加。Git が読む親・tree・日時込み identity・本文は intent と一致。未 stage の内容を含まず、index と worktree のバイト列は不変。SHA-256 unborn で 1 個の root commit を作成。 |
| `VCSW-COMMIT-02` | Required | Pass | 競合 writer の ref 更新を上書きせず `HeadMoved`。同一 OID の別 branch への切替時もいずれの branch も上書きせず、index と worktree は不変。 |
| `VCSW-COMMIT-03` | Required | Pass | 実行マーカーを残した前段 hook 3 種の失敗を区別。HEAD、refs、生 index、worktree、commit object 集合は不変。後段 hook の失敗では ref の公開 OID と失敗を両方記録。 |
| `VCSW-COMMIT-04` | Required | Pass | ACK gap の再送で同じ receipt。post hook 実行は 1 回で、保存済み object とリポジトリ状態に差がない。 |
| `VCSW-COMMIT-05` | Required | Pass | 実 Git の ref transaction 中に取消し `UnknownOutcome`。新しい provider が HEAD の同一 OID を確認し、二重 commit なし。 |
| `VCSW-COMMIT-06` | Required | Pass | 親と同じ tree は `NothingToCommit`、事前取消は `Cancelled`。HEAD、refs、生 index、worktree、commit object 集合は不変。 |
| Redaction / 非変更補助 | Required | Pass | 合成チケット・本文・identity・hook 出力は診断に現れない。scope 外の staged 変更、空承認、一時 index・本文を書き換える hook を拒否し、live state は不変。 |

判定は [テスト仕様](../../docs/test-specs/vcs-w02-commit.md) に対応する実装の例示試験であり、形式証明ではない。マージ対象 SHA における Windows/macOS/Linux の OS-L1 最終受入、Stage→Commit E2E、実クラッシュの永続復旧は `NotRun`。
