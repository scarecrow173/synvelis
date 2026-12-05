# sv28 ruviform pin 8ed7cd7d diff review

- 記録日: 2026-12-05
- before pin: `29ee79587b4c80327e7a6532722a7a519a976c52`
- after pin / fixed target: `8ed7cd7dd8e5e42eb43fe9bc280ed77f1eabd677`
- freeze 方法: Worker 開始時に `git ls-remote https://github.com/scarecrow173/ruviform.git refs/heads/main` を実行し、返り値が fixed target full SHA と一致することを確認した。drift はなかった。
- synvelis base: `031cbc46cecb26fe9927901fd656f7ddf4eccbcb`（Worker 開始時の `git ls-remote origin refs/heads/main`、ローカル HEAD、Coordinator 指定 base snapshot が一致）
- open PR: `gh pr list --repo scarecrow173/synvelis --state open` は `[]`
- branch collision: remote `refs/heads/chore/28-ruviform-pin-8ed7cd7d` は `git ls-remote` で確認できなかった。
- 調査対象: sibling `G:/repositry/audio-products/ruviform` の read-only git object。ruviform 側 worktree には書き込まなかった。

## range の再計算

`29ee79587b4c80327e7a6532722a7a519a976c52..8ed7cd7dd8e5e42eb43fe9bc280ed77f1eabd677` は線形 29 commits だった。全 tree で 222 files changed, 49,028 insertions, 480 deletions。内訳は upstream evidence/docs/harness が大半で、`crates/` は 10 files / +3,555 / -124、`drivers/` は 8 files、`tools/virtual-audio-driver/` は 10 files、`.github/workflows/` は 2 files、upstream root `Cargo.lock` は 1 file。upstream `ui/` の TypeScript 差分は 0 件だった。

