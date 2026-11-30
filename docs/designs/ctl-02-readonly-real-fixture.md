---
id: "DESIGN-H5jdoRH8VMKfwoNfZTnmJI"
type: "design"
status: "approved"
title: "CTL-02 readonly real fixture design"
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
  implements:
    - "docs/specs/ctl-02-readonly-real-fixture.md"
  implemented-by:
    - "docs/plans/ctl-02-readonly-real-fixture.md"
  depends-on:
    - "docs/designs/pc-c4-l1-typed-rejects.md"
    - "docs/discovery/ctl-02-readonly-real-fixture.md"
  blocks: []
  supersedes: []
  superseded-by: []
  related: []
  refines: []
  refined-by: []
  derives-from:
    - "docs/discovery/ctl-02-readonly-real-fixture.md"
  derived-by: []
  verifies: []
  verified-by: []
  references:
    - "evidence/sv122/readonly-real-fixture-verification.md"
    - "evidence/sv122/pc_c4_l1_typed_rejects_readonly.jsonl"
    - "evidence/sv28/sv28-ruviform-pin-f4d1334e-fixture-impact.md"
  defers: []
  deferred-by: []
---

# CTL-02 readonly real fixture design

## 境界

この slice が変更するのは test harness と docs/evidence だけである。production composition、L1 runner、plugin ABI adapter、binding/dispatch implementation は変更しない。static catalog は host enumeration の偽造ではなく、pinned `test_gain` fixture surface を production composition explicit catalog として表現するテスト入力である。

## Catalog と target

`tests/common/tim03_l1.rs` の `readonly_meter_param()` / `test_gain_params()` が `Gain` id 0 と `ReadOnlyMeter` id 1 の single source である。typed reject test の L1 composition registration と manual bind の両方がこの catalog を使う。

project fixture には `target_readonly` を追加する。target capability は `ReadOnlyMeter` の id/range/default/flags と一致させる。missing target には id 1 を使わず、catalog 外 id 2 の capability を与える。test は catalog 全件を検査し、id 2 が存在しないことを assert する。

## Reject oracle

readonly case は production `PluginBindingSession::bind` / `ParamDispatch` に対して実行し、`BindingError::WriteRejected` の upstream token `param_readonly`、no plan staging、no session binding record、positive control、wrong-target delivery count 0 をセットで確認する。fake fixture `pc_c4_binding` は語彙の parity reference にすぎず、Pass は real VST3/CLAP fixture 上の結果だけから判断する。

## Unsupported boundary

dynamic post-attach parameter removal/re-enumeration は Unsupported のまま残す。static catalog absence による `ParamRemoved` vocabulary は real catalog を前提に検証するが、dynamic removal の evidence として扱わない。
