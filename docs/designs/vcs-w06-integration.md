---
id: "DESIGN-VCSW06Integration760"
type: "design"
status: "active"
title: "VCS-W06 独立 Oracle の設計"
created: "2026-12-02"
updated: "2026-12-02"
owners: ["scarecrow173"]
relations:
  implements: ["docs/specs/vcs-w06-integration.md"]
  related: ["docs/test-specs/vcs-w06-integration.md"]
---

# VCS-W06 独立 Oracle の設計

## Git の公開状態

Library の実 Git fixture を使い、CLI による作成・初期 Commit・別の writer によるリモート更新を準備操作として分ける。被検証操作には `VcsWriteProvider` を使う。`write-tree` は Commit 意図に必要な tree OID の取得に限るため、オブジェクト増分を測る直前の基準に含める。公開結果は CLI で直接検証し、receipt から ref や object の期待値を作らない。

Linked worktree の index は `--git-dir` で、共有オブジェクト格納先は `--git-common-dir` で特定する。SHA-1 と SHA-256 で順に両 worktree を更新し、反対側の HEAD・index バイト・status・ファイルを比較する。hook は fixture ごとの `core.hooksPath` に置く。Windows で Git にパスを渡す際は verbatim prefix を避け、空白を含む worktree 名で引数の扱いを確認する。

Push の ACK 欠落は `post-receive` で ref 公開後に停止し、CLI で ref が変わったことを確かめた後、待機中の送信元をキャンセルする。再照合と再承認後の試行で、ref と object inventory を変えず、receiver の実行回数を増やさないことを検証する。Commit の process kill は公開前の `pre-commit` を合図に行い、子プロセスの終了後に別 provider から同じ意図を試す。

## Project と Workspace

Project の fault fixture は、競合を含む Project と file-backed Apply journal を使う。`Pending` 書き込み直後のキャンセルと、Live 更新後の terminal journal 書き込み失敗を別々に注入する。判定には Live の値、revision、Undo、ディスク上の journal JSON を使う。

Workspace では Git で分岐した三つの commit を fixed revision として読み、semantic merge と Controlled Apply を実行する。適用直後には Git と Saved HEAD が変わっていないことを確認する。その後に明示的に保存し、bundle の snapshot bytes を作業ファイルに置くテスト用の接続を介して製品 Stage と Commit に渡す。結果は single-parent の通常 Commit であり、Git の merge commit を作る仕様ではない。二つの FakeWindowHost 上の History view は、それぞれ committed と live を問い合わせる。

## RT と Render の境界

RT 補助試験では、Git `pre-commit` と Controlled Apply の `Pending` 書き込みを非 RT 側で停止した間に、rolling transport で開いた録音の `record_event_rt` にイベントを投入する。グローバル allocator の計測を別のテストプロセスに隔離し、割り当て・再割り当て・解放と、制御側を解放する前にキュー投入が完了したことを確認する。これは RT ingress の headless 試験で、実 audio callback に接続された製品の write/merge 操作は検証しない。

Render の試験は、実 Git Commit と Push 結果をテスト内で既存の RCP イベントに変換する。固定 snapshot に対する manifest attach、Push の外部 receipt、Render の job receipt を別々に観測する。実 renderer の代わりに決定的な WAV または失敗を返す executor を使うが、job と attach の処理は既存の RCP 実装を使う。
