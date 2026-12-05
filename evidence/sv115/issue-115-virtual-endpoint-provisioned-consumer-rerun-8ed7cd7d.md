# Issue #115 RCD-01 pinned 8ed7cd7d provisioned virtual endpoint consumer rerun evidence

対象 slice は、pinned Ruviform revision `8ed7cd7dd8e5e42eb43fe9bc280ed77f1eabd677` に対する provisioned consumer rerun evidence gate である。本 evidence は rf#1191 修正後、または rf#1191 修正を取り込んだ pin の evidence ではない。Synvelis `Cargo.lock` が解決した pinned revision を read-only consumer として使い、default branch の manual-only workflow を実行した観測を記録する。

結論は、run `47497094564` attempt `1` の Windows virtual endpoint EXT-L3 Recorder case が **Pass** である。terminal RunMetadata は `result=pass` で、全 provenance 検証が一致し、consumer/cleanup 両 artifact の検収で欠損はなかった。workflow verdict は `ext-l3-pass-candidate` だった。ただしこれは sv#115 全体の受入完了を意味しない。mock fixture、fault injection、Punch/Monitor/Arm、macOS/Linux L1、GUI Option B、統合 CI 証拠は本 run の対象外である。

## Run identity と pin 境界

| 項目 | 値 |
| --- | --- |
| 記録日時 | 2026-12-05 |
| 実施者 | Orca dispatched worker `orca_session_id:5cfeb965-caeb-49d2-91c7-a21aba7620a1` |
| 対象 Issue | `scarecrow173/synvelis#115` |
| 本 gate の種別 | pinned `8ed7cd7dd8e5e42eb43fe9bc280ed77f1eabd677` provisioned consumer rerun evidence gate |
| 対象 SHA | `4b9e28ec5b98591f3e8f72ec367afb81b4e7d4d1`（dispatch 時点の main HEAD） |
| run id / attempt | `47497094564` / `1` |
| run URL | <https://github.com/scarecrow173/synvelis/actions/runs/47497094564> |
| workflow | `virtual-endpoint-consumer-acceptance` |
| event / ref | `workflow_dispatch` / `refs/heads/main` |
| run created / completed | `2026-12-05T08:03:04Z` / job completed `2026-12-05T08:10:05Z` |
| runner | GitHub-hosted `windows-2025`、runner OS `Windows`、arch `X64`、image `win25-vs2026`、image version `20261129.326.1` |
| runner OS detail | Microsoft Windows Server 2025 Datacenter `10.0.26100` |
| Ruviform lock rev | `8ed7cd7dd8e5e42eb43fe9bc280ed77f1eabd677` |
| Ruviform checkout rev | `8ed7cd7dd8e5e42eb43fe9bc280ed77f1eabd677` |
| dependency access | anonymous |

pin `8ed7cd7dd8e5e42eb43fe9bc280ed77f1eabd677` は、synvelis#28 の依存追従として PR #862 が main へ入れた resolved revision である。dispatch 前にこの worktree の `Cargo.lock` で `scarecrow173/ruviform.git` source 36 件がすべて同じ revision を指すことを確認した。rf#1191 は 2026-12-05 時点で OPEN であり、この run の evidence を post-rf1191 evidence として扱ってはいけない。

## Dispatch、watch、job conclusion

dispatch は次のコマンドで行った。

```sh
gh workflow run virtual-endpoint-consumer-acceptance.yml \
  --repo scarecrow173/synvelis \
  --ref main \
  -f expected_sha=4b9e28ec5b98591f3e8f72ec367afb81b4e7d4d1
```

run の `headSha`、workflow 内 `github_sha`、checkout 後 `target_sha`、`expected_sha` input、terminal RunMetadata `sha` はいずれも `4b9e28ec5b98591f3e8f72ec367afb81b4e7d4d1` だった。raw run log の fail-closed step には `target_sha=4b9e28ec5b98591f3e8f72ec367afb81b4e7d4d1 github_sha=4b9e28ec5b98591f3e8f72ec367afb81b4e7d4d1 expected_sha=4b9e28ec5b98591f3e8f72ec367afb81b4e7d4d1` が残っている。

watch は `gh run watch 47497094564 --repo scarecrow173/synvelis --exit-status` を foreground で行った。Orca の shell 出力/idle 上限で長時間 watch の表示が切れたため、run を cancel せず同じ run id に対して foreground watch を再開し、最終 exit status `0` を確認した。job conclusion は `success` だったが、これは acceptance verdict ではない。acceptance 判定は terminal RunMetadata と artifact 検収へ依存し、job green を Pass へ転用していない。

