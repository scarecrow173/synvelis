---
id: "SPEC-PNHCtDyMCfr812cBJXHOrP"
type: "spec"
status: "approved"
title: "CTL-02 readonly real fixture spec"
created: "2026-12-01"
updated: "2026-12-01"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/122"
  changes:
    added:
      - type: "file"
        path: "docs/discovery/ctl-02-readonly-real-fixture.md"
      - type: "file"
        path: "docs/specs/ctl-02-readonly-real-fixture.md"
      - type: "file"
        path: "docs/designs/ctl-02-readonly-real-fixture.md"
      - type: "file"
        path: "docs/plans/ctl-02-readonly-real-fixture.md"
      - type: "file"
        path: "docs/test-specs/ctl-02-readonly-real-fixture.md"
      - type: "file"
        path: "docs/tasks/ctl-02-readonly-real-fixture.md"
      - type: "file"
        path: "docs/impl/ir/ctl-02-readonly-real-fixture.md"
      - type: "file"
        path: "evidence/sv122/readonly-real-fixture-verification.md"
      - type: "file"
        path: "evidence/sv122/pc_c4_l1_typed_rejects_readonly.jsonl"
    modified:
      - type: "file"
        path: "crates/synvelis-app/tests/pc_c4_l1_typed_rejects.rs"
      - type: "file"
        path: "crates/synvelis-app/tests/common/tim03_l1.rs"
    deleted: []
    renamed: []
    moved: []
    generated: []
  implements: []
  implemented-by:
    - "docs/designs/ctl-02-readonly-real-fixture.md"
  depends-on:
    - "docs/specs/pc-c4-l1-typed-rejects.md"
  blocks: []
  supersedes: []
  superseded-by: []
  related:
    - "docs/discovery/ctl-02-readonly-real-fixture.md"
  refines: []
  refined-by: []
  derives-from:
    - "docs/discovery/ctl-02-readonly-real-fixture.md"
  derived-by: []
  verifies: []
  verified-by:
    - "docs/test-specs/ctl-02-readonly-real-fixture.md"
  references:
    - "evidence/sv122/readonly-real-fixture-verification.md"
    - "evidence/sv122/pc_c4_l1_typed_rejects_readonly.jsonl"
    - "evidence/sv28/sv28-ruviform-pin-f4d1334e-fixture-impact.md"
  defers: []
  deferred-by: []
---

# CTL-02 readonly real fixture spec

## 目的

pinned ruviform `f4d1334ef22af7b9781b27166c763512e8b1f44c` の VST3/CLAP `test_gain` が公開する `ReadOnlyMeter` id 1 を production static catalog に登録し、readonly parameter write が `param_readonly` で typed reject されることを real ABI evidence として検証する。

## Scope

- explicit static catalog を `Gain` id 0 と `ReadOnlyMeter` id 1 の 2 件へ更新する。
- project fixture に readonly target を追加し、production `PluginBindingSession::bind` で write reject を観測する。
- reject で plan staging がなく、session binding record が残らないことを確認する。
- writable `Gain` positive control、same raw param id を持つ独立 instance、wrong-target delivery count 0 を維持する。
- missing-param case を catalog に存在しない id 2 へ移し、id 2 が catalog にないことを assert する。
- capability generation / instance pin / graph generation の既存 oracle を維持する。
- VST3 と CLAP の両方で実行する。

## Out of Scope

dynamic post-attach parameter removal/re-enumeration、rf#1090 consumer implementation、output Reported fixture、offline parity、GUI、2Window、Realtime/Offline、AudioLens、cross-oracle、3OS/CI、production source、TIM-04 tests、`plugin_state.rs`、docs index、ruviform/audio-lens の変更。

## Acceptance Criteria（この slice）

1. static catalog が `Gain` id 0 `AUTOMATABLE` [0,2]/1.0 と `ReadOnlyMeter` id 1 `READONLY` [0,1]/1.0 を正確に持つ。
2. readonly target への bind/write が `BindingError::WriteRejected` の cause token `param_readonly` で reject され、plan staging と session binding record がない。
3. wrong-target delivery count、reject/cross-target ledger observation、PCM reject gain sample がすべて 0。
4. writable positive control が correct target A/B へ delivery され、PCM oracle が unity gain 後の half gain を観測する。
5. missing-param case が id 2 を使い、catalog id [0,1] に存在しないことを evidence へ記録する。
6. readonly static fixture の Pass を dynamic removal/re-enumeration の Pass に読み替えない。
