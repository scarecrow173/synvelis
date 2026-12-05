# Issue #115 RCD-01 pinned 543dced7 post-rf1191 provisioned virtual endpoint consumer rerun evidence

対象 slice は、pinned Ruviform revision `543dced72218c93df510896a618024fe4eb80748` に対する **post-rf1191 provisioned consumer rerun evidence gate** である。Synvelis `Cargo.lock` が解決した pinned revision を read-only consumer として使い、default branch の manual-only workflow を実行した観測を記録する。本 evidence は Pass を前提にせず、run の実結果を acceptance vocabulary で転記する。

結論は、run `47554629382` attempt `1` の Windows virtual endpoint EXT-L3 Recorder case が **Pass** である。terminal RunMetadata は `result=pass` で、全 provenance 検証が一致し、consumer/cleanup 両 artifact の検収で欠損はなかった。workflow verdict は `ext-l3-pass-candidate` だった。ただしこれは sv#115 全体の受入完了を意味しない。mock fixture、fault injection、Punch/Monitor/Arm、macOS/Linux L1、GUI Option B、統合 CI 証拠は本 run の対象外である。

## Run identity と pin 境界

| 項目 | 値 |
| --- | --- |
| 記録日時 | 2026-12-06（JST。run は 2026-12-05 UTC） |
| 実施者 | Orca dispatched worker `orca_session_id:f346858e-07cd-4fe5-93f0-7347deb4fada` |
| 対象 Issue | `scarecrow173/synvelis#115` |
| 本 gate の種別 | pinned `543dced72218c93df510896a618024fe4eb80748` post-rf1191 provisioned consumer rerun evidence gate |
| 対象 SHA | `54e69eb73f263caf412e4e5b37c08f2482693d78`（dispatch 時点の main HEAD） |
| run id / attempt | `47554629382` / `1` |
| run URL | <https://github.com/scarecrow173/synvelis/actions/runs/47554629382> |
| workflow | `virtual-endpoint-consumer-acceptance` |
| event / ref | `workflow_dispatch` / `refs/heads/main` |
| run created / job started / job completed | `2026-12-05T18:35:33Z` / `2026-12-05T18:35:39Z` / `2026-12-05T18:41:08Z` |
| runner | GitHub-hosted `windows-2025`、runner OS `Windows`、arch `X64`、image `win25-vs2026`、image version `20261129.326.1` |
| runner tool | mise `2026.12.3 windows-x64`、rustc/cargo `1.99.0`、git `2.56.1.windows.1`、pwsh `7.6.10` |
| Ruviform lock rev | `543dced72218c93df510896a618024fe4eb80748` |
| Ruviform checkout rev | `543dced72218c93df510896a618024fe4eb80748` |
| dependency access | anonymous |

dispatch 前にこの worktree の `Cargo.lock` で `scarecrow173/ruviform.git` source 36 件がすべて同じ revision `543dced72218c93df510896a618024fe4eb80748` を指すことを確認した。pin、workflow 契約、main HEAD は前提と一致したため `ask` は行わなかった。

## Dispatch、watch、job conclusion

dispatch は次のコマンドで行った。

```sh
gh workflow run virtual-endpoint-consumer-acceptance.yml \
  --repo scarecrow173/synvelis \
  --ref main \
  -f expected_sha=54e69eb73f263caf412e4e5b37c08f2482693d78
```

run の `headSha`、workflow 内 `github_sha`、checkout 後 `target_sha`、`expected_sha` input、terminal RunMetadata `sha` はいずれも `54e69eb73f263caf412e4e5b37c08f2482693d78` だった。raw run log の fail-closed step には `target_sha=54e69eb73f263caf412e4e5b37c08f2482693d78 github_sha=54e69eb73f263caf412e4e5b37c08f2482693d78 expected_sha=54e69eb73f263caf412e4e5b37c08f2482693d78` が残っている。

watch は `gh run watch 47554629382 --repo scarecrow173/synvelis --exit-status` を foreground で開始した。Orca/shell の出力上限で最初の watch は途中で background へ移されたため、run は cancel せず、local watch client だけを停止して同じ run id に対して foreground watch を再開した。再開時には run が完了しており、最終 exit status `0` を確認した。job conclusion は `success` だったが、これは acceptance verdict ではない。acceptance 判定は terminal RunMetadata と artifact 検収へ依存し、job green を Pass へ転用していない。

