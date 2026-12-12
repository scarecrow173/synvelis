# RCD-01 Virtual L1 Oracle — Case Matrix (synvelis#115)

Issue `scarecrow173/synvelis#115`（RCD-01 実 Audio Device 録音統合）の
Required case を、検証 lane 別に分類する matrix。本 slice（Option A —
synthetic-L1 最終 Oracle の確立）が閉じるのは **synthetic-L1** と
**Evidence/Case Matrix** のみ。Issue は rf#629 仮想 endpoint EXT-L3・
physical・GUI（Option B）の gate が残るため **open 継続**。

> **2026-11-15 更新（rf#628-fixture consumer oracle slice）**:
> pinned ruviform が `ac10a2f7` → `abb9f372`（`ruviform-audio-test`
> `pipeline/` 収録済み最新 main）へ更新され、`rf#628-fixture` 列の
> deterministic fixture lane が `tests/rf628_oracle.rs` /
> `tests/rf628_oracle_rt_alloc.rs` で実測 Pass となった。各 cell の
> Pass は **deterministic-backend headless lane のみ**を意味し、
> real OS audio・GUI・physical・rf#629 の verdict を変更しない。
> 詳細は `issue-115-rf628-consumer-oracle-verification.md` と
> `rcd-01-virtual-l1-oracle-ledger.md` を参照。
>
> **2026-11-16 更新（record-after-recovery residual gap closure
> slice）**: 同 lane の残 gap 2 件を `tests/rf628_oracle.rs` の
> test 追加のみで閉じた — SV-7 `rf628_open_fault_recovery_
> commit_reload`（open-fault re-open 後の record/commit/reload
> E2E）と SV-8 `rf628_stereo_device_two_mono_taps_commit_reload`
> （literal stereo→2mono tap）。詳細は
> `issue-115-rf628-record-after-recovery-verification.md` を参照。

> **2026-11-25 更新（consumer virtual-WASAPI EXT-L3 harness slice）**:
> `tests/virtual_endpoint.rs` に Ruviform Cable Input/Output を対象とする
> consumer virtual endpoint harness が実装され、fail-closed NotRun、
> pure matcher/metadata tests、production Recorder commit→save→reload
> 経路、marker/RMS + journal/digest oracle が追加された。upstream
> ruviform#1001 / PR #1008（merge `f332e462`）では SysVAD 派生
> `Ruviform Cable Input/Output` の install→実 WASAPI render→capture
> round-trip が GitHub-hosted Windows で Pass 済みである。一方、本 slice
> を実行した開発 host には Ruviform virtual endpoint pair が provisioning
> されておらず、Synvelis consumer EXT-L3 lane は `result=not-run` /
> `NOT_PROVISIONED` を実測した（exit 0、Pass ではない）。詳細は
> `issue-115-virtual-endpoint-verification.md`。したがって matrix 内の
> rf#629/仮想 endpoint EXT-L3 verdict は NotRun のままであり、
> upstream base round-trip の Pass と consumer harness 実走を混同しない。

> **2026-11-25 更新（headless fault closeout slice）**: pinned ruviform
> `543dced7` の `StreamFault::Cancellation` / `StreamFault::Error` を使い、
> `rf628_backend_cancellation_failstop_verified_prefix` と
> `rf628_backend_queue_full_error_failstop_verified_prefix` を deterministic-
> backend headless lane で実測 Pass とした。backend 由来
> `DeviceError::Backend("cancelled")` / `Backend("queue_full")` は input
> error-mapping boundary で `FAULT_INPUT_DISCONTINUITY` に分類される。
> これらは product-level user cancel、physical device、GUI、virtual endpoint
> EXT-L3 の verdict を変更しない。詳細は
> `headless-fault-closeout/verification.md` を参照。
>
> **2026-11-16 更新（GUI Option B headless wire slice）**:
> `synvelis#114` の `sv114-gui-option-b-recorder-wire` slice で
> `synvelis-app` 層の Recorder command/UI wire の **headless lane**
> が実装・実測された（`syn.recorder.*` lifecycle ops・fake
> `Device`/`InputStream` E2E・capabilities/close_veto/
> recording_info の実態一致）。証拠は `evidence/sv114/
> recorder-wire-option-b-headless.md`。これは headless
> fake-device wire の Pass であり、GUI（Option B）列が表す
> EXT-L3/GUI-L2（実 device 列挙・実 GPUI Window・実 audio
> hardware）の verdict は一切変更しない — 各 cell の NotRun を
> 維持する。


