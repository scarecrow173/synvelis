---
id: "TESTSPEC-tim03Capability127"
type: "test-spec"
status: "approved"
title: "TIM-03 Capability Matrix"
created: "2026-12-02"
updated: "2026-12-03"
owners: ["scarecrow173"]
relations:
  source: ["https://github.com/scarecrow173/synvelis/issues/127"]
---

# TIM-03 Capability Matrix — テスト仕様

## Rules / Guarantees

- Headless テストは測定履歴と runtime pin が異なる型であること、完全一致しないセル、測定失敗、出所を検証できない測定が exact にならないことを扱う。
- 実 ABI lane は 48 kHz、256 frame、offset 100、固定ステレオ PCM の `test_gain` を CLAP/VST3 で実行する。独立オラクルはイベント 1 件の call/offset/target/value と、2 ブロックの L1 遅延後の全 256 frame × 2 channel を照合する。入力 provenance は RF `#628` `PcmFixture` であり、WAV へ具体化する PCM16 入力も `PcmFixture::sample_at` から作る。参照サンプルは独立実装の `pcm_reference_block`、比較は `pcm_assert_eq` を使い、gain step 則は Synvelis 所有のまま区別する。
- instrument-timing セルは RF `#628` `MidiScenario`/`MidiCue` の固定 note-on(frame 100、key 60、full velocity)を 960 division の MIDI source/clip に正確に写像し、production MIDI clip pipeline と実 L1 `test_instrument` で測定する。期待値は `midi_expected_playthrough` に由来し、onset は post-command run の cue frame + 512 frame(L1 lookahead 2 ブロック)で first sample ちょうど -1.0、それ以前は無音である。実測 onset は仮定位置ではなく最初の非ゼロ出力 frame から求め、RunMetadata の expected/observed は比較可能な onset summary digest とする。endpoint 注入も caller 供給 `TransportInfo` も使わない。note-off/release は範囲外である。
- 証跡 `synvelis.tim03.capability-matrix/v1` は `case_id`、RF `#628` `RunMetadata` の level(`os-l1`)、descriptor、ABI、OS/arch/backend、サンプルレート、block geometry とイベント種別、`verdict`、`precision`、provenance、oracle、artifact、production wiring、および非対象を区別する。canonical exit code はテストプロセス終了後に記録する。

## Examples

| ケース | 判定対象 |
| --- | --- |
| CLAP/VST3 gain step | 両形式で baseline は `Unknown`、独立オラクル合格後の attach は `FrameAccurateEvents` |
| Interior command・複数/同時イベント・object detach receipt | 表現上の境界を持つ `Unsupported` |
| Stateful/Fault のタイミング | lifecycle の結果を流用せず `Unknown` |
| instrument note-on onset | 両形式で `Pass` / `FrameAccurateEvents`、onset frame 612、first sample -1.0 |
| 全 fault mode・外部ゲート | 測定していないため `NotRun` |

正規入口は `mise run test-tim03-capability-matrix`。通常の app テストにおける ignore は実 ABI 測定の合格ではない。実行結果は [matrix](../../evidence/sv127/tim03-capability-matrix/matrix.jsonl) と [verification](../../evidence/sv127/tim03-capability-matrix/verification.md) を参照する。

## Non-goals

この測定から Loop/Tempo の精度、製品の同時イベント順、offline export、GUI-L2/EXT-L3、全 OS の互換性を推定しない。
