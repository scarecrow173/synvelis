# Issue #115 RCD-01 provisioned virtual endpoint consumer run — oracle `recorder-baseline-gate-failstop-v2`

対象 slice は、PR #970 で導入された EXT-L3 suite（oracle id
`recorder-baseline-gate-failstop-v2`、baseline + gate VE-E2 + failstop
VE-E3）を provisioned Ruviform virtual endpoint 上で実行し、その
Pass/Fail/NotRun evidence を記録する gate である。本 evidence は
synvelis SHA `aa4e1fed926cf16a9e9ce711002370f029263ac0` と `Cargo.lock`
が解決した ruviform revision
`52c99529ff97ed04b7f1f1051591a98a22711587` の組合せに束縛される。
current pin 全体や他 SHA への主張には拡大しない。

結論は、run `49028945042` attempt `1` の Windows virtual endpoint
EXT-L3 Recorder suite が **Pass** である。terminal RunMetadata は
`result=pass` で、全 provenance 検証が一致し、consumer/cleanup 両
artifact の検収で欠損はなかった。workflow verdict は
`ext-l3-pass-candidate` だった。ただしこれは sv#115 全体の受入完了を
意味しない。旧 oracle `marker-rms-journal-commit-reload-v1` の過去
Pass を本 oracle へ転用しない。rate change / device loss / cancel /
RT error の virtual EXT-L3 case、mock fixture、GUI Option B、
macOS/Linux、physical device は本 run の対象外である。

## Run identity と pin 境界

| 項目 | 値 |
| --- | --- |
| 記録日時 | 2026-12-13 |
| 実施者 | Orca dispatched worker `orca_session_id:1afb835c-8591-4f8d-a7a7-daf071ba75a9`（task `task_5882225c4fa1`） |
| 対象 Issue | `scarecrow173/synvelis#115` |
| 本 gate の種別 | `recorder-baseline-gate-failstop-v2` provisioned consumer run evidence gate（PR #970 の次 slice） |
| 対象 SHA | `aa4e1fed926cf16a9e9ce711002370f029263ac0`（dispatch 時点の `wip/115-provisioned-gate` head = `origin/main` head） |
| run id / attempt | `49028945042` / `1` |
| run URL | <https://github.com/scarecrow173/synvelis/actions/runs/49028945042> |
| workflow | `virtual-endpoint-consumer-acceptance` |
| event / ref | `workflow_dispatch` / `refs/heads/wip/115-provisioned-gate` |
| run created / completed | `2026-12-12T21:32:44Z` / job completed `2026-12-12T21:40:25Z` |
| runner | GitHub-hosted `windows-2025`、runner OS `Windows`、arch `X64`、image `win25-vs2026`、image version `20261207.335.1` |
| runner OS detail | Microsoft Windows Server 2025 Datacenter `10.0.26100` |
| Ruviform lock rev | `52c99529ff97ed04b7f1f1051591a98a22711587` |
| Ruviform checkout rev | `52c99529ff97ed04b7f1f1051591a98a22711587` |
| dependency access | anonymous |

pin `52c99529ff97ed04b7f1f1051591a98a22711587` は dispatch 前にこの
worktree の `Cargo.lock` で `scarecrow173/ruviform.git` source 37 件が
すべて同じ revision を指すことを確認した値である。dispatch は次の
コマンドで行った。

```sh
gh workflow run virtual-endpoint-consumer-acceptance.yml \
  --repo scarecrow173/synvelis \
  --ref wip/115-provisioned-gate \
  -f expected_sha=aa4e1fed926cf16a9e9ce711002370f029263ac0
```

run の `headSha`、workflow 内 `github_sha`、checkout 後 `target_sha`、
`expected_sha` input、terminal RunMetadata `sha` はいずれも
`aa4e1fed926cf16a9e9ce711002370f029263ac0` だった。

## Watch、job conclusion、verdict

watch は `gh run watch 49028945042 --repo scarecrow173/synvelis
--exit-status` を foreground で行い、exit status `0`・job conclusion
`success`（7m37s）を確認した。job conclusion は operational completion
であり acceptance verdict ではない。acceptance 判定は terminal
RunMetadata と artifact 検収へ依存し、job green を Pass へ転用して
いない。