> **2026-12-06 更新（real-device OS-L1 CI wiring / evidence reconcile
> slice）**: `mise run test-recording-real-device-headless` を canonical
> lane として追加し、既存 `ci.yml` の `verify`（ubuntu/windows）と
> `verify-macos` に接続した。この lane は `real-device` feature の
> compile と `tests/real_input.rs` headless 部だけを対象にし、
> `real_lane::` 配下の ignored hardware test を実行しない。PR #884 /
> run `47554629382` は pin `543dced72218c93df510896a618024fe4eb80748` /
> Synvelis SHA `54e69eb73f263caf412e4e5b37c08f2482693d78` の Windows
> virtual endpoint EXT-L3 baseline Pass として記録する。探索時点の
> current pin `437aaa8a` に対する exact Pass ではない。open-stream typed
> invalidation と positive overflow injection は正式 Unsupported のまま
> であり、device recreation + re-enumeration + manual clean reopen の
> Pass を typed invalidation Pass に読み替えない。

## 分類 vocabulary

- **synthetic-L1**: fake port oracle（`MockPcm` 非依存の独立
  `oracle_sample` generator + scripted `OracleInputDevice`/
  `OracleInputStream`）による headless 実測 lane。本 slice の主題。
- **rf#628-fixture variant**: `scarecrow173/ruviform#628`
  （RF-VTEST-01 deterministic test runtime）の固定 PCM/Clock fixture を
  使う派生 case。pinned ruviform `abb9f372` に fixture 収録済み
  （`ruviform-audio-test`）。consumer oracle slice で実測。
- **consumer virtual endpoint EXT-L3**: OS が列挙・Open できる
  Ruviform 仮想 WASAPI endpoint → 本番 Callback → Synvelis Recorder を
  通す EXT-L3 case。upstream ruviform#1001 の base round-trip Pass と、
  Synvelis consumer harness の provisioning/実走状態は分離する。
- **real-device OS-L1 compile/headless**: `real-device` feature 付き
  compile と、`tests/real_input.rs` の非 ignored headless test を検証する
  lane。hardware lane、physical device、virtual endpoint EXT-L3、GUI は
  対象外。表内の `NotApplicable` はその case をこの lane が判定しないことを示す。
- **physical**: 物理 Audio Device（Audient iD4 等）の実機検証。
- **GUI（Option B）**: `synvelis-app` 層の Recorder command/UI wire
  （EXT-L3/GUI-L2）。headless fake-device wire lane は
  `sv114-gui-option-b-recorder-wire` slice で実装済み
  （`evidence/sv114/recorder-wire-option-b-headless.md`）だが、
  本列が表す EXT-L3/GUI-L2 verdict は変更しない。

## Required case × lane matrix

