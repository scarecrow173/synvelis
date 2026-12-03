# TIM-03 capability matrix verification note

検証対象は origin/main `744a8528` を取り込んだ merge 後のコード SHA `569682baf2e44efb7723515fd9fed7678f5f7510` である。この記録と `matrix.jsonl` をコミットする evidence/docs コミットは測定対象の Rust コードを変更しない。以下は Windows x86_64 のローカル検証であり、Issue 全体や製品受入の判定ではない。統合検証は merge 後の対象 SHA に対する必須 CI 証拠で行う。

## 結果

`mise run test-tim03-capability-matrix` は exit 0、2 passed で完了し、`extract-matrix.mjs` も exit 0 で 24 row を `matrix.jsonl` へ抽出した。各 ABI は Pass 3 / Unsupported 7 / Unknown 1 / NotRun 1 である。RF#628 統合後の measured cell は次の通りである。

- `gain-single-offset-100`: 両 ABI で Pass / `FrameAccurateEvents`。`PcmFixture` provenance、fixture 由来 PCM16 WAV 入力、独立参照 `pcm_reference_block`、比較 `pcm_assert_eq`、Case Schema v1 `RunMetadata` を記録した。gain step 則自体は Synvelis 所有 oracle `synvelis.rf630.gain-step/v1` である。
- `instrument-timing`: 両 ABI で Pass / `FrameAccurateEvents`。RF#628 `MidiScenario`/`MidiCue` の固定 note-on を production MIDI clip pipeline と実 L1 `test_instrument` で測定し、onset output frame 612(cue frame 100 + L1 lookahead 512)、first sample ちょうど -1.0、`caller_supplied_transport_info == false`、`direct_endpoint_injection == false` を確認した。`RunMetadata` の level は headless lane に合わせて `os-l1` であり、expected/observed は比較可能な onset summary digest が一致する。

`fault-timing` の Pass は automation ledger の media frame 640、transport anchor 512、`call_start=1024`、`frame_offset=128`、expected physical frame 1152 の再構成に基づく。nonfatal mode effect は 2-block L1 lookahead 後の block granularity 観測であり、mode effect 自体の frame accuracy は主張しない。`full-fault-matrix` は error status が両 ABI で production surface から観測できず、VST3 bad_time tail も観測できないため Unsupported のままである。rt_alloc/invalid/permission_denied/abort/exit/hang/none と CLAP bad_time は dedicated fault isolation lane で実測した。

note_off/release(rf `#1127` 未 pin)、stateful timing、production scan/registry、detach receipt、same-plugin simultaneous ordering、GUI/EXT-L3/3OS/AudioLens cross-consumer は Pass と主張していない。

## canonical verification

| コマンド | exit | 結果 |
| --- | ---: | --- |
| `mise run test-tim03-capability-matrix` | 0 | 2 passed / 0 failed。24 row 抽出。 |
| `mise exec -- node evidence/sv127/tim03-capability-matrix/extract-matrix.mjs ...` | 0 | 行数、verdict 分布、RF#628 provenance、onset、non-injection、RunMetadata digest/level を照合。 |
| `mise run fmt-check` | 1 | workspace 全体 `cargo fmt --all -- --check` が Windows path length OS error 206 で起動失敗。既知の環境制約であり本 slice の範囲外。補助証拠として `cargo fmt -p synvelis-app -- --check` は exit 0。 |
| `mise run check synvelis-app` | 0 | Pass |
| `mise run lint synvelis-app` | 0 | Pass |
| `mise run test synvelis-app` | 0 | 551 passed / 0 failed |
| `mise run test synvelis-player` | 0 | 397 passed / 0 failed |
| `mise run test-tim03-production-transport` | 0 | 4 passed / 0 failed |
| `mise run test-tim03-instrument-transport` | 0 | 2 passed / 0 failed |
| `mise run test-tim03-l1` | 0 | 2 passed / 0 failed |
| `mise run test-tim03-frame-boundary-matrix` | 0 | 48 passed / 0 failed |
| `mise run test-tim03-automation-frame-matrix` | 0 | 2 passed / 0 failed |
| `mise run test-tim03-loop-automation-coexistence` | 0 | 2 passed / 0 failed |
| `mise run test-rt` | 0 | `rt_` filter で 184 passed / 0 failed |
| `mise run check-headless-deps` | 0 | Pass |
| `mise run check-ruviform-rev` | 0 | ruviform resolved revision `c6d87d1` を確認 |
| `mise exec -- prek run --all-files` | 0 | 全 hook Passed。 |
