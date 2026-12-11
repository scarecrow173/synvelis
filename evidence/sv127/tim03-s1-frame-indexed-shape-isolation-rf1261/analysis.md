# TIM-03 S1 frame-indexed shape isolation analysis (ruviform#1261/#1263 revalidation)

## 結論

ruviform pin を `b2526842` → `3c878bd4`（ruviform main HEAD、PR #1262 = Fix #1261 `2520acb9` を含む）へ更新して再検証した。

- **rf#1261 は解消**: `test-tim03-frame-boundary-matrix` が VST3/CLAP 両方で Pass に回復した。`seek_derived_positive` W100 は期待 `[1800]` / 実測 `[1800]` の単一 click、loop case も `[1800,5000]` で一致。`1796` の早期 click はログ中に一切出現しない。headless player tests（7+8+21+10）と real-ABI matrix（2 tests）全て Pass。
- **新規の upstream 依存を検出**: rf#1262 の exact-position scheduling が、f64 / fixed-point wire の量子化ノイズ（〜2⁻³¹ beat）を fixture に持ち込み、真の click offset が厳密な整数 frame 数になるケースで `ceil` が +1 frame される。`test-tim03-s1-vst3`/`s1-clap`（W128/B0: observed `[833]` / expected `[832]`）、`test-tim03-production-transport`/`test-tim03-dynamic-musical-transport`（delta 3: `[705]`/`[704]`、undo: `[641]`/`[640]`、両 ABI 同一 signature）が Fail。ruviform#1263 として起票した。
- shape probe は両 ABI で 18/18 rows exact を維持。`test-tim03-transport` は旧 evidence と同一 signature の既存 Fail（automation gain oracle、line 474）で、本 pin 更新とは無関係。

## #1261 解消の確認

`lane-logs/test-tim03-frame-boundary-matrix.log`:

- `format:"clap"` / `format:"vst3"` の `tim03-l1-frame-boundary-matrix` JSON で `ruviform_resolved_revision: 3c878bd42a18480d312fa179ecdc06dcc318315f` を確認。
- `seek_derived_positive` の `observed_click_frames` は W100=`[1800]`、W128=`[768]`/`[1792,3584]` 系、tempo revision=`[1200]` 等、全て `expected_click_frame` と一致。二重発火 `[1796,1800]` / `[1796,1800,4996,5000]` は消失。
- `test result: ok. 2 passed; 0 failed`（real-ABI matrix）、headless 4 binaries も `0 failed`。

## 新規 Fail の機構（rf#1263）

rf#1262 で fixture は block-start position を exact rational beat count として読み、`frame = ceil(delta_beats * rate * 60000 / bpm_milli)` を i128 整数演算で計算する。しかし ABI wire は beats を f64 / fixed-point で運ぶ:

- VST3: host が `projectTimeMusic = exact.to_f64()`（`num as f64 / den as f64`）を書き、fixture が `round(beats * 2³¹)` で `BeatPosition` に再量子化（`events.rs` `exact_position_from_beats`）。
- CLAP: host が `song_pos_beats = FixedPoint::from_float(exact.to_f64())`（`BeatTime::FACTOR` = 2³¹）を書き、fixture が fixed-point bits を `BeatPosition::new(bits, 2³¹)` として lossless に読む。

どちらも最終的に約 2⁻³¹ beat（≒4.7×10⁻¹⁰ beat）の量子化ノイズを持つ。project PPQN=480 由来の位置（例: 3837/480 = 1279/160 beats）は分母に因数 5 を含み 2 冪有理数でないため、2⁻ᵏ グリッドでは厳密に表現できず、真値から最大 ~2⁻³² beat ずれた位置が fixture に届く。

`schedule_clicks` の `ceil` はこのノイズをそのまま反映する。**非対称性**: 真の click offset が厳密な整数 frame K のとき、位置が早く見えるノイズ（ε>0）は `ceil(K+ε') = K+1` で +1 frame、逆符号なら `ceil(K-ε') = K` で一致。つまりこの経路の誤差は 0 か +1 にしかならない — 観測された失敗が全て +1 であることと一致する。

旧経路では `position_ticks = round(beats * 960)` の整数丸めがこのノイズを吸収していた（例: 7.99375 beats → 7674 ticks 厳密）。tick グリッド丸めが事実上のノイズフィルタだった。

### 具体例（production-transport `delta 3`、93.75 BPM、30720 frames/beat、BLOCK=256、lookahead=512）

- seek 先 3837/480 beats = 7.99375 beats → `beat_to_media` で media frame 245568（整数・厳密）。beat 8 boundary は frame 245760 → click offset は厳密に 192 frames。
- 配信 position は f64 → 2⁻³¹ 再量子化で ~10⁻⁶ frame 程度ずれ得る。正側ノイズで delta = 192.0000x → `ceil` = 193 → 出力 705（期待 704）。
- s1 W128/B0 も同型: seek 7.4 beats = 7104 frames、call 開始 7616 frames = 119/15 beats（非 2 冪）で delta = 64 frames 厳密 → ノイズで 65 → 出力 833（期待 832）。

## test-tim03-transport の扱い

`test-tim03-transport`（`tim03_l1_transport_application`）は旧 evidence dir と同一 signature で Fail: 4 tests 全て `tim03_l1_transport_application.rs:474` の automation gain oracle（gain 遷移が 1 block late、期待 block 4 / 実測 block 5 系）。本 pin 更新とは無関係の既存失敗であり、別 Issue 対象として継続記録する。

## shape probe / s1 rows の扱い

- shape probe は `TIM03_S1_SHAPE_PROBE_DIR=evidence/sv127/tim03-s1-frame-indexed-shape-isolation-rf1261` で再実行し、`rows-{vst3,clap}.jsonl`（各 18 rows）と `summary-{vst3,clap}.json`（pass 18 / fail 0 / inconclusive 0 / skip 0）を新 head 束縛で記録した。
- s1 arbitrary-interior-scheduling は W128/B0 の assert で panic し、`write_rows` に到達しなかったため `evidence/sv127/tim03-s1-arbitrary-interior-scheduling/{vst3,clap}.jsonl` は旧 head（`ce43b402`/`b2526842`）の 35/35 pass rows のまま変更していない。失敗 signature は `lane-logs/test-tim03-s1-{vst3,clap}.log` に記録。

## 残件

- `test-tim03-s1-vst3` / `test-tim03-s1-clap` / `test-tim03-production-transport` / `test-tim03-dynamic-musical-transport`: ruviform#1263 の fixture 対応待ち。oracle 緩和・synvelis 側 workaround は行わない。
- `test-tim03-transport`: 既存 Fail（旧 evidence から継続）。別 Issue 対象。
- PR #921 は canonical lane に upstream 要因の Fail が残るため `(blocked)` を維持する。rf#1261 blocker 自体は解消済み。