| Required case（Issue 受入条件） | synthetic-L1（本 slice） | rf#628-fixture | consumer virtual endpoint EXT-L3 | real-device OS-L1 compile/headless（本 slice） | physical | GUI（Option B） |
| --- | --- | --- | --- | --- | --- | --- |
| 独立 PCM oracle（`MockPcm` 非依存 generator で sample/byte 検算） | **Pass**（`oracle_sample` + emission-log + golden const） | **Pass**（`pcm_reference_block` — `PcmFixture::fill` 非依存の独立再実装 + `pcm_assert_eq`） | NotRun（bit/sample oracle 未実施。baseline EXT-L3 は marker/RMS scope） | NotApplicable | NotRequired | NotRun |
| E2E byte/sample fidelity（mono/stereo/multichannel、commit→reload→digest resolve→bitwise 照合） | **Pass**（`oracle_stereo_identity`/`oracle_multichannel_identity`） | **Pass**（`rf628_stereo_scenario_commit_reload`/`rf628_multichannel_two_mono_taps_commit_reload`） | NotRun（bitwise capture fidelity 未実施。baseline EXT-L3 は digest chain + marker/RMS scope） | NotApplicable | NotRequired | NotRun |
| Multi-track (i): 1 stereo → 2 mono tap 別 stream・別 staging media 分離 | **Pass**（`oracle_stereo_device_two_mono_taps`） | **Pass**（`rf628_multichannel_two_mono_taps_commit_reload`（4ch→mono(1)/mono(3)）+ `rf628_stereo_device_two_mono_taps_commit_reload`（literal stereo→mono(0)/mono(1)、2026-11-16 追加）— 両構成を網羅） | **Pass**（baseline pin `543dced7` / run `47554629382` / SHA `54e69eb73f263caf412e4e5b37c08f2482693d78` の stereo→2 mono scope） | NotApplicable | NotRequired | NotRun |
| Multi-track (ii): same-clock 2 device が別 stream に別 seed PCM | **Pass**（`oracle_two_devices_same_clock`） | **Pass**（`rf628_two_devices_same_clock_commit_reload` + 別 domain rejection） | NotRun | NotApplicable | NotRequired | NotRun |
| `verified_sha256` 独立再計算照合（`sha2`、journaled verified prefix） | **Pass**（全 fidelity/fault case で pin） | **Pass**（全 commit/reload case で `sha2` 再計算照合） | **Pass**（baseline pin `543dced7` scopeで `verified_sha256` を独立再計算照合） | NotApplicable | NotRequired | NotRun |
| Fault: input drop/rate change/device loss/internal queue full → fail-stop → verified prefix + recoverable 分類 | **Pass**（`fake_input_drop_fails_stop_and_preserves_verified_prefix`/`fake_clock_epoch_change_fails_stop`/`fake_sample_rate_change_fails_stop`/`fake_device_disconnect_fails_stop`/`fake_rt_queue_full_fails_stop`/`fake_filled_queue_full_fails_stop`。internal SPSC queue full は backend queue full と別系統） | **Pass**（scenario gap/`FramePosition`/`ClockDiscontinuity`/vanish + 本 slice の cancellation/backend queue_full で verified prefix + recoverable 分類） | NotRun（virtual endpoint fault injection 未実施） | NotApplicable | NotRequired | NotRun |
| Fault: stream cancellation（data callback skip、`Backend("cancelled")`、invalidation、cancel 直前 verified prefix） | NotRun（synthetic-L1 では未注入） | **Pass**（`rf628_backend_cancellation_failstop_verified_prefix`、2026-11-25 追加） | NotRun | NotApplicable | NotRequired | NotRun |
| Fault: backend/RT-style `Backend("queue_full")`（internal SPSC queue full とは別系統） | NotRun（synthetic-L1 では未注入） | **Pass**（`rf628_backend_queue_full_error_failstop_verified_prefix`、2026-11-25 追加） | NotRun | NotApplicable | NotRequired | NotRun |
| Open fault → defined rejection → clear → re-open → record/commit/reload（Recovery/安全停止） | NotRun（本 slice 対象外 — 別 slice/Issue） | **Pass**（`rf628_open_fault_rejected_then_recovers`（rejection→re-open）+ `rf628_open_fault_recovery_commit_reload`（re-open 後 record→commit→save→reload E2E、2026-11-16 追加）） | NotRun | NotApplicable | NotRequired | NotRun |
| Punch/Loop/Arm/Monitor・block 途中 frame 境界の一意性、Raw vs Software Monitor 非混入 | **Pass**（headless 既存 coverage: `fake_punch_boundaries_are_sample_exact`/`fake_punch_in_loop_pass_boundaries_are_sample_exact`/`fake_loop_gate_records_each_pass`/`fake_arm_off_monitor_on_creates_no_writer_and_no_media`/`fake_monitor_on_does_not_alter_raw_pcm`、`monitor_probe_*`、`raw_capture_bytes_are_identical_across_monitor_states`、`session_monitor_routes_track_gate_and_raw_stays_gated`。RCD-03 記録 `docs/evidence/recording.md` を参照） | NotRun（rf#628 fixture 経路では未結合） | NotRun | NotApplicable | NotRequired | NotRun |
| Windows/macOS/Linux 既存 CI Native Build/Link・Recording/RT/Project/WAV・必要 real-device Feature compile/headless | NotRun（CI lane — merge 後対象 SHA の CI 証拠で確認） | NotRun | NotRun | NotRun（3OS branch CI。canonical lane wiring済み、local Windows Pass） | NotRequired | NotRun |
| Windows GUI-L2/EXT-L3（仮想 WASAPI endpoint → 本番 Callback → Synvelis 独立 oracle 照合） | NotRun | NotRun | **Pass**（baseline pin `543dced7` / run `47554629382` の Recorder round-trip scopeのみ） | NotApplicable | NotRequired | NotRun |
| macOS/Linux L1（Native Build/Link・Headless/RT/必要 Feature を既存 CI 同 SHA で検証） | NotRun（CI lane） | NotRun | NotRun | NotRun（macOS/Linux branch CI。canonical lane wiring済み） | NotRequired | NotRun |
| OS/機能別 Evidence（実測/NotRun/Fail/NotRequired を混同しない） | **Pass**（本 ledger + case matrix で分類記録） | **Pass**（`issue-115-rf628-consumer-oracle-verification.md` で分類記録） | **Pass**（baseline scopeと残りの NotRun/Unsupported を区別して記録） | Pass（local evidence。3OS CI証拠は別途記録） | NotRequired | NotRun |