## 過去 run との区別

過去 run の artifact を今回 run の証拠へ転用しない。4 回の provisioned run は、対象 SHA、pin、harness generation、verdict、failure signature が別である。

| run | 対象 SHA | Ruviform pin | harness/pin generation | job conclusion | terminal RunMetadata / verdict | signature |
| --- | --- | --- | --- | --- | --- | --- |
| `45797309944` attempt `1` | `a133050b682ea0a73f45359e122431ed59ede258` | `87a7ba8ff3fbe6d4502bea27d152d7f74c105899` | pre-rf1191 | `failure` | `result=fail` / `consumer-fail` | `multi-track stereo split requires >=2 channels (in=1 out=2)` |
| `45834341661` attempt `1` | `bff8114ed5056be82b6b3ce370c2141bf2e355d1` | `0479fa62e77e669a7bf84320d3d5418ffb949fc6` | pre-rf1191 stereo rerun | `failure` | `result=fail` / `consumer-fail` | `output timestamp regressions: 9` |
| `47497094564` attempt `1` | `4b9e28ec5b98591f3e8f72ec367afb81b4e7d4d1` | `8ed7cd7dd8e5e42eb43fe9bc280ed77f1eabd677` | pre-rf1191 pinned rerun | `success` | `result=pass` / `ext-l3-pass-candidate` | rf#1118-class signature ゼロ。marker/RMS/latency、journal verified prefix、commit→save→reload digest chain を観測 |
| `47554629382` attempt `1` | `54e69eb73f263caf412e4e5b37c08f2482693d78` | `543dced72218c93df510896a618024fe4eb80748` | post-rf1191 pinned rerun | `success` | `result=pass` / `ext-l3-pass-candidate` | rf#1118-class signature ゼロ。marker/RMS/latency、journal verified prefix、commit→save→reload digest chain を観測 |

stereo rerun `45834341661` の `output timestamp regressions: 9` は consumer Fail だった。prior pinned run `47497094564` では pin `8ed7cd7d` で同 signature がゼロだった。今回の run は pin `543dced7` / post-rf1191 harness での非回帰確認であり、過去 run の Pass/Fail を今回へ転用しない。

## Artifact 検収

GitHub artifact は upload-artifact v4 の immutable artifact で、workflow 側の retention 設定は 90 日である。artifact API が返した expires_at は両方とも `2027-03-05T18:35:34Z` だった。採取日時は 2026-12-05 UTC で、run URL と artifact 名を一次参照先とする。

| artifact | id | archive sha256 | entry 数 | archive bytes | 欠損 |
| --- | ---: | --- | ---: | ---: | --- |
| `sv115-virtual-endpoint-consumer-47554629382-1` | `15947029080` | `abe6b3b4cc9f990f5d8b6db9a1133b9a5310b03bf3b8a1d462152b0a9a169959` | 28 | 27,348 | なし |
| `sv115-virtual-endpoint-cleanup-47554629382-1` | `15947491985` | `5152edf414e722628c28cdf1e522e3c3915c6f01e6d9ec3338fe104a4386fdce` | 13 | 9,748 | なし |

consumer artifact には terminal RunMetadata、`readiness-gate.json`、`run-manifest.json`、`provision-state.json`、`ruviform-lock-revision.txt`、`ruviform-checkout-revision.txt`、provision exit code、harness stdout/stderr/exit code、provisioning stage log、provisioning artifact manifest、公開 cert が含まれていた。cleanup artifact には cleanup exit code、unprovision state、unprovision log、stage cleanup log、residue-check log、cleanup artifact manifest が含まれていた。全 entry の path、size、sha256 は [`run-47554629382/artifact-inspection.json`](run-47554629382/artifact-inspection.json) に記録した。

artifact の実物を download して自分で parse し、verdict step の summary だけへ依存しない検収を行った。run log 全体は size が大きいため repository へコミットせず、GitHub run を一次参照先とする。取得した raw run log の sha256 は `2a01147961ebf468a499e3fdc6c71f58851f95ea6a86f63a02979c3f808e1a63`、bytes は 394,279 だった。

## Terminal RunMetadata と provenance

