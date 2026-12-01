---
id: "SPEC-VCSW03RemoteSync757"
type: "spec"
status: "active"
title: "VCS-W03 Remote Sync 契約"
created: "2026-12-02"
updated: "2026-12-02"
owners: ["scarecrow173"]
relations:
  source: ["https://github.com/scarecrow173/synvelis/issues/757"]
  related: ["docs/specs/vcs-w02-commit.md"]
---

# VCS-W03 Remote Sync 契約

`SyncRequest` に設定済み remote 名、`refs/heads/` 以下の宛先、送信する固定 commit OID を指定する。通常は [W02](vcs-w02-commit.md) の `CommitReceipt` で確認した OID を使う。`preview_sync` は remote ref を読み、二つの OID と関係（`UpToDate` / `Ahead` / `Behind` / `Diverged`）を返す。この段階に承認は不要で、ref、object store、HEAD、index、worktree は変更しない。

呼び出し側は比較結果を提示し、明示的な同意を得てから `SyncPreview::approve` を呼ぶ。空白のチケットは `Unapproved`、`Behind` / `Diverged` は `RejectedNonFastForward` となる。`push_sync` は承認済みの `SyncIntent` だけを受け取り、一回の試行で消費する。`Ahead` でも観測した remote OID が書き込み時点の値と一致しなければ更新しない。force、暗黙の pull / merge / rebase / checkout は提供しない。

| `SyncReceipt` の結果 | 意味 |
| --- | --- |
| `Pushed` | 承認した OID への ref 更新を receiver が確認した。 |
| `UpToDate` | 承認済み OID と現在の remote OID が一致するため、送信しない。 |
| `RemoteChanged` / `RejectedNonFastForward` / `Rejected` | 宛先・期待値の変更、非 fast-forward、receiver による拒否を区別する。 |
| `Cancelled` / `Timeout` / `BudgetExceeded` | 更新要求を送信する前に、取消・時間制限・サイズ制限で終了した。 |
| `UnknownOutcome` | 送信後に確定応答を取得できなかった。再送せず、`SyncRecheck` で読み合わせる。 |
| `AuthFailed` / `PermissionDenied` / `Offline` / `Unsupported` | 認証失効、権限不足、到達不能、未対応を区別する。 |

`reconcile_sync` は現在の remote ref が承認した OID（`RemoteAtTarget`）、元の期待 OID（`RemoteAtExpected`）、それ以外または消失（`RemoteAtOther`）のどれかを返す。観測は現在の状態を示し、別の writer を含む過去の更新順序は断定しない。次に送信する場合は照合後に改めて提示と承認を行う。

Receipt の tracking 欄は慣例的なローカル tracking ref の観測であり、remote OID とは別に扱う。この slice では tracking ref を移動しない。Receipt に credential、URL、チケット、Git や hook の生出力を載せない。Submit 側は `Pushed` を公開の根拠にできるが、本契約は review の作成や hosting API の呼び出しを含まない。

対象は同一 object format のローカル bare remote と既存の直接 branch ref に限る。HTTP/SSH と実 credential は W06/REAL lane、LFS object の転送、ref の新設・削除、競合解消は対象外とする。
