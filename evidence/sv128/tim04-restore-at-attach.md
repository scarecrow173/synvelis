# TIM-04 restore-at-attach evidence

## Measurement SHA chain

- measurement HEAD: `b56a5d30c1203e1c274ed0cb17ad89d8fc3be085`。implementation commits `66fff070dc4ae11a955fcf2017fe8fe78513ad46`、`d4a70ab1350887bb53479515376cadb56d567729`、`b56a5d30c1203e1c274ed0cb17ad89d8fc3be085` と最新 `origin/main` `7db17c45be0edf8015aaf8fb0a45b99dbc296deb` の mergeを含む HEADで canonical laneを実行した。
- evidence/docs commit: このファイルと `tim04_restore_at_attach.jsonl` を更新する commit。measurement後の evidence-only fixed-point commitなので final PR HEADは measurement HEADより進む。
- OS/Arch: Windows/x86_64。artifact generation HEAD: real ABI artifactを生成しないため measurement HEADと同じ。rows内 `synvelis_sha` は measurement HEADへ統一した。
- measurement surface固定根拠: evidence working treeに対して `git diff --name-only b56a5d30c1203e1c274ed0cb17ad89d8fc3be085 -- crates Cargo.toml Cargo.lock mise.toml .github ui` を実行し、結果は空（`EMPTY`）だった。evidence/docs-only commitはこの working treeをそのまま commitするため、final HEADでも measurement surface差分はゼロである。

## Restore hardening matrix

| case | verdict / measured stream |
|---|---|
| stable_identity_binding_unavailable | Pass: stable identity mismatch / NeedsRebind inputは top-level `binding_unavailable` になり、endpoint/store failure語彙へ潰れない。bytesは restore hookへ届かない。 |
| missing_blob | Pass: 実 store fixtureで missing blobを発生させ、top-level `blob_missing`、pre-execution typed failure、restore hook未受信を観測。 |
| corrupt_blob | Pass: 実 store fixtureで corrupt blobを発生させ、top-level `blob_corrupt`、pre-execution typed failure、restore hook未受信を観測。 |
| store_read_failure | Unsupported: lease内の composition testから実 filesystem read failureを安全に注入する seamはない。typed mappingは unit oracleで `store_failed` を固定したが、実 fault behavioral Passへは昇格しない。 |
| endpoint_unavailable | Pass: mock endpoint streamで endpoint list empty を注入。record outcome=`endpoint_unavailable`、lifecycle=`not_attempted`、endpoint_rejection=`endpoint_absent`。bytes applyへ進まない。 |
| coverage_gap | NotRun: endpoint absenceと generation mismatchは独立 oracle化したが、coverage issue countだけが非ゼロで endpoint自体は存在する coverage-gap-only faultは lease内 seamから独立再現していない。Passへ昇格しない。 |
| stale_control_generation | Pass: mock endpoint streamで selected generation=9/control generation=10を注入。record outcome=`endpoint_unavailable`、endpoint_rejection=`control_generation_mismatch`、lifecycle=`not_attempted`、independent restored byte log empty。generation一致 control caseは lifecycle完了と bytes=`state` を観測。 |
| parameter_enumeration_unsupported | Pass: 有効な processing pluginへ bytes=`state`を実適用し、mock post-restore enumeration=`Unsupported`を注入。record outcome=`applied`、enumeration=`unsupported`、overall verdict=`degraded`、failure_reason=`parameter_enumeration_degraded`、failure_causesに同statusを観測。 |
| parameter_enumeration_invalidated_unknown_failed | NotRun: `Unsupported` 1statusで non-current enumeration oracleを非vacuousに固定した。`Invalidated`/`Unknown`/`Failed` の個別 behavioral faultは本 sliceでは未注入であり、Passへ昇格しない。 |
| host_lifecycle_success_order | Pass: integration plugin independent logが `stop_processing`→`deactivate`→`restore_state`→`enumerate_parameters`→`activate`→`start_processing` を観測。 |
| host_lifecycle_failure_prefix | Pass: restore failure注入で independent logが `stop_processing`→`deactivate`→`restore_state` のprefixで停止し、receiptは failed lifecycle/rollback unavailable。 |
| mixed_partial | Pass: mixed Unsupported+appliedは overall `degraded/partial_restore` のまま `restored` へ昇格しない。 |
| best_effort_degraded | Pass: BestEffort capture qualityは bytes適用後も overall `degraded/capture_quality_degraded` のまま `restored` へ昇格しない。 |
| empty_success_restored_promotion | Pass: empty registryは `artifact_unavailable`、missing manifest/project_newは typed skip/no-opであり、empty success/restored昇格は観測されない。 |

## Lane ledger

14必須laneとfmt mirrorを記録する。lane 1の dispatch worktree実行は Windows `os error 206` の InfrastructureFailureであり、product failureではない。short-path exact-commit mirrorで同一 HEAD・clean status・同一 empty diff SHA・同一 `composition.rs` hash-objectを確認した上で fmt-checkを実行し Passを記録した。full outputは一時ファイルへ保存したが、その pathを再現証拠とはしない。`output sha256` は captureした complete stdout/stderr bytesの SHA-256であり、JSONL `observed.output_sha256` と機械的に一致する。