run-metadata directory には terminal RunMetadata JSON がちょうど 1 件あった。file sha256 は `829e073bca5c123acfea849929b13359693a17e353c3345fb144871480777f8e` で、`run-manifest.json` に記録された metadata sha256 と一致した。機械可読 copy は [`run-47554629382/terminal-run-metadata.json`](run-47554629382/terminal-run-metadata.json) に保存した。

| 検証項目 | 値 / 期待値 | 結果 |
| --- | --- | --- |
| `result` | `pass` | consumer Pass |
| `repo` | `scarecrow173/synvelis` | 一致 |
| `sha` | `54e69eb73f263caf412e4e5b37c08f2482693d78` | 一致 |
| `level` | `ext-l3` | 一致 |
| `environment_kind` | `virtual-os-endpoint` | 一致 |
| `oracle` | `marker-rms-journal-commit-reload-v1` | 一致 |
| GitHub run evidence | `github-run:scarecrow173/synvelis:47554629382:1` | 存在 |
| Ruviform lock evidence | `ruviform-lock-rev:543dced72218c93df510896a618024fe4eb80748` | 存在 |
| Ruviform checkout evidence | `ruviform-checkout-rev:543dced72218c93df510896a618024fe4eb80748` | 存在 |
| `ruviform-lock-revision.txt` | `543dced72218c93df510896a618024fe4eb80748` | 一致 |
| `ruviform-checkout-revision.txt` | `lock_rev` / `checkout_rev` がともに `543dced72218c93df510896a618024fe4eb80748` | 一致 |
| run manifest | `github_sha` / `target_sha` / `expected_sha_input` / run id / attempt / Ruviform rev | すべて一致 |
| metadata file 数 | 1 | 一致 |
| metadata sha256 | manifest 記載値と artifact 実物 | 一致 |

canonical chain evidence として、consumer target SHA は run `headSha`、workflow 内 `github_sha`、checkout 後 `target_sha`、`expected_sha` input、terminal RunMetadata `sha` のすべてで一致した。Ruviform lock revision と actual checkout revision はともに `543dced72218c93df510896a618024fe4eb80748` で一致した。`Cargo.lock` の ruviform source は 36 件すべて単一 revision だった。不一致はなかった。

terminal RunMetadata の `observed` は次だった。

> `pair[0] EXT-L3 observed through real OS streams (in=48000 Hz out=48000 Hz session_frames=150000 pumps=1569 out_cb=395 out_frames=189216); s0 markers=32 interval=100.00ms first=592 latency=12.3ms rms=0.01168 ratio=1.01; s1 markers=32 interval=100.00ms first=592 latency=12.3ms rms=0.01168 ratio=1.01; input_latency=Some(Ok(Some(StreamLatency { frames: 0, coverage: Unknown, provenance: Carried }))) output_latency=Ok(None); commit sources=2 takes=2 clips=2 reload_sources=2 recommit=AlreadyApplied`

harness exit code file は `0` で、harness stdout でも 1 test passed が確認できた。workflow verdict step が raw run log に出力した machine-readable record は [`run-47554629382/consumer-verdict.json`](run-47554629382/consumer-verdict.json) に抽出して保存した。内容は `verdict=ext-l3-pass-candidate`、`reason=terminal RunMetadata result=pass with matching repo/SHA/level/environment/oracle/run/revision evidence`、`terminal_metadata_count=1`、`consumer_upload_outcome=success`、`cleanup_step_outcome=success`、`cleanup_upload_outcome=success` だった。

## rf#1118-class timestamp regression absence check

`output timestamp regressions`、`backward-then-catch-up`、`backward then catch up`、`mid-stream backward` を、harness stdout、harness stderr、terminal RunMetadata、consumer verdict record、raw run log から検索した。一致件数はゼロだった。機械可読 record は [`run-47554629382/artifact-inspection.json`](run-47554629382/artifact-inspection.json) の `rf1118_regression_scan` にある。

この結果は pin `543dced7` / post-rf1191 harness / target SHA `54e69eb73f263caf412e4e5b37c08f2482693d78` の run 範囲における非回帰観測である。rf#1118 全体の形式的保証や、別 SHA・別 pin・将来 run の保証とは記録しない。signature があれば terminal RunMetadata に従って consumer Fail とする予定だったが、今回は検出されなかった。