## 過去 run との区別

過去 run の artifact を今回 run の証拠へ転用しない。3 回の provisioned run は、対象 SHA、pin、verdict、failure signature が別である。

| run | 対象 SHA | Ruviform pin | job conclusion | terminal RunMetadata / verdict | signature |
| --- | --- | --- | --- | --- | --- |
| `45797309944` attempt `1` | `a133050b682ea0a73f45359e122431ed59ede258` | `87a7ba8ff3fbe6d4502bea27d152d7f74c105899` | `failure` | `result=fail` / `consumer-fail` | `multi-track stereo split requires >=2 channels (in=1 out=2)` |
| `45834341661` attempt `1` | `bff8114ed5056be82b6b3ce370c2141bf2e355d1` | `0479fa62e77e669a7bf84320d3d5418ffb949fc6` | `failure` | `result=fail` / `consumer-fail` | `output timestamp regressions: 9` |
| `47497094564` attempt `1` | `4b9e28ec5b98591f3e8f72ec367afb81b4e7d4d1` | `8ed7cd7dd8e5e42eb43fe9bc280ed77f1eabd677` | `success` | `result=pass` / `ext-l3-pass-candidate` | marker/RMS/latency、journal verified prefix、commit→save→reload digest chain を観測 |

stereo rerun `45834341661` の `output timestamp regressions: 9` は consumer Fail だった。rf#1118（output timestamp の間欠的 mid-stream backward-then-catch-up）は 2026-12-05 時点で OPEN であり、同系統 Fail の再現は想定内だった。今回の pinned run ではその signature は観測されず、consumer harness は Pass に到達した。この結果を過去 run へ遡及させない。

## Artifact 検収

GitHub artifact は upload-artifact v4 の immutable artifact で、workflow 側の retention 設定は 90 日である。artifact API が返した expires_at は両方とも `2027-03-05T08:03:05Z` だった。採取日時は 2026-12-05 で、run URL と artifact 名を一次参照先とする。

| artifact | id | archive sha256 | entry 数 | 欠損 |
| --- | ---: | --- | ---: | --- |
| `sv115-virtual-endpoint-consumer-47497094564-1` | `15923154183` | `1de9638783d57c022cbc707f19492f9af70e42dfeecf09546e2f44694f136f05` | 28 | なし |
| `sv115-virtual-endpoint-cleanup-47497094564-1` | `15923331508` | `abb702289917bb09ecd88b7ed7827989d2a85d4a41e46e6a2715f8cd2fa3336d` | 13 | なし |

consumer artifact には terminal RunMetadata、`readiness-gate.json`、`run-manifest.json`、`provision-state.json`、`ruviform-lock-revision.txt`、`ruviform-checkout-revision.txt`、provision exit code、harness stdout/stderr/exit code、provisioning stage log、provisioning artifact manifest、公開 cert が含まれていた。cleanup artifact には cleanup exit code、unprovision state、unprovision log、stage cleanup log、residue-check log、cleanup artifact manifest が含まれていた。全 entry の path、size、sha256 は [`run-47497094564/artifact-inspection.json`](run-47497094564/artifact-inspection.json) に記録した。

artifact の実物を download して自分で parse し、verdict step の summary だけへ依存しない検収を行った。run log 全体は size が大きいため repository へコミットせず、GitHub run を一次参照先とする。取得した raw run log の sha256 は `63068afd7089d4a09538c3dbed7c61f59e6084907955d5eb2ea95c0f4493bd21` だった。

## Terminal RunMetadata と provenance

run-metadata directory には terminal RunMetadata JSON がちょうど 1 件あった。file sha256 は `b736bdb4c37767bce3c272385765a2078e4f70a70321c02472d06a38011a9755` で、`run-manifest.json` に記録された metadata sha256 と一致した。機械可読 copy は [`run-47497094564/terminal-run-metadata.json`](run-47497094564/terminal-run-metadata.json) に保存した。

