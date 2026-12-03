---
id: "DESIGN-036Sv808Apl8Km3Qw7Zx2N"
type: "design"
status: "approved"
lifecycle: "current"
title: "render_policy VCS Safe Apply 設計 — presence-aware singleton patch"
created: "2026-12-03"
updated: "2026-12-03"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/808"
    - "docs/specs/render-policy-vcs-apply.md"
    - "docs/designs/render-policy-vcs-diff.md"
  realizes:
    - "docs/specs/render-policy-vcs-apply.md"
---

# render_policy VCS Safe Apply 設計 — presence-aware singleton patch

## Context

`render_policy` は Project singleton の opaque field であり、独立
entity ではない。したがって apply も whole-entity transplant では
なく、Project singleton に対する field patch として設計する。
compare が確立した presence-aware canonical leaf を唯一の表現
契約とし、apply 側で別 encoding を発明しない。

## Decisions

### D1: canonical leaf の正本は diff 側に置く

`diff::render_policy` に canonical writer、encoder、decoderを置く。
compare は encoder を使い、apply は encoder を fingerprint/payload
構築に、decoder を write 時の境界検査に使う。decoder は JSONを
parse したうえで canonical round-trip を要求し、空白や key 順だけ
異なる非 canonical payload を黙って正規化しない。opaque な内部
key の意味はどちらにも入れない。

### D2: Project fingerprint は singleton view に leaf を含める

`apply::entity::entity_value(Project)` の singleton viewに
`render_policy` leaf を追加する。これにより absent/present や
exact value の差異が target fingerprint に現れ、stale target は
mutation 前の `FingerprintMismatch` で拒否される。absent entityの
`null` encoding とは別に、Project singleton の field absenceは
`"absent"` string として表現される。

### D3: VCS apply の Project payload は evidence 駆動の patch

VCS apply planner は新しい `payload_for_change` を使う。Project
以外の kind は従来どおり whole-entity transplantへ委譲し、Project
だけは typed field evidence に含まれる supported field だけを
patch に入れる。`render_policy` は after projection の値を再
encode した leaf で運ぶ。evidence が `name` と `render_policy`
を両方含む real change は 1 apply で両方を適用し、`ppqn` 等を
含む change は planner が先に拒否する。

legacy `payload_for` は merge/variant の round-trip contractを
守るため Project の従来挙動（`name` のみ）を維持する。これは
merge engine を本 slice の外に保つための境界であり、VCS applyは
この legacy path を使わない。

### D4: write は decode 済みの値だけを singleton に書く

`write_entity(Project)` は payload object の未知 key、非 string
`name`、非 string leaf、不正/non-canonical leafを `Error::Validation`
で拒否する。書き込みは controller の scratch clone 上で行われる
ため、decode や validation の失敗は live stateへ到達しない。
`"absent"` は `None`、`"present:{canonical}"` は decode した
`Some(Value)` として代入する。

### D5: fail-closed target 境界を explicit にする

selection 外の contextual `target_object` は live に存在することを
apply engine が直接確認する。選択対象 object 自身は従来どおり
planner の presence 規則に任せる。`Added` は live absent が正しく、
`Modified` は absent なら `TargetMissing` である。これにより
fingerprint 上はどちらも `null` になる contextual target の欠落を
黙って通さない。

### D6: `Some(Value::Null)` は storage boundary のまま

encoder/decoder は `"present:null"` を表現できる。しかし現行
persistence pipeline は bytes の re-parse で `Some(Value::Null)` を
`None` に collapse する。本 slice は `project.rs` serde contractを
変更しないため、real snapshot pipeline 経由の null-present
presence round-trip は capability の保証外とする。compare の
persistence boundary pinを弱めず、apply docs/evidenceにも同じ
境界を記録する。

### D7: merge engine と render semantics は触らない

merge engine、3-way semantic merge、render policy の意味解釈・
validation・render 実行は本設計の外。apply は opaque exact
transplantだけを行い、policy key 単位の独立 mergeabilityを示唆
しない。

## File map

- `crates/synvelis-project/src/diff/render_policy.rs` —
  canonical writer・encoder・decoder。
- `crates/synvelis-project/src/diff/adapters.rs` — compare は共有
  encoderを使う。
- `crates/synvelis-project/src/apply/entity.rs` — Project singleton
  fingerprint view、evidence-driven payload、write/decode。
- `crates/synvelis-project/src/apply/plan.rs` — singleton field gate
  と planner の payload 構築。
- `crates/synvelis-project/src/apply/mod.rs` — contextual target
  existence check。
- `crates/synvelis-project/tests/vcs06_render_policy_matrix.rs` —
  capability・presence branches・rejection・journal/undo/replay
  fixtures。

## Risks / rollback

- fingerprint の Project singleton view が変わるため、旧来の外部
  caller が保存した fingerprint は互換ではない。apply intentは
  短命な approval artifact であり永続 contract ではないため、本
  sliceでは能力追加として扱う。rollback は本 sliceの revertで
  完結する。
- `payload_for` legacy path は merge/variant 用に残る。VCS apply
  以外の caller を `payload_for_change` へ広げるのは別設計。