verdict step が raw run log へ出力した機械可読 record
（[`run-49028945042/consumer-verdict.json`](run-49028945042/consumer-verdict.json)）は
`verdict=ext-l3-pass-candidate`、`reason=terminal RunMetadata
result=pass with matching repo/SHA/level/environment/oracle/run/revision
evidence`、`terminal_metadata_count=1`、`consumer_upload_outcome=success`、
`cleanup_step_outcome=success`、`cleanup_upload_outcome=success` だった。

## 過去 run との区別

過去 run の artifact を今回 run の証拠へ転用しない。provisioned run は
対象 SHA・pin・oracle・verdict が別である。

| run | 対象 SHA | Ruviform pin | oracle | job conclusion | terminal RunMetadata / verdict | signature |
| --- | --- | --- | --- | --- | --- | --- |
| `45797309944` attempt `1` | `a133050b682ea0a73f45359e122431ed59ede258` | `87a7ba8ff3fbe6d4502bea27d152d7f74c105899` | `marker-rms-journal-commit-reload-v1` | `failure` | `result=fail` / `consumer-fail` | `multi-track stereo split requires >=2 channels (in=1 out=2)` |
| `45834341661` attempt `1` | `bff8114ed5056be82b6b3ce370c2141bf2e355d1` | `0479fa62e77e669a7bf84320d3d5418ffb949fc6` | `marker-rms-journal-commit-reload-v1` | `failure` | `result=fail` / `consumer-fail` | `output timestamp regressions: 9` |
| `47497094564` attempt `1` | `4b9e28ec5b98591f3e8f72ec367afb81b4e7d4d1` | `8ed7cd7dd8e5e42eb43fe9bc280ed77f1eabd677` | `marker-rms-journal-commit-reload-v1` | `success` | `result=pass` / `ext-l3-pass-candidate` | baseline round-trip のみ |
| `47554629382` attempt `1` | `54e69eb73f263caf412e4e5b37c08f2482693d78` | `543dced72218c93df510896a618024fe4eb80748` | `marker-rms-journal-commit-reload-v1` | `success` | `result=pass` / `ext-l3-pass-candidate` | baseline round-trip のみ |
| `49028945042` attempt `1` | `aa4e1fed926cf16a9e9ce711002370f029263ac0` | `52c99529ff97ed04b7f1f1051591a98a22711587` | `recorder-baseline-gate-failstop-v2` | `success` | `result=pass` / `ext-l3-pass-candidate` | baseline + PunchInLoop gate + Arm/Monitor + queue-full fail-stop の 3 scenario 全 Pass |

`47497094564` / `47554629382` の Pass は旧 oracle
`marker-rms-journal-commit-reload-v1`（baseline scenario のみ）の証拠で
あり、本 run の `recorder-baseline-gate-failstop-v2`（gate/failstop を
含む）の証拠へ転用しない。本 run が新 oracle id の最初の EXT-L3
Pass 証拠である。

## Artifact 検収

GitHub artifact は upload-artifact v4 の immutable artifact で、
workflow 側の retention 設定は 90 日である。artifact API が返した
expires_at は両方とも `2027-03-12T21:32:46Z` だった。採取日時は
2026-12-13 で、run URL と artifact 名を一次参照先とする。

| artifact | id | archive sha256 | entry 数 | 欠損 |
| --- | ---: | --- | ---: | --- |
| `sv115-virtual-endpoint-consumer-49028945042-1` | `16640197451` | `6bcff96a354c109411b424c6b9c89bb2dd8c5d321b3f49265be5889c76c9724a` | 28 | なし |
| `sv115-virtual-endpoint-cleanup-49028945042-1` | `16639669543` | `cddfd5a50d4d9990ccb891d2458df85a1de51b31057b5caaeb263bd303ee4bde` | 13 | なし |