| 検証項目 | 値 / 期待値 | 結果 |
| --- | --- | --- |
| `result` | `pass` | consumer Pass |
| `repo` | `scarecrow173/synvelis` | 一致 |
| `sha` | `4b9e28ec5b98591f3e8f72ec367afb81b4e7d4d1` | 一致 |
| `level` | `ext-l3` | 一致 |
| `environment_kind` | `virtual-os-endpoint` | 一致 |
| `oracle` | `marker-rms-journal-commit-reload-v1` | 一致 |
| GitHub run evidence | `github-run:scarecrow173/synvelis:47497094564:1` | 存在 |
| Ruviform lock evidence | `ruviform-lock-rev:8ed7cd7dd8e5e42eb43fe9bc280ed77f1eabd677` | 存在 |
| Ruviform checkout evidence | `ruviform-checkout-rev:8ed7cd7dd8e5e42eb43fe9bc280ed77f1eabd677` | 存在 |
| `ruviform-lock-revision.txt` | `8ed7cd7dd8e5e42eb43fe9bc280ed77f1eabd677` | 一致 |
| `ruviform-checkout-revision.txt` | `lock_rev` / `checkout_rev` がともに `8ed7cd7dd8e5e42eb43fe9bc280ed77f1eabd677` | 一致 |
| run manifest | `github_sha` / `target_sha` / `expected_sha_input` / run id / attempt / Ruviform rev | すべて一致 |
| metadata file 数 | 1 | 一致 |
| metadata sha256 | manifest 記載値と artifact 実物 | 一致 |

terminal RunMetadata の `observed` は次だった。

> `pair[0] EXT-L3 observed through real OS streams (in=48000 Hz out=48000 Hz session_frames=150000 pumps=1567 out_cb=395 out_frames=189216); s0 markers=32 interval=100.00ms first=1024 latency=21.3ms rms=0.01168 ratio=1.01; s1 markers=32 interval=100.00ms first=1024 latency=21.3ms rms=0.01168 ratio=1.01; input_latency=Some(Ok(Some(StreamLatency { frames: 0, coverage: Unknown, provenance: Carried }))) output_latency=Ok(None); commit sources=2 takes=2 clips=2 reload_sources=2 recommit=AlreadyApplied`

harness exit code file は `0` で、harness stdout でも 1 test passed が確認できた。workflow verdict step が raw run log に出力した machine-readable record は [`run-47497094564/consumer-verdict.json`](run-47497094564/consumer-verdict.json) に抽出して保存した。内容は `verdict=ext-l3-pass-candidate`、`reason=terminal RunMetadata result=pass with matching repo/SHA/level/environment/oracle/run/revision evidence`、`terminal_metadata_count=1`、`consumer_upload_outcome=success`、`cleanup_step_outcome=success`、`cleanup_upload_outcome=success` だった。

## Provisioning readiness と cleanup

readiness gate は `ready=true`、`reason=OK` だった。provision state は `operation=provision`、`status=ok`、`exit_code=0` で、endpoint candidate は true、pair count は 1 だった。機械可読 copy は [`run-47497094564/readiness-gate.json`](run-47497094564/readiness-gate.json) と [`run-47497094564/provision-state.json`](run-47497094564/provision-state.json) に保存した。

観測された endpoint pair は次だった。

| direction | name | id |
| --- | --- | --- |
| render | `Ruviform Cable Input (Ruviform Virtual Audio Device)` | `{0.0.0.00000000}.{35cd225e-4618-4c2c-b117-08b72619b6f8}` |
| capture | `Ruviform Cable Output (Ruviform Virtual Audio Device)` | `{0.0.1.00000000}.{827fa0fc-32fa-4987-9bcb-bdc6a658f687}` |

driver package provenance は provision state に残っている。`inf_sha256=5da93e51d9c7d772286df3287efe2f8e79b0385cbe558382597a1699f85c31b3`、`cat_sha256=d2cbacb9cad61900b2c0377dd96cb5a67483770811d4aea1c69016678fc7fd57`、`sys_sha256=407c5c7ad200849f362d1428b6870f68e03a539d80cda8c4a34915bd743262f5`、publisher は `RvfVirtualAudio Probe (rf977)`、cert thumbprint は `733CBD62C09A817D7CC805F5608F4AEF7B4F9072`、cert notAfter は `2026-12-07T08:07:50Z` だった。

cleanup は consumer verdict と分離して評価する。cleanup artifact の `cleanup-exit-code.txt` は `0`、unprovision state は `operation=unprovision`、`status=ok`、`exit_code=0` で、residue-check は `leftovers=0` だった。機械可読 copy は [`run-47497094564/unprovision-state.json`](run-47497094564/unprovision-state.json) と [`run-47497094564/cleanup-artifact-manifest.json`](run-47497094564/cleanup-artifact-manifest.json) に保存した。provisioning readiness と cleanup の成功は運用 verdict であり、Pass evidence とみなしていない。Pass の根拠は terminal RunMetadata、provenance 一致、artifact 検収である。

