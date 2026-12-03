---
id: "SPEC-036Sv808Apl7Qw2Zx9LmNp"
type: "spec"
status: "approved"
lifecycle: "current"
title: "render_policy VCS Safe Apply capability (synvelis#808)"
created: "2026-12-03"
updated: "2026-12-03"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/808"
    - "docs/specs/render-policy-vcs-diff.md"
---

# render_policy VCS Safe Apply capability (synvelis#808)

## Context

sv#805（merge `834285d5`）で `Project::render_policy` は VCS-02
semantic diff の Project singleton compare surface に入り、real
emitted typed change として観測できるようになった。しかし apply
surface は Project singleton の `name` 以外を `UnsupportedField`
で拒否していたため、emit された change を Safe Apply へ適用
できなかった。本 spec は typed diff selection に基づく Project
singleton `render_policy` transplant capability を、fail-closed
境界を保ったまま定義する。

`render_policy` は opaque JSON であり、本 spec はその意味解釈、
validation、render 実行、key 単位の mergeability を対象にしない。

## Requirements

- typed diff の Project singleton `Modified` change に含まれる
  `render_policy` field evidence を apply plan が受理する。新しい
  `ObjectKind`/`ComparisonDomain`/entity lifecycle は作らない。
- Project singleton の target fingerprint extraction に
  `render_policy` を含める。encoding は compare と同じ
  presence-aware canonical leaf（`None` → `"absent"`、
  `Some(v)` → `"present:{canonical-json}"`）を使い、apply 独自の
  表現を作らない。
- payload は field evidence に基づく Project singleton patch とし、
  `render_policy` は同じ leaf encoding で運ぶ。write 側は leafを
  decodeし、非 canonical・不正 shape・未知 field を拒否する。
- `name` と exact `render_policy` leaf だけを Project singleton
  apply の対象とする。`ppqn`・`tempo_map`・`render_policy` の
  内部 path（例 `render_policy.render.tail`）などは
  `ApplyError::UnsupportedField` で拒否し、部分適用しない。
- absent → present、present → absent、present → different present
  の代表分岐を real emitted typed change から適用できる。適用は
  `ProjectController` の single writer を通り、1 apply = 1 undo
  step とする。
- stale target fingerprint は `FingerprintMismatch`、selection 外の
  contextual target が live に存在しない場合は `TargetMissing`、
  unsupported shape / non-whitelisted field は defined rejection
  とし、いずれも live project・revision・undo history を変更しない。
- journal / undo / replay の既存契約を維持する。Applied receipt が
  ある retry は `Replayed` であり、二重適用や追加 undo step を
  作らない。
- `Some(Value::Null)` の persistence collapse は変更しない。現行
  storage contract では canonical bytes の re-parse で
  `Some(Value::Null)` が `None` に collapse するため、null-present
  の永続的な presence 区別は apply capability の保証外境界とする。

## Acceptance Criteria

- real emitted typed change に対して `render_policy` apply が Pass
  し、VCS-APPLY-11 が capability implemented の実測 verdict に
  更新される。
- absent → present、present → absent、present → different present
  が deterministic test で検証される。
- stale target fingerprint / missing contextual target / nested
  unsupported shape / non-whitelisted project field が部分適用なく
  fail-closed rejection になる test がある。
- journal / undo / replay の既存 test が非回帰である。
- `Some(Value::Null)` persistence collapse が storage boundary
  として docs/test/evidence に記録される。
- `mise run check synvelis-project`、`mise run lint synvelis-project`、
  `mise run test synvelis-project`、`mise run test-rt` が Windows で
  pass する。

## Non-goals

- merge engine / 3-way semantic merge。
- render policy の意味解釈、validation、render 実行。
- `project.rs` serde storage contract の再設計。
- VCS Writer / Push / Sync、GUI/UX、実 OS/GUI gate。
