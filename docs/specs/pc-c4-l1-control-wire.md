---
id: "SPEC-pcC4L1ControlWire01"
type: "spec"
status: "approved"
title: "PC-C4 L1 syn.control wire real ABI verification"
created: "2026-12-01"
updated: "2026-12-01"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/101"
  references:
    - "evidence/sv101/pc-c4-l1-control-wire.jsonl"
---

# PC-C4 L1 `syn.control.*` wire real ABI verification

## 目的

real VST3/CLAP `test_gain` を production out-of-process L1 route からロードし、writable Gain への write を AppService wire op `syn.control.fast_control` の JSON 入力から実行する。control ledger・PCM oracle・generation evidence と照合し、`status`/`observe` の実値 typed evidence を確認する。

## Scope

- normalized fast write `0.25`（plain gain `0.5`）を media frame 900 へ wire write。
- `status`: generation、active_generation、frame_base、surface、tick、drain、observe。
- `observe`: engine-derived span を使う success、malformed params、unknown processor、generation mismatch、replacement 後 stale generation。
- malformed target/value/means/position/project_revision、unsupported means、unbound target。
- wrong-target observation count 0。

## Out of Scope

readonly、dynamic re-enumeration/removal、offline parity、GUI、cross-consumer/AudioLens/3OS、ruviform pin bump、upstream 変更。`test_gain` が output report を emit しないため `Reported`/`fed>0` は Unsupported。

## Acceptance evidence

`mise run test-pc-c4-l1` が passし、`evidence/sv101/pc-c4-l1-control-wire.jsonl` に artifact provenance、wire outcome、status/observe/negative evidence、ledger projection、PCM oracle を記録する。
