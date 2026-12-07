# TIM-04 restore-at-attach evidence

## Measurement SHA chain

- measurement HEAD: `725a73af1067d8d5871ea2f49b5b04b723e8bdd3`。round-1 implementation commits `66fff070dc4ae11a955fcf2017fe8fe78513ad46`、`d4a70ab1350887bb53479515376cadb56d567729`、`b56a5d30c1203e1c274ed0cb17ad89d8fc3be085` と round-2 endpoint oracle commit `725a73af1067d8d5871ea2f49b5b04b723e8bdd3` を含む HEADで canonical laneを実行した。最新 `origin/main` `7db17c45be0edf8015aaf8fb0a45b99dbc296deb` はこの HEADの ancestorである。
- evidence/docs commit: このファイルと `tim04_restore_at_attach.jsonl` を更新する commit。measurement後の evidence-only fixed-point commitなので final PR HEADは measurement HEADより進む。
- OS/Arch: Windows/x86_64。artifact generation HEAD: real ABI artifactを生成しないため measurement HEADと同じ。rows内 `synvelis_sha` は measurement HEADへ統一した。round-2変更は `composition.rs` の `#[cfg(test)]` endpoint oracle追加だが、fmt mirrorを含む14必須laneを同じ measurement HEADで再実行した。
- measurement surface固定根拠: evidence working treeに対して `git diff --name-only 725a73af1067d8d5871ea2f49b5b04b723e8bdd3 -- crates Cargo.toml Cargo.lock mise.toml .github ui` を実行し、結果は空（`EMPTY`）だった。evidence/docs-only commitはこの working treeをそのまま commitするため、final HEADでも measurement surface差分はゼロである。

## Restore hardening matrix

| case | verdict / measured stream |
|---|---|
| stable_identity_binding_unavailable | Pass: stable identity mismatch / NeedsRebind inputは top-level `binding_unavailable` になり、endpoint/store failure語彙へ潰れない。bytesは restore hookへ届かない。 |
| missing_blob | Pass: 実 store fixtureで missing blobを発生させ、top-level `blob_missing`、pre-execution typed failure、restore hook未受信を観測。 |
| corrupt_blob | Pass: 実 store fixtureで corrupt blobを発生させ、top-level `blob_corrupt`、pre-execution typed failure、restore hook未受信を観測。 |
| store_read_failure | Unsupported: lease内の composition testから実 filesystem read failureを安全に注入する seamはない。typed mappingは unit oracleで `store_failed` を固定したが、実 fault behavioral Passへは昇格しない。 |
| endpoint_unavailable | Pass: mock endpoint streamで endpoint list empty を注入。record outcome=`endpoint_unavailable`、lifecycle=`not_attempted`、endpoint_rejection=`endpoint_absent`。live processing pluginの independent restored byte logが emptyであることを確認し、endpoint available positive controlでは bytes=`state` が同じ logへ届いた。 |
| endpoint_unavailable_multi_partial | Pass: 2 record planで applied recordと endpoint-unavailable recordを混在させた。independent byte logは `applied-state` 1件だけを観測し `unavailable-state` を観測しない。record outcomesは `applied` + `endpoint_unavailable`、overall `degraded`/`partial`/`partial_restore` で `restored` 昇格なし。 |
| coverage_gap | NotRun: endpoint absenceと generation mismatchは独立 oracle化したが、coverage issue countだけが非ゼロで endpoint自体は存在する coverage-gap-only faultは lease内 seamから独立再現していない。Passへ昇格しない。 |
| stale_control_generation | Pass: mock endpoint streamで selected generation=9/control generation=10を注入。record outcome=`endpoint_unavailable`、endpoint_rejection=`control_generation_mismatch`、lifecycle=`not_attempted`、independent restored byte log empty。generation一致 control caseは lifecycle完了と bytes=`state` を観測。 |
| parameter_enumeration_unsupported | Pass: 有効な processing pluginへ bytes=`state`を実適用し、mock post-restore enumeration=`Unsupported`を注入。record outcome=`applied`、enumeration=`unsupported`、overall verdict=`degraded`、failure_reason=`parameter_enumeration_degraded`、failure_causesに同statusを観測。 |
| parameter_enumeration_invalidated_unknown_failed | NotRun: `Unsupported` 1statusで non-current enumeration oracleを非vacuousに固定した。`Invalidated`/`Unknown`/`Failed` の個別 behavioral faultは本 sliceでは未注入であり、Passへ昇格しない。 |
| host_lifecycle_success_order | Pass: integration plugin independent logが `stop_processing`→`deactivate`→`restore_state`→`enumerate_parameters`→`activate`→`start_processing` を観測。 |
| host_lifecycle_failure_prefix | Pass: restore failure注入で independent logが `stop_processing`→`deactivate`→`restore_state` のprefixで停止し、receiptは failed lifecycle/rollback unavailable。 |
| mixed_partial | Pass: mixed Unsupported+appliedは overall `degraded/partial_restore` のまま `restored` へ昇格しない。endpoint unavailable mixed partialは endpoint_unavailable_multi_partial rowで別途固定した。 |
| best_effort_degraded | Pass: BestEffort capture qualityは bytes適用後も overall `degraded/capture_quality_degraded` のまま `restored` へ昇格しない。 |
| empty_success_restored_promotion | Pass: empty registryは `artifact_unavailable`、missing manifest/project_newは typed skip/no-opであり、empty success/restored昇格は観測されない。 |

