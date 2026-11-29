# TIM-03 dedicated fault isolation の実 ABI 検証

Windows の production composition/routing/control 経路で、Ruviform の実 VST3/CLAP `test_fault` を dedicated out-of-process isolation に置き、fault chain の crash/hang が親 process と独立 gain chain の PCM を壊さないことを検証した。fault arming は本番 project/automation/control surface だけを通し、直接 endpoint injection、runner bypass、caller-supplied `TransportInfo`、child argv/env による武装は使っていない。Refs #127。

## 検証対象

- テスト実装 SHA: `4593940c99f535700638b39167d868821773bae2`（base `origin/main` `5f8e6a271870344f186e9b0de958c035f6a8b3eb`）
- Ruviform の `Cargo.lock` 解決 SHA: `511e1a7944c35797942ba065c092b9263067c48a`
- 実行環境: Windows 11 Pro、version `10.0.26300`、build `26300`、x86_64。Rust `1.99.1`、`x86_64-pc-windows-msvc`
- Dispatch run id: `run_e9e66b833704`
- 正規実行コマンド: `mise run test-tim03-fault-isolation`

対象は `synvelis-app` integration test `tim03_l1_fault_isolation` の 6 件である。VST3/CLAP それぞれで baseline `none`、crash 代表 `abort`、liveness 代表 `hang` を実行し、全件 `--ignored` gate を明示的に外して実走した。zero test、全 ignored、filter mismatch、artifact missing は合格にしていない。

## topology と fault arming

各ケースは 2 本の独立 track strip を使う。fault processor には clip/input material を与えず、gain processor には独立した constant stereo clip を与える。観測は master mix だけだが、fault chain には定義済み入力がないため、master の defined PCM は独立に計算できる gain-chain 出力だけになる。直列接続はしていない。

fault 値は upstream descriptor の authoritative な plain range `[0.0, 9.0]` から normalized へ変換し、`ParamId(0)` の automation target に書いた。`abort` は unit band 内の代表値 plain `1.5` / normalized `0.16666666666666666`、`hang` は plain `3.5` / normalized `0.3888888888888889`、baseline は `0.0` / `0.0` である。境界値では mode が偶然変わり得る値を避けた。

arming は `ProjectOp::AddParameterTarget`、`AddAutomationLane`、`WriteAutomationRegion` を通し、`SessionRoutingEngine::control_apply_transport` の automation tick で dispatch した。media frame `640` と call/frame-offset から期待物理 frame `1152` を独立に計算し、control ledger は `evaluated=2`、`events=2`、`dispatch_errors=0`、`stale=false` を記録した。baseline `none` も同じ production arming path を通し、typed failure が発生しないことを確認した。fake plugin や headless-only pass を production real ABI pass に昇格していない。

## 判定結果

dedicated row では、fault 後も親 test process が生存し、post-fault `control_apply_transport(gain, Play)` が bounded time で返り、teardown も bounded であった。independent gain chain の期待 PCM は input 左 `+0.25` / 右 `-0.25`、gain plain `0.75` から独立に計算した左 `+0.1875` / 右 `-0.1875` である。2 ブロックの L1 lookahead と 1 ブロックの遷移を除外し、fault 適用後区間の block 3–5 を判定した。全サンプル比較ではなく deterministic stereo 値の block 分類だが、wrong output、parent death、silent pass は全件で否定された。

| format | fault | verdict | typed failure | matching blocks | teardown ms | RT proxy max engine us/block | post-fault control us |
| --- | --- | --- | --- | --- | ---: | ---: | ---: |
| CLAP | none | Pass | なし | 3,4,5 | 26 | 1048 | 85 |
| CLAP | abort | Pass | `HostNotification::InstanceFailed`, cause `Transport`, child exit `-1073740791` | 3,4,5 | 23 | 942 | 95 |
| CLAP | hang | Pass | `HostNotification::InstanceFailed`, cause `Timeout`, command timeout `500ms` | 3,4,5 | 18 | 1270 | 114 |
| VST3 | none | Pass | なし | 3,4,5 | 20 | 1200 | 78 |
| VST3 | abort | Pass | `HostNotification::InstanceFailed`, cause `Transport`, child exit `-1073740791` | 3,4,5 | 11 | 921 | 86 |
| VST3 | hang | Pass | `HostNotification::InstanceFailed`, cause `Timeout`, command timeout `500ms` | 3,4,5 | 17 | 749 | 101 |

