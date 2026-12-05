---
id: "TSPEC-SV115HFC6R4TDN9B2XQW7"
type: "test-spec"
status: "approved"
title: "sv#115 headless fault closeout test-spec"
created: "2026-11-25"
updated: "2026-11-25"
owners: []
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/115"
  changes:
    added: []
    modified: []
    deleted: []
    renamed: []
    moved: []
    generated: []
  implements: []
  implemented-by: []
  depends-on:
    - "docs/specs/sv115-headless-fault-closeout.md"
  blocks: []
  supersedes: []
  superseded-by: []
  related:
    - "docs/test-specs/rcd-01-virtual-l1-oracle.md"
    - "docs/test-specs/issue-115-rf628-consumer-oracle.md"
  refines: []
  refined-by: []
  derives-from:
    - "docs/specs/sv115-headless-fault-closeout.md"
  derived-by: []
  verifies:
    - "docs/specs/sv115-headless-fault-closeout.md"
  verified-by: []
  references: []
  defers: []
  deferred-by: []
---

# sv#115 headless fault closeout — test-spec

## 対象 lane

deterministic-backend headless lane。pinned ruviform は最終検証時点の `Cargo.lock` に従い、本 slice の merge base では `543dced72218c93df510896a618024fe4eb80748` とする。Pass を real OS audio、GUI、physical、virtual endpoint EXT-L3 に転用しない。

## rule/test mapping

| Rule | Test | Expected/Observed |
| --- | --- | --- |
| HFC-1/HFC-2 | `rf628_backend_cancellation_failstop_verified_prefix` | cancel index で `frames=0`、capture timestamp/frame position なし、`errors_fired>=1`、`invalidated=true`。error probe が `Backend("cancelled")` を観測し、継続 pump が `StreamInvalidated` で失敗する。consumer bits は `FAULT_INPUT_DISCONTINUITY` を含み、`FAULT_CONTRACT`/`FAULT_QUEUE_FULL` を含まない。verified prefix は `cancel_at * BLOCK`、commit は `NothingCommitted` + recoverable |
| HFC-3/HFC-4 | `rf628_backend_queue_full_error_failstop_verified_prefix` | backend error index の data は backend 上では供給されるが、error probe が `Backend("queue_full")` を観測し、consumer fail-stop により verified prefix は `fault_at * BLOCK` に固定される。consumer bits は `FAULT_INPUT_DISCONTINUITY` を含み、`FAULT_CONTRACT`/`FAULT_QUEUE_FULL` を含まない。commit は `NothingCommitted` + recoverable |
| HFC-5 | `device_error_callbacks_map_to_faults`（`input_adapter.rs`） | `Backend("cancelled")` と `Backend("queue_full")` が `FAULT_INPUT_DISCONTINUITY` に写像される。未知 error は fail-closed のまま |
| HFC-6 | 既存 `device_recording.rs` / `input_adapter.rs` / `monitor_gate.rs` / `monitor_punch_session.rs` | matrix/ledger へ test名付きで転記する。再実装しない |

## 実行レベル

- Runtime Verification: `mise run fmt-check`、`mise run check synvelis-recording`、`mise run lint synvelis-recording`、`mise run test synvelis-recording`、`mise run test-rt`、changed-file prek。
- Formal Verification: 本 slice では実行しない。形式検証対象のモデルや証明器を変更していないため NotRun とする。
- GUI/EXT-L3/physical: 本 slice 対象外。NotRun/NotRequired の区別は matrix に従う。

## negative oracle

internal SPSC queue full の test名には `fake_rt_queue_full` / `fake_filled_queue_full` / internal queue の語を残し、backend queue full oracle には `backend_queue_full` の語を使う。`FAULT_QUEUE_FULL` が backend queue full で立たないことを assert し、混同を検出する。
