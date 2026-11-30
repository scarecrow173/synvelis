---
id: "IMPL-JGLZXgjs3vfraaypdb5hXj"
type: "impl"
status: "completed"
title: "CTL-02 readonly real fixture implementation record"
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
    - "docs/plans/ctl-02-readonly-real-fixture.md"
  implemented-by: []
  depends-on:
    - "docs/designs/ctl-02-readonly-real-fixture.md"
  blocks: []
  supersedes: []
  superseded-by: []
  related:
    - "docs/test-specs/ctl-02-readonly-real-fixture.md"
  refines: []
  refined-by: []
  derives-from: []
  derived-by: []
  verifies: []
  verified-by: []
  references:
    - "evidence/sv122/readonly-real-fixture-verification.md"
    - "evidence/sv122/pc_c4_l1_typed_rejects_readonly.jsonl"
    - "evidence/sv28/sv28-ruviform-pin-f4d1334e-fixture-impact.md"
  defers: []
  deferred-by: []
metadata:
  experiments:
    adopted: []
    rejected: []
---

# CTL-02 readonly real fixture implementation record

## Summary

PC-C4 L1 typed reject matrix の readonly case を、pinned ruviform `f4d1334ef22af7b9781b27166c763512e8b1f44c` の real `test_gain` fixture surface で検証する実装へ変更した。VST3/CLAP とも readonly write は `param_readonly` で bind 時に reject され、wrong-target delivery count 0 と writable positive control を維持した。

## Context

従来の matrix は fixture に read-only parameter がなかったため readonly reject を Unsupported とし、missing-param case に id 1 を使っていた。pinned fixture は `Gain` id 0 `AUTOMATABLE` [0,2]/1.0 と `ReadOnlyMeter` id 1 `READONLY` [0,1]/1.0 を公開する。production composition seam は host enumeration を公開しないため、test harness は explicit static catalog としてこの 2-parameter surface を正直に渡す。

## Implementation

- `crates/synvelis-app/tests/common/tim03_l1.rs` に `readonly_meter_param()` / `test_gain_params()` を追加し、pinned `test_gain` の 2-parameter surface を single source 化した。
- `crates/synvelis-app/tests/pc_c4_l1_typed_rejects.rs` の production composition registration と manual bind を `test_gain_params()` へ統一した。
- readonly `ProcessorParam` target を project fixture に追加し、missing target を catalog 外 id 2 へ変更した。
- readonly case を Unsupported placeholder から real executable case へ変更し、cause token `param_readonly`、no plan staging、no session binding record、wrong-target delivery 0 を assert した。
- catalog shape assert を追加し、dynamic post-attach removal を Unsupported boundary として明記した。
- clippy `-D warnings` に従い、catalog assertion と JSON summary emission を小さな helper へ分けた。動作契約は変えていない。

## Related Experiments

なし。この slice は exploratory experiment log を持たず、実装記録と canonical verification evidence を正本とする。

## Validation

canonical `mise run test-pc-c4-l1`（Windows, exit 0）で real ABI binding、typed rejects、RT contract の各 ignored suite が pass した。typed rejects は VST3/CLAP とも 16/16 Pass、Unsupported 0 で、readonly case は `param_readonly`、missing-param case は id 2 / catalog ids [0,1]、positive isolation oracle は wrong-target delivery count 0 を記録した。

その他の canonical lane と `fmt-check` の Windows `os error 206` InfrastructureFailure、package-scoped rustfmt の補助証拠は `evidence/sv122/readonly-real-fixture-verification.md` に記録した。machine-readable evidence は `evidence/sv122/pc_c4_l1_typed_rejects_readonly.jsonl` である。

## Risks

readonly reject は bind 時に reject され plan staging 前に失敗する。このため write path への誤配送ではなく、binding authority が readonly capability を正しく拒否した evidence として扱う。`ParamRemoved` は static catalog absence の vocabulary evidence であり、dynamic post-attach removal の Pass ではない。positive control は reject case が delivery 全般の失敗を誤検知したものでないことを示す。

## Follow-ups

dynamic removal/re-enumeration、rf#1090 consumer implementation、output Reported fixture、offline parity、GUI/2Window/Realtime/Offline/AudioLens/cross-oracle、3OS/CI、docs index 整備（Coordinator）。
