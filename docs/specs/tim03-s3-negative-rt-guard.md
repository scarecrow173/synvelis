---
id: "SPEC-s3n127a4t8m2r6g0d1"
type: "spec"
status: "approved"
title: "TIM-03 S3 negative rows and RT allocation guard"
created: "2026-12-07"
updated: "2026-12-07"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/127"
  changes:
    added: []
    modified: []
    deleted: []
    renamed: []
    moved: []
    generated: []
  implements: []
  implemented-by:
    - "docs/designs/tim03-s3-negative-rt-guard.md"
  depends-on:
    - "docs/specs/tim-03-arbitrary-interior-scheduling.md"
  blocks: []
  supersedes: []
  superseded-by: []
  related: []
  refines: []
  refined-by: []
  derives-from: []
  derived-by: []
  verifies: []
  verified-by:
    - "docs/test-specs/tim03-s3-negative-rt-guard.md"
  references: []
  defers: []
  deferred-by: []
---

# TIM-03 S3 negative rows and RT allocation guard — Spec

## 目的

TIM-03 arbitrary interior scheduling の S3 partial slice として、scheduled transport/plan install の rejection taxonomy と RT allocation guard を production harness 上で証拠化する。本書は Issue #127 全体の完了ではなく、negative rows と RT guard の意味境界を固定する。

## scope

対象は production composition → `PluginNode` → out-of-process L1 runner → real ABI fixture を使う scheduled control path である。S1/S2 が実装した positive semantics、commands-only rows、staged MIDI invariant、既存 TIM-03/PC-C4 lanes、RT NoAlloc/NoBlock を非回帰とするが、それらを再設計しない。

S3 では natural-loop-wrap positive row、tiny-edge positive split、ruviform pin 更新、crash/hang isolation、GUI-L2/EXT-L3、macOS/Linux runtime を扱わない。

## rejection taxonomy

次の 19 類を row inventory とする。typed rejection は success、skip、empty success、generic error へ落下してはならない。pre-staging rejection では zero staging、zero delivery、zero partial application を独立 oracle で確認する。

1. `NoControlSurface`
2. `NoFrameBase`
3. `NoObservedWindow`
4. `TempoMapCompile`
5. `PositionUnrepresentable`
6. `InvalidLoopRange`
7. `ScheduleOutOfWindow`
8. `ScheduleWindowUnavailable`
9. `ScheduleLate`
10. `InactiveGeneration`
11. `BoundaryRefusal`
12. `ControlQueueUnavailable`
13. `VaultExceeded`
14. `CapabilityStale`
15. `BindingRejected`
16. `EmptyBatch`
17. `UnsupportedExactTransport`
18. `DeferralExceeded`
19. `CorrelationExpired`

`ScheduleOutOfWindow` は half-open window `[0, window_frames)` を使い、`offset_frames >= window_frames` を clamp せず拒否する。少なくとも `W=100/B=100` row を含める。`ScheduleLate` は callback head への quantize/clamp ではなく、upstream の `ApplyInPast` 系 typed rejection と zero delivery を証拠とする。

## RT allocation guard

scheduled install/staging/apply 経路のうち RT callback に入る queue drain、scheduler apply、event dispatch、receipt projection を対象に、warm 後の RT callback 内 allocation/deallocation/reallocation 0 を thread-local `assert_no_alloc` oracle で検証する。control thread の staging で許容される allocation と、RT callback で禁止される allocation を混同しない。意図的 allocation を検出できる negative control を残し、検出できない oracle を Pass にしない。

## evidence

real ABI negative matrix JSONL は schema `tim03-arbitrary-interior-scheduling/v1` に従い、1 row 1 object とする。すべての row で `fake_evidence_promoted=false`、`partial_staging_observed=false`、`late_quantization_observed=false` を満たす。実行できない rejection は Pass にせず `Unsupported` または `NotRun` とし、根拠・試した入口・残リスクを残す。