| lane | canonical command | execution shape | OS/Arch | start HEAD | end HEAD | status start/end | exit | verdict | output sha256 | 要点 / 最初の失敗 |
|---|---|---|---|---|---|---|---:|---|---|---|
| fmt-check | `mise run fmt-check` | dispatch worktree canonical | windows/x86_64 | `b56a5d30c1203e1c274ed0cb17ad89d8fc3be085` | `b56a5d30c1203e1c274ed0cb17ad89d8fc3be085` | clean/clean | 1 | InfrastructureFailure | `329a4a5c90936bf524fe1f7636aaad866827bcabbfb9ca312c64924eb72ab00c` | ファイル名または拡張子が長すぎます。 (os error 206) / [fmt-check] ERROR task failed |
| fmt-check-mirror | `mise run fmt-check` | short-path exact-commit mirror canonical equivalent | windows/x86_64 | `b56a5d30c1203e1c274ed0cb17ad89d8fc3be085` | `b56a5d30c1203e1c274ed0cb17ad89d8fc3be085` | clean/clean | 0 | Pass | `d9e30b38ec3f2bb2561f7d67fe2080be9bc7db4e4d6053fb11b0302d36847184` | [fmt-check] $ cargo fmt --all -- --check |
| check-app | `mise run check synvelis-app` | dispatch worktree canonical | windows/x86_64 | `b56a5d30c1203e1c274ed0cb17ad89d8fc3be085` | `b56a5d30c1203e1c274ed0cb17ad89d8fc3be085` | clean/clean | 0 | Pass | `75cae91fdc573f192ef406dc0b147f71e130c8f5f8d671d483421129e3b3a4a4` | Finished `dev` profile [unoptimized + debuginfo] target(s) in 15.67s |
| lint-app | `mise run lint synvelis-app` | dispatch worktree canonical | windows/x86_64 | `b56a5d30c1203e1c274ed0cb17ad89d8fc3be085` | `b56a5d30c1203e1c274ed0cb17ad89d8fc3be085` | clean/clean | 0 | Pass | `ace5019ab7a2deb7c13c5c7d8349e6514d659b10954618d60470382474479988` | Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.91s |
| test-app-restore | `mise run test synvelis-app --test tim04_restore_at_attach` | dispatch worktree canonical | windows/x86_64 | `b56a5d30c1203e1c274ed0cb17ad89d8fc3be085` | `b56a5d30c1203e1c274ed0cb17ad89d8fc3be085` | clean/clean | 0 | Pass | `f7916b78d8a72e78c45d2cc36e2ea0b12301629ab04c208486d4cc657300fb55` | test result suites=1; passed=11; failed=0; ignored=0; filtered_out=0 |
| test-app-reattach | `mise run test synvelis-app --test tim04_project_switch_reattach` | dispatch worktree canonical | windows/x86_64 | `b56a5d30c1203e1c274ed0cb17ad89d8fc3be085` | `b56a5d30c1203e1c274ed0cb17ad89d8fc3be085` | clean/clean | 0 | Pass | `4f9b511820c6aeca22b9e3096770d1b897c901c57ddb022f5d16dc5fa1a2553c` | test result suites=1; passed=8; failed=0; ignored=0; filtered_out=0 |
| test-app-save | `mise run test synvelis-app --test tim04_save_path_wiring` | dispatch worktree canonical | windows/x86_64 | `b56a5d30c1203e1c274ed0cb17ad89d8fc3be085` | `b56a5d30c1203e1c274ed0cb17ad89d8fc3be085` | clean/clean | 0 | Pass | `ddda06849f7b6ef39e3daa2a712be5d0f4cc8e5a170234f5eb7a9a41106c3695` | test result suites=1; passed=9; failed=0; ignored=0; filtered_out=0 |
| test-app-full | `mise run test synvelis-app` | dispatch worktree canonical | windows/x86_64 | `b56a5d30c1203e1c274ed0cb17ad89d8fc3be085` | `b56a5d30c1203e1c274ed0cb17ad89d8fc3be085` | clean/clean | 0 | Pass | `4c2f2959745c2e84b31ced9f0afc8a3f12a8f468e28763b4656226187b947235` | test result suites=90; passed=595; failed=0; ignored=51; filtered_out=0 |
| check-project | `mise run check synvelis-project` | dispatch worktree canonical | windows/x86_64 | `b56a5d30c1203e1c274ed0cb17ad89d8fc3be085` | `b56a5d30c1203e1c274ed0cb17ad89d8fc3be085` | clean/clean | 0 | Pass | `4c13275fef3957721573a6235290d145627b11539cff681f5a8cc102e65bc453` | Finished `dev` profile [unoptimized + debuginfo] target(s) in 19.24s |
| lint-project | `mise run lint synvelis-project` | dispatch worktree canonical | windows/x86_64 | `b56a5d30c1203e1c274ed0cb17ad89d8fc3be085` | `b56a5d30c1203e1c274ed0cb17ad89d8fc3be085` | clean/clean | 0 | Pass | `fac2292226e8a4e803bb43c069d0a94b1c02eb9695a22181a00737fe89c667a5` | Finished `dev` profile [unoptimized + debuginfo] target(s) in 16.21s |
| test-project-restore | `mise run test synvelis-project --test tim04_restore_at_attach` | dispatch worktree canonical | windows/x86_64 | `b56a5d30c1203e1c274ed0cb17ad89d8fc3be085` | `b56a5d30c1203e1c274ed0cb17ad89d8fc3be085` | clean/clean | 0 | Pass | `6141283028613eb2d59c6b362bf59caaafc04a92e2219c3e888f7f04bad77e9d` | test result suites=1; passed=5; failed=0; ignored=0; filtered_out=0 |
| test-project-plugin-state | `mise run test synvelis-project --test plugin_state` | dispatch worktree canonical | windows/x86_64 | `b56a5d30c1203e1c274ed0cb17ad89d8fc3be085` | `b56a5d30c1203e1c274ed0cb17ad89d8fc3be085` | clean/clean | 0 | Pass | `64d1e572f174f7dc8619b4f1a90db0500ee16b1335024e6c261c5168c4e264ba` | test result suites=1; passed=46; failed=0; ignored=0; filtered_out=0 |
| test-project-full | `mise run test synvelis-project` | dispatch worktree canonical | windows/x86_64 | `b56a5d30c1203e1c274ed0cb17ad89d8fc3be085` | `b56a5d30c1203e1c274ed0cb17ad89d8fc3be085` | clean/clean | 0 | Pass | `5512eabca7bbf8a83f734486c94e606396924a4f1f5b81b048995dd7330e874f` | test result suites=73; passed=800; failed=0; ignored=3; filtered_out=0 |
| test-rt | `mise run test-rt` | dispatch worktree canonical | windows/x86_64 | `b56a5d30c1203e1c274ed0cb17ad89d8fc3be085` | `b56a5d30c1203e1c274ed0cb17ad89d8fc3be085` | clean/clean | 0 | Pass | `2d006a6848d04b57c1a70a947a1a11b9e46415844c3aa0a5e37323d192e4caa7` | test result suites=402; passed=194; failed=0; ignored=14; filtered_out=3937 |
| check-headless-deps | `mise run check-headless-deps` | dispatch worktree canonical | windows/x86_64 | `b56a5d30c1203e1c274ed0cb17ad89d8fc3be085` | `b56a5d30c1203e1c274ed0cb17ad89d8fc3be085` | clean/clean | 0 | Pass | `43300f4b506fd23f3bcc0bd5b6f209345d7950b600b524d4e820a6fc97a9b05c` | check-headless-deps: no GUI framework deps in 12 headless crates |