archive sha256 は artifact API の `digest` フィールドと一致した。
consumer artifact には terminal RunMetadata、`readiness-gate.json`、
`run-manifest.json`、`provision-state.json`、
`ruviform-lock-revision.txt`、`ruviform-checkout-revision.txt`、
provision exit code、harness stdout/stderr/exit code、provisioning
stage log、provisioning artifact manifest、公開 cert が含まれていた。
cleanup artifact には cleanup exit code、unprovision state、
unprovision log、stage cleanup log、residue-check log、cleanup
artifact manifest が含まれていた。全 entry の path、size、sha256 と
provenance/operational 検収は
[`run-49028945042/artifact-inspection.json`](run-49028945042/artifact-inspection.json)
に記録した。

artifact の実物を download して自分で parse し、verdict step の
summary だけへ依存しない検収を行った。run log 全体は size が大きい
ため repository へコミットせず、GitHub run を一次参照先とする。
取得した raw run log の sha256 は
`4db4629d0586b110c1d1ba7f94074d2e1d46fb220043938936e4797cc7e1a183`
（412,332 bytes）だった。

## Terminal RunMetadata と provenance

run-metadata directory には terminal RunMetadata JSON がちょうど
1 件あった。file sha256 は
`cea3c50d11fc1eb3a229c6637faa1146bd6d953b533ea4da74ee79a9850964a9`
で、`run-manifest.json` に記録された metadata sha256 と一致した。
機械可読 copy は
[`run-49028945042/terminal-run-metadata.json`](run-49028945042/terminal-run-metadata.json)
に保存した。

| 検証項目 | 値 / 期待値 | 結果 |
| --- | --- | --- |
| `result` | `pass` | consumer Pass |
| `repo` | `scarecrow173/synvelis` | 一致 |
| `sha` | `aa4e1fed926cf16a9e9ce711002370f029263ac0` | 一致 |
| `level` | `ext-l3` | 一致 |
| `environment_kind` | `virtual-os-endpoint` | 一致 |
| `oracle` | `recorder-baseline-gate-failstop-v2` | 一致 |
| GitHub run evidence | `github-run:scarecrow173/synvelis:49028945042:1` | 存在 |
| Ruviform lock evidence | `ruviform-lock-rev:52c99529ff97ed04b7f1f1051591a98a22711587` | 存在 |
| Ruviform checkout evidence | `ruviform-checkout-rev:52c99529ff97ed04b7f1f1051591a98a22711587` | 存在 |
| `ruviform-lock-revision.txt` | `52c99529ff97ed04b7f1f1051591a98a22711587` | 一致 |
| `ruviform-checkout-revision.txt` | `lock_rev` / `checkout_rev` がともに `52c99529ff97ed04b7f1f1051591a98a22711587` | 一致 |
| run manifest | `github_sha` / `target_sha` / `expected_sha_input` / run id / attempt / Ruviform rev | すべて一致 |
| metadata file 数 | 1 | 一致 |
| metadata sha256 | manifest 記載値と artifact 実物 | 一致 |

terminal RunMetadata の `observed` は次だった（verbatim）。

> `baseline: baseline in=48000 Hz out=48000 Hz session_frames=150000 pumps=1559 out_cb=395 out_frames=189216; s0 markers=32 interval=100.00ms first=592 latency=12.3ms rms=0.01168 ratio=1.01; s1 markers=32 interval=100.00ms first=592 latency=12.3ms rms=0.01168 ratio=1.01; input_latency=Some(Ok(Some(StreamLatency { frames: 0, coverage: Unknown, provenance: Carried }))) output_latency=Ok(None); commit sources=2 takes=2 clips=2 reload_sources=2 recommit=AlreadyApplied | gate: gate in=48000 Hz out=48000 Hz session_frames=165000 pumps=1692 pass_windows=4 expected_frames=81000 out_cb=426 out_frames=204096; s0 markers=17 rms=0.01159 ratio=1.00; s1 markers=17 rms=0.01159 ratio=1.00; arm[on,off-mix] monitor[off,on,on] arm-off=no writer/stream/commit; commit sources=2 takes=8 clips=2 reload_sources=2 recommit=AlreadyApplied | failstop: failstop in=48000 Hz out=48000 Hz prefix=[37920, 37920] fault_bits=0x0002 recoverable=2 out_cb=121 out_frames=57696`

harness exit code file は `0` で、harness stdout は `1 passed; 0
failed`（10.41s）だった。3 scenario すべてが同一 endpoint pair で
Pass している:

