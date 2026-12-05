---
id: "SPEC-sv127NoteoffReleaseCapability"
type: "spec"
status: "approved"
title: "TIM-03 note-off/release capability evidence"
created: "2026-12-05"
updated: "2026-12-05"
owners: ["scarecrow173"]
relations:
  source: ["https://github.com/scarecrow173/synvelis/issues/127"]
---

# TIM-03 note-off/release capability evidence — 仕様

本仕様は Issue #127 の部分 slice として、TIM-03 capability matrix の instrument-timing セルに対する note-off/release 実測証拠を定める。Issue 全体の完了条件、precision certification 全体、Windows GUI-L2/EXT-L3、3OS 受入、AudioLens gate をここでは主張しない。

## 初動ゲートの判定

最新 `origin/main` は `8f0d71db7e0ebded0196fd54f043670f4be1b055`、ruviform resolved revision は `29ee79587b4c80327e7a6532722a7a519a976c52`、実行環境は Windows x86_64 である。実装前の read-only 確認では、matrix row、note_off_release derivation、oracle law、scope_note、生成済み `matrix.jsonl` のいずれも、960 tick の note-off が 1,280 frame の onset 測定窓外であることを Unsupported 理由にしていた。rf#1127 は pin 済みで、残件は upstream 待ちではなく consumer fixture/oracle の測定窓境界だった。したがって narrow/early-close ではなく note-off/release cell を閉じる本 slice を実施する。

## 測定条件

fixture の note 長は 960 tick(120 BPM・PPQN 960 で 24,000 frame)のまま変えない。RF#628 `MidiScenario`/`MidiCue` は play-from anchor から frame 100 の full-velocity note-on(key 60)と frame 24,100 の note-off を持つ。production MIDI clip pipeline は project tick 384 への Seek と Play だけを transport command とし、caller 供給 `TransportInfo` や endpoint 注入を使わない。

測定窓は post-command run 106 block、block 長 256 frame、合計 27,136 output frame とする。L1 lookahead は 2 block(512 frame)なので、入力空間では 26,624 frame を観測する。note-on output frame は 612、note-off output frame は 24,612、release 完了 output frame は 27,012、窓内の release 完了後 exact silence は 124 frame である。

## Oracle

note-on onset law `synvelis.tim03.note-on-onset/v1` と同格の release law を `synvelis.tim03.note-off-release/v1` とする。法則は次の通りである。

- onset 以前は exact silence。
- onset の最初の voice sample は bit exact に `-1.0`。
- note-off までは deterministic triangle voice が sustain する。
- note-off + k(0 ≤ k < 2400)では同一 voice phase に `(2400 - k) / 2400` の線形 envelope を掛ける。
- note-off + 2400 以降は voice が inactive で exact silence。
- 本入力では velocity、CC7 master volume、gain、tremolo depth の係数はいずれも 1。CC1 tremolo は無効。
- production 経路では caller 供給 `TransportInfo` を使わない。project-owned musical transport は production plan 経由で供給され、fixture の transport click law に従う additive click を independent oracle に含める。固定 geometry では click は input frame 14,411 / output frame 14,923 の 1 回だけで、release tail には入らない。

期待配送 frame は `midi_expected_playthrough` から独立に導く。production compile は cross-check に留め、期待 PCM は production output から複写しない。観測 PCM と期待 PCM は stereo 全測定窓で bit 比較し、補助的に RF#628 `pcm_assert_eq` の誤差も記録する。

## verdict と境界

両 VST3/CLAP で上記を満たした場合だけ instrument-timing を Pass / FrameAccurateEvents とする。note-off/resend や note-on retrigger は production input に追加しない。production test は L1 output-loss counter を参照できないため、release 完了後の無音 block が fresh delivery であるとは主張しない。release 完了前の非ゼロ・減衰区間は全域 bit 比較されるため、substituted/dropped block があれば失敗する。

残る Unsupported/NotRun cell、production arbitrary interior scheduling、same-window multi-event、same-instant duplicate、same-plugin simultaneous ordering、production scan/registry、stateful timing、GUI/EXT-L3/3OS/AudioLens gate は本仕様で閉じない。

## 検証結果

Windows x86_64、Rust 1.99.1、base `8f0d71db7e0ebded0196fd54f043670f4be1b055`、測定コード head `4c6b58e63e7f0cf44d46f2335e04a93937da6623` で、`mise run test-tim03-capability-matrix` は exit 0 / 2 passed / 0 failed、extractor は exit 0 だった。VST3/CLAP 両 format で onset 612、note-off 24,612、release complete 27,012、post-release exact silence 124 frame を観測し、expected/observed PCM SHA-256 はいずれも `ffd35dedfe4d9663488577381d259da75e3776d75a4330aeb892040c3994bf17`、max abs diff は 0 だった。matrix は ABI あたり Pass 5 / Unsupported 5 / Unknown 1 / NotRun 1 で、instrument-timing は Pass / FrameAccurateEvents である。

残る canonical laneでは `fmt-check` が Windows path length OS error 206、`check-ruviform-rev` が lease 外 generated vendor の stale REV で InfrastructureFailure。`test-tim03-fault-isolation` は初回 exit 101(transient slot_busy)の後、再実行 exit 0 / 18 passed。その他の canonical laneは exit 0。詳細な lane 表と raw log は `evidence/sv127/tim03-capability-matrix/verification.md` に記録するが、本仕様の Pass 主張は上記の production VST3/CLAP matrix evidence に限定する。
