---
id: "TASK-SV28ObsNoninterference01"
type: "task"
status: "approved"
title: "SV28 OBS non-interference oracle tasks"
created: "2026-12-04"
updated: "2026-12-04"
owners: ["scarecrow173"]
relations:
  source: ["https://github.com/scarecrow173/synvelis/issues/28"]
---

# SV28 OBS non-interference oracle tasks

- [x] logging scoped dispatch/build_logging/degraded semantics、rf628 deterministic backend、recording/project public API、RT alloc seam を診断する。
- [x] `crates/synvelis-app/tests/obs_noninterference.rs` を追加する。
- [x] logging OFF/scoped ON/degraded file sink で record→commit→save→reload の PCM/project/journal/reload 一致を検証する。
- [x] RT measurement window の allocation/drop 非増加を検証する。
- [x] sentinel PCM/secret/path が sink に出ないことを検証する。
- [x] machine-readable stdout JSONL を出す。
- [ ] canonical mise verification と非回帰 lane を evidence に記録する。
- [ ] PR を作成し、docs index は Coordinator が統合時に整備する旨を残す。

Issue #28 は継続 tracking Issue であり、この task list の完了は Issue close を意味しない。
