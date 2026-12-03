---
id: "DESIGN-VCSWriteFaultMatrix760"
type: "design"
status: "active"
title: "VCS push 中断の独立 Oracle"
created: "2026-12-04"
updated: "2026-12-04"
owners: ["scarecrow173"]
relations:
  implements: ["docs/specs/vcs-write-fault-matrix.md"]
---

# VCS push 中断の独立 Oracle

既存 `VcsGitFixture` の temp repo、bare remote、isolated hook を使う。被検証の Stage、Commit、Push は公開 `VcsWriteProvider` 経由で実行し、期待値は CLI の ref、object inventory、生 index、worktree bytes、hook の受信カウンターから求める。実装内部の結果だけで成功を判定しない。

公開前 Case は `pre-receive` に入った marker を確認してからキャンセルする。hook は release 後にも非零終了するため、送信元終了後に残る receiver が遅れて公開することを防ぐ。receiver の終了 marker を待ち、fresh provider の読み取り再照合と CLI で remote が元の ref のままであることを確かめる。

公開後 Case は `post-receive` に入った marker と更新済み remote ref を確認する。既存の cancel Case と deadline Case は同じ Oracle を使う。deadline Case では cancel flag を操作しない。hook の上限は 120 秒相当とし、呼び出しが 50 秒以上 110 秒未満で終了することを要求する。この範囲は速度の性能保証ではなく、本番 60 秒 deadline と hook 自体の終了を区別する検出条件である。極端なホスト停止では環境要因の Fail として調べる。

読み取り再照合後に同じ承認対象を preview して再試行する。`UpToDate`、受信カウンター 1、remote object/ref 不変、local tracking/index 不変を要求する。外部 network を使わず実 Git process の deadline を通すため、TCP の切断・認証の保証は含まない。

全 Case は Example Tested である。形式的証明は追加しない。Git の子プロセスや hook が走る実 OS 上の振る舞いを対象にし、production seam の変更はこの slice に含めない。

## Commit hook 中のキャンセル

fixture と観測型 `Worktree` を再利用し、新しい fault runner は作らない。SHA-1/SHA-256 と `pre-commit`、`prepare-commit-msg`、`commit-msg` の直積を入力にする。hook の entered marker を待ってから cancel flag を立て、release を作成して正常終了させる。hook を強制終了する保証やキャンセル応答時間は測らない。

公開前の Oracle は CLI の HEAD・status・全 object inventory と生 index・作業ファイル bytes の完全一致である。`post-commit` の実行 marker は存在せず、lock/scratch は残らない。同じ意図を fresh provider で完了し、さらに再送しても commit と `post-commit` は一度だけであることを確認する。

公開後は `post-commit` の entered marker と CLI HEAD の進行を確認してからキャンセルする。CLI parent/tree/blob と commit 数により公開を検証し、最初の Receipt は `UnknownOutcome` を要求する。正常終了済み hook を記憶する元 provider の再送は `Committed`、記憶のない fresh provider は `UnknownOutcome` を返す。これは既存 W02 契約の消費であり、Receipt の意味を変更しない。両者の再送後に全 object inventory、HEAD/index/file/status、hook カウンターが不変であることを要求する。
