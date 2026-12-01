---
id: "TEST-VCSW03RemoteSync757"
type: "test-spec"
status: "active"
title: "VCS-W03 ローカル bare remote 検証"
created: "2026-12-02"
updated: "2026-12-02"
owners: ["scarecrow173"]
relations:
  verifies: ["docs/specs/vcs-w03-sync.md", "docs/designs/vcs-w03-sync.md"]
---

# VCS-W03 ローカル bare remote 検証

対象は実装の例示試験（Example Tested）とする。外部ホスティングを使わず、実 Git の一時 worktree と file URL の bare remote を使う。adapter の receipt だけでなく、別の Git command による ref・object・index・worktree の観測で判定する。

| Case | 操作 | 独立した判定条件 |
| --- | --- | --- |
| `VCSW-SYNC-01` | 同じ OID を比較して承認 | `UpToDate`。bare ref と object 集合は不変で、受信 hook は起動しない。 |
| `VCSW-SYNC-02` | `Ahead` を承認し、送信前に source HEAD を進める | SHA-1 / SHA-256 とも承認済み OID とその内容だけが remote の tip になる。source HEAD、index、worktree、tracking ref は変更しない。 |
| `VCSW-SYNC-03` | `Behind` / `Diverged` と、申告上 `Ahead` にした入力を渡す | いずれも `RejectedNonFastForward`。receiver は起動せず ref と object 集合は不変。 |
| `VCSW-SYNC-04` | `post-receive` で停止し、結果を受け取る前に取り消す | `UnknownOutcome`。新規 provider が実 ref を照合し `RemoteAtTarget`。送信は一回。他 writer による期待 OID への移動と ref 消失を別々に観測する。 |
| `VCSW-SYNC-05` | 認証失効・権限不足・到達不能の合成診断を分類し、実 file receiver の拒否も発生させる | 型を区別し、合成 credential・ticket・hook 出力を receipt に出さない。file receiver の拒否では ref を進めない。HTTP/SSH credential の実結合は W06/REAL lane。 |
| `VCSW-SYNC-06` | 事前に取消トークンをセット | `Cancelled`。remote ref と object 集合は不変。 |
| 承認・競合補助 | 空チケット、宛先変更、receiver の ref transaction 直前に競合 writer が別の祖先へ更新 | 空承認では local/remote の object と refs は不変。宛先変更では両 remote は不変。競合時に新 tip から fast-forward 可能でも CAS は拒否する。 |

再実行: `mise run test synvelis-project` と `mise run test synvelis-library`。前者は request 検証と preview から直接 push できないことを含む。後者は実 Git fixture と診断分類を実行する。上限超過、ケーブル切断や実 credential 失効、対象 SHA の 3 OS 最終受入を、この例示試験の実行結果から推定しない。
