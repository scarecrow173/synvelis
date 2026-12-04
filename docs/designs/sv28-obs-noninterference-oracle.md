---
id: "DESIGN-SV28ObsNoninterference01"
type: "design"
status: "approved"
title: "SV28 OBS non-interference oracle 設計"
created: "2026-12-04"
updated: "2026-12-04"
owners: ["scarecrow173"]
relations:
  source: ["https://github.com/scarecrow173/synvelis/issues/28"]
  implements: ["docs/specs/sv28-obs-noninterference-oracle.md"]
---

# SV28 OBS non-interference oracle 設計

## 3 状態比較

同一の deterministic fixture を logging OFF、scoped ON、degraded file sink で独立した一時 directory に実行する。project/session/stream ID は固定 seed の `CounterIdGenerator` から作り、3 状態で同じ byte 列を比較可能にする。OFF は dispatch を作らない control、scoped ON は stderr JSONL + rolling file JSONL、degraded は rolling file sink の parent を通常ファイルにして構築失敗を explicit degraded にする。

observability active の witness は mode 名を含む `tracing::info!` event とする。scoped ON では file sink 内容に witness があること、health の stderr/file `events_written` が 1 以上であることを確認する。degraded では `degraded.len() == 1`、stderr sink は live、commit が `Applied` であることを確認する。

## Recording/Project Oracle

scripted stereo input を production `InputSession`/`InputAdapter` に接続し、`StreamWriter`、staging media/journal、finalize、`commit_session`、bundle save、HEAD reload まで通す。比較対象は raw PCM media bytes、journal bytes、published project snapshot bytes、commit outcome/counts、reload project/revision一致フラグである。fixture generator や logging 実装そのものを正解にしない。fault latch bits が 0 であることも確認する。

## RT 測定境界

`stats_alloc::Region` は scripted backend の 1 callback pump だけを囲む。warm-up は 8 callback 行い、時計進行と non-RT drain は測定 window の外に置く。これは実機 RT 保証ではなく、logging state の有無が deterministic callback path の allocation/drop を増やさないという headless contract である。

## Privacy Canary

secret 文字列は project/track/session 名に埋め込み、sentinel path component は temp directory 名に、sentinel PCM は入力 sample に使う。child process の stdout/stderr を親が capture し、scoped file sink 内容と合わせて 3 系統の文字列表現を検査する。raw PCM byte pattern そのものは log format が binary を出力しない限り direct string 化されないため、decimal/debug 表現と little-endian hex を canary とする。

## Machine-readable Output

assertion とは別に、各 case を 1 行 JSONL として stdout に出す。key は `lane`、`case`、`expected`、`observed`、`result` で固定し、各行を出力前に `serde_json` で parse して形式を確認する。ruviform 側 emitter/ingest 接続は本 slice に含めない。