## 補助 lane（本 slice で実行・記録）

| Lane | Status | Note |
| --- | --- | --- |
| `mise run test-recording-real-input` | Pass（構造検証） | opt-in HW lane を実行。Audient iD4（WASAPI）で 10/10 pass。real PCM 内容の deterministic oracle 検証は不能のため structural verification が Pass 権威（`real_deterministic_pcm_source_records_not_run` が NotRun を記録）。oracle-grade PCM fidelity は synthetic-L1 lane のみ |
| `mise run test-recording-real-device-headless` | Pass（local Windows） | 本 slice で追加した canonical OS-L1 lane。compile、guard（headless 5 件）、headless test（5 passed / 10 ignored）を実測。branch CI と merge 後 Daily CI の target-SHA 証拠とは分離する |
| canonical blob publish 脚 | Deferred | `synvelis-player` 管轄。既存証拠 `crates/synvelis-player/tests/rcd02_blob_digest.rs`・`evidence/sv116/rcd-02-blob-sha256-ledger.md` を参照。本 slice で Pass 転用しない。digest adoption 契約の範囲で raw fold digest → staging media verified prefix bytes を解決する方式を採用 |

## 正直記録の原則

- synthetic-L1 と rf#628-fixture の Pass は **headless deterministic
  lane のみ**を意味し、real OS audio-device capture・real WASAPI
  callback・real GUI・other-OS filesystem 挙動・product acceptance
  を一切含意しない。
- rf#628-fixture variant は pinned ruviform `abb9f372` の
  `ruviform-audio-test` により consumer oracle slice で実測 Pass
  （deterministic-backend lane）。consumer virtual endpoint EXT-L3 は
  PR #884 / run `47554629382` で baseline Pass を観測したが、対象は
  pin `543dced72218c93df510896a618024fe4eb80748` / Synvelis SHA
  `54e69eb73f263caf412e4e5b37c08f2482693d78` の stereo→2 mono tracks、
  marker/RMS/latency、journal verified prefix、commit→save→reload
  digest chain に限られる。current pin `437aaa8a` の exact Pass、
  fault injection、Punch/Loop/Arm/Monitor 全 case、GUI Option B、
  macOS/Linux、physical device へ転用しない。
- physical は追加検証が通常必須外（NotRequired）。iD4 10/10 は既存
  履歴のまま。
- canonical blob publish 脚は `synvelis-player` 管轄の既存証拠を参照
  し、本 slice で Pass 転用しない。
- Issue #115 は上記 gate が残るため **open 継続**。本 slice が閉じるのは
  (a) 独立 PCM oracle と (b) Required case 分類の evidence/case matrix
  のみ。


## 2026-12-06 evidence reconcile — OS-L1 と EXT-L3 の境界

- PR #881 の headless fault closeout は deterministic backend lane の
  fault closeout evidence であり、Windows virtual endpoint EXT-L3 Pass
  や real-device OS-L1 CI Pass に転用しない。
