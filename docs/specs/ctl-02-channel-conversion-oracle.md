---
id: "SPEC-wHCABXYXCNBiuGOx6qn7aR"
type: "spec"
status: "approved"
title: "CTL-02 channel conversion oracle — persisted routing invariant"
created: "2026-12-05"
updated: "2026-12-05"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/122"
  changes:
    added: []
    modified: []
    deleted: []
    renamed: []
    moved: []
    generated: []
  implements: []
  implemented-by: []
  depends-on:
    - "docs/specs/ctl-02-canonical-persistence.md"
  blocks: []
  supersedes: []
  superseded-by: []
  related:
    - "docs/test-specs/ctl-02-channel-conversion-oracle.md"
  refines: []
  refined-by: []
  derives-from:
    - "https://github.com/scarecrow173/synvelis/issues/122"
  derived-by: []
  verifies: []
  verified-by: []
  references:
    - "docs/designs/ctl-02-channel-conversion-oracle.md"
  defers: []
  deferred-by: []
---

# CTL-02 channel conversion oracle — persisted routing invariant

## What Should Be Built

Issue `#122`（CTL-02）の channel conversion slice として、connection 両端の channel count と explicit conversion map の関係を persisted model の central oracle にする。`RoutingModel::validate` は、routing transaction、direct `ProjectOp`、save/load のどの経路で到達した状態でも、不正な conversion shape を持つ connection を current persisted state として残さない。

対象の invariant は次の通りである。

1. source channels と destination channels が異なり、かつ `channel_map: None` の connection は invalid。
2. `Some(channel_map)` で `entries` が空の connection は invalid。
3. `entries.len()` は destination channels と一致しなければならない。
4. 各 `entries[i]` は source channel index として範囲内でなければならない。
5. 上記を満たす map は same-layout の explicit swap（例: stereo `[1, 0]`）であっても valid。layout mismatch に対する fold map（例: mono→stereo `[0, 0]`）も valid。duplicate entry を禁止しない。

この invariant は enabled/disabled を問わず persisted connection に適用する。disabled edge を不正な conversion state の退避場所にしない。

## Approval Boundary

persisted `Some(channel_map)` は central oracle から見て「承認済み conversion の record」である。central oracle は shape/compatibility だけを判定し、approval が実際にどう得られたかを推測しない。ユーザー承認の要否と `ExplicitConversionPolicy` の解釈は routing transaction 境界に残す。

既存の routing transaction 分類を維持する。map を持たない layout mismatch と未承認 map は `RequiresUserDecision`、shape が malformed な map は `UnsupportedChannelMap` である。direct `ProjectOp` は consent judgement を新設せず、shape invariant だけを fail-closed に適用する。

## Fail-Closed Boundaries

少なくとも次の経路は同じ shape rule を通る。

- central persisted oracle: `RoutingModel::validate`
- routing transaction preflight/staging
- direct `ProjectOp::AddConnection`
- direct `ProjectOp::SetConnectionChannelMap`
- save/load 時の `Project::validate_references`

post-apply/load の central oracle が最終権威であり、op preflight と transaction preflight は commit 前の早期拒否である。shape 判定ロジックは一箇所に置き、経路ごとへ複製しない。

reject は atomic でなければならない。失敗した edit/op/transaction は project bytes、revision、undo/redo の観測可能な状態を変えない。load reject では以前の live state が保持される。

## Migration Boundary

schema version や migration ladder は変更しない。migration は identity/fold/swap map を発明しない。legacy snapshot の default route は `channel_map: None` のまま投影する。current または migrated snapshot が fail-closed invariant に適合しない場合は silent repair せず load error にする。

## Out of Scope

- mixed-layout DSP conversion の実装、conversion policy、playback/source/sink format conversion の変更。
- GUI approval prompt、Mixer/Inspector 表示、2Window、Realtime/Offline、AudioLens、実 plugin/EXT-L3、GUI-L2 の最終受入。
- ruviform-graph validator、lowering runtime、schema/migration ladder の変更。

## Guarantees

- malformed map と mismatch + no map は commit/save/load されない。
- routing transaction で承認された valid conversion map は persisted record として保持され、save/load round-trip で失われず変形されない。
- same-layout explicit swap は malformed ではなく、既存 lowering 契約を壊さない。
