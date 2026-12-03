---
id: "IMPL-tim03Capability127"
type: "impl"
status: "approved"
title: "TIM-03 Capability Matrix"
created: "2026-12-02"
updated: "2026-12-03"
owners: ["scarecrow173"]
relations:
  source: ["https://github.com/scarecrow173/synvelis/issues/127"]
---

# TIM-03 Capability Matrix — 実装

- Player の `process_boundary.rs` に計測セル、provenance、精度導出を追加した。`host.rs` の adapter と `lib.rs` の export を通じ、既存の構成 API から利用できる。
- App の standalone integration test は共有 staging helper を再利用する。新 helper はハッシュ、観測値、証跡を扱い、テストは本番 project/control/runner 経路を使う。
- `mise.toml` に runner build を含む正規入口を追加した。Ruviform pin、既存の composition、検証 lane は変更していない。
- RF `#628` 統合では `ruviform-audio-test` を synvelis-app の test-only dev-dependency に追加した(`Cargo.lock` には依存 edge のみ追加、解決 revision は `c6d87d1` のまま)。gain セルは `PcmFixture` 入力 provenance、fixture 由来 PCM16 WAV 具体化、`pcm_reference_block` 参照、`pcm_assert_eq` 比較、`RunMetadata` JSON を行に記録する。instrument-timing セルは `MidiScenario`/`MidiCue` の固定 note-on を 960 division の source tick 4 へ写像し、clip start tick 384 へ Seek してから Play する構成で activation 時の再生汚染を排除した。production engine 側のコード変更は無い。instrument の `RunMetadata` では入力 digest を expected に流用せず、独立 oracle summary と実測 onset summary の digest を比較対象として記録する。
- [検証](../../evidence/sv127/tim03-capability-matrix/verification.md) はローカルの記録であり、Issue 全体や製品受入の判定ではない。RF `#628` 固定 oracle の統合条件は [設計](../designs/tim-03-capability-matrix.md) に記載する。
