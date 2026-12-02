---
id: "DESIGN-126tim02midiTransportProd01"
type: "design"
status: "draft"
title: "TIM-02 MIDI transport production matrix — staging/transport ownership boundary"
created: "2026-12-03"
updated: "2026-12-03"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/126"
  changes:
    added: []
    modified: []
    deleted: []
    renamed: []
    moved: []
    generated: []
  implements:
    - "docs/specs/tim-02-midi-transport-production.md"
  implemented-by: []
  depends-on:
    - "docs/designs/tim-02-midi-node-delivery.md"
    - "docs/designs/tim-02-player-midi-rt-offline.md"
  blocks: []
  supersedes: []
  superseded-by: []
  related: []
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

# TIM-02 MIDI transport production matrix — staging/transport ownership boundary

## Context

変更前の `RoutingControlDispatch::stage_midi_plan` は clip event
install 前に `TransportCommand::Play(due=0)` を node control queue
へ push し、成功後に同じ command を `staged_transport` mirror へ
記録していた。当時のコメントは「この surface には transport
anchor を所有する driver がいない」ことを理由に、staging を
playback 開始とみなす設計だった。

一方、app production path では TIM-03 の
`SessionRoutingEngine::control_apply_transport` が project beat を
verified frame base へ変換し、`boundary_stage_window` を通じて
Play/Pause/Stop/Seek/SetLoop/ClearLoop を stage する。つまり
transport state の所有者は app-owned transport seam であり、MIDI
content staging seam ではない。

この2つが衝突すると、routing generation swap で同じ clip content
が fresh node control に再 install されただけで `Play` が復活し、
app が意図した停止状態を裏から上書きできる。generation swap の
surface attach/sync は rebuild 内部で自動実行されるため、app が
その間に介入して順序を修正することはできない。

## Decision — staging は content install、transport は explicit seam

**採用: `stage_midi_plan` から暗黙 `Play` push を除去する。**

- `stage_midi_plan`/`clear_midi_plan`/`sync_midi_plans` は MIDI
  content ownership のみを持つ。成功しても node の transport
  state を変えない。
- transport command は app production path では
  `control_apply_transport` → boundary oracle →
  `ProcessBoundarySession::stage_window` が stage する。
  player-level boundary test も同じ `boundary_stage_window` で
  explicit Play を stage する。
- `staged_transport` mirror は transport owner が実際に stage
  した command のみを記録する。MIDI staging が mirror を汚さない。
- generation swap では fresh node control の初期状態（Stopped）
  のまま content が install される。playback を再開するかは
  app/consumer が explicit に決める。状態引継ぎそのものは本
  slice の範囲外であり、暗黙 Play で偽装しない。

この修正は破られた責務を所有する層で行う。app 側や各 caller に
「staging 後へ毎回 Stop を追加入れする」補正は重複実装であり、
queue ordering や generation timing によっても崩れるため採用しない。

却下した選択肢:

- **現状維持（staging=Play）**: 受入条件の Loop/Seek/Stop matrix
  を組むほど、generation swap や初期 staging で所有者不明の
  Play が混入する。却下。
- **app が rebuild 後に Stop を再適用**: 新 generation の node
  initial state を知らない caller に責務を移し、Paused/Stopped/
  Seek 済み状態を区別できない。広い transport redesign にも
  踏み込む。却下。
- **staging API に `start_transport: bool` を追加**: 呼出し側が
  毎回正しく渡すことを前提にし、MIDI staging seam に transport
  policy を残す。所有境界の修復にならない。却下。

## Controller chase の境界

region-start controller chase は project 層 comp plan に存在し、
wire event として配送できる。一方、Seek/loop discontinuity 後の
dynamic controller-state chase は、Ruviform
`ruviform-plugin-core::transport_bridge::chase_span_events` が non-note payload を
「deliberately deferred」として無視する。動的 seek 先は compile
時に未知であり、Synvelis 側で plan event を事前生成しても正しい
解決にならない。基盤修正は lease 外なので、本 slice は note
chase を検証し、dynamic controller-state chase を Unsupported
として証拠化する。loop 内に実際に存在する controller event の
lap ごとの replay は upstream chase ではなく plan event の通常
replay として検証できる。

## Panic の境界

app `TransportApplicationCommand` に独立した Panic variant は
存在しない。upstream/driver の panic 契約は Stop による release
と `resume_attached_transport` の二段構成であり、driver-level
fixture は既存 `tim02_midi_playback` が固定する。production
surface では Stop release と後続 Seek+Play の再構成を検証し、
独立 Panic command の有無を偽装しない。

## Consequences

- staging API の意味は変わるが、これは暗黙 transport副作用を
  除去する修正である。既存 test は explicit Play を必要に応じて
  staging する形へ追従する。
- param fast-control path が install 前に Play を push する既存
  契約は本 slice の原因ではないため変更しない。MIDI staging
  ownership に限定する。
- 広い transport redesign（generation swap への transport state
  引継ぎ、独立 Panic command、controller-state chase）は後続
  Issue/upstream gate に返す。
