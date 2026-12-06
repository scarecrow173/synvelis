---
id: "SPEC-Tim04RestoreExternalDependencyEvidence01"
type: "spec"
status: "approved"
title: "TIM-04 restore external dependency evidence and admission"
created: "2026-12-06"
updated: "2026-12-06"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/128"
---

# TIM-04 restore external dependency evidence and admission

## What Should Be Built

Issue #128 の restoration-contract follow-up として、plugin-state capture が外部 preset、impulse response、sample などの mutable asset に依存するかどうかを typed evidence として保存し、restore admission と Recipe/Eligibility handoff が同じ authoritative model を使うようにする。

少なくとも次を区別できる。

- `SelfContained`: host/plugin が state bytes だけで復元できると positive に主張する。
- `Referenced { assets }`: host/plugin が外部依存 inventory を positive に主張し、asset ごとに pin 状態を持つ。
- `Unknown`: host/plugin が信頼できる dependency evidence を提供しない。
- asset pin: `Pinned { digest }`、`Unpinned`、`Live`、`Unresolvable`、`Unknown`。

`Pinned` は evidence supplier が asset bytes を content digest に照合済みであることを意味する。locator は opaque identity であり、content identity や pin の証拠ではない。空リスト、API 不在、未取得を `SelfContained` または `Pinned` へ変換しない。

## Restore admission requirement

`Strict` restore は、capture 済み record の dependency evidence が `SelfContained` または非空かつ全件 `Pinned` の inventory でない場合、最初の `PluginStatePort::restore` 呼び出し前に whole-manifest admission を reject する。対象は `Unknown`、空 inventory、`Unpinned`、`Live`、`Unresolvable`、pin `Unknown` を含む。rejection reason は `PluginStateRestoreAdmissionFailure::ExternalDependency` と typed non-exact reason で区別できる。複数 processor の一部だけが non-exact でも、他 processor を含む部分的な plugin mutation を起こさない。

`Strict` restore が plugin mutation へ進むのは、dependency evidence が exact-eligibleであり、既存の capture quality、coverage、duplicate/count、stable identity、blob integrity admission もすべて通る場合だけである。

`Standard` restore は既存の conditional per-record semantics を維持する。bytes が plugin へ適用された場合でも `Restored` は byte application の事実だけを表し、exact/BitExact/self-contained の主張へ格上げしない。restore receipt record は capture/manifest に保存された dependency evidence を typed に引き継ぐ。

## Recipe/Eligibility requirement

Recipe/Eligibility は同じ evidence model の consumer であり、独立した dependency truth を捏造しない。`plugin_state` と `recipe_eligibility` に意味の重複した平行 enum を新設しない。external asset kind/reference/pin 語彙の owner は `plugin_state` とし、`recipe_eligibility` は compatibility re-export と assessment に限定する。

exact eligibility は少なくとも、exact-eligible capture quality、同一 manifest の verified reload、exact-eligible dependency evidence、pinned external asset inventory、構造的に consistent な receipt input を同時に要求する。unknown/unpinned/live/unresolvable asset や missing evidence を exact evidence にしない。

## Persistence compatibility requirement

manifest は plugin-state schema v1 を維持する。`PluginStateRecord.external_dependencies` は additive optional field であり、field がない schema v1 bytes は新 reader で `Unknown` として読む。`Unknown` は新 writer でも省略するため、evidence を持たない v1 bytes の表現は変えない。

evidence を持つ新しい v1 bytes は、旧 reader の `deny_unknown_fields` では fail-closed に reject される。これは silent misread ではなく compatibility boundary である。schema v1 bytes の後方読み取り互換を採用し、ordering key migration や project schema migration には拡大しない。

## Player/render boundary

player adapter は host/plugin から dependency evidence を取得できない限り `Unknown` を返す。Ruviform host/plugin API が evidence を返さない現状では、空 inventory や state hook 成功を `SelfContained` とみなさない。

render projection は dependency evidence が exact-eligibleでない capture を exact recipe evidence へ昇格させない。capture bytes と quality の事実は typed に保持してよいが、recipe resolution では unknown として fail-closed に扱う。

## Out of scope / non-claims

- undo/history runtime re-apply、project-switch re-attach、restore execution orchestration、parameter re-enumeration、quiescence/atomicity receipt。
- manifest ordering key migration、timestamp/digest による順序推測。
- 実 plugin dependency discovery、Ruviform host/plugin API 拡張、real ABI evidence。
- app composition、GUI/UX/wire API、commercial plugin、physical equipment、3OS acceptance、AudioLens cross-gate。
- Issue #128 全体の close、Windows virtual-first 製品受入、BitExact/音響同一性の宣言。

## Acceptance mapping

本 spec は Issue #128 のうち restoration-contract の dependency evidence、Strict fail-closed admission、Standard conditional continuation receipt、Recipe/Eligibility の語彙一元化、player の honest unknown、schema v1 読み取り意味を対象とする。実 plugin discovery と undo/history continuity implementation は残件である。
