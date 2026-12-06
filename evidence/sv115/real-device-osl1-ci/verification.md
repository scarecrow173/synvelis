# sv#115 real-device OS-L1 CI wiring — verification evidence

本 evidence は、`real-device` feature の compile/headless OS-L1 laneを既存 CI へ配線した slice の検証記録である。local Windows の結果、branch CI、merge 後 main/Daily CI を区別する。local Pass を 3OS CI Pass や統合受入へ転用しない。

## 対象と環境

| 項目 | 値 |
| --- | --- |
| 対象 Issue | `scarecrow173/synvelis#115` |
| branch | `test/115-real-device-osl1-ci` |
| merged origin/main SHA | `64793031a1618494324113cff0cc26e203cdf94d` |
| local validation tree | merge commit `5005330fbc82752fc9e36e5cd736596342c3100d`（evidence-only commit 前の code tree） |
| local OS | Windows 11 x86_64（MINGW64、10.0.26300） |
| local toolchain | rustc 1.99.1（58cf8f9c3 2026-10-13） |
| ruviform pin | `437aaa8a`（`Cargo.lock` の解決 revision） |
| 記録日 | 2026-12-06 |

## 実装した lane

`mise run test-recording-real-device-headless` は次の 3 段を 1 つの canonical入口へ束ねる。

1. `cargo check -p synvelis-recording --all-targets --locked --features real-device`。
2. `cargo test -p synvelis-recording --locked --features real-device --test real_input -- --list --skip 'real_lane::'` の `: test$` 行を数える非空 guard。
3. `cargo test -p synvelis-recording --locked --features real-device --test real_input`。

guard が `real_lane::` を skip するのは、ignored hardware test を count から外すためである。test 実行には `--ignored` と `--include-ignored` を付けない。出力に ignored test 名が出ても、それらは実行されていない。

## 正規検証

| command | OS | exit code | verdict | 記録 |
| --- | --- | ---: | --- | --- |
| `mise run lint-actions` | Windows | 0 | Pass | actionlint pass |
| `mise run fmt-check` | Windows | 1 | InfrastructureFailure | `cargo fmt --all -- --check` の起動が `ファイル名または拡張子が長すぎます。 (os error 206)` で失敗した。file 単位の formatting verdict へ到達していない。product defect や fmt Pass と混同しない |
| `mise run test-recording-real-device-headless` | Windows | 0 | Pass | merge 後 tree で compile exit 0、guard count 5、headless test 5 passed / 10 ignored。ignored hardware lane は実行していない |
| `mise run check synvelis-recording --features real-device` | Windows | 0 | Pass | merge 後 tree で `cargo check --locked --all-targets -p synvelis-recording --features real-device` pass |
| `mise run lint-recording-real-input` | Windows | 0 | Pass | merge 後 tree で clippy `-D warnings` pass。本 lane は opt-in lint であり、CI job/leg は追加していない |
| `mise run test synvelis-recording --features real-device` | Windows | 0 | Pass | merge 後 tree で package test pass。`real_lane::` hardware test と provisioned virtual endpoint test は ignored のまま実行されていない |
| `mise run test-ci-summary` | Windows | 0 | Pass | node:test 39 passed |
| `mise exec -- prek run --files <changed files>` | Windows | 1 → 修正後 0、merge 後最終 0 | Pass（修正後） | 初回は `end-of-file-fixer` が ledger の末尾改行を修正して exit 1。修正後の再実行と merge 後最終実行で全 hook pass。actionlint hook も pass |

補助証拠として、canonical task 作成前に `mise exec -- cargo test -p synvelis-recording --locked --features real-device --test real_input -- --list --skip 'real_lane::'` を実行した。exit code 0で、headless test 5 件だけが列挙された。これは guard 方式の確認であり、canonical validation は上表の mise task である。`fmt-check` の切り分けとして direct cargo の `cargo fmt -p synvelis-recording -- --check` と `cargo fmt -p synvelis-app -- --check` は merge 後 tree で exit 0 だったが、`cargo fmt --all -- --check` は同じ Windows host で os error 206 のままである。direct cargo の結果は補助証拠であり、canonical `mise run fmt-check` の InfrastructureFailure を Pass に読み替えない。

## guard の観測

`--list --skip 'real_lane::'` の出力は次の 5 件だった。

- `negotiate_prefers_f32_default_format`
- `negotiated_config_drives_adapter_end_to_end`
- `real_input_config_uses_default_buffer_size`
- `select_f32_prefers_stereo_then_48k`
- `select_f32_rejects_unusable_ranges`

同じ test binaryの非 ignored 実行は 5 passed / 10 ignored だった。10 ignored は `real_lane::` 配下の hardware lane であり、実行されていない。guard の count 5 は ignored hardware lane を数えた結果ではない。

## CI wiring

`.github/workflows/ci.yml` の既存 `verify`（ubuntu/windows matrix）と `verify-macos` に、step id `test-recording-real-device-headless` を追加した。両 job の lane evidence table に `real-device headless` 行を追加した。新規 workflow、job、leg は追加していない。

ubuntu leg では、既存 Linux dependency install が `libxkbcommon-dev` / `libxkbcommon-x11-dev` を保持したまま `libasound2-dev` も install する。追加した system package は cpal/ALSA compile のための `libasound2-dev` だけである。

## branch CI / Daily CI の責務

本ファイル作成時点では branch CI は未実行である。push 後に branch target SHA で `ci.yml` を dispatch し、run ID、SHA、ubuntu/windows/macOS leg、step outcome を PR 本文 `## Verification` に記録する。merge 後 main target SHA の最終証拠は既存 Daily CI が担い、Coordinator が収集する integration gate とする。

## Pass を主張しない範囲

- open-stream typed invalidation。現行 virtual endpoint architecture では正式 Unsupported。
- positive overflow injection。rf#1186 で正式 Unsupported。
- Ruviform fault-case harness の eject、`Invoke-FaultCases.ps1`、virtual device-loss/fault harness。
- physical Audient iD4、device permission、物理 USB/eject、実 ADC/DAC 特性。
- Ruviform virtual endpoint provisioningと GUI Option B。
- PR #884 baseline EXT-L3 Pass の current-pin exact 化。run `47554629382` は pin `543dced72218c93df510896a618024fe4eb80748` / Synvelis SHA `54e69eb73f263caf412e4e5b37c08f2482693d78` の baseline Passである。
- merge 後 main target SHA の CI Pass。