- `baseline`: stereo→2 mono round-trip。marker 32 個・平均間隔
  100.00ms・first marker latency 12.3ms・RMS ratio 1.01、journal
  verified prefix、commit→save→reload digest chain、recommit
  `AlreadyApplied`。
- `gate`: `PunchInLoop` で pass_windows=4・expected_frames=81000 の
  punch 区間 coverage、`session_end` clamp 済み最終 pass、
  Arm Off + Monitor On tap が writer/staging stream/commit を作ら
  ないこと、armed 2 stream の commit→reload。
- `failstop`: 極小 `callback_queue` + pump 停止で
  `fault_bits=0x0002`（`FAULT_QUEUE_FULL`）を誘発、verified prefix
  `[37920, 37920]` 凍結、capture-fault marker durable、commit 層が
  2 stream を recoverable に分離。

## Provisioning readiness と cleanup

readiness gate は `ready=true`、`reason=OK` だった。provision state は
`operation=provision`、`status=ok`、`exit_code=0` で、endpoint
candidate は true、pair count は 1 だった。機械可読 copy は
[`run-49028945042/readiness-gate.json`](run-49028945042/readiness-gate.json)
と [`run-49028945042/provision-state.json`](run-49028945042/provision-state.json)
に保存した。

観測された endpoint pair は次だった。

| direction | name | id |
| --- | --- | --- |
| render | `Ruviform Cable Input (Ruviform Virtual Audio Device)` | `{0.0.0.00000000}.{47e64ca8-8446-4354-96c2-968339c270f9}` |
| capture | `Ruviform Cable Output (Ruviform Virtual Audio Device)` | `{0.0.1.00000000}.{b25b45d1-775b-45c7-ae21-538e4ffdd82e}` |

driver package provenance は provision state に残っている。
`inf_sha256=5da93e51d9c7d772286df3287efe2f8e79b0385cbe558382597a1699f85c31b3`、
`cat_sha256=f678083c7594d2cb0cc790ef9d26c0e4f7d294c71a5fbca056e92c1132bd8176`、
`sys_sha256=27ac0d8e1b956d0cb5e35fc075fc340db1957bf4236d525c429aaa559e247cca`、
publisher は `RvfVirtualAudio Probe (rf977)`、cert thumbprint は
`49E642E94AFC85CCC99946FAD39F3CEE93ABFE68`、cert notAfter は
`2026-12-14T21:38:03Z` だった。

cleanup は consumer verdict と分離して評価する。cleanup artifact の
`cleanup-exit-code.txt` は `0`、unprovision state は
`operation=unprovision`、`status=ok`、`exit_code=0` で、
residue-check は `leftovers=0` だった。機械可読 copy は
[`run-49028945042/unprovision-state.json`](run-49028945042/unprovision-state.json)
と [`run-49028945042/cleanup-artifact-manifest.json`](run-49028945042/cleanup-artifact-manifest.json)
に保存した。provisioning readiness と cleanup の成功は運用 verdict
であり、Pass evidence とみなしていない。Pass の根拠は terminal
RunMetadata、provenance 一致、artifact 検収である。

## Pass の観測範囲と責務境界

この run は、Ruviform Cable Input への deterministic impulse train
供給、Ruviform Cable Output からの capture、production Recorder の
stereo→2 mono tracks、baseline の marker/RMS/latency oracle と
journal verified prefix・commit→save→reload digest chain、
`PunchInLoop` gate の sample 単位 pass coverage と
`session_end` clamp 補間、Arm Off + Monitor On の writer/stream/
commit 非生成、極小 callback queue の `FAULT_QUEUE_FULL`
fail-stop（verified prefix 凍結・capture-fault marker・recoverable
分離）を実 WASAPI virtual endpoint 経路で観測した。endpoint 名一致
だけでなく、stream open/start と callback 経由の観測が残っている。

一方で、この Pass は synvelis
`aa4e1fed926cf16a9e9ce711002370f029263ac0` × ruviform
`52c99529ff97ed04b7f1f1051591a98a22711587` の virtual endpoint
EXT-L3 Recorder suite（oracle
`recorder-baseline-gate-failstop-v2`）に限定される。
rate change / device loss / cancel / RT error の virtual EXT-L3
case、GUI Option B、macOS/Linux endpoint、physical device、mock
fixture lane の証拠へ転用しない。旧 oracle の過去 Pass や headless
deterministic-backend lane の Pass を本 run の証拠として再利用しない。