## rf#1191 / rf#1186 settled facts と今回の境界

rf#1191 の settled facts は次の通り扱う。open-stream typed invalidation は現行 virtual endpoint architecture では正式に Unsupported であり、観測語彙は `invalidated 0/control error 0/endpoint active` である。recovery capability は recreate + endpoint re-enumeration + manual clean reopen が Pass である。rf#1186 の positive overflow injection は正式に Unsupported である。本 rerun はこれらを Pass 期待にしない。

今回の consumer acceptance lane は endpoint provisioning と production Recorder round-trip を実行するが、Ruviform fault-case harness の `TestDevice.ps1` eject、`Invoke-FaultCases.ps1`、positive overflow injection を実行しない。consumer/cleanup artifact を検索した結果、capability bits（`device_capabilities`、`cap_removable`、`cap_surprise_removal_ok`）、eject precheck、remove/recreate fallback、stimulus separation、positive overflow injection に対応する rf#1191/rf#1186 artifact record は現れなかった。これは failure ではなく lane 境界である。cleanup log 中の devnode remove は通常 unprovision であり、rf#1191 remove/recreate fallback の証拠ではない。

一方で、driver/harness source は workflow が runner temp へ checkout した pinned `543dced72218c93df510896a618024fe4eb80748` から使われた。provision state の source revision、driver build、package hashは残っているが、hash の変化だけを capability bits や fault-case behavior の証拠にはしていない。rf#1191 harness improvements の運用観測と consumer verdict は分離する。

## Provisioning readiness と cleanup

readiness gate は `ready=true`、`reason=OK` だった。provision state は `operation=provision`、`status=ok`、`exit_code=0` で、endpoint candidate は true、pair count は 1 だった。機械可読 copy は [`run-47554629382/readiness-gate.json`](run-47554629382/readiness-gate.json) と [`run-47554629382/provision-state.json`](run-47554629382/provision-state.json) に保存した。

観測された endpoint pair は次だった。

| direction | name | id |
| --- | --- | --- |
| render | `Ruviform Cable Input (Ruviform Virtual Audio Device)` | `{0.0.0.00000000}.{c04d3aae-4ef4-4e93-926d-5c3fc17c66af}` |
| capture | `Ruviform Cable Output (Ruviform Virtual Audio Device)` | `{0.0.1.00000000}.{fa9eff75-3b24-4bd2-bc7a-bc2683f3fc35}` |

driver package provenance は provision state に残っている。`inf_sha256=5da93e51d9c7d772286df3287efe2f8e79b0385cbe558382597a1699f85c31b3`、`cat_sha256=35b1ad72e4cb931fc55dbb1bab559334135c396be5f4ac4deea98c4f705925d6`、`sys_sha256=9ac27113782eea86850c1bf51cdaa86071ee8b3f9af8fbdf4d71cb95c77c3b8c`、publisher は `RvfVirtualAudio Probe (rf977)`、cert thumbprint は `0D3B4C6DE8510F3CB9688820936F0F12D00621FB`、cert notAfter は `2026-12-07T18:39:41Z` だった。

cleanup は consumer verdict と分離して評価する。cleanup artifact の `cleanup-exit-code.txt` は `0`、unprovision state は `operation=unprovision`、`status=ok`、`exit_code=0` で、residue-check は `leftovers=0` だった。機械可読 copy は [`run-47554629382/unprovision-state.json`](run-47554629382/unprovision-state.json) と [`run-47554629382/cleanup-artifact-manifest.json`](run-47554629382/cleanup-artifact-manifest.json) に保存した。provisioning readiness と cleanup の成功は運用 verdict であり、Pass evidence とみなしていない。Pass の根拠は terminal RunMetadata、provenance 一致、artifact 検収である。

## Pass の観測範囲と責務境界

この run は、Ruviform Cable Input への deterministic impulse train 供給、Ruviform Cable Output からの capture、production Recorder の stereo→2 mono tracks、marker/RMS/latency oracle、journal verified prefix、commit→save→reload digest chain、recommit `AlreadyApplied` を通した。endpoint 名一致だけでなく、stream open/start と callback 経由の観測が残っている。

