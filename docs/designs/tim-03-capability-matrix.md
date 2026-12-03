---
id: "DESIGN-tim03Capability127"
type: "design"
status: "approved"
title: "TIM-03 Capability Matrix"
created: "2026-12-02"
updated: "2026-12-03"
owners: ["scarecrow173"]
relations:
  source: ["https://github.com/scarecrow173/synvelis/issues/127"]
---

# TIM-03 Capability Matrix — 設計

`MeasurementProvenance` は実測の入力、観測結果、オラクル、アーティファクト、対象 revision に結び付く。対して既存の `PrecisionProvenance` は attach 後の instance、node、capability generation、graph generation を固定する。測定資料はライブの世代を保証せず、ライブの世代 pin は精度を保証しない。

`CapabilityMatrix::record` は provenance が欠けた `Pass` を `Fail` として保存する。同一セルへの再記録は古い判定を置き換える。`BoundaryDeclaration::from_matrix` は呼び出し側の live scope と完全一致するセルだけを参照する。既存の `BoundaryDeclaration` のフィールドや constructor 利用箇所は変更しない。adapter は配送同意を付与せず、RT callback からの参照も追加しない。

期待値は plugin に渡した値だけから合否を決めない。最初の composition は宣言 `Unknown` で開始し、実 ABI の PCM と parameter dispatch を観測する。合格後に同じ scope から宣言を作り、新しい production composition の attach、connect、plan、report で照合する。従来の plan が返す配送形態の精度は、attach された測定済み精度と別に記録する。

Locked RF `#628` の `ruviform-audio-test` は決定的 PCM 生成・照合、MIDI 固定入力と独立 playthrough oracle、Case Schema v1 `RunMetadata` を公開する。Synvelis app は同クレートを test-only の dev-dependency として採用した。gain セルは `PcmFixture` を入力 provenance とし、独立参照 `pcm_reference_block` の出力へ Synvelis 所有の gain step 則を掛けた期待値を `pcm_assert_eq` で照合する。instrument-timing セルは `MidiScenario`/`MidiCue` の固定 note-on を project の MIDI source/clip へ正確に写像し、production clip pipeline(`plan_midi_clips` → `compile_midi_comp` → `compile_midi_events` → `stage_midi_delivery`)と実 L1 `test_instrument` を通じて onset を測定する。期待配送 frame は `midi_expected_playthrough` に由来し、production compile は派生の cross-check に留まる。RF `#628` は gain step 則や production onset 則を定義しないため、両則は Synvelis 所有 oracle として明記し、両セルの証跡に `RunMetadata` JSON と digest を記録する。
