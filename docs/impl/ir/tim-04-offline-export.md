---
id: "IMPL-Tim04OfflineExport01"
type: "impl"
status: "approved"
title: "TIM-04 offline export decode budget and event program implementation record"
created: "2026-12-02"
updated: "2026-12-03"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/764"
---

# TIM-04 offline export decode budget and event program implementation record

`crates/synvelis-render/src/export.rs` は、接続済み processor を検証済み graph の順で参照し、audio path の最大累積遅延を decode budget に加える。decode 済み clip renderer と同じ factory に processor を渡し、compile 後の遅延が予測と異なる場合は出力を開始しない。

AC2 では `crates/synvelis-render/src/spec.rs` の `OfflineTransportEventProgram` が semantic `ProcessorId` と `Arc<TransportPlan<EventKind>>` を保持する。`export_with_host_and_event_programs` はこの slice を受け取り、duplicate/unknown scope を decode 前に拒否し、compile 成功後に lowering 済み chain processor と照合する。対象 node の existing `PluginNodeControl` に対し、frame base を確認して `install_plan`、必要な `Seek`、`Play` を due 0 で stage する。error は `InvalidTransportProgram`、`TransportProgramInstall`、`TransportProgramSeekPlay` に分かれ、出力前に fail closed で停止する。`export` と `export_with_host` は空 slice へ委譲するため、program なしの既存挙動を維持する。

`crates/synvelis-render/tests/tim04_offline_export.rs` は WAV readback の PCM oracle と frame count で公開 API を検証し、遅延不一致では Compile failure と destination 不在を確認する。event program test は in-process headless plugin を ruviform plugin bridge へ接続し、test-scoped `Verified` wrapper で offline gate を通す。frame 137/2048/5000 の delivery、param id/value、seek 後の transport position/status、空 program、frame-base 不一致、control seam 不在、bounded queue による Play rejection を検証する。実行結果は [検証記録](../../../evidence/sv764/verification.md) を参照。

AC3 では `synvelis-player/src/host.rs` に `AttestedProcessorConnection` と `ProcessorHost::connect_with_offline_attestation` を additive に追加した。`ProcessorConnection` construction は変えず、real `PluginHostProcessors` だけが attach 済み `PluginNode` の scoped attestation を sidecar として返す。`synvelis-render` は sidecar を `held` connection lifetime で保持し、`offline_attestation.rs` の schema v1 で export geometry、runtime seek/play、node scope/frame base、event position/source sequence/param id/value bits、verified source content digest/window/decode range から digest を再計算する。render 前に mismatch、attestation 欠落、scope 不整合を typed error で拒否する。

AC4 では `tim04_offline_export_l1.rs` が real VST3/CLAP `test_stateful` fixture を production scan/load/instantiate/activate/start/attach 経路で使い、full export API の publish PCM を独立 oracle と bit-exact に照合する。attestation issuance は coordinated initial state capture、host provenance、artifact hash、adapter revision、runtime digest を actual instance から採取する。`mise run test-tim04-offline-export-l1` は fixture cdylib と runner を build して ignored test を single-thread で実行する。sv128 の direct `PreparedRender` 証跡は本 slice の full export 証跡とは別に扱う。`Cargo.lock` は `synvelis-render` の direct dependency 追加分だけを再生成した。docs index と merge 後の統合 CI 確認は Coordinator が担当する。