一方で、この Pass は pinned `543dced72218c93df510896a618024fe4eb80748` に対する `54e69eb73f263caf412e4e5b37c08f2482693d78` の virtual endpoint EXT-L3 Recorder case に限定される。queue full、device loss、rate change、cancel、RT error の fault injection、Punch/Loop/Arm/Monitor 全 case、GUI Option B、macOS/Linux endpoint、physical device の証拠へ転用しない。headless fault closeout の Pass も本 EXT-L3 Pass へ転用しない。

## 受入条件行ごとの転記

今回の run は Windows virtual endpoint EXT-L3 の post-rf1191 pinned rerun だけを扱う。他の受入条件行へこの結果を転用しない。

| Issue 受入条件行 | 本 run における verdict | 根拠 / 後続 |
| --- | --- | --- |
| 仮想優先の置換 DoD。Ruviform#628固定PCM/ClockをSynvelis本番Recorderで記録し独立Byte/Sample Oracle、複数Track、Clock/Queue/Recovery/VerifiedPrefixを検証 | **Pass（本 run がカバーする Windows virtual endpoint EXT-L3 case）** | deterministic PCM stimulus、production Recorder、stereo→2 mono tracks、marker/RMS/latency、journal verified prefix、commit→save→reload を観測。queue full や fault recovery の拡張 case は本 run の対象外であり、行全体の統合受入をこの run だけで完了とは記録しない |
| Mock InputStream/Clock Epoch/PCM/Mono Stereo Multi-track/Raw Native FrameとRecording Journal Verified Prefixの独立Fixtureでsample/byte fidelityを検証 | **NotRun（本 run では対象外）** | mock fixture case は provisioned manual run の対象ではない。既存 headless/L1 evidence と後続 gate で扱う |
| Input drop/rate change/device loss/queue full/Cancel/RT ErrorをFake/Injected Faultで再現しRecovery/安全停止を確認 | **NotRun（本 run では対象外）** | fault injection 拡張は対象外。virtual endpoint run の Pass を fault recovery evidence へ転用しない。typed invalidation Unsupported を Fail に格下げしない |
| Punch/Loop/Arm/Monitorとblock途中frame境界の一意性、Raw vs Software Monitorの非混入をHeadless/RTで確認 | **NotRun（本 run では対象外）** | Punch/Monitor/Arm 全 case は後続 Issue/slice。今回の run は Monitor off の録音 round-trip caseであり、Monitor 非混入の全 case ではない |
| Windows/macOS/Linux既存CI Native Build/Link・Recording/RT/Project/WAV・必要real-device FeatureのCompile/Headless Testを対象SHAで確認 | **NotRun（本 run では対象外）** | main 対象 SHA の必須 CI / Daily CI 証拠は Coordinator が確認する。本 evidence は manual EXT-L3 run とローカル衛生検証だけを記録する |
| Windows GUI-L2/EXT-L3。WindowsのRecorderのEXT-L3は仮想WASAPI Endpoint→本番Callbackを通し、RF #628固定PCMと独立Oracleを照合する | **Pass（Recorder EXT-L3 case）** | terminal RunMetadata `result=pass`、workflow verdict `ext-l3-pass-candidate`、artifact/provenance 検収一致。GUI Option B と物理 Audient iD4 の扱いは変更しない |
| macOS/Linux L1必須。Native Build/Link、Headless/RT/必要Featureを既存CIの同SHAで検証 | **NotRun（本 run では対象外）** | macOS/Linux L1 は別 CI evidence。今回の Windows manual run から転用しない |
| OS/機能別Evidence。実測/NotRun/Fail/NotRequiredを混同しない | **Pass/NotRun/Unsupported を区別して記録** | Windows virtual endpoint EXT-L3 Recorder case は Pass。GUI Option B、fault injection、macOS/Linux、physical acceptance は本 run では NotRun/後続。typed invalidation と positive overflow injection は正式 Unsupported。証拠不備ではない |

## 修正の有無

workflow、harness、production code、Ruviform driver/harness、provisioning script、`.github`、`Cargo.toml`、`Cargo.lock`、`mise.toml` は変更していない。oracle、endpoint selection、stream/capture/commit/reload 判定、Pass/Fail/NotRun 条件、fail-closed SHA/rev 検証、readiness gate の判定条件は変更していない。lease 外修正が必要な不備は今回の検収では発生しなかったため、`ask` は行わなかった。

