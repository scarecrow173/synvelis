---
id: "IMPLIR-tim03Capability127"
type: "impl"
status: "approved"
title: "TIM-03 Capability Matrix"
created: "2026-12-02"
updated: "2026-12-03"
owners: ["scarecrow173"]
relations:
  source: ["https://github.com/scarecrow173/synvelis/issues/127"]
---

# TIM-03 Capability Matrix — Implementation IR

| 入力 | 変換 | 観測点 |
| --- | --- | --- |
| 実 ABI artifact、runner、固定 PCM、プロジェクト上の automation | 既存の production composition と boundary `Unknown` で測定 | plugin 出力、parameter plan と dispatch |
| RF `#628` 固定 note-on(`MidiScenario`/`MidiCue`)と MIDI source/clip | production clip pipeline → chain-head instrument node → 実 L1 `test_instrument` | staged clip evidence、post-command PCM onset(frame 612、first sample -1.0) |
| 独立オラクルに合格した観測と provenance | Exact-scope lookup → `BoundaryDeclaration::from_matrix` | 新規 attach の capability、runtime pin、適用 report |
| 未測定・不一致・失敗・非対応 | 精度を exact にしない | 型付き理由と JSONL の verdict |

手動 exact 宣言を再利用する案は、宣言が観測より先に決まるため退けた。既存構成の public field は変更しない。RF `#628` 統合では、locked API の固定入力(`PcmFixture`/`MidiScenario`)、fixture 由来 PCM16 入力具体化、独立 oracle(`pcm_reference_block`/`pcm_assert_eq`/`midi_expected_playthrough`)を採用しつつ、RF `#630` gain step 則と production onset 則は Synvelis 所有 oracle として分けて記録する。instrument-timing の入力変換は cue frame ÷ 25 frame/tick = source tick(960 division、120 BPM で正確)であり、期待配送 frame は RF `#628` oracle 由来、production compile は cross-check に留まる。Loop/Tempo、State/Fault の全受入、note-off/release、Windows GUI-L2/EXT-L3 と他 OS のゲートは残る。