- PR #884 / run `47554629382` は baseline pin `543dced7` の Windows
  virtual endpoint EXT-L3 Recorder round-trip Pass である。対象は
  stereo→2 mono tracks、marker/RMS/latency、journal verified prefix、
  commit→save→reload digest chain に限られる。queue full、device loss、
  rate change、cancel、RT error、Punch/Loop/Arm/Monitor 全 case、GUI
  Option B、macOS/Linux、physical device へ転用しない。
- open-stream typed invalidation は現行 virtual endpoint architecture
  では正式 Unsupported、positive overflow injection も正式
  Unsupported である。Unsupported を Fail に格下げしない。consumer
  lane が Ruviform fault-case harness の eject、`Invoke-FaultCases.ps1`、
  positive overflow injection を実行しないため capability/eject 系
  artifact が出ないことは failure ではなく lane 境界である。cleanup
  log の devnode remove は通常 unprovision であり、rf#1191
  remove/recreate fallback の証拠ではない。
- physical Audient iD4 10/10 は既存履歴の構造・continuity 検証であり、
  deterministic PCM fidelity、virtual EXT-L3 Pass、本 slice の OS-L1
  compile/headless Pass へ転用しない。physical lane は Required に
  変更しない。
- real-device OS-L1 compile/headless 行は、本 slice が配線した
  `test-recording-real-device-headless` lane、実行対象 SHA、OS、
  branch CI/Daily CI の区別を持って記録する。local Windows Pass は
  3OS branch CI Pass ではなく、merge 後 main target SHA の最終証拠は
  Coordinator が収集する integration gate として残る。

## 2026-12-10 harness 拡張 — EXT-L3 scenario suite（実装済み・lane 未実行）

- `crates/synvelis-recording/tests/virtual_endpoint.rs` の
  `virtual_endpoint_records_through_production_recorder` を、1 pair
  候補あたり 3 scenario の suite へ拡張した。oracle id は
  `recorder-baseline-gate-failstop-v2`。
  - `baseline`: 従来の stereo→2 mono round-trip（marker/RMS/latency、
    journal verified prefix、commit→save→reload digest chain）を
    そのまま維持。
  - `gate`（VE-E2 相当）: `PunchInLoop` gate の pass ごと punch 区間が
    sample 単位で journal span 化されること、`TapRecord` が
    arm/monitor/capturing を独立保持し、Arm Off + Monitor On tap が
    writer/staging stream/commit を作らないことを検証する。
  - `failstop`（VE-E3 相当）: 極小 `callback_queue` + pump 停止で
    `FAULT_QUEUE_FULL` を誘発し、verified prefix 凍結・capture-fault
    marker・commit 層 recoverable 分離を検証する。
- 共有 workflow `virtual-endpoint-consumer-acceptance.yml` の oracle
  判定を `recorder-baseline-gate-failstop-v2` へ更新した。lane は
  manual `workflow_dispatch` のままで、現時点では新 oracle id の
  EXT-L3 Pass 証拠は存在しない（旧 pin `543dced7` の baseline Pass
  は `marker-rms-journal-commit-reload-v1` の証拠であり転用しない）。
- 残る未カバー: rate change / device loss / cancel / RT error の
  virtual EXT-L3 case、GUI Option B、macOS/Linux、physical device。
  これらは引き続き本 slice の対象外。

## 2026-12-11 post-merge 再検証（merge head `b945c3f9`）

PR #970 freshness merge: `origin/main` `d7f22e01`（ruviform pin
`b2526842`、#963 input boundary、#971 slice45 等を含む）を branch
`scarecrow173/sv115-rcd01-audit` へ merge（conflict なし、merge commit
`b945c3f99a5aa7d31555614ea0ee40c1885221b8`）。`mise run sync-ui-deps`
で vendor を `b2526842` へ同期し、`mise run check-ruviform-rev` Pass
（REV match）。コード変更なしの freshness rebase のみ。

merge 後 head での canonical lane 実測（Windows / x86_64）:

