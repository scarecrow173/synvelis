---
id: "DESIGN-VCSWriteFaultMatrix760"
type: "design"
status: "active"
title: "VCS write/merge の独立 Oracle"
created: "2026-12-04"
updated: "2026-12-04"
owners: ["scarecrow173"]
relations:
  implements: ["docs/specs/vcs-write-fault-matrix.md"]
---

# VCS write/merge の独立 Oracle

既存 `VcsGitFixture` の temp repo、bare remote、isolated hook を使う。被検証の Stage、Commit、Push は公開 `VcsWriteProvider` 経由で実行し、期待値は CLI の ref、object inventory、生 index、worktree bytes、hook の受信カウンターから求める。実装内部の結果だけで成功を判定しない。

公開前 Case は `pre-receive` に入った marker を確認してからキャンセルする。hook は release 後にも非零終了するため、送信元終了後に残る receiver が遅れて公開することを防ぐ。receiver の終了 marker を待ち、fresh provider の読み取り再照合と CLI で remote が元の ref のままであることを確かめる。

公開後 Case は `post-receive` に入った marker と更新済み remote ref を確認する。既存の cancel Case と deadline Case は同じ Oracle を使う。deadline Case では cancel flag を操作しない。hook の上限は 120 秒相当とし、呼び出しが 50 秒以上 110 秒未満で終了することを要求する。この範囲は速度の性能保証ではなく、本番 60 秒 deadline と hook 自体の終了を区別する検出条件である。極端なホスト停止では環境要因の Fail として調べる。

読み取り再照合後に同じ承認対象を preview して再試行する。`UpToDate`、受信カウンター 1、remote object/ref 不変、local tracking/index 不変を要求する。外部 network を使わず実 Git process の deadline を通すため、TCP の切断・認証の保証は含まない。

全 Case は Example Tested である。形式的証明は追加しない。Git の子プロセスや hook が走る実 OS 上の振る舞いを対象にし、production seam の変更はこの slice に含めない。

## Commit hook 中のキャンセル

fixture と観測型 `Worktree` を再利用し、新しい fault runner は作らない。SHA-1/SHA-256 と `pre-commit`、`prepare-commit-msg`、`commit-msg` の直積を入力にする。hook の entered marker を待ってから cancel flag を立て、release を作成して正常終了させる。hook を強制終了する保証やキャンセル応答時間は測らない。

公開前の Oracle は CLI の HEAD・status・全 object inventory と生 index・作業ファイル bytes の完全一致である。`post-commit` の実行 marker は存在せず、lock/scratch は残らない。同じ意図を fresh provider で完了し、さらに再送しても commit と `post-commit` は一度だけであることを確認する。

公開後は `post-commit` の entered marker と CLI HEAD の進行を確認してからキャンセルする。CLI parent/tree/blob と commit 数により公開を検証し、最初の Receipt は `UnknownOutcome` を要求する。正常終了済み hook を記憶する元 provider の再送は `Committed`、記憶のない fresh provider は `UnknownOutcome` を返す。これは既存 W02 契約の消費であり、Receipt の意味を変更しない。両者の再送後に全 object inventory、HEAD/index/file/status、hook カウンターが不変であることを要求する。

## 既存テストの統合実走

追加の実装や fault runner を製品へ入れず、W01 の実 Git index lock 観測と W06 の project/workspace テストを利用する。Stage は lock の生成をポーリングして取消す既存試験であり、特定の命令位置で停止させる新しい seam は作らない。境界到達を観測できなければテストは失敗する。Apply は実 DirectoryApplyJournal の Pending 永続化後に取消し、terminal 書込み障害を注入して bundle/journal を再度開く。実 process kill は Git commit Case に限り、Apply の障害注入を process kill の証拠にはしない。

merge E2E は CLI の共通祖先、save/reload bytes と commit blob、Undo 回数を照合する。保存 bytes を Git 作業ファイルへ転記する test-only bridge を含むため、製品の自動保存連携の受入にはしない。RCP は実 Commit と拒否される bare Push に既存 Render 契約を接続し、fixture executor と in-memory registry の範囲で SHA 不変・Receipt 区別を確認する。実 renderer の成功をこの試験から主張しない。

RT 補助試験は commit と Apply のゲート待機中に 64 イベントを RT ingress へ投入し、allocator 増分 0 と warmup を含む 65 件の drain を照合する。両操作の release 前の進行を確認するが、製品 audio callback と同じ project/session を共有する統合ではない。

## RT process と Apply process kill の追加 Case

Pending 永続化後の実 child kill（保存済み pre/postimage）と、本番 RtRuntime::process を headless で駆動する PCM/no-alloc Case を追加した。独立 Oracle・再実行方法・未保証範囲は [追加台帳](../../evidence/vcs-write/rt-process/ledger.md) を参照する。既存統合台帳は当時の証拠として保持する。
