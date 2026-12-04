---
id: "PLAN-SV28ObsNoninterference01"
type: "plan"
status: "approved"
title: "SV28 OBS non-interference oracle plan"
created: "2026-12-04"
updated: "2026-12-04"
owners: ["scarecrow173"]
relations:
  source: ["https://github.com/scarecrow173/synvelis/issues/28"]
---

# SV28 OBS non-interference oracle plan

1. 現行 main の logging、rf628 deterministic backend、recording/project public API、RT alloc 測定 seam を診断する。
2. `crates/synvelis-app/tests/obs_noninterference.rs` を新規作成し、3 状態 record/commit/save/reload 比較、RT 非増加、sentinel privacy、JSONL summary を実装する。
3. canonical mise lane を実行し、fmt/check/lint/test/prek の結果を `evidence/sv28/obs-noninterference-oracle/` に記録する。
4. 既存 logging/rf628 oracle の非回帰と workspace RT contract lane を確認する。
5. 最新 main を取り込んで最終確認し、`Refs #28` の partial slice PR を作成する。

依存追加、production src 変更、ruviform pin update、GUI/physical device/real plugin は行わない。docs index は Coordinator が統合時に整備する。