今回追加したのは evidence と lease 内 docs 3 件だけである。docs index は更新しない。

## pstack Verification 分類

| 分類 | verdict | 対象・根拠 |
| --- | --- | --- |
| Runtime Verification | **Pass（pinned post-rf1191 provisioned EXT-L3 scope）** | manual dispatch した `mise run test-recording-virtual-endpoint` が Windows Server 2025 runner の provisioned virtual WASAPI endpoint 上で exit 0、terminal RunMetadata `result=pass`。artifact 検収で provenance 一致を確認した。local `lint-actions`、`fmt-check`、`check-ruviform-rev`、`prek` は Runtime Verification ではなく static/hygiene evidence として扱う |
| Formal Verification | **NotRun / NotApplicable** | 本 gate は workflow run の観測と evidence 転記であり、Kani/TLA+/model checking/proof artifact を追加・変更していない。canonical tests を formal proof と呼ばない |
| GUI-L2/EXT-L3 fault capability/physical | **NotRun / Unsupported / 後続** | GUI、fault injection 拡張、macOS/Linux、physical acceptance は対象外。typed invalidation と positive overflow injection は正式 Unsupported であり、本 run で Pass/Fail を再判定していない |

同じ分類と verdict を PR 本文 `## Verification` に転記する。manual dispatch/artifact 検収は Runtime Verification の証拠、actionlint/prek/fmt/check 系は static/hygiene または infrastructure 結果として区別した。

## 正規の検証コマンド

ローカル検証は Microsoft Windows 11 x86_64（`10.0.26300`）で実施した。canonical 入口は mise である。cargo を直接実行した結果は使っていない。`virtual_endpoint.rs` や production/test source を変更していないため、recording package の local check/lint/test lane は本 gate の変更範囲に比例する検証としては実行していない。manual run 内では workflow が canonical `mise run test-recording-virtual-endpoint` を実行した。

| command | exit code | verdict | 要点 |
| --- | ---: | --- | --- |
| `mise run lint-actions` | 0 | Pass | actionlint pass。workflow ファイルは変更していないが、manual dispatch した workflow の static sanity を確認した |
| `mise run fmt-check`（Dispatch worktree） | 1 | Fail（validation infrastructure） | `cargo fmt --all -- --check` の起動が Windows `os error 206` で失敗し、file 単位の formatting verdict へ進まなかった。pre-approved mirror pattern で再検証する |
| mirror `mise run fmt-check` | 0 | Pass | pre-approved short-path mirror `C:\sv115fmt`（base `54e69eb73f263caf412e4e5b37c08f2482693d78` + 本 evidence/docs diff を再適用）で実行。implementation/commit は Dispatch worktree に残し、mirror は commit 対象外 |
| `mise run check-ruviform-rev` | 0 | Pass | lockfile は 36 source / single rev `543dced72218c93df510896a618024fe4eb80748`。`ui/vendor/ruviform` は存在せず、checker は `no vendor tree` で lockfile-primary の一致を確認した。`sync-ui-deps` は不要だった |
| `mise exec -- prek run --all-files` | 0 | Pass | trailing whitespace、end-of-file、YAML/TOML、mixed line ending、BOM、private key、changed workflows の hooks が pass |

## 保存した machine-readable records

保存した JSON copy は repository の text 規約に合わせて newline が正規化されている場合がある。byte 単位の一次参照は artifact archive と本文中の archive / artifact-entry sha256 とし、copy は provenance と acceptance 判定を確認するための機械可読 record として扱う。

