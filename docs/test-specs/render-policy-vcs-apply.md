---
id: "TSPEC-036Sv808Apl9Qz4Wx8Lm2N"
type: "test-spec"
status: "approved"
title: "render_policy VCS Safe Apply fixture matrix"
created: "2026-12-03"
updated: "2026-12-03"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/808"
  derives-from:
    - "docs/specs/render-policy-vcs-apply.md"
    - "docs/designs/render-policy-vcs-apply.md"
  verifies:
    - "docs/specs/render-policy-vcs-apply.md"
    - "docs/designs/render-policy-vcs-apply.md"
---

# render_policy VCS Safe Apply fixture matrix

## Purpose

`render_policy` の real emitted typed change が Safe Apply で opaque exact transplant されること、および fail-closed 境界が部分適用を起こさないことを headless fixture で保証する。実装を退行させる変更（leaf encoding の分岐、presence の喪失、内部 path 受理、stale target の黙認）は本 spec の失敗として検出する。

## Feature

`apply_selected` は Project singleton `Modified` change の exact `render_policy` leaf を、compare と同じ presence-aware canonical encoding に基づいて適用する。適用は single writer を通り、1 apply = 1 undo step、journal retry = `Replayed` でなければならない。

## Rules

- absent → present、present → absent、present → different present は real emitted typed change から `Applied` になり、live `render_policy` が after projection と一致する。
- Project singleton fingerprint は render-policy state を区別する。
- Applied receipt の retry は `Replayed` で、追加 undo step や二重 transplant を起こさない。
- undo は before presence state、redo は after presence state を復元する。
- `name` と `render_policy` を両方含む real emitted change は 1 apply で両方を適用する。
- stale target fingerprint は `FingerprintMismatch`、missing contextual target は `TargetMissing` で、live/revision は不変。
- nested shape（例 `render_policy.render.tail`）と non-whitelisted project field を含む change は `UnsupportedField` で拒否し、`render_policy` を含めて部分適用しない。
- `Some(Value::Null)` の persistence collapse は storage boundary として扱い、real snapshot pipeline での null-present presence round-trip を保証しない。
- 実 GUI / engine / render / provider lane は対象外。

## Examples

- Given alpha を持つ project、When beta への real emitted change を apply、Then live は beta、receipt は `Applied`、retry は `Replayed`。
- Given render_policy absent の project、When alpha への change を apply、Then live は `Some(alpha)`。逆方向では live は `None`。
- Given intent 捕捉後に live policy が gamma へ drift、When apply、Then `FingerprintMismatch` で live gamma のまま。
- Given selected render_policy change と存在しない Track target、When apply、Then `TargetMissing` で policy は不変。
- Given evidence field が `render_policy.render.tail`、When apply、Then `UnsupportedField` で policy は不変。
- Given render_policy と ppqn の両方が変化、When apply、Then `UnsupportedField` で policy も ppqn も不変。

## Guarantees

- real emitted change を synthetic fixture へ置き換えない。
- compare coverage（`VCS-DIFF-12`）を弱めない。
- opaque leaf が内部 key へ分解されない。
- fail-closed rejection が部分適用にならない。
- persistence collapse を隠して apply Pass に偽装しない。

## Non-goals

- merge engine / 3-way semantic merge。
- render policy validation・render 実行。
- storage/schema contract 変更。
- 実 GUI / OS / provider / plugin host / RT lane。

## Risk

保証を落とすと typed diff に存在する authored render-policy 差分が apply で silent drop・partial write・presence 潰れを起こし、VCS 履歴と undo/replay の整合性が壊れる。
