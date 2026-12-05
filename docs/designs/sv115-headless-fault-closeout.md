---
id: "DESIGN-SV115HFC3N8QW7Z2X6LPA"
type: "design"
status: "approved"
title: "sv#115 headless fault closeout design"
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
  implements:
    - "docs/specs/sv115-headless-fault-closeout.md"
  implemented-by: []
  depends-on:
    - "docs/designs/rcd-01-virtual-l1-oracle.md"
    - "docs/designs/issue-115-rf628-consumer-oracle.md"
  blocks: []
  supersedes: []
  superseded-by: []
  related:
    - "docs/designs/issue-115-rf628-record-after-recovery.md"
  refines: []
  refined-by: []
  derives-from:
    - "docs/specs/sv115-headless-fault-closeout.md"
  derived-by: []
  verifies: []
  verified-by: []
  references: []
  defers: []
  deferred-by: []
---

# sv#115 headless fault closeout — 設計

## 設計方針

既存の rf628 consumer oracle 経路を拡張する。scripted device → production `InputSession`/`InputAdapter` → `StreamWriter` → staging media/journal → finalize → commit → save → reload の経路は変えず、独立 `pcm_reference_block` oracle と `pcm_assert_eq` による prefix 照合を再利用する。

ruviform の scripted backend は error 値そのものを `PumpReport` に保持しない。そのため test-only の `ErrorProbeDevice` wrapper を挟み、production が登録した error callback を観測して `Backend("cancelled")` / `Backend("queue_full")` / `StreamInvalidated` / その他を atomic bit として記録する。wrapper は観測だけを行い、stream 制御や PCM 生成には介入しない。

## fault の駆動順

`StreamFault::Error` は同じ callback index の data callback を先に実行し、その後 error callback を実行する。consumer は error を観測すると fail-stop するため、同 index の data block は verified prefix に昇格しない。したがって backend queue full の expected prefix は `fault_at * BLOCK` frame である。

`StreamFault::Cancellation` は cancel index の data callbackを skip し、`Backend("cancelled")` を error callbackへ届けて stream を terminate する。同 index 以降の frame position・delivered frame count は進まず、継続 pump は `StreamInvalidated` を返す。expected prefix は `cancel_at * BLOCK` frame である。

## production error mapping の最小修正

変更前は `DeviceError::Backend(_)` が未知 error として一律 `FAULT_CONTRACT` に落ちた。これは backend が報告した入力供給の中断を、Synvelis 内部契約違反と混同する defect だった。修正は input error-mapping boundary に限定し、次の分類を採る。

| error/fault | bit | 理由 |
| --- | --- | --- |
| `Backend("cancelled")` | `FAULT_INPUT_DISCONTINUITY` | backend 側で入力 stream の継続供給が失われるため |
| `Backend("queue_full")` | `FAULT_INPUT_DISCONTINUITY` | backend 側で入力供給の連続性が失われるため |
| internal work/filled SPSC overflow | `FAULT_QUEUE_FULL` | Synvelis 内部 queue の容量破綻であり backend error と別系統 |
| `Xrun`/`StreamInvalidated`/`DeviceNotFound` | `FAULT_INPUT_DISCONTINUITY` | 既存分類を維持 |
| `ClockDiscontinuity` | `FAULT_EPOCH_DISCONTINUITY` | 既存分類を維持 |
| 未知の `Backend(_)` 等 | `FAULT_CONTRACT` | fail-closed を維持し、語彙を広げない |

## 既存 coverage の reconciliation

case matrix/ledger は再実装せず、既存 test を参照する。input drop/rate change/device loss/internal queue full は `device_recording.rs` と `input_adapter.rs` の fake/fault tests、Punch/Loop/Arm/Monitor は `device_recording.rs`、`monitor_gate.rs`、`monitor_punch_session.rs` の headless tests を転記する。いずれも deterministic headless lane の証拠であり、virtual endpoint EXT-L3、GUI、physical device の verdict へ転用しない。

## 残件

product-level user cancel は stream cancellation と語義が異なる可能性があるため、本 slice では NotRun/needs issue clarification とする。open 済み stream に対する product recovery/new-session reopen は既存 production contract だけでは本 slice の oracle と区別できないため、Pass を主張しない。