## Lane ledger

14必須lane、fmt mirror、filtered unit oracle補助laneを記録する。lane 1の dispatch worktree実行は Windows `os error 206` の InfrastructureFailureであり、product failureではない。short-path exact-commit mirrorで同一 HEAD・clean status・同一 empty diff SHA・同一 `composition.rs` hash-objectを確認した上で fmt-checkを実行し Passを記録した。`unit-composition-oracle` は endpoint/generation/enumeration unit oracleの attributionを明示する補助laneであり、canonical full laneの代替ではない。full outputは一時ファイルへ保存したが、その pathを再現証拠とはしない。`output sha256` は captureした complete stdout/stderr bytesの SHA-256であり、JSONL `observed.output_sha256` と機械的に一致する。

| lane | canonical command | execution shape | OS/Arch | start HEAD | end HEAD | status start/end | exit | verdict | output sha256 | 要点 / 最初の失敗 |
|---|---|---|---|---|---|---|---:|---|---|---|
| fmt-check | `mise run fmt-check` | dispatch worktree canonical | windows/x86_64 | `725a73af1067d8d5871ea2f49b5b04b723e8bdd3` | `725a73af1067d8d5871ea2f49b5b04b723e8bdd3` | clean/clean | 1 | InfrastructureFailure | `329a4a5c90936bf524fe1f7636aaad866827bcabbfb9ca312c64924eb72ab00c` | ファイル名または拡張子が長すぎます。 (os error 206) / [fmt-check] ERROR task failed |
| fmt-check-mirror | `mise run fmt-check` | short-path exact-commit mirror canonical equivalent | windows/x86_64 | `725a73af1067d8d5871ea2f49b5b04b723e8bdd3` | `725a73af1067d8d5871ea2f49b5b04b723e8bdd3` | clean/clean | 0 | Pass | `d9e30b38ec3f2bb2561f7d67fe2080be9bc7db4e4d6053fb11b0302d36847184` | [fmt-check] $ cargo fmt --all -- --check |
| check-app | `mise run check synvelis-app` | dispatch worktree canonical | windows/x86_64 | `725a73af1067d8d5871ea2f49b5b04b723e8bdd3` | `725a73af1067d8d5871ea2f49b5b04b723e8bdd3` | clean/clean | 0 | Pass | `57cf185de87a5b5fa1ceccf88f801def58ed7d0d3fb258b8294bb01d684434a0` | Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.97s |
| lint-app | `mise run lint synvelis-app` | dispatch worktree canonical | windows/x86_64 | `725a73af1067d8d5871ea2f49b5b04b723e8bdd3` | `725a73af1067d8d5871ea2f49b5b04b723e8bdd3` | clean/clean | 0 | Pass | `264a92951c3cacd8ed94644a135d99a5d1ca30bf889b39293f63d2d30d601748` | Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.75s |
| test-app-restore | `mise run test synvelis-app --test tim04_restore_at_attach` | dispatch worktree canonical | windows/x86_64 | `725a73af1067d8d5871ea2f49b5b04b723e8bdd3` | `725a73af1067d8d5871ea2f49b5b04b723e8bdd3` | clean/clean | 0 | Pass | `ae60070af9dbe6b33658a3a447d60634c4cdb2440e5e89d2eb9d3c495fa1fe30` | test result suites=1; passed=11; failed=0; ignored=0; filtered_out=0 |
| test-app-reattach | `mise run test synvelis-app --test tim04_project_switch_reattach` | dispatch worktree canonical | windows/x86_64 | `725a73af1067d8d5871ea2f49b5b04b723e8bdd3` | `725a73af1067d8d5871ea2f49b5b04b723e8bdd3` | clean/clean | 0 | Pass | `4541f9ce7eec6b9ba1ecc6cdc4d4acc0abae9a42606f1bcbc62289708532399e` | test result suites=1; passed=8; failed=0; ignored=0; filtered_out=0 |
| test-app-save | `mise run test synvelis-app --test tim04_save_path_wiring` | dispatch worktree canonical | windows/x86_64 | `725a73af1067d8d5871ea2f49b5b04b723e8bdd3` | `725a73af1067d8d5871ea2f49b5b04b723e8bdd3` | clean/clean | 0 | Pass | `fd1e7826facb7ff9b536d434f036db519e8cfbf3c33d5109d82bae031c675e42` | test result suites=1; passed=9; failed=0; ignored=0; filtered_out=0 |
| test-app-full | `mise run test synvelis-app` | dispatch worktree canonical | windows/x86_64 | `725a73af1067d8d5871ea2f49b5b04b723e8bdd3` | `725a73af1067d8d5871ea2f49b5b04b723e8bdd3` | clean/clean | 0 | Pass | `24cfb99bcc0bc1353e27a7d85b2de6fc962f079bfae77e457a05f42130d3df8a` | test result suites=90; passed=596; failed=0; ignored=51; filtered_out=0 |
| check-project | `mise run check synvelis-project` | dispatch worktree canonical | windows/x86_64 | `725a73af1067d8d5871ea2f49b5b04b723e8bdd3` | `725a73af1067d8d5871ea2f49b5b04b723e8bdd3` | clean/clean | 0 | Pass | `a970720075654548d69f075035fc72839225d3857456a6deb5b63acefbb5e2c5` | Finished `dev` profile [unoptimized + debuginfo] target(s) in 1.06s |
| lint-project | `mise run lint synvelis-project` | dispatch worktree canonical | windows/x86_64 | `725a73af1067d8d5871ea2f49b5b04b723e8bdd3` | `725a73af1067d8d5871ea2f49b5b04b723e8bdd3` | clean/clean | 0 | Pass | `92b5a14f5ab16c22924976bfb03dd24ec2c4c117f72fb4faf3c13eba0454a1b7` | Finished `dev` profile [unoptimized + debuginfo] target(s) in 1.10s |
| test-project-restore | `mise run test synvelis-project --test tim04_restore_at_attach` | dispatch worktree canonical | windows/x86_64 | `725a73af1067d8d5871ea2f49b5b04b723e8bdd3` | `725a73af1067d8d5871ea2f49b5b04b723e8bdd3` | clean/clean | 0 | Pass | `ab400002f00dea0ab3d41fc45db9d9c57703c1e4f6dba44747150f69fd18dacf` | test result suites=1; passed=5; failed=0; ignored=0; filtered_out=0 |
| test-project-plugin-state | `mise run test synvelis-project --test plugin_state` | dispatch worktree canonical | windows/x86_64 | `725a73af1067d8d5871ea2f49b5b04b723e8bdd3` | `725a73af1067d8d5871ea2f49b5b04b723e8bdd3` | clean/clean | 0 | Pass | `33fadb02e38db821fe7a5438904d5cf49edf85430335ef72941f16dd121854f3` | test result suites=1; passed=46; failed=0; ignored=0; filtered_out=0 |
| test-project-full | `mise run test synvelis-project` | dispatch worktree canonical | windows/x86_64 | `725a73af1067d8d5871ea2f49b5b04b723e8bdd3` | `725a73af1067d8d5871ea2f49b5b04b723e8bdd3` | clean/clean | 0 | Pass | `11b0e828a5a7b9afd33ede10acc960d3e85b00689497e935b62f147289e587df` | test result suites=73; passed=800; failed=0; ignored=3; filtered_out=0 |
| test-rt | `mise run test-rt` | dispatch worktree canonical | windows/x86_64 | `725a73af1067d8d5871ea2f49b5b04b723e8bdd3` | `725a73af1067d8d5871ea2f49b5b04b723e8bdd3` | clean/clean | 0 | Pass | `63e16f94b1dd5557b9905d86299d0c2a7207fd11348ed4dd87ba25b8d57533f9` | test result suites=402; passed=194; failed=0; ignored=14; filtered_out=3938 |
| check-headless-deps | `mise run check-headless-deps` | dispatch worktree canonical | windows/x86_64 | `725a73af1067d8d5871ea2f49b5b04b723e8bdd3` | `725a73af1067d8d5871ea2f49b5b04b723e8bdd3` | clean/clean | 0 | Pass | `43300f4b506fd23f3bcc0bd5b6f209345d7950b600b524d4e820a6fc97a9b05c` | check-headless-deps: no GUI framework deps in 12 headless crates |
| unit-composition-oracle | `mise run test synvelis-app --lib composition::tests` | auxiliary filtered unit oracle; canonical full laneの代替ではない | windows/x86_64 | `725a73af1067d8d5871ea2f49b5b04b723e8bdd3` | `725a73af1067d8d5871ea2f49b5b04b723e8bdd3` | clean/clean | 0 | Pass | `d16daed57938022b19d8489300c497c820d41da53d454c5eb21b5edad35e619b` | test result suites=1; passed=10; failed=0; ignored=0; filtered_out=9 |