## 受入条件行ごとの転記

今回の run は Windows virtual endpoint EXT-L3 の
`recorder-baseline-gate-failstop-v2` suite だけを扱う。他の受入条件
行へこの結果を転用しない。

| Issue 受入条件行 | 本 run における verdict | 根拠 / 後続 |
| --- | --- | --- |
| 仮想優先の置換 DoD。Ruviform#628固定PCM/ClockをSynvelis本番Recorderで記録し独立Byte/Sample Oracle、複数Track、Clock/Queue/Recovery/VerifiedPrefixを検証 | **Pass（本 run がカバーする Windows virtual endpoint EXT-L3 suite scope）** | deterministic PCM stimulus、production Recorder、stereo→2 mono tracks、marker/RMS/latency、journal verified prefix、commit→save→reload digest chain、PunchInLoop gate、Arm Off/Monitor On 非生成、queue-full fail-stop verified prefix→recoverable を観測。行全体の統合受入をこの run だけで完了とは記録しない |
| Mock InputStream/Clock Epoch/PCM/Mono Stereo Multi-track/Raw Native FrameとRecording Journal Verified Prefixの独立Fixtureでsample/byte fidelityを検証 | **NotRun（本 run では対象外）** | mock fixture case は provisioned manual run の対象ではない。既存 headless/L1 evidence と後続 gate で扱う |
| Input drop/rate change/device loss/queue full/Cancel/RT ErrorをFake/Injected Faultで再現しRecovery/安全停止を確認 | **NotRun（Fake/Injected Fault lane は本 run 対象外）** | 本 run は実 virtual endpoint 上の queue-full fail-stop を観測したが、Fake/Injected Fault lane の網羅的再現ではない。input drop/rate change/device loss/cancel/RT error の virtual EXT-L3 case は後続 |
| Punch/Loop/Arm/Monitorとblock途中frame境界の一意性、Raw vs Software Monitorの非混入をHeadless/RTで確認 | **Pass（本 run がカバーする EXT-L3 PunchInLoop gate + Arm Off/Monitor On case）** | terminal RunMetadata の gate scenario で pass coverage・session_end clamp・arm-off 非生成を実 endpoint で観測。Headless/RT 側の block 途中 frame 境界・Raw vs Software Monitor 非混入は既存 headless evidence が権威であり、本 run はその転用ではなく EXT-L3 側の追加観測 |
| Windows/macOS/Linux既存CI Native Build/Link・Recording/RT/Project/WAV・必要real-device FeatureのCompile/Headless Testを対象SHAで確認 | **NotRun（本 run では対象外）** | main 対象 SHA の必須 CI / Daily CI 証拠は Coordinator が確認する。本 evidence は manual EXT-L3 run とローカル衛生検証だけを記録する |
| Windows GUI-L2/EXT-L3。WindowsのRecorderのEXT-L3は仮想WASAPI Endpoint→本番Callbackを通し、RF #628固定PCMと独立Oracleを照合する | **Pass（Recorder EXT-L3 suite case）** | terminal RunMetadata `result=pass`、workflow verdict `ext-l3-pass-candidate`、artifact/provenance 検収一致。GUI Option B と物理 Audient iD4 の扱いは変更しない |
| macOS/Linux L1必須。Native Build/Link、Headless/RT/必要Featureを既存CIの同SHAで検証 | **NotRun（本 run では対象外）** | macOS/Linux L1 は別 CI evidence。今回の Windows manual run から転用しない |
| OS/機能別Evidence。実測/NotRun/Fail/NotRequiredを混同しない | **Pass/NotRun を区別して記録** | Windows virtual endpoint EXT-L3 Recorder suite は Pass。GUI Option B、fault injection lane、rate change/device loss/cancel/RT error、macOS/Linux、physical acceptance は本 run では NotRun/後続。証拠不備ではない |

## 修正の有無

