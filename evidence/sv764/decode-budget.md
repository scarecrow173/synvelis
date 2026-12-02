# TIM-04 offline export: AC1 の実測

Windows x86_64 で `StaticProcessorHost` に headless Rust processor を登録し、Synvelis の public export API から WAV の検証と publish までを実行した。processor は PCM を実際に遅延させ、現在の入力サンプルの符号に応じて遅延済みサンプルを 1/4 または 1/8 にする。実 plugin や実 ABI は使っていない。

| ケース | 予測と compile の遅延 | decode / drive 範囲 | 出力 |
| --- | ---: | --- | --- |
| 単一の chain processor | 524288 | `0..532480` | 8192 frames、独立 WAV reopen、全 stereo F32 sample が bit-exact、publish 成功 |
| 並列 524288 / 2048、合流後に `OnePole` 23 | 524311 | `0..532503`（実 clip との共通部分は `0..532480`） | 同じ 8192 frames、全 stereo F32 sample が bit-exact、publish 成功 |
| 予測値と compile 値が異なる processor | 1 / 2 | `0..8193` を decode し、drive しない | Compile 段階で Graph failure、process / publish なし |

共通条件は 48 kHz stereo、range `0..4096`、tail `Known(4096)`、preroll 0、設定 callback / max block 8192。完了 receipt が返す compiler 遅延と、予測値との一致を要求する実装条件から予測値を確認した。decode 範囲はこの遅延と request から導いた値で、reader の計測カウンタではない。

oracle は入力 WAV の位置関数から出力を計算する。単一経路で最初と最後の stereo PCM は `[-0.25, -0.2491455078125]` と `[0.12310791015625, 0.12353515625]`。末尾の gain に使う入力は frame 532479 にあり、従来の `0..8192` decode で無音になれば最終 PCM が変わる。並列ケースでは 526359 の単純合算ではなく、`max(524288, 2048) + 23` の 524311 を確認した。

AC2 event-install contract は headless fixture で実施済みだが、real ABI/scoped offline equivalence の証拠ではない（[event-program](event-program.md)）。AC3/AC4 は fixture scope で実施済み（[attested-offline-export](attested-offline-export.md)）。sv128 の direct `PreparedRender` 実測は AC4 の証拠に含めない。fixture scope 外の ABI 一般、市販 plugin、GUI、AudioLens、3OS、製品最終受入については判定しない。

[測定行](decode-budget.jsonl) · [event-program 測定行](event-program.jsonl) · [AC3/AC4](attested-offline-export.md) · [検証コマンドと結果](verification.md)