## Oracle evidence

- taxonomy: integration oracleが missing/corrupt blobと stable identity mismatchを実 faultとして発生させ、top-level exact reasonと additive `failure_causes`、restore hook未受信を観測した。store read failureは実 faultを起こせないため Unsupportedであって Passにしない。
- endpoint: composition unit seamの mock `PublishedPluginStateEndpoints` が endpoint emptyを直接注入した。single-record oracleは testから `execute_restore_record` を直接呼ばず `execute_restore_plan` を通り、independent restored byte log emptyと endpoint available positive controlを比較した。multi-record oracleは applied recordと endpoint-unavailable recordを同じ planで実行し、independent byte logが `applied-state` だけを持ち `unavailable-state` を持たないこと、overallが `degraded/partial_restore` で `restored` に昇格しないことを観測した。mockは production successの代用ではなく、executor/aggregator防御の evidenceである。
- generation: composition unit seamで control generation mismatchを注入し、bytes未到達と generation一致 controlの bytes到達を比較した。
- parameter enumeration: 有効な processing host instanceへ bytesを実適用した後、mock enumeration status `Unsupported`を返し、byte applicationと non-current enumerationの両方を観測した。overallは `degraded` で `restored`ではない。
- lifecycle ordering: integration plugin自身の hook logを使い、receipt self-reportへ依存しない。setup noiseは `restore_state` を境界に除外した。parameter notice drainは plugin hookとして観測できないため順序証拠に含めない。
- 非vacuity: 各 negative oracleは実 fault injection、endpoint gap、generation mismatch、non-current enumerationの少なくとも1つを発生させた。固定値を expected receiptへ代入しただけの testは Passに数えない。filtered unit oracle laneは10件実行・0件失敗で、endpoint absenceと multi-record endpoint partialを含む。