workflow と harness は変更していない。terminal RunMetadata、
readiness、run manifest、artifact upload、cleanup record はそろって
おり、lease 内で修正すべき metadata/provenance 不備はなかった。
oracle、endpoint selection、stream/capture/commit/reload 判定、
production Recorder 呼出し、Pass/Fail/NotRun 条件、fail-closed
SHA/rev 検証、readiness gate の判定条件は変更していない。修正が
ないため validation dispatch は行っていない。

今回追加したのは evidence のみである。production code、workflow、
harness、`Cargo.lock`/`Cargo.toml`、`docs/**` の index は変更して
いない（`docs/test-specs/issue-115-virtual-endpoint.md` の VE-E1〜E3
定義は PR #970 で整備済み）。

## pstack Verification 分類

| 分類 | verdict | 対象・根拠 |
| --- | --- | --- |
| Runtime Verification | **Pass（provisioned EXT-L3 suite scope）** | manual dispatch した `mise run test-recording-virtual-endpoint` が GitHub-hosted `windows-2025` runner の provisioned virtual WASAPI endpoint 上で exit 0、terminal RunMetadata `result=pass`（baseline + gate + failstop）。artifact 検収で provenance 一致を確認した。local `lint-actions`/`fmt-check`/`check-ruviform-rev` は Runtime Verification ではなく static/hygiene evidence として扱う |
| Formal Verification | **NotRun / NotApplicable** | 本 gate は workflow run の観測と evidence 転記であり、Kani/TLA+/model checking/proof artifact を追加・変更していない。canonical tests を formal proof と呼ばない |

同じ分類と verdict を PR 本文 `## Verification` に転記した。
manual dispatch/artifact 検収は Runtime Verification の証拠、
actionlint/fmt/check 系は static/hygiene または infrastructure
結果として区別した。

## 正規の検証コマンド

ローカル検証は Microsoft Windows 11 Pro x86_64（`10.0.26300`）、
rustc 1.99.0（mise pin）で実施した。canonical 入口は mise である。
cargo を直接実行した結果は完了証拠に使っていない。
`virtual_endpoint.rs` を変更していないため、recording package の
local check/lint/test lane は本 gate の変更範囲に比例する検証とし
ては実行していない。manual run 内では workflow が canonical
`mise run test-recording-virtual-endpoint` を実行した。

| command | exit code | verdict | 要点 |
| --- | ---: | --- | --- |
| `mise run setup` | 0 | Pass | fresh worktree の初回セットアップ。`apm install`・`prek install`・`git lfs install --local` 完了 |
| `mise run sync-ui-deps` | 0 | Pass（環境同期） | ignored な生成物 `ui/vendor/ruviform` を lock rev `52c99529ff97ed04b7f1f1051591a98a22711587` へ同期した。commit 対象外のローカル生成物の更新であり、`Cargo.lock` は変更していない |
| `mise run check-ruviform-rev`（初回） | 1 | Fail（stale generated vendor） | `.worktreeinclude` で引き継いだ ignored 生成物 `ui/vendor/ruviform` が旧 rev `437aaa8ab81a23c92915573dcd56c50fbb817899` だった。fail-closed の検出として期待どおりであり、`sync-ui-deps` で復旧した |
| `mise run check-ruviform-rev`（同期後） | 0 | Pass | lockfile は 37 source / single rev `52c99529ff97ed04b7f1f1051591a98a22711587`、同期後の `ui/vendor/ruviform/REV` も同じ revision で一致した |
| `mise run fmt-check` | 0 | Pass | `cargo-fmt-batched --check` exit 0（418 target roots） |
| `mise run lint-actions` | 0 | Pass | actionlint pass。workflow ファイルは変更していないが、manual dispatch した workflow の static sanity を確認した |

## 保存した machine-readable records

保存した JSON copy は repository の text 規約に合わせて newline が
正規化されている場合がある。byte 単位の一次参照は artifact archive
と本文中の archive / artifact-entry sha256 とし、copy は provenance
と acceptance 判定を確認するための機械可読 record として扱う。

