---
id: "SPEC-Tim04OfflineExport01"
type: "spec"
status: "approved"
title: "TIM-04 offline export decode budget and event program"
created: "2026-12-02"
updated: "2026-12-03"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/764"
---

# TIM-04 offline export decode budget and event program

Issue #764 の AC1 は、offline export が chain processor の遅延を含む範囲を decode し、compile、render、検証、publish まで完了できることを求める。decode 範囲は `[max(0, start - preroll), end + tail + graph_latency)` とする。書き出す範囲 `[start, end + tail)` は変わらない。

遅延は接続済みの processor instance が報告する `GraphProcessor::latency()` を使う。直列経路では加算し、合流点では上流の最大値を選ぶ。compile 後の `PreparedRender::total_latency()` が最終判定の正本であり、予測値と違えば処理を停止する。`OnePole` の遅延は含めるが、`Delay` は tail を持つ effect であり PDC 遅延には含めない。

AC2 は、offline export が node-scoped な transport event program を explicit input として受け取り、render 開始前に対象 node へ install できることを求める。`OfflineTransportEventProgram` は frozen project snapshot 内の semantic chain processor を示す `ProcessorId` と、compiled `TransportPlan<EventKind>` の `Arc` を持つ。呼び出しは `export_with_host_and_event_programs` が受け取り、type-erased installer callback や app/UI state への依存を作らない。project automation lane の compile はこの仕様に含めない。

program の対象は frozen snapshot に存在し、offline lowering で chain processor node にならなければならない。`plan.frame_base` は接続された `PluginNodeControl::frame_base()` と一致しなければならない。compile 成功後、最初の render callback の前に、対象 control へ `install_plan`、必要な `Seek`、および `Play` をこの順に stage する。`play_pos = max(0, range_start - preroll)` が 0 のときは `Seek` を送らず、export 本体の従来 transport と同じ位置規則を使う。program slice が空なら従来どおり control へ何も送らない。

重複 scope、snapshot に存在しない scope、chain processor node へ lower されない scope、frame-base 不一致は `InvalidTransportProgram` とする。control seam 不在または install queue rejection は `TransportProgramInstall`、必要な seek/play の staging rejection は `TransportProgramSeekPlay` とする。いずれも output を作らず fail closed で停止し、呼び出し側が区別できる。install 済みの別 node があっても render は開始せず、generation の lease drop による従来の teardown に任せる。

host 不在の chain processor は `PluginUnavailable`、`Verified` でない instance は `OfflineCapabilityMismatch` のまま拒否する。既存の scoped attestation の意味は変更しない。

AC3 では、real plugin control/state を持つ offline connection に scoped attestation を要求する。attestation は `Verified` で、semantic plugin binding の id/version と接続 port format に一致しなければならない。export は schema `synvelis-offline-transport-program/1` に従い、export geometry、seek/play、node scope、frame base、event position/source sequence/param id/value bits、decode する verified source の content digest/window/range から runtime digest を再計算する。最初の render callback の前に照合し、digest mismatch、必要な attestation 欠落、scope/provenance 不整合を `OfflineTransportDigestMismatch`、`OfflineAttestationMissing`、`OfflineAttestationScope` として fail closed にする。attestation 内 digest を正解として再利用しない。

AC4 の fixture scope は 48 kHz stereo、8192-frame block、lookahead 64、latency 524288、live input なし、range `0..4096`、tail `Known(4096)`、frames 137/2048/5000 の gain programである。production host/bridge 経由の VST3/CLAP `test_stateful` L1 instance を full export API で render し、deterministic source PCM と event gain law から独立に計算した PCM oracle と bit-exact で照合する。fixture scope 外への generalization はしない。