## 機械一致監査

- 一時 script `audit_tim04_evidence.py` が markdown ledger、JSONL rows、exit integer、output SHA-256、start/end HEADを機械照合した。`mismatch_count=0`。fmt mirror laneと filtered unit oracle補助laneも同じ粒度で記録した。
- lintを含む全 laneは実行後に exit codeと complete output digestを captureした。実行前に ledgerへ Passを書いていない。

## Scope boundaryと残件

- 本 evidenceは headless/internal receipt hardeningの local verificationである。merge後の対象 SHAに対する integration verificationは branch CI/Daily CIが担う。
- endpoint unavailable oracleは composition executor/aggregatorの unit seam evidenceである。project-side admissionを通る production-shaped endpoint-absent faultでは、coverage/binding問題が先に `NeedsRebind` 系へ分類されるため、この unit oracleを production planning pathの証拠へ昇格しない。
- real ABI/EXT-L3製品受入、undo/redo runtime re-apply、恒久 wire/API shape、UX/history surfaceは本 slice外。Issue #128全体の closeや製品受入完了を主張しない。
- coverage identityの一部（project binding unresolved、missing stable identity、coverage gapそのもの）は exact additive endpoint/binding rejectionとしては未実装であり、project-side `NeedsRebind` outcomeと coverage countの範囲に留まる。