## Pass の観測範囲と責務境界

この run は、Ruviform Cable Input への deterministic impulse train 供給、Ruviform Cable Output からの capture、production Recorder の stereo→2 mono tracks、marker/RMS/latency oracle、journal verified prefix、commit→save→reload digest chain、recommit `AlreadyApplied` を通した。endpoint 名一致だけでなく、stream open/start と callback 経由の観測が残っている。

一方で、この Passは pinned `8ed7cd7dd8e5e42eb43fe9bc280ed77f1eabd677` の virtual endpoint EXT-L3 Recorder case に限定される。rf#1118、rf#1191 の修正を検証したものではない。queue full、device loss、rate change、cancel、RT error の fault injection、Punch/Loop/Arm/Monitor 全 case、GUI Option B、macOS/Linux endpoint、physical device の証拠へ転用しない。

## 受入条件行ごとの転記

今回の run は Windows virtual endpoint EXT-L3 の pinned rerun だけを扱う。他の受入条件行へこの結果を転用しない。

| Issue 受入条件行 | 本 run における verdict | 根拠 / 後続 |
| --- | --- | --- |
| 仮想優先の置換 DoD。Ruviform#628固定PCM/ClockをSynvelis本番Recorderで記録し独立Byte/Sample Oracle、複数Track、Clock/Queue/Recovery/VerifiedPrefixを検証 | **Pass（本 run がカバーする Windows virtual endpoint EXT-L3 case）** | deterministic PCM stimulus、production Recorder、stereo→2 mono tracks、marker/RMS/latency、journal verified prefix、commit→save→reload を観測。queue full や fault recovery の拡張 case は本 run の対象外であり、行全体の統合受入をこの run だけで完了とは記録しない |
| Mock InputStream/Clock Epoch/PCM/Mono Stereo Multi-track/Raw Native FrameとRecording Journal Verified Prefixの独立Fixtureでsample/byte fidelityを検証 | **NotRun（本 run では対象外）** | mock fixture case は provisioned manual run の対象ではない。既存 headless/L1 evidence と後続 gate で扱う |
| Input drop/rate change/device loss/queue full/Cancel/RT ErrorをFake/Injected Faultで再現しRecovery/安全停止を確認 | **NotRun（本 run では対象外）** | fault injection 拡張は対象外。virtual endpoint run の Pass を fault recovery evidence へ転用しない |
| Punch/Loop/Arm/Monitorとblock途中frame境界の一意性、Raw vs Software Monitorの非混入をHeadless/RTで確認 | **NotRun（本 run では対象外）** | Punch/Monitor/Arm 全 case は後続 Issue/slice。今回の run は Monitor off の録音 round-trip caseであり、Monitor 非混入の全 case ではない |
| Windows/macOS/Linux既存CI Native Build/Link・Recording/RT/Project/WAV・必要real-device FeatureのCompile/Headless Testを対象SHAで確認 | **NotRun（本 run では対象外）** | main 対象 SHA の必須 CI / Daily CI 証拠は Coordinator が確認する。本 evidence は manual EXT-L3 run とローカル衛生検証だけを記録する |
| Windows GUI-L2/EXT-L3。WindowsのRecorderのEXT-L3は仮想WASAPI Endpoint→本番Callbackを通し、RF #628固定PCMと独立Oracleを照合する | **Pass（Recorder EXT-L3 case）** | terminal RunMetadata `result=pass`、workflow verdict `ext-l3-pass-candidate`、artifact/provenance 検収一致。GUI Option B と物理 Audient iD4 の扱いは変更しない |
| macOS/Linux L1必須。Native Build/Link、Headless/RT/必要Featureを既存CIの同SHAで検証 | **NotRun（本 run では対象外）** | macOS/Linux L1 は別 CI evidence。今回の Windows manual run から転用しない |
| OS/機能別Evidence。実測/NotRun/Fail/NotRequiredを混同しない | **Pass/NotRun を区別して記録** | Windows virtual endpoint EXT-L3 Recorder case は Pass。GUI Option B、fault injection、macOS/Linux、physical acceptance は本 run では NotRun/後続。証拠不備ではない |