`abort` の待機は typed notification に限定し、CLAP は 938ms / timeout 1500ms、VST3 は 53ms / timeout 1500ms で収束した。`hang` は production report drain である `SessionRoutingEngine::control_drain_reports` を通じて typed timeout を観測し、direct endpoint/state endpoint は使わなかった。CLAP は 95ms / timeout 1000ms、VST3 は 15ms / timeout 1000ms で `Timeout` に収束し、report drain 自体は約 503–504ms で bounded に返った。

RT proxy wall-clock budget は 1 block あたり 100000us、teardown budget は 3000ms で、上記の実測はいずれも大きな margin で内側にある。これは bounded headless proxy evidence であり、TIM-03 全体の最終 RT certification ではない。

## artifact / hash evidence

[JSONL](tim03-l1-fault-isolation.jsonl) の各 dedicated row に、runner executable、resolved fixture、staged fixture の path と SHA-256、`runner_fixture_staging_hash_match=true` を記録した。runner/fixture mismatch、stale staged artifact、artifact missing、skip は fail-closed であり、今回は発生していない。環境変数による fixture 差し替えではなく、runner build 後の canonical artifact layout を使った。

## bundled capability boundary

bundled isolation は shared child process 上で fan-out するため、dedicated isolation の証拠に昇格できない capability boundary である。この slice では optional bundled abort row を実行せず、VST3/CLAP の `*-bundled-abort` を JSONL で `NotRun` として分離記録した。これは dedicated fault isolation の失敗ではなく、non-isolated capability boundary を dedicated pass と混同しないための正直な分類である。

## canonical verification

| # | canonical command | exit | verdict / evidence |
| ---: | --- | ---: | --- |
| 1 | `mise run fmt-check` | 1 | InfrastructureFailure; Windows path-length rustfmt invocation failed with os error 206 before package formatting could be assessed; canonical failure is not replaced by package fmt |
| 2 | `mise run check synvelis-app` | 0 | Pass |
| 3 | `mise run lint synvelis-app` | 0 | Pass |
| 4 | `mise run test synvelis-app` | 0 | Pass; 496 passed, 0 failed, 24 artifact-dependent ignored |
| 5 | `mise run test-tim03-fault-isolation` | 0 | Pass; 6 passed, 0 failed, 0 ignored |
| 6 | `mise run test-tim03-l1` | 0 | Pass; 2 passed, 0 failed, 0 ignored |
| 7 | `mise run test-tim03-transport` | 0 | Pass; 4 passed, 0 failed, 0 ignored |
| 8 | `mise run test-pc-c4-l1` | 0 | Pass; 4 passed across two test binaries, 0 failed, 0 ignored |
| 9 | `mise run test-rt` | 0 | Pass; 178 passed, 0 failed, 8 ignored |
| 10 | `mise run check-headless-deps` | 0 | Pass; no GUI framework deps in 12 headless crates |
| 11 | `mise run check-ruviform-rev` | 1 | Fail; ignored ui vendor generated artifact REV 20a24a66ee90f4d462224391e78c10c93f4f31ba != lockfile 511e1a7944c35797942ba065c092b9263067c48a; sync-ui-deps touches lease-prohibited ui/vendor/ruviform and was not performed |
| 12 | `mise exec -- prek run --all-files` | 0 | Pass; all hooks passed |

補助証拠（canonical = mise ではない）として `mise exec -- cargo fmt -p synvelis-app -- --check` は exit 0 で Pass だった。これは canonical `fmt-check` の失敗を代替・上書きしない。

## 未実施と判定範囲

- `check-full`、`lint-full`、`test-full`、`build-full`、`verify-full`、Feature Matrix、MSRV、3OS 横断、長時間回帰は本 slice の canonical verification に含めず `NotRun` とする。
- macOS/Linux runtime、Windows GUI-L2、EXT-L3、AudioLens cross-consumer evidence、TIM-04 state quality、upstream fault contract の再検証、production interior scheduling、precision certification、restart/recovery UX は `NotRun` / 範囲外であり、Pass と主張しない。
- `error`、`rt_alloc`、`bad_time`、`invalid`、`permission-denied`、全 fault mode matrix、state save/restore、permission/corruption matrix は対象外である。
- ローカル実行は変更範囲の検証であり、統合検証は merge 後の対象 SHA に対する CI 証拠で確認する。ローカル headless Pass を integration acceptance に昇格しない。
