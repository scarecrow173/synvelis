---
id: "DESIGN-sv127NoteoffReleaseCapability"
type: "design"
status: "approved"
title: "TIM-03 note-off/release capability evidence"
created: "2026-12-05"
updated: "2026-12-05"
owners: ["scarecrow173"]
relations:
  source: ["https://github.com/scarecrow173/synvelis/issues/127"]
---

# TIM-03 note-off/release capability evidence — 設計

## 配置と責務

本 slice は test-only である。production source、dependency manifest、ruviform pin、vendor、CI を変更しない。変更は `crates/synvelis-app/tests/tim03_l1_capability_matrix.rs` の harness/oracle/evidence 出力と、lease 内の extractor/docs/evidence に閉じる。

fixture の note 長を短くせず、note-off を既存窓へ移動もしない。 authoritative な harness の run block 数を 5 から 106 へ拡張し、aggregate PCM と report frame count が release 完了後まで届くことを assert する。matrix row だけに大きい window を書く設計は採らない。

## 入力設計

RF#628 fixed input は frame 100 の note-on と frame 24,100 の note-offである。`frames_per_tick` は 120 BPM・48 kHz・960 PPQN から 25 と独立に導く。note-on source tick は 4、clip start project tick は 384、note-on media frame は 9,700、note-off media frame は 33,700。production compile の `compiled_note_on_frame`/`compiled_note_off_frame` はこの derivation への cross-check であり、期待値の生成元ではない。

note-off resend と note-on retrigger は追加しない。rf#1127 の upstream direct attach oracle は output-loss に備えて resend/retrigger を使うが、本 slice は production MIDI clip pipeline の単一 staged note-off を測る。製品 delivery semantics を変更したとは主張しない。

## 独立 oracle

expected PCM は fixture の deterministic voice law から生成する。位相は Q32.32 accumulator、周波数は key 60 の equal temperament、frame 0 attack は `-1.0`、release envelope は note-off + k で `(2400 - k) / 2400`、k = 2400 で inactive とする。velocity、CC7、gain、tremolo depth はこの入力では係数 1 なので、比較は voice phase と envelope を厳密に対象にする。transport click は production project-owned musical transport に由来する fixture law として期待に含める。block-start snapshot の project tick は nearest-even rounding で独立に導き、固定 geometry では output frame 14,923 の click 1 回を比較する。

observed PCM は production composition → MIDI clip compile/staging → real L1 `test_instrument` が出力した stereo 27,136 frame である。left/right の bit 一致を確認し、left を independent expected PCM と全 frame bit 比較する。digest は expected/observed を独立に作り、RunMetadata の expected/observed に full-window PCM digest を記録する。

## output-loss boundary

production test は direct attach lane の `passthrough_submits`/`dropped_submits` counter を参照できない。そこで verdict は「この run で release 完了までの波形が independent PCM と bit 一致した」ことに限定する。release 完了後の exact silence は fresh block delivery の証拠にしない。 stale silent output と区別できないためである。一方、release 完了前に dropped/substituted block があれば波形がずれて fail になる。

## 意図的な証跡変更

instrument-timing row の primary oracle は onset-only `synvelis.tim03.note-on-onset/v1` から release を含む `synvelis.tim03.note-off-release/v1` へ進める。onset law は peer law として残し、onset frame 612・first sample -1.0・pre-onset silence の assertion を弱めない。RunMetadata の expected/observed は onset summary digest から full-window PCM digest へ強化する。

## 対象外

precision certification 全体、production arbitrary interior scheduling、same-window multi-event、same-instant duplicate、same-plugin simultaneous ordering、production scan/registry、GUI/EXT-L3/3OS/AudioLens、rf#1040 production musical transport handoff 本体は対象外である。残る Unsupported cell は product/design boundary を要するため、本 slice で test-only narrow しなかった。

## 実装結果と検証

設計どおり、note 長短縮や note-off 移動ではなく run block 数 106 への拡張で実装した。production compile の note-on 9,700 / note-off 33,700 は独立 derivation と一致し、staged note event count は 2、caller-supplied `TransportInfo` と direct endpoint injection は false だった。expected PCM は production output から複写せず、transport click output frame 14,923 を独立に含めた。

`mise run test-tim03-capability-matrix` は exit 0 / 2 passed。両 ABI で full-window stereo bit equality、expected/observed PCM SHA-256 `ffd35dedfe4d9663488577381d259da75e3776d75a4330aeb892040c3994bf17`、max abs diff 0、release 完了後 exact silence 124 frame を確認した。onset assertion は退行していない。output-loss boundary は設計どおり限定し、post-release silence を fresh delivery evidence にしていない。

canonical verification では `fmt-check` と `check-ruviform-rev` が lease 外/環境起因の InfrastructureFailure、`test-tim03-fault-isolation` が初回 transient slot_busy の後 retry Pass、その他の lane は Pass だった。設計変更による production source・dependency・pin・vendor・CI の変更はない。