## 修正の有無

workflow と harness は変更していない。terminal RunMetadata、readiness、run manifest、artifact upload、cleanup record はそろっており、lease 内で修正すべき metadata/provenance 不備はなかった。oracle、endpoint selection、stream/capture/commit/reload 判定、production Recorder 呼出し、Pass/Fail/NotRun 条件、fail-closed SHA/rev 検証、readiness gate の判定条件は変更していない。修正がないため validation dispatch は行っていない。

今回追加したのは evidence と、run 実施により古くなった status 記述の最小更新だけである。docs index は更新しない。

## pstack Verification 分類

| 分類 | verdict | 対象・根拠 |
| --- | --- | --- |
| Runtime Verification | **Pass（pinned provisioned EXT-L3 scope）** | manual dispatch した `mise run test-recording-virtual-endpoint` が Windows Server 2025 runner の provisioned virtual WASAPI endpoint 上で exit 0、terminal RunMetadata `result=pass`。artifact 検収で provenance 一致を確認した。local `lint-actions`、`check-ruviform-rev`、`prek` は Runtime Verification ではなく static/hygiene evidence として扱う |
| Formal Verification | **NotRun / NotApplicable** | 本 gate は workflow run の観測と evidence 転記であり、Kani/TLA+/model checking/proof artifact を追加・変更していない。canonical tests を formal proof と呼ばない |

同じ分類と verdict を PR 本文 `## Verification` に転記した。manual dispatch/artifact 検収は Runtime Verification の証拠、actionlint/prek/fmt/check 系は static/hygiene または infrastructure 結果として区別した。

## 正規の検証コマンド

ローカル検証は Microsoft Windows 11 x86_64（`10.0.26300.9974`）で実施した。canonical 入口は mise である。cargo を直接実行した結果は使っていない。`virtual_endpoint.rs` を変更していないため、recording package の local check/lint/test lane は本 gate の変更範囲に比例する検証としては実行していない。manual run 内では workflow が canonical `mise run test-recording-virtual-endpoint` を実行した。

| command | exit code | verdict | 要点 |
| --- | ---: | --- | --- |
| `mise run sync-ui-deps` | 0 | Pass（環境同期） | ignored な生成物 `ui/vendor/ruviform` を lock rev `8ed7cd7dd8e5e42eb43fe9bc280ed77f1eabd677` へ同期した。commit 対象外のローカル生成物の更新であり、Ruviform リポジトリや `Cargo.lock` は変更していない |
| `mise run lint-actions` | 0 | Pass | actionlint pass。workflow ファイルは変更していないが、manual dispatch した workflow の static sanity を確認した |
| `mise run fmt-check` | 1 | Fail（validation infrastructure） | `cargo fmt --all -- --check` の起動が Windows `os error 206` で失敗し、file 単位の formatting verdict へ進まなかった。Orca worktreeと短い main checkoutの両方で同じ結果だった。本 gate は Rust code を変更していない。formatting 違反の証拠ではないが、canonical check の Pass でもない |
| `mise run check-ruviform-rev`（初回） | 1 | Fail（stale generated vendor） | `.worktreeinclude` で引き継いだ ignored 生成物 `ui/vendor/ruviform` が旧 rev `29ee79587b4c80327e7a6532722a7a519a976c52` だった。fail-closed の検出として期待どおりであり、`sync-ui-deps` で復旧した |
| `mise run check-ruviform-rev`（同期後） | 0 | Pass | lockfile は 36 source / single rev `8ed7cd7dd8e5e42eb43fe9bc280ed77f1eabd677`、同期後の `ui/vendor/ruviform/REV` も同じ revision で一致した |
| `mise exec -- prek run --all-files` | 0 | Pass | trailing whitespace、EOF、YAML/TOML、mixed line ending、BOM、private key、actionlint の全 hook pass |

## 保存した machine-readable records

保存した JSON copy は repository の text 規約に合わせて newline が正規化されている場合がある。byte 単位の一次参照は artifact archive と本文中の archive / artifact-entry sha256 とし、copy は provenance と acceptance 判定を確認するための機械可読 record として扱う。

