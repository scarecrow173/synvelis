# VCS-W03 Remote Sync 実行証拠

## 検証対象

- `scarecrow173/synvelis` の取得済み `origin/main` は `13643d1837ad8b2dc52b051e48d7a67c4d483408`。実装 SHA は `99b6102d3b4fae8f7d93e7fd33175ff4d147ee39`。
- Windows x86_64 `10.0.26300.9974`、Git `2.54.0.windows.1`、Rust `1.99.1`、mise `2026.11.2`。Ruviform 解決 SHA は `c6d87d19167aa56f23d9eaa46f02e85f2faf1fa7`、既定 feature。
- 一時 worktree と bare file URL を使用。外部 hosting と実 credential を使用しない。

## コマンド

| コマンド | Exit | 判定 |
| --- | ---: | --- |
| `mise run test synvelis-project` | 0 | Pass。W03 契約 2 件、compile-fail 1 件。 |
| `mise run test synvelis-library` | 0 | Pass。W03 実 Git 9 件、合成診断分類 1 件。W03 skip なし。 |
| `mise run lint synvelis-project` / `mise run lint synvelis-library` | 0 / 0 | Pass |
| `mise run check synvelis-project` / `mise run check synvelis-library` | 0 / 0 | Pass |
| `mise run fmt-check` | 1 | Windows の既知の制限（OS error 206）。 |
| `mise exec -- cargo fmt -p synvelis-project -p synvelis-library -- --check` | 0 | Pass（対象 package の代替検証）。 |

## 観測

| Case | 判定 | 実測 |
| --- | --- | --- |
| `VCSW-SYNC-01` | Pass | `UpToDate`。bare ref と object 集合は不変。受信 hook は未実行。 |
| `VCSW-SYNC-02` | Pass | SHA-1 / SHA-256 とも固定 commit OID を公開。承認後に進んだ local HEAD、raw index、worktree、tracking ref は不変。 |
| `VCSW-SYNC-03` | Pass | `Behind` / `Diverged` と誤った `Ahead` の申告を拒否。bare ref、object 集合、local HEAD は不変。 |
| `VCSW-SYNC-04` | Pass | `post-receive` 中の取消後に `UnknownOutcome`。新規 provider は実 ref を読み `RemoteAtTarget`、更新 hook の実行は 1 回。後続の外部 ref 更新・消失をそれぞれ別の状態に分類。 |
| `VCSW-SYNC-05` | Pass（合成診断と file fixture の範囲） | 合成診断を `AuthFailed` / `PermissionDenied` / `Offline` に分離。実 file receiver の hook 拒否は tip を進めず、hook 出力・ticket・非対応 URL の credential は結果に出ない。 |
| `VCSW-SYNC-06` | Pass | 事前取消は `Cancelled`。bare ref と object 集合は不変。 |
| 承認・競合補助 | Pass | 空承認では両 object store と ref が不変。変更した宛先へ書き込まない。receiver 内で別の祖先に進めた競合を CAS が拒否。 |

これは [テスト仕様](../../docs/test-specs/vcs-w03-sync.md) の実装に対する例示試験で、形式証明ではない。マージ対象 SHA の Windows/macOS/Linux OS-L1 最終受入、および W06/REAL lane の HTTP/SSH 実 credential E2E は `NotRun`。
