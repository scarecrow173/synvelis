---
id: "SPEC-tP8okJEyy6PbslN4"
type: "spec"
status: "approved"
title: "TIM-03 fault isolation consumer oracle"
created: "2026-11-29"
updated: "2026-11-29"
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
    - "docs/designs/tim-03-fault-isolation.md"
  depends-on:
    - "docs/specs/tim-03-l1-out-of-process-hosting.md"
    - "docs/specs/tim-03-transport-application.md"
  blocks: []
  supersedes: []
  superseded-by: []
  related:
    - "docs/specs/tim-03-real-abi-process-oracle.md"
  refines: []
  refined-by: []
  derives-from: []
  derived-by: []
  verifies: []
  verified-by: []
  references: []
  defers: []
  deferred-by: []
---

# TIM-03 fault isolation consumer oracle

## What Should Be Built

Synvelis production composition/routing/control surface から、ruviform pin
`511e1a7944c35797942ba065c092b9263067c48a` の実 VST3/CLAP `test_fault` を
L1 dedicated out-of-process instance として実行し、fault child の crash/hang が
parent process、engine pump/control liveness、独立 gain 系統の defined PCM を壊さないことを
検証する。対象は baseline `none`、代表 crash の `abort`、代表 liveness fault の `hang` とする。

fault 武装には production project/automation/control path を使う。direct endpoint injection、
runner bypass、caller-supplied `TransportInfo`、child argv/env による武装、test-only seeding は
いずれも禁止である。`test_fault` の `Fault` parameter は id 0、plain range `[0.0, 9.0]`、default
0.0、automatable + stepped を正本とし、mode には unit band の代表値 `none=0.0`、`abort=1.5`、
`hang=3.5` を使う。normalized 値は `plain / 9.0` で計算し、plain と normalized を混同しない。

## Why

Issue #127 の real ABI 受入は、fake plugin や headless substitute の成功を production ABI Pass に
昇格しないことを要求する。L1 dedicated isolation の意味は、child process が死亡・hang しても
parent と独立系統が defined behavior を保つことにある。したがって、単に master output が無音で
あることや test が終了することではなく、次を独立に証明しなければならない。

1. fault 武装が production automation/control surface を通ったこと。
2. typed failure/timeout observation が upstream host contract で取得できたこと。
3. parent process が生存し、engine pump/control call が bounded に返ったこと。
4. independent gain branch が独立 expectation `input * 0.75` に一致したこと。
5. teardown/destroy が bounded であり、baseline `none` が false positive でないこと。

## Acceptance Criteria (this slice)

- VST3/CLAP それぞれについて、dedicated `abort` row が parent survival、independent gain PCM、
  typed `HostNotification::InstanceFailed` を示す。
- VST3/CLAP それぞれについて、dedicated `hang` row が production report-drain command path による
  bounded timeout、typed `FailureCause::Timeout`、parent/control-liveness、independent gain PCM を示す。
- VST3/CLAP それぞれの baseline `none` row が failure notification を出さず、fault arming evidence と
  gain PCM evidence を持ち、false positive でないことを示す。
- fault chain と gain chain は直列にしない。fault chain は入力 material を持たず、gain chain だけが
  constant stereo clip を処理する parallel strips とする。master mix しか観測しない場合でも、
  fault chain の contribution が silence であることを topology から説明できること。
- runner/fixture/staged artifact path・SHA-256、ruviform resolved revision、OS/arch、isolation mode、
  command timeout、RT proxy wall-clock、teardown boundedness、negative evidence を JSONL に記録する。
- artifact missing、runner/fixture hash mismatch、zero test、全 skip、filter mismatch は Pass にしない。

## Non-goals

TIM-04 state quality、state save/restore、permission/corruption matrix、`error`/`rt_alloc`/`bad_time`/
`invalid`/`permission-denied` の full nonfatal matrix、upstream fault contract の再検証、production
interior scheduling、precision certification/CapabilityMatrix、GUI/EXT-L3、macOS/Linux runtime、
AudioLens、restart/recovery UX、bundled isolation の dedicated-equivalent な扱いは対象外である。
bundled fan-out は shared-child pooling の capability boundary であり、dedicated isolation pass に
昇格しない。本 slice では bundled row を実走せず NotRun として記録する。
