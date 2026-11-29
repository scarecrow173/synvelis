---
id: "IMPL-tm03Ir127DynMatrix"
type: "impl"
status: "approved"
title: "TIM-03 dynamic tempo edit matrix"
created: "2026-11-29"
updated: "2026-11-29"
owners: ["scarecrow173"]
relations:
  references: ["docs/tasks/tim-03-dynamic-tempo-matrix.md"]
---

# TIM-03 dynamic tempo edit matrix 実装記録

変更は `crates/synvelis-player/tests/tim03_dynamic_tempo_matrix.rs`、本 slice の文書、evidence に限定した。production code、ruviform pin、`Cargo.toml`、`Cargo.lock`、`mise.toml` は変更していない。

テスト実装は in-process recorder plugin を `PluginNode` 経由で `GraphRuntime` に接続し、`ParamDispatch` の production plan builder/install path を使う。`ProjectController` の committed `AddTempoEvent`/`SetProjectPpqn`/undo/redo で source を変え、`compile_project_musical_transport` と `refresh_musical_plan` を通す。direct endpoint injection や caller-supplied `TransportInfo` で musical transport を偽装しない。

調査では `PlanMusicalTransport::same_project_basis` が persisted snapshot を比較し、`plan_carries` が revision・PPQN・compiled map `Arc` identity を確認すること、`refresh_musical_plan` が event position/payload/source sequence/transport-generation binding/staged MIDI を保持することを確認した。本 slice の行列で再現する production 欠陥は見つからなかったため、`musical_transport.rs`/`dispatch.rs`/`routing_control.rs` の修正はない。

測定値と canonical lane の結果は[検証記録](../../evidence/sv127/dynamic-tempo-matrix-verification.md)に記録する。この実装記録は real ABI/GUI/EXT-L3 acceptance を主張しない。
