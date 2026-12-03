---
id: "DESIGN-vcs-git-large-history"
type: "design"
status: "approved"
title: "VCS-GIT large-history batched metadata design"
created: "2026-12-04"
updated: "2026-12-04"
owners: ["scarecrow173"]
relations:
  source:
    - "SPEC-vcs-git-large-history"
  supersedes: []
  superseded_by: []
---

# VCS-GIT large-history batched metadata design

## Current bottleneck

従来の `list_history` は `git rev-list` で page の commit oid を得た後、各 node
ごとに `git cat-file commit <oid>` を起動し、さらに parent ごとに
`git cat-file -e <parent>` を起動していた。page cap 100 では 1 page につき
約 200 個の短命 process が必要で、8192 commit fixture の初回 page は Windows
local lane で約 9〜10 秒を要した。`rev-list` 自体は約 0.1 秒なので、主要因は
commit 数ではなく process spawn 数に比例する metadata read path にある。

## Design

1. `rev-list --topo-order --skip --max-count=limit+1` の page 構造、cursor、
   fingerprint、path scope は変更しない。
2. page 内 commit metadata は 1 回の `git cat-file --batch` で読む。
   output は header が宣言する object size に従って切り出す。commit message
   には任意の改行を含み得るため、空行区切りで parse しない。
3. unique な valid parent oid は 1 回の `git cat-file --batch-check` で確認し、
   missing または non-commit parent を `Partial` completeness として扱う。
   malformed output は partial history にせず `Unavailable` で fail closed する。
4. batch stdout には固定 byte cap を置く。stdin/stdout は pipe し、stdin close
   後に stdout を読む既存 runner の bounded sync path を使う。
5. cancellation checkpoint は `rev-list`、metadata batch、parent batch、node 構築
   の間に保持する。既存の `ProviderContext` 経由で git child cancellation/kill
   契約を変えない。
6. provider は plumbing argv を固定し、credential helper と prompt を無効化した
   read-only inquiry のままにする。writer/remote/sync 実装には触れない。

## Measurement design

- fixture は 8192 個の deterministic linear commit を `git fast-import` で作り、
  `git reset -q --hard HEAD` で working tree/index を materialize する。
- wall time は first page (`HEAD`) と middle page (`HEAD~4096`) を計測する。
- baseline は同じ fixture で scoped `git rev-list` だけを実行した wall time。
  provider page は `max(1s, baseline × 20)` 以下を要求する。`1s` は process
  scheduling noise floor、倍率 20 は batch 化後の余裕を持つ回帰 tripwire であり、
  product-wide performance baseline ではない。
- RSS は test parent process の peak working set delta。Windows では
  `Get-Process.PeakWorkingSet64`、Linux では `/proc/self/status`、その他 Unix
  では `ps` を使う。child git process の peak RSS はこの指標に含まれず、
  取得不能として evidence に記録する。
- memory tripwire 64 MiB は provider output cap と同程度の保守的な親プロセス
  envelope であり、性能 baseline ではない。

## Read-only oracle

fixture 側で index bytes hash、porcelain status、HEAD commit/ref、staged entries
を取得する。fixture の `git status` は最初の一度だけ index stat data を refresh
し得るため、検証では oracle を一度 warm-up した後の stable oracle を baseline
に使う。provider 呼び出し後に同じ oracle を再取得して完全一致を要求し、
`.git/index.lock` が残っていないことも確認する。

## Explicit non-goals

GUI、RT audio callback、real network remote、認証情報、Writer/sync、OS crash
durability、consumer precision acceptance は本 design の対象外。これらは
`synvelis#97` の別 lane のまま NotRun/未解消として扱う。