| Lane | Result | Note |
| --- | --- | --- |
| `mise run fmt-check` | Pass | `cargo-fmt-batched` exit 0 |
| `mise run check synvelis-recording` | Pass | `--locked --all-targets` |
| `mise run lint synvelis-recording` | Pass | `--locked --all-targets -D warnings` |
| `mise run test synvelis-recording` | Pass | 既定 feature 全 tests（virtual_endpoint pure tests 6 件含む） |
| `mise run test-rt` | Pass | workspace `rt_` filter、exit 0。artifact-dependent L1 lane は設計どおり ignored |
| `mise run lint-recording-real-input` | Pass | `--features real-device --all-targets` clippy |
| `mise run test-recording-real-device-headless` | Pass | real-device `cargo check --all-targets` + headless real_input 5 passed / 10 ignored（hardware-gated） |
| `mise run test-recording-virtual-endpoint` | lane exit 0 / EXT-L3 **NotRun** | 下記 run_metadata 参照 |

`test-recording-virtual-endpoint` の terminal RunMetadata（verbatim、
oracle id は本 PR の `recorder-baseline-gate-failstop-v2`）:

```json
{"case_id":"sv115.rcd01.virtual-endpoint.render-capture-recorder","requirement":"required","result":"not-run","level":"ext-l3","environment_kind":"virtual-os-endpoint","oracle":"recorder-baseline-gate-failstop-v2","parameters":{"seed":277,"fixture_version":1,"clock_config":{"sample_rate":48000,"epoch":0,"offset_ticks":0,"drift_ppm":0,"jitter":{"seed":0,"period_frames":0,"amplitude_ticks":0}}},"repo":"scarecrow173/synvelis","sha":"b945c3f99a5aa7d31555614ea0ee40c1885221b8","os":"windows","arch":"x86_64","expected":"","observed":"ENUMERATION_EMPTY no input devices on this host","evidence":[]}
```

判定: merge 後 head でも consumer virtual endpoint EXT-L3 suite
（baseline + gate VE-E2 + failstop VE-E3、oracle
`recorder-baseline-gate-failstop-v2`）は fail-closed に **NotRun** を
記録し lane exit 0。本実行環境では capture device 列挙自体が空
（`ENUMERATION_EMPTY`）であり、2026-11-25 記録の `NOT_PROVISIONED`
（pair 候補 0 件）とは観測理由が異なるが、いずれも endpoint 未
provisioning に起因する NotRun であり Pass ではない。gate/failstop
scenario の EXT-L3 実走 Pass 証拠は依然として存在せず、旧 pin
`543dced7` baseline Pass（`marker-rms-journal-commit-reload-v1`）を
新 oracle へ転用しない。matrix 内の EXT-L3 / GUI / physical /
macOS-Linux cell の NotRun 記述は本追記で変更しない。

## 2026-12-13 provisioned consumer run — oracle `recorder-baseline-gate-failstop-v2` 初回 Pass

manual `workflow_dispatch` の `virtual-endpoint-consumer-acceptance`
workflow が、synvelis SHA
`aa4e1fed926cf16a9e9ce711002370f029263ac0`（`wip/115-provisioned-gate`
head = dispatch 時点の `origin/main` head）× ruviform pin
`52c99529ff97ed04b7f1f1051591a98a22711587` で run `49028945042`
attempt `1` を実行した。GitHub-hosted `windows-2025` runner 上で
Ruviform Cable Input/Output pair を provision し、canonical
`mise run test-recording-virtual-endpoint` が terminal
RunMetadata `result=pass` / oracle `recorder-baseline-gate-failstop-v2`
を記録した。baseline（stereo→2 mono round-trip）・gate
（PunchInLoop pass coverage + session_end clamp + Arm Off/Monitor On
非生成）・failstop（`FAULT_QUEUE_FULL` verified prefix→recoverable）
の 3 scenario が同一 pair で Pass。workflow verdict は
`ext-l3-pass-candidate`、consumer/cleanup 両 artifact の検収で欠損
なし。詳細は `issue-115-virtual-endpoint-baseline-gate-failstop-v2.md`
と `run-49028945042/` を参照。

この Pass は当該 SHA×pin の virtual endpoint EXT-L3 suite に限定される。
旧 oracle `marker-rms-journal-commit-reload-v1` の過去 Pass
（run `47497094564` / `47554629382`）を本 oracle へ転用しない。
rate change / device loss / cancel / RT error の virtual EXT-L3、
GUI Option B、macOS/Linux、physical device は引き続き本 slice の
対象外であり、matrix 内の該当 cell の NotRun 記述は本追記では
変更しない（cell 単位の reconcile は後続 slice が行う）。