| file | 内容 |
| --- | --- |
| [`run-49028945042/terminal-run-metadata.json`](run-49028945042/terminal-run-metadata.json) | consumer harness の terminal RunMetadata の機械可読 copy |
| [`run-49028945042/readiness-gate.json`](run-49028945042/readiness-gate.json) | provisioning readiness gate の機械可読 copy |
| [`run-49028945042/run-manifest.json`](run-49028945042/run-manifest.json) | pre-cleanup consumer evidence manifest の機械可読 copy |
| [`run-49028945042/provision-state.json`](run-49028945042/provision-state.json) | Ruviform provision primitive state の機械可読 copy |
| [`run-49028945042/provisioning-artifact-manifest.json`](run-49028945042/provisioning-artifact-manifest.json) | provisioning evidence manifest の機械可読 copy |
| [`run-49028945042/unprovision-state.json`](run-49028945042/unprovision-state.json) | Ruviform unprovision primitive state の機械可読 copy |
| [`run-49028945042/cleanup-artifact-manifest.json`](run-49028945042/cleanup-artifact-manifest.json) | cleanup evidence manifest の機械可読 copy |
| [`run-49028945042/consumer-verdict.json`](run-49028945042/consumer-verdict.json) | verdict step が raw run log へ出力した JSON の抽出 |
| [`run-49028945042/ruviform-lock-revision.txt`](run-49028945042/ruviform-lock-revision.txt) | workflow が抽出した single Ruviform lock revision |
| [`run-49028945042/ruviform-checkout-revision.txt`](run-49028945042/ruviform-checkout-revision.txt) | lock revision と actual checkout revision の記録 |
| [`run-49028945042/artifact-inspection.json`](run-49028945042/artifact-inspection.json) | artifact inventory、archive sha256、保存 record の検収用索引 |

容量の大きい log、driver package、cert binary は repository へ
コミットせず、artifact 名・run URL・retention・archive sha256 で
参照する。`vaudio-cert.cer` は public cert であっても evidence
転記の必須対象ではないためコミットしなかった。

## 実施しなかったもの

| 項目 | status | 理由 / 後続 |
| --- | --- | --- |
| workflow/harness 修正後 validation run | NotRun | lease 内で直すべき metadata/provenance 不備がなく、canonical run が Pass 水準へ達したため |
| local provisioning | NotRun / 対象外 | provision/unprovision script は GitHub-hosted ephemeral `windows-2025` runner 専用。local machine では実行していない |
| rate change / device loss / cancel / RT error の virtual EXT-L3 case | NotRun / 後続 | 本 oracle suite の対象外。別 slice/Issue で扱う |
| GUI Option B | NotRun / 後続 | 本 gate の対象外 |
| mock fixture lane の再実行 | NotRun / 対象外 | package Rust test を新たな完了証拠に見立てない指示どおり、既存 evidence を転用し本 run の証拠にしない |
| macOS/Linux endpoint acceptance | NotRun / 後続 | 現行方針では macOS/Linux GUI-L2/EXT-L3 は Deferred。OS-L1 CI evidence は別途確認する |
| physical device 検証 | NotRun / 後続 | 通常必須から外す方針を維持する |
| sv#115 の終了判定 | NotRun / 対象外 | 本 gate は evidence 転記まで。終了判定は Coordinator とユーザーが行う |

## 残件

- sv#115 の残り受入条件（rate change/device loss/cancel/RT error の
  virtual EXT-L3、GUI Option B、macOS/Linux L1、OS/機能別 Evidence
  の総合）は後続 slice/gate で扱う。
- merge 後 main SHA に対する必須 CI / Daily CI の統合検証は
  Coordinator が確認する。
- docs index（`docs/**/README.md`）は Coordinator が統合時に整備する。

## 判定

run `49028945042` attempt `1` は、provisioning readiness、consumer
evidence artifact、cleanup artifact、terminal RunMetadata、全
provenance の検収に成功し、oracle
`recorder-baseline-gate-failstop-v2` の Windows virtual endpoint
EXT-L3 Recorder suite（baseline + gate + failstop）の **Pass**
evidence である。Pass の範囲は synvelis
`aa4e1fed926cf16a9e9ce711002370f029263ac0` × ruviform
`52c99529ff97ed04b7f1f1051591a98a22711587` の run に限定される。
sv#115 全体の受入完了、rate change/device loss/cancel/RT error、
GUI Option B、macOS/Linux L1、physical acceptance を意味しない。