| file | 内容 |
| --- | --- |
| [`run-47554629382/terminal-run-metadata.json`](run-47554629382/terminal-run-metadata.json) | consumer harness の terminal RunMetadata の機械可読 copy |
| [`run-47554629382/readiness-gate.json`](run-47554629382/readiness-gate.json) | provisioning readiness gate の機械可読 copy |
| [`run-47554629382/run-manifest.json`](run-47554629382/run-manifest.json) | pre-cleanup consumer evidence manifest の機械可読 copy |
| [`run-47554629382/provision-state.json`](run-47554629382/provision-state.json) | Ruviform provision primitive state の機械可読 copy |
| [`run-47554629382/provisioning-artifact-manifest.json`](run-47554629382/provisioning-artifact-manifest.json) | provisioning evidence manifest の機械可読 copy |
| [`run-47554629382/unprovision-state.json`](run-47554629382/unprovision-state.json) | Ruviform unprovision primitive state の機械可読 copy |
| [`run-47554629382/cleanup-artifact-manifest.json`](run-47554629382/cleanup-artifact-manifest.json) | cleanup evidence manifest の機械可読 copy |
| [`run-47554629382/consumer-verdict.json`](run-47554629382/consumer-verdict.json) | verdict step が raw run log へ出力した JSON の抽出 |
| [`run-47554629382/ruviform-lock-revision.txt`](run-47554629382/ruviform-lock-revision.txt) | workflow が抽出した single Ruviform lock revision |
| [`run-47554629382/ruviform-checkout-revision.txt`](run-47554629382/ruviform-checkout-revision.txt) | lock revision と actual checkout revision の記録 |
| [`run-47554629382/artifact-inspection.json`](run-47554629382/artifact-inspection.json) | artifact inventory、archive sha256、保存 record、rf#1118/rf#1191 scan の検収用索引 |

容量の大きい log、driver package、cert binary は repository へコミットせず、artifact 名・run URL・retention・archive sha256 で参照する。`vaudio-cert.cer` は public cert であっても evidence 転記の必須対象ではないためコミットしなかった。

## 実施しなかったもの

| 項目 | status | 理由 / 後続 |
| --- | --- | --- |
| workflow/harness 修正後 validation run | NotRun | lease 内で直すべき metadata/provenance 不備がなく、canonical run が Pass 水準へ達したため |
| GUI Option B | NotRun / 後続 | 本 gate の対象外 |
| fault injection 拡張 | NotRun / 後続 | 本 gate の対象外。headless fault closeout の結果を EXT-L3 evidence へ転用しない |
| macOS/Linux endpoint acceptance | NotRun / 後続 | 現行方針では macOS/Linux GUI-L2/EXT-L3 は Deferred。OS-L1 CI evidence は別途確認する |
| physical device 検証 | NotRun / 後続 | 通常必須から外す方針を維持する |
| local provisioning | NotRun / 対象外 | provision/unprovision script は GitHub-hosted ephemeral `windows-2025` runner 専用。local machine では実行していない |
| rf#1118 の追加検証 | NotRun / 対象外 | 今回は run 範囲の非回帰観測だけを記録する。rf#1118 全体の形式的保証ではない |
| rf#1191 typed invalidation の Pass 判定 | Unsupported / 対象外 | 現行 virtual endpoint architecture では正式 Unsupported。今回の consumer lane は直接検証しない |
| positive overflow injection の Pass 判定 | Unsupported / 対象外 | rf#1186 で正式 Unsupported。今回の consumer lane は直接検証しない |
| sv#115 の終了判定 | NotRun / 対象外 | 本 gate は evidence 転記まで。終了判定は Coordinator とユーザーが行う |

## 残件

- sv#115 の残り受入条件行（mock fixture、fault injection、Punch/Monitor/Arm、macOS/Linux L1、OS/機能別 Evidence の総合）は後続 slice/gate で扱う。
- 既存 CI / Daily / 必要な manual Full CI の target SHA 証拠は Coordinator が確認する。
- GUI Option B、fault injection、macOS/Linux/physical acceptance vocabulary、Punch/Monitor/Arm 全 case は broad Issue または後続 Issue で整理する。
- open-stream typed invalidation と positive overflow injection は現行 architecture/contract 上 Unsupported。capability を変える場合は Ruviform 側の設計・契約変更と別 gate が必要である。
- docs index（`docs/**/README.md`）は Coordinator が統合時に整備する。

## 判定

run `47554629382` attempt `1` は、provisioning readiness、consumer evidence artifact、cleanup artifact、terminal RunMetadata、全 provenance の検収に成功し、Windows virtual endpoint EXT-L3 Recorder case の **Pass** evidence である。EXT-L3 Pass の範囲は pinned `543dced72218c93df510896a618024fe4eb80748` に対する `54e69eb73f263caf412e4e5b37c08f2482693d78` の run に限定される。sv#115 全体の受入完了、fault injection、typed invalidation/positive overflow injection の Pass、macOS/Linux L1、GUI Option B、physical acceptance を意味しない。