## Oracle evidence

- taxonomy: integration oracleが missing/corrupt blobと stable identity mismatchを実 faultとして発生させ、top-level exact reasonと additive `failure_causes`、restore hook未受信を観測した。store read failureは実 faultを起こせないため Unsupportedであって Passにしない。
- endpoint/generation: composition unit seamの mock `PublishedPluginStateEndpoints` が endpoint emptyと control generation mismatchを直接注入した。mockは production successの代用ではなく、executor/aggregator防御の evidenceである。
- parameter enumeration: 有効な processing host instanceへ bytesを実適用した後、mock enumeration status `Unsupported`を返し、byte applicationと non-current enumerationの両方を観測した。overallは `degraded` で `restored`ではない。
- lifecycle ordering: integration plugin自身の hook logを使い、receipt self-reportへ依存しない。setup noiseは `restore_state` を境界に除外した。parameter notice drainは plugin hookとして観測できないため順序証拠に含めない。
- 非vacuity: 各 negative oracleは実 fault injection、endpoint gap、generation mismatch、non-current enumerationの少なくとも1つを発生させた。固定値を expected receiptへ代入しただけの testは Passに数えない。

## 機械一致監査

- 一時 script `audit_tim04_evidence.py` が markdown ledger、JSONL rows、exit integer、output SHA-256、start/end HEADを機械照合した。`mismatch_count=0`。fmt mirror laneも同じ粒度で記録した。
- lintを含む全 laneは実行後に exit codeと complete output digestを captureした。実行前に ledgerへ Passを書いていない。

## Scope boundaryと残件

- 本 evidenceは headless/internal receipt hardeningの local verificationである。merge後の対象 SHAに対する integration verificationは branch CI/Daily CIが担う。
- real ABI/EXT-L3製品受入、undo/redo runtime re-apply、恒久 wire/API shape、UX/history surfaceは本 slice外。Issue #128全体の closeや製品受入完了を主張しない。
- coverage identityの一部（project binding unresolved、missing stable identity、coverage gapそのもの）は exact additive endpoint/binding rejectionとしては未実装であり、project-side `NeedsRebind` outcomeと coverage countの範囲に留まる。
