# sv28 ruviform pin 8ed7cd7d consumer impact classification

- 記録日: 2026-12-05
- before pin: `29ee79587b4c80327e7a6532722a7a519a976c52`
- after pin: `8ed7cd7dd8e5e42eb43fe9bc280ed77f1eabd677`
- 対象 range: `29ee79587b4c80327e7a6532722a7a519a976c52..8ed7cd7dd8e5e42eb43fe9bc280ed77f1eabd677`

## dependency boundary

| upstream crate | Synvelis での位置付け | range 内差分 | consumer impact 分類 |
| --- | --- | --- | --- |
| `ruviform-audio-device` | `synvelis-recording` の optional production dependency（`real-device` feature）。`src/real_input.rs` は `default_host` を re-export し、host/device negotiation を行う | `error.rs` +23/-1、`wasapi_input.rs` +188/-19。いずれも Windows + `real-device` feature 配下の fault trace/provenance。公開 `pub` item の削除なし | compile/lint 影響の中心。error mapping 分岐は変わらず、trace は `RUVIFORM_FAULT_DEVICE_LOSS_TRACE=1` opt-in。adapter fix が不要かは `lint-recording-real-input` と workspace lane の実測で判断する。実 device/pass acceptance には転用しない |
| `ruviform-audio-test` | `synvelis-recording` / `synvelis-app` の dev dependency。既存テストは `PcmFixture`、`pcm_reference_block`、`pcm_assert_eq`、clock/backend/metadata/MIDI test primitives を利用する | `oracle.rs` +583/-0、`pcm.rs` +102/-0、tests 追加/更新。新規 oracle と witness は additive | 既存利用 API の削除はない。新規 oracle の製品テスト移植は行わない。dev graph compile/test 非回帰のみを確認する |
| `ruviform-io-wav` | `synvelis-player` / `synvelis-render` の production dependency。WAV export/reopen path で利用する | production `src/` 差分なし。`Cargo.toml` に dev-dep 追加、`tests/roundtrip.rs` で oracle 接続 | production WAV 書き出し/読み込み契約の upstream 変更なし。test-only 変更として分類し、Synvelis 側の既存 export/playback/headless lane 非回帰で裏付ける |
| `ruviform-plugin-*` / TIM runner fixture | TIM-03/TIM-04/PC-C4 の host、runner、fixture cdylib graph | range 内に `crates/ruviform-plugin-*` diff なし。wire protocol/fixture contract 変更なし | 契約変更は確認されないが、36 package rev bump により全 artifact が再 build される。dedicated lane で protocol mismatch/fixture build failure がないことを確認する |
| virtual audio driver / PowerShell harness / workflow | upstream rf#1118/rf#1186/rf#251 の driver・endpoint・fault harness | `drivers/` 8 files、`tools/virtual-audio-driver/` 10 files、workflow 2 files | Synvelis consumer implementation へ接続しない。endpoint acceptance、regression count zero、state-capture quality、positive xrun injection 成立/Unsupported の製品判定へ転用しない |
| `ruviform-ui*` | `ui/vendor/ruviform` と frontend manifest 経由で rev 整合を取る | upstream `ui/` TypeScript 差分 0 件 | 機能差分なし。lock/vendor/manifest の revision 一致だけを確認する |

## adapter fix 判定の境界

diff review では公開 `pub` item の削除を確認しなかった。`ruviform-audio-device` の新規関数は `pub(crate)`、`ruviform-audio-test` の新規公開 API は additive、`ruviform-io-wav` production source は非変更である。したがって探索上は adapter fix 不要と評価できるが、この評価は lane 実測の根拠なしには採用しない。最終判定は `mise run verify-full`、`mise run lint-recording-real-input`、TIM/UI/native/gpui lane の exit code と失敗有無を `sv28-ruviform-pin-8ed7cd7d-validation-summary.md` に記録して確定する。

## 採用しない seam

- ruviform-audio-test の PCM transfer/精度変換/endian repacking/float→integer/no-position provenance oracle を Synvelis 製品テストへ移植しない。
- `wasapi_input.rs` fault trace/provenance を使う製品機能を実装しない。
- state-capture quality を upstream harness evidence から採用しない。
- rf#1118 virtual driver removal lifecycle evidence を endpoint acceptance や regression count zero の証拠にしない。
- rf#1186 positive xrun injection の `Unsupported` 再分類を Synvelis acceptance の verdict 変更へ使わない。
- cross-consumer exact tuple、consumer-verify exact run、AudioLens pin、実 GUI/実 device/provisioned endpoint acceptance はこの slice の完了条件にしない。

## wire/fixture contract

range 内に `crates/ruviform-plugin-*`、wire protocol、TIM fixture cdylib、runner contract の差分はなかった。このため consumer adaptation は不要と分類するが、artifact-dependent lane の skip を Pass にせず、dedicated mise lane が fixture/runner を build してテストを実行したことを確認する。lane 実測結果、実行 test 数、ignored 数、evidence JSON の有無は validation summary に記録する。