| file | 内容 |
| --- | --- |
| [`run-47497094564/terminal-run-metadata.json`](run-47497094564/terminal-run-metadata.json) | consumer harness の terminal RunMetadata の機械可読 copy |
| [`run-47497094564/readiness-gate.json`](run-47497094564/readiness-gate.json) | provisioning readiness gate の機械可読 copy |
| [`run-47497094564/run-manifest.json`](run-47497094564/run-manifest.json) | pre-cleanup consumer evidence manifest の機械可読 copy |
| [`run-47497094564/provision-state.json`](run-47497094564/provision-state.json) | Ruviform provision primitive state の機械可読 copy |
| [`run-47497094564/provisioning-artifact-manifest.json`](run-47497094564/provisioning-artifact-manifest.json) | provisioning evidence manifest の機械可読 copy |
| [`run-47497094564/unprovision-state.json`](run-47497094564/unprovision-state.json) | Ruviform unprovision primitive state の機械可読 copy |
| [`run-47497094564/cleanup-artifact-manifest.json`](run-47497094564/cleanup-artifact-manifest.json) | cleanup evidence manifest の機械可読 copy |
| [`run-47497094564/consumer-verdict.json`](run-47497094564/consumer-verdict.json) | verdict step が raw run log へ出力した JSON の抽出 |
| [`run-47497094564/ruviform-lock-revision.txt`](run-47497094564/ruviform-lock-revision.txt) | workflow が抽出した single Ruviform lock revision |
| [`run-47497094564/ruviform-checkout-revision.txt`](run-47497094564/ruviform-checkout-revision.txt) | lock revision と actual checkout revision の記録 |
| [`run-47497094564/artifact-inspection.json`](run-47497094564/artifact-inspection.json) | artifact inventory、archive sha256、保存 record の検収用索引 |

容量の大きい log、driver package、cert binary は repository へコミットせず、artifact 名・run URL・retention・archive sha256 で参照する。`vaudio-cert.cer` は public cert であっても evidence 転記の必須対象ではないためコミットしなかった。

## 実施しなかったもの

| 項目 | status | 理由 / 後続 |
| --- | --- | --- |
| workflow/harness 修正後 validation run | NotRun | lease 内で直すべき metadata/provenance 不備がなく、canonical run が Pass 水準へ達したため |
| GUI Option B | NotRun / 後続 | 本 gate の対象外 |
| fault injection 拡張 | NotRun / 後続 | 本 gate の対象外 |
| macOS/Linux endpoint acceptance | NotRun / 後続 | 現行方針では macOS/Linux GUI-L2/EXT-L3 は Deferred。OS-L1 CI evidence は別途確認する |
| physical device 検証 | NotRun / 後続 | 通常必須から外す方針を維持する |
| local provisioning | NotRun / 対象外 | provision/unprovision script は GitHub-hosted ephemeral `windows-2025` runner 専用。local machine では実行していない |
| rf#1118 の修正・検証 | NotRun / 対象外 | Ruviform 側の責務。今回の evidence は同 Issue の修正後 evidence ではない |
| rf#1191 の修正・検証 | NotRun / 対象外 | Ruviform 側の責務。今回の evidence は post-rf1191 evidence ではない |
| sv#115 の終了判定 | NotRun / 対象外 | 本 gate は evidence 転記まで。終了判定は Coordinator とユーザーが行う |

## 残件

- rf#1118 の修正、rf#1191 の修正、またはそれらを取り込んだ Ruviform pin へ進んだ後の provisioned consumer rerun と evidence 追記。今回の evidence は pinned `8ed7cd7dd8e5e42eb43fe9bc280ed77f1eabd677` のものであり、post-rf1191 evidence ではない。
- sv#115 の残り受入条件行（mock fixture、fault injection、Punch/Monitor/Arm、macOS/Linux L1、OS/機能別 Evidence の総合）は後続 slice/gate で扱う。
- merge 後 main SHA に対する必須 CI / Daily CI の統合検証は Coordinator が確認する。
- docs index（`docs/**/README.md`）は Coordinator が統合時に整備する。

## 判定

run `47497094564` attempt `1` は、provisioning readiness、consumer evidence artifact、cleanup artifact、terminal RunMetadata、全 provenance の検収に成功し、Windows virtual endpoint EXT-L3 Recorder case の **Pass** evidence である。EXT-L3 Pass の範囲は pinned `8ed7cd7dd8e5e42eb43fe9bc280ed77f1eabd677` に対する `4b9e28ec5b98591f3e8f72ec367afb81b4e7d4d1` の run に限定される。sv#115 全体の受入完了、post-rf1191 evidence、macOS/Linux L1、fault injection、GUI Option B、physical acceptance を意味しない。
