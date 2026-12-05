---
id: "TESTSPEC-sv127NoteoffReleaseCapability"
type: "test-spec"
status: "approved"
title: "TIM-03 note-off/release capability evidence"
created: "2026-12-05"
updated: "2026-12-05"
owners: ["scarecrow173"]
relations:
  source: ["https://github.com/scarecrow173/synvelis/issues/127"]
---

# TIM-03 note-off/release capability evidence — テスト仕様

## Rules / Guarantees

- VST3/CLAP 両 format で production composition → MIDI clip compile/staging → real L1 `test_instrument` を実行する。direct endpoint injection と caller-supplied `TransportInfo` は使わない。
- measured window は 106 blocks × 256 frames = 27,136 output frames。aggregate report frame count が同じであることを assert する。
- RF#628 independent delivery framesは note-on 100、note-off 24,100。L1 lookahead 512 frame を加えた output frame は onset 612、note-off 24,612、release complete 27,012。
- onset 前 exact silence、onset first sample -1.0、note-off 前 sustain、0..2399 の線形 release、release 完了後 exact silence を independent expected PCM で検証する。
- 比較は stereo 全測定窓の bit equality。RF#628 `pcm_assert_eq` は補助比較として max abs diff を記録するが、exact silence と bit 一致を許容誤差へ弱めない。
- production compile の event framesは cross-checkで note-on 9,700・note-off 33,700に一致する。input note event countは 2、staged note event countも 2。
- output-loss boundaryを記録する。release 完了後の無音を fresh delivery と主張せず、release 完了前の substituted/dropped output は full-window bit mismatch として fail-closed にする。
- artifact path、staged path、SHA-256、runner path、input digest、expected digest、observed digest、matrix verdict、run metadata を VST3/CLAP ごとに独立して残す。
- 既存 gain、fault、detach、transport、stateful、RT lanesの assertion を弱めない。

## Examples

| ケース | 判定対象 |
| --- | --- |
| CLAP instrument note lifecycle | onset 612、note-off 24,612、release complete 27,012、post-release silence 124 frame、expected/observed PCM digest一致 |
| VST3 instrument note lifecycle | CLAP と同じ独立 law を別 artifact hash で実測 |
| block boundary | note-off output frameの block内 offset 36、release complete output frameの offset 132、releaseは block boundaryを跨ぐ |
| output-loss boundary | loss counter非公開を明示し、post-release silent blockを fresh deliveryに算入しない |
| transport click | production project-owned musical transport による click を output frame 14,923 の 1 回として独立に導き、release tail に入らないことを確認する |

正規入口は `mise run test-tim03-capability-matrix`。matrix extraction は `evidence/sv127/tim03-capability-matrix/extract-matrix.mjs` を使い、手編集で `matrix.jsonl` を貼り替えない。

## Non-goals

低層 testだけを production matrix row の根拠にしない。direct endpoint oracleを production evidenceと混同しない。GUI-L2/EXT-L3、3OS、AudioLens、offline export、arbitrary interior schedulingをこの slice の Passに含めない。

## 検証記録

正規入口 `mise run test-tim03-capability-matrix` は Windows x86_64 / Rust 1.99.1 / 測定コード head `4c6b58e63e7f0cf44d46f2335e04a93937da6623` で exit 0、2 passed / 0 failed / 0 ignored だった。extractor は exit 0 で 24 rows を照合し、両 ABI で instrument lifecycle Pass / FrameAccurateEvents、onset 612、note-off 24,612、release complete 27,012、post-release exact silence 124 frame、expected/observed PCM digest 一致、max abs diff 0、compiled note-off frame 33,700、staged note event count 2 を確認した。

非退行 laneでは `test-tim03-instrument-transport`、`test-tim03-l1`、`test-tim03-transport`、`test-tim03-stateful-boundary`、`test-tim03-frame-boundary-matrix`、`test-rt` が exit 0。`test-tim03-fault-isolation` は初回 exit 101(vst3 abort で independent gain submit が transient に slot_busy drop)を記録し、再実行は exit 0 / 18 passed / drop 0 だった。`fmt-check` は Windows path length OS error 206、`check-ruviform-rev` は lease 外 generated vendor stale で InfrastructureFailure。scoped `cargo fmt -p synvelis-player -p synvelis-app -- --check` は補助証拠として exit 0。未実行を Pass に読み替えていない。
