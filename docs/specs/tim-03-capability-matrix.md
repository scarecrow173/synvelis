---
id: "SPEC-tim03Capability127"
type: "spec"
status: "approved"
title: "TIM-03 Capability Matrix"
created: "2026-12-02"
updated: "2026-12-03"
owners: ["scarecrow173"]
relations:
  source: ["https://github.com/scarecrow173/synvelis/issues/127"]
---

# TIM-03 Capability Matrix — 仕様

Capability Matrix は、Synvelis が独立オラクルで測定したタイミング精度を、同一の条件で参照するための記録である。条件にはプラグイン ID・名前・バージョン、ABI、fixture/runner の SHA-256、OS/arch/backend、サンプルレート、窓長と物理ブロック長、イベント種別と測定範囲を含める。条件が異なるセルへの推定は行わない。

| 測定状態 | 意味 |
| --- | --- |
| Pass | 対象セルの出力を独立オラクルで検証した |
| Fail | 実行、オラクル、または証跡の検証が失敗した |
| Unknown | 測定結果がない |
| NotRun | 判定対象は記録したが実行していない |
| Unsupported | 製品、fixture、または upstream の契約で表現できない。境界と理由を記録する |

`Pass` と精度分類は別に判定する。実測したイベント位置に対してのみ `FrameAccurateEvents` を導出でき、`ExactWithinVerifiedCapability` には in-block transport の実測に加えてアダプターの `Verified` が要る。OfflineExact は従来どおり exact-class を要求する。`DegradedWithConsent` は配送時の同意に基づく結果であり、測定で付与する精度ではない。

実 ABI 測定は Windows OS-L1 の CLAP/VST3 を対象とする。gain step セルは RF `#628` の `PcmFixture` による入力 provenance、独立参照 PCM、比較プリミティブを採用しつつ、RF `#630` の gain step 則自体は Synvelis 所有の consumer oracle として検証する。instrument-timing セルは RF `#628` `MidiScenario`/`MidiCue` の固定 note-on を production MIDI clip pipeline と実 L1 `test_instrument` で測定し、cue frame + 2 ブロックの L1 lookahead における onset を独立オラクルで検証する。note-off/release は rf `#1127` が pin に無いため対象外である。これらのセルはループ、テンポ変化、同時イベント順、State 品質、全 fault mode、production scan/registry、offline export の受入証拠ではない。Windows GUI-L2/EXT-L3、macOS/Linux OS-L1、AudioLens 側の検証は別のゲートに残る。