| commit | 分類 |
| --- | --- |
| `9a965005` fix(audio): upstream SysVAD endpoint contract の topology backlink 誤判定を修正 (#1161) | virtual driver/harness contract 修正 |
| `42e8310e` docs: reassess rf1118 closeout evidence (#1162) | upstream docs/evidence |
| `15a2d0ca` docs: index rf1118 closeout reassessment (#1163) | upstream docs index |
| `f9be4e9c` docs: reassess rf1034 closeout evidence (#1164) | upstream docs/evidence |
| `39671e87` docs: index rf1034 closeout reassessment (#1165) | upstream docs index |
| `c259c65b` docs: record rf1034 final ci confirmation (#1167) | upstream docs/evidence |
| `8f955b6e` test(audio): upstream SysVAD の Native WASAPI 比較を追加 (#1168) | virtual endpoint/native WASAPI harness |
| `f00be6fa` test(audio): xrun と device loss の注入・観測を追跡する (#1169) | fault trace/observability harness |
| `337b9a17` test(audio): device loss の endpoint 状態と HRESULT を記録する (#1170) | device-loss provenance harness |
| `334c1b0d` test(audio): device interface と PortCls の remove を相関する (#1172) | driver removal correlation harness |
| `ced89e58` test(audio): 仮想ドライバーの remove と STATUS_DEVICE_BUSY を相関する (#1173) | driver removal correlation harness |
| `0d798bd7` test(audio): PCM 転送と精度変換の独立 oracle を追加 (#1174) | ruviform-audio-test additive oracle |
| `53f3cb52` docs: reassess rf1118 closeout evidence after native and fault probes | upstream docs/evidence |
| `0883ab1d` test(driver): adapter lifetime attribution observability | virtual driver observability |
| `1895352e` docs(rf1118): device recreation の責務境界と次実装 slice の設計 | upstream design docs |
| `d9e1f896` test(rf1118): removal完了証拠を待ってからdeviceを再作成する | removal lifecycle harness |
| `7dce4ae1` test(va-driver): removal wait の strong evidence validation を記録する | removal lifecycle harness evidence |
| `e07d59ef` docs(va-driver): removal quiescence contract を再設計する | upstream design docs |
| `f8d6d7e5` test(driver): removal quiescence gate を lifecycle evidence で fail-closed 化する | removal lifecycle harness |
| `b50dd296` docs(midi): preserve hosted BLOOP probe evidence (#1183) | upstream MIDI evidence preservation |
| `9b9cf71e` test(audio): endian repacking oracle を追加 (#1184) | ruviform-audio-test additive oracle |
| `a7d36141` docs(audio): refresh rf251 virtual endpoint evidence (#1185) | upstream endpoint evidence |
| `f6e23580` test(driver): removal positive path harness evidence (#1187) | removal positive path harness evidence |
| `efe77dcc` docs(rf465): refresh legacy webview removal ledger (#1188) | upstream docs/evidence |
| `c808eff2` test(audio): float→integer PCM conversion oracle を追加 (#1189) | ruviform-audio-test additive oracle |
| `cdabcbfd` docs: index rf1118 removal positive path records (#1190) | upstream docs index |
| `37db4192` fix(audio): positive xrun injection を正式 Unsupported へ分類する (rf#1186) (#1192) | xrun positive injection classification harness |
| `eaf11aab` test(audio): pin no-position input provenance (#1193) | input provenance test/oracle |
| `8ed7cd7d` test(io-wav): WAV round-trip へ独立 PCM oracle を接続 (Refs #1171) (#1194) | ruviform-io-wav test-only oracle 接続 |

## Rust crate diff と公開 API

`crates/` の変更対象は次の 10 files に限定される。

- `crates/ruviform-audio-device/src/error.rs` +23/-1
- `crates/ruviform-audio-device/src/wasapi_input.rs` +188/-19
- `crates/ruviform-audio-device/tests/virtual_endpoint.rs` +435/-80
- `crates/ruviform-audio-test/src/oracle.rs` +583/-0
- `crates/ruviform-audio-test/src/pcm.rs` +102/-0
- `crates/ruviform-audio-test/tests/native_wasapi_clock_probe.rs` +34/-18
- `crates/ruviform-audio-test/tests/oracle.rs` +952/-0（新規）
- `crates/ruviform-audio-test/tests/pipeline_input.rs` +430/-4
- `crates/ruviform-io-wav/Cargo.toml` +5/-0
- `crates/ruviform-io-wav/tests/roundtrip.rs` +803/-2

`crates/*/src/*.rs` の diff で削除された `pub` 行は確認されなかった。追加された公開面は `ruviform-audio-test` の additive oracle/witness（`PcmWordWidth`、`PcmByteOrder`、`PcmIntegerFormat`、`pcm_assert_transparent_transfer`、`pcm_assert_endian_repacking`、`pcm_assert_f32_to_integer`、`pcm_assert_f64_to_integer`、`pcm_assert_f32_to_f64`、`pcm_assert_f64_to_f32`、`pcm_describe_f32_bits`、`pcm_describe_f64_bits`、`PCM_WITNESS_*`、`PCM_FLOAT_TO_INT_WITNESS_*` など）である。`ruviform-audio-device` の `fault_trace_enabled`/`fault_trace_time` は `pub(crate)` であり public API ではない。

## 項目別の影響分類

| 項目 | upstream 内容 | 本 slice の採否 | consumer 影響と証拠転用可否 |
| --- | --- | --- | --- |
| ruviform-audio-device `error.rs` | cpal error mapping の結果は変更せず、Windows + `real-device` feature かつ `RUVIFORM_FAULT_DEVICE_LOSS_TRACE=1` のときだけ mapping trace を stderr へ出す内部診断を追加 | 機能採用しない | mapping 自体の `DeviceError` 分岐は同じで、behavior 変更は env opt-in の診断出力に限定される。Synvelis の production optional dependency なので compile/lint 非回帰を `lint-recording-real-input` で実測する。endpoint acceptance や device-loss 検出能力の証拠には転用しない。 |
| ruviform-audio-device `wasapi_input.rs` | WASAPI capture packet loop に fault trace/provenance を追加。`GetNextPacketSize`/`GetBuffer`/`ReleaseBuffer` の HRESULT・frame 数・position/qpc を bounded buffer に記録し、worker 終了時に flush する。`real-device` feature + env opt-in 配下 | 機能採用しない | 既定では trace なしだが、feature 有効 compile 時の分岐・vtable 呼び出しが増える。実 device capture fault analysis の製品採用、state-capture quality 採用、regression count zero の証拠にはしない。compile/lint 影響だけを本 slice で見る。 |
| ruviform-audio-test `oracle.rs`/`pcm.rs` | transparent transfer、endian repacking、float→integer conversion、f32/f64 precision conversion、bit description、PCM witness constants の test-only 独立 oracle を additive 追加 | 製品テストへ移植しない | additive で既存公開 API の削除はない。Synvelis は `ruviform-audio-test` を dev dependency で使うため compile/test 非回帰は確認するが、新 oracle の意味論を Synvelis 製品受入へ接続しない。 |
| ruviform-io-wav `Cargo.toml`/`tests/roundtrip.rs` | WAV round-trip test が `ruviform-audio-test` oracle を使うように接続。`ruviform-audio-test` は dev-dependency。production `src/` は変更なし | test-only 変更として分類 | production WAV writer/reader 契約・dependency graph への直接変更はない。upstream lock の dev-dep 記録は consumer production graph に波及しない。Synvelis 側 export/playback の非回帰は既存 workspace lane で確認する。 |
| rf#1118 virtual driver/removal lifecycle | SysVAD topology backlink、driver removal quiescence、device recreation wait、adapter lifetime attribution、positive path evidence、PowerShell harness/ workflow 拡充 | consumer 採用しない | Synvelis endpoint acceptance、virtual endpoint regression zero、state-capture quality、device removal recovery 完了の証拠へ転用しない。upstream harness evidence/classification として記録する。 |
| rf#1186 positive xrun injection | non-notification allocation では suppression trigger が契約上成立しないため、特定完全一致条件の positive Fail を正式に `Unsupported` へ再分類する harness 判定を追加。production driver semantic は非変更 | 製品解釈へ反映しない | upstream が positive xrun injection の再現限界を分類した事実だけを記録する。Synvelis の xrun acceptance、endpoint 実走、device fault capability の Pass/Unsupported 判定へ転用しない。 |
| `virtual_endpoint.rs` / `native_wasapi_clock_probe.rs` / pipeline input tests | fault controller、endpoint observer、native WASAPI 比較、no-position provenance など upstream test harness を拡充 | consumer 採用しない | upstream harness の観測性向上であり、Synvelis real-device 受入や provisioned endpoint 証拠の代用ではない。 |
| docs closeout reassessment（rf#1034/rf#1118/rf#251/rf#465/BLOOP） | upstream docs/evidence の再評価・保全 | 対象外の upstream documentation | Synvelis 側 acceptance 完了や docs index 更新の根拠にしない。 |

## Synvelis dependency tree との交差

- `ruviform-audio-device` は `synvelis-recording` の optional production dependency（`real-device` feature）である。既定 workspace graph では無効だが、`mise run lint-recording-real-input` で feature 有効 compile/lint を確認する必要がある。
- `ruviform-audio-test` は `synvelis-recording` と `synvelis-app` の dev dependency、および upstream `ruviform-plugin-dock-test` 経由の test graph に入る。新規 oracle は additive なので既存テストの compile 非回帰を確認すればよく、consumer adoption は行わない。
- `ruviform-io-wav` は `synvelis-player` と `synvelis-render` の production dependency、および `synvelis-player` dev test に入る。upstream production source は非変更で、round-trip test のみ oracle 接続が増えた。
- range 内に `crates/ruviform-plugin-*` の diff はなく、wire protocol、TIM-03/TIM-04/PC-C4 fixture cdylib、runner contract の変更は確認されなかった。ただし 36 ruviform packages の rev が変わるため、runner/fixture/host を同一 locked graph から build できることを dedicated lane で確認する。
- upstream `ui/` TypeScript 差分は 0 件。Synvelis 側は vendor revision を target へ揃え、lock/vendor/frontend manifest の同一性だけを確認する。

## 判断

target range は upstream test harness、driver evidence、additive test oracle が中心で、public API breaking change は確認されなかった。consumer 側で新機能を採用する必要はない。一方、`ruviform-audio-device` は optional production dependency、`ruviform-io-wav` は production dependency、`ruviform-audio-test` は dev dependencyであり、36 package の rev bump により全 locked graph が再 build される。したがって adapter fix 不要かどうかは upstream diff の外形だけで判断せず、canonical lane の compile/lint/test 実測で確認する。最終採否と lane 結果は `sv28-ruviform-pin-8ed7cd7d-validation-summary.md` を正とする。

## post-target drift（最終確認）

canonical lane 完了後の最終確認で、ruviform upstream main は `46d2d1a646c73548bc8d131032f49d00cabd91b7` へ進んでいた。`8ed7cd7d..46d2d1a6` は `46d2d1a6 ci(consumer-verify): Synvelis OBS非干渉oracleをcanonical wiringへ接続 (#1195)` 1 commitで、`crates/` 配下 source diff は 0 filesだった。差分は `.github/workflows/consumer-verify.yml`、workflow contract test、rf#281 docs/evidence に限られる。Coordinator は crate source に意味的影響がなく、consumer 間で pin を揃える利点があるため fixed target `8ed7cd7d` のまま PR 作成する判断を返した。本 slice は upstream drift を取り込まず、次回 pin bump で `46d2d1a6` 以降を target にする。
