# TIM-03 S1 frame-indexed shape isolation verification (ruviform#1220 revalidation)

measurement head: `ce43b4023dd0a8db6fcd984498344d31ed0d5f10`（`origin/main` merge `c4a5104c`、rustfmt 修正 `49da5d5a`、shape probe evidence dir override `ce43b402` を含む）。ruviform resolved revision は `b252684211675b7bcc1f5cfd0a0611f7858d9165`（`check-ruviform-rev` REV match、`sync-ui-deps` synced）。OS は Windows、arch は x86_64。

## rootcause verdict（更新）

旧 verdict の blocker — ruviform `TempoMap::time_info` の exact beat position → project PPQN480 `Rounding::NearestEven` 投影 → per-call `TransportInfo` が quantized position を adapter へ渡す問題 — は upstream ruviform#1220 で修正済み。`TransportInfo::exact_musical_position`（versioned `reserved` field の rational `BeatPosition`）を VST3 `projectTimeMusic` / CLAP `song_pos_beats` が優先利用する。pin `b2526842` は fix `e028ce1e` + `410a0d6c` を含む。

再検証では shape probe 18/18 rows exact（両 ABI）、arbitrary-interior-scheduling 35/35 pass rows（両 ABI、旧 pin では Fail）、production/dynamic musical transport 各 4/4 Pass を確認した。frame-indexed PCM slice を blocked としていた musical transport continuation の upstream blocker は解消と判定する。

## matrix disclosure

`rows-vst3.jsonl` / `rows-clap.jsonl` は各 18 rows、pass 18 / fail 0 / inconclusive 0 / skip 0。旧 evidence（`tim03-s1-frame-indexed-shape-isolation/`）では pass 9 / fail 9 であり、delayed interior B1 early / B99 late の ±1 frame mismatch は exact position 配信により解消した。row schema と hypothesis discriminator は `docs/test-specs/tim03-s1-frame-indexed-shape-isolation.md`、解釈は `docs/specs/tim03-s1-frame-indexed-shape-isolation.md`、分析は `analysis.md` を参照する。

## 新規 upstream 依存

`test-tim03-frame-boundary-matrix` が VST3/CLAP 両方で Fail（`seek_derived_positive` W100: expected `[1800]` / observed `[1796,1800]`）。原因は ruviform test fixture が exact f64 position を整数 adapter tick に再量子化する際の block 端またぎ二重発火であり、ruviform#1261 として起票した。synvelis 側のコード・oracle は変更していない。

`test-tim03-transport` は旧 evidence と同一 signature の既存 Fail（automation gain oracle が 1 block late を検出）であり、本 pin 更新とは無関係。

## lane evidence

全 canonical lane の machine-readable ledger は `lane-ledger.jsonl`。raw log/exit は `lane-logs/`。`evidence/sv127/tim03-s1-arbitrary-interior-scheduling/{clap,vst3}.jsonl` は s1 lane が新 head/pin で再生成した 35/35 pass rows であり、追跡対象の更新として残す。診断目的で ruviform cargo checkout と synvelis test file に一時加えた patch はすべて revert 済みであり、最終 lane log は pristine `b2526842` artifact で取得した。

## 残件

- `test-tim03-frame-boundary-matrix`: ruviform#1261 の fixture 対応待ち。oracle 緩和・synvelis 側 workaround は行わない。
- `test-tim03-transport`: 既存 Fail（旧 evidence から継続）。別 Issue 対象。
- PR #921 / Issue #127 には上記を反映して更新する。
