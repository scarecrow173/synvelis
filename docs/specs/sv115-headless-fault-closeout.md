---
id: "SPEC-SV115HFC7KQ2M9X4T8RBN"
type: "spec"
status: "approved"
title: "sv#115 headless fault closeout — Cancellation / Backend error oracle"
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
    - "docs/specs/rcd-01-virtual-l1-oracle.md"
    - "docs/specs/issue-115-rf628-consumer-oracle.md"
  blocks: []
  supersedes: []
  superseded-by: []
  related:
    - "docs/specs/issue-115-rf628-record-after-recovery.md"
  refines: []
  refined-by: []
  derives-from: []
  derived-by: []
  verifies: []
  verified-by: []
  references:
    - "https://github.com/scarecrow173/synvelis/issues/115"
  defers: []
  deferred-by: []
---

# sv#115 headless fault closeout — 仕様

## 目的

Issue `scarecrow173/synvelis#115` のうち、headless deterministic Rust test で閉じられる fault oracle の残件を検証する。対象は stream cancellation と backend/RT-style error であり、virtual endpoint provisioning、GUI、physical device、device-removal/eject は対象外である。

本仕様は partial slice の仕様である。sv#115 全体の close 判定、Windows virtual endpoint EXT-L3、macOS/Linux L1 の target-SHA CI evidence、GUI、physical device の受入は後続 slice に残す。

## 用語

- **stream cancellation**: `ruviform-audio-test` の `StreamFault::Cancellation` が注入する入力 stream の取消し。data callback を skip し、error callback に `DeviceError::Backend("cancelled")` を届け、stream を terminate する。
- **backend queue full**: backend 側の入力供給破綻として error callback に届く `DeviceError::Backend("queue_full")`。Synvelis 内部の SPSC work/filled queue full とは別系統である。
- **product-level user cancel**: ユーザーが録音操作を中止する product 操作。本 slice では stream cancellation と同一視しない。

## 要求

| ID | 要求 | 要求状態 |
| --- | --- | --- |
| HFC-1 | cancellation oracle は、cancel index の data callback が skip されること、`Backend("cancelled")` が error callback に届くこと、その後の pump が `StreamInvalidated` で失敗することを独立に観測する | Required |
| HFC-2 | cancellation oracle は、consumer が fail-stop し、verified prefix が cancel 直前までの frame/byte に exactly 一致し、commit/reload で faulted stream が `Source` へ昇格せず recoverable に分類されることを検証する | Required |
| HFC-3 | `DeviceError::Backend("queue_full")` を `StreamFault::Error` で注入し、commit/reload まで同じ consumer oracle を検証する | Required |
| HFC-4 | backend queue full と internal SPSC queue full を test名、fault bit、evidence で区別する | Required |
| HFC-5 | production error mapping を変更するのは、新規 oracle が既存 contract の defect を示す場合に限り、`crates/synvelis-recording/src/input.rs` の input error-mapping boundary で最小修正とする | Required |
| HFC-6 | input drop/rate change/device loss/internal queue full と Punch/Loop/Arm/Monitor の既存 headless coverage を case matrix/ledger へ test名付きで転記する | Required |
| HFC-7 | product-level user cancel、virtual endpoint EXT-L3、GUI、physical device、macOS/Linux L1 CI を本 slice の Pass に混ぜない | Required |

## 非要求

- typed invalidation を期待する virtual device-loss/eject/remove-recreate scenario の新設。
- ruviform pin 更新、Ruviform 側変更、external dependency 追加。
- docs index の更新。
- sv#115 を自動 close する記述。

## lane の正直性

Pass は deterministic-backend headless lane のみを意味する。実 OS audio device、実 WASAPI callback、GUI、physical hardware、rf#629 virtual endpoint acceptance を含意しない。実行していない分類は Pass とせず、NotRun/Unsupported/Deferred と理由を記録する。
