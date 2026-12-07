# TIM-04 restore-at-attach evidence

## Measurement SHA chain

- measurement HEAD: `3186bcb1abbbb6932a1cb2ec8911aac2de92d1be`。round-3 では `origin/main` `0e3e286879dcea2ab2affd37e4abe59bc1adb115` を merge した後に全 canonical lane を実行した。
- implementation commit: `bbc0d03342e0329cae83dad44a76a5bc676ecbaf`。round-2 の B2 修正を含む。
- evidence commit: このファイルと `tim04_restore_at_attach.jsonl` を更新する commit。measurement 後の evidence-only fixed-point commit なので、final PR HEAD は measurement HEAD より進む。final HEAD は PR 本文へ記録する。
- OS/Arch: Windows/x86_64。
- artifact generation HEAD: 本 slice は real ABI artifact を生成しない。headless test artifact は各 canonical lane が既存の build/test cache 内で解決した。
- rows 内 `synvelis_sha` は measurement HEAD `3186bcb1abbbb6932a1cb2ec8911aac2de92d1be` に統一した。fmt mirror lane だけ execution shape が short-path mirror で、残りは dispatch worktree canonical である。

## Restore matrix

| case | verdict / disclosure |
|---|---|
| manifest selection | ordering key 最高値選択、ambiguous/legacy/mixed/duplicate/total ordering 不在の fail-closed を project focused oracle が観測 |
| Standard admission | production restore policy は Standard 固定。verified identity+digest の record だけ apply plan、missing/corrupt/unsupported/not captured/needs rebind は typed skip |
| Strict admission | 意味を変えていない。既存 `plugin_state` lane が Pass |
| exact-quality open/reload/boot | `restored`。verified bytes が restore hook へ届くことを independent oracle で観測。`restored` は Exact/BitExact や RT active を意味しない |
| project_new | saved manifest 不在は `new_project_no_saved_state` の typed no-op |
| missing manifest | open/reload では `no_candidates` / `no_correlated_manifest` の typed skip |
| empty registry / artifact unavailable | empty success にせず `artifact_unavailable` |
| corrupt blob | restore hook へ到達せず pre-execution typed failure |
| restore hook failure | failed lifecycle、rollback unavailable を receipt へ記録 |
| BestEffort capture quality | bytes 適用を観測しても overall `degraded/capture_quality_degraded`。`restored` へ昇格しない |
| mixed Unsupported + applied | partial continuity は overall `degraded/partial_restore`。`restored` へ昇格しない |
| endpoint unavailable / parameter enumeration mismatch | taxonomy と aggregation にはあるが、独立した focused oracle は未追加。NotRun/coverage gap として開示し、Pass に昇格しない |
| copy materialize | runtime continuity とみなさない。VCS/history correlation laneは Pass |
| RT callback | restore/filesystem IOをRT callbackへ入れていない。`test-rt` laneは後述のとおり post-fix measurement HEADで実行 |

## Lane ledger

canonical lane 20行すべてを記録する。`fmt-check` は dispatch path と short-path mirror の 2 execution row に分け、canonical 20行の lane 1を両面で開示する。full output は一時ファイルへ保存したが、その path を再現証拠とはしない。各行の `output sha256` は capture した complete stdout/stderr bytes の SHA-256であり、JSONL の `observed.output_sha256` と機械的に一致する。

| lane | canonical command | execution shape | OS/Arch | start HEAD | end HEAD | status start/end | exit | verdict | output sha256 | 要点 / 最初の失敗 |
|---|---|---|---|---|---|---|---:|---|---|---|
| fmt-check | `mise run fmt-check` | dispatch worktree canonical | windows/x86_64 | `3186bcb1abbbb6932a1cb2ec8911aac2de92d1be` | `3186bcb1abbbb6932a1cb2ec8911aac2de92d1be` | clean/clean | 1 | InfrastructureFailure | `329a4a5c90936bf524fe1f7636aaad866827bcabbfb9ca312c64924eb72ab00c` | ファイル名または拡張子が長すぎます。 (os error 206) / [fmt-check] ERROR task failed |
| fmt-check-mirror | `mise run fmt-check` | short-path mirror canonical equivalent | windows/x86_64 | `3186bcb1abbbb6932a1cb2ec8911aac2de92d1be` | `3186bcb1abbbb6932a1cb2ec8911aac2de92d1be` | clean/clean | 0 | Pass | `d9e30b38ec3f2bb2561f7d67fe2080be9bc7db4e4d6053fb11b0302d36847184` | [fmt-check] $ cargo fmt --all -- --check |
| check-project | `mise run check synvelis-project` | dispatch worktree canonical | windows/x86_64 | `3186bcb1abbbb6932a1cb2ec8911aac2de92d1be` | `3186bcb1abbbb6932a1cb2ec8911aac2de92d1be` | clean/clean | 0 | Pass | `159c8395613c91f81014ff7747eaf013a088d7be5336eede36755e68a17a57a3` | Finished `dev` profile [unoptimized + debuginfo] target(s) in 20.75s / mbx[cache]: 18 hits, 73 misses, 1 incremental; 0 B downloaded, 0 B uploaded, 9.6 MiB stored locally / mbx[savings]: 453165 compilations retrieved with a straight face. |
| lint-project | `mise run lint synvelis-project` | dispatch worktree canonical | windows/x86_64 | `3186bcb1abbbb6932a1cb2ec8911aac2de92d1be` | `3186bcb1abbbb6932a1cb2ec8911aac2de92d1be` | clean/clean | 0 | Pass | `300a5b42c458b61cb3b04b8c79c32a534642db04fa8ed5cee9a66bf6bb8ae13f` | Finished `dev` profile [unoptimized + debuginfo] target(s) in 17.07s / mbx[cache]: 0 hits, 73 misses, 1 incremental; 0 B downloaded, 0 B uploaded, 9.6 MiB stored locally / mbx[savings]: the sweep found 42.1 TiB logical nobody would miss. nobody has. |
| test-project-restore | `mise run test synvelis-project --test tim04_restore_at_attach` | dispatch worktree canonical | windows/x86_64 | `3186bcb1abbbb6932a1cb2ec8911aac2de92d1be` | `3186bcb1abbbb6932a1cb2ec8911aac2de92d1be` | clean/clean | 0 | Pass | `51d9cbf1caa32b7f48b5402790f87e092a2b8c77f2f3d3235ea4fe47145d1d97` | test result suites=1; passed=5; failed=0; ignored=0; filtered_out=0 |
| test-project-plugin-state | `mise run test synvelis-project --test plugin_state` | dispatch worktree canonical | windows/x86_64 | `3186bcb1abbbb6932a1cb2ec8911aac2de92d1be` | `3186bcb1abbbb6932a1cb2ec8911aac2de92d1be` | clean/clean | 0 | Pass | `429c66517154216c0cbbc7853fbf4ff8a587ffab46c15a97b9f064d598cdb764` | test result suites=1; passed=46; failed=0; ignored=0; filtered_out=0 |
| test-project-vcs | `mise run test synvelis-project --test tim04_vcs_history_manifest_correlation` | dispatch worktree canonical | windows/x86_64 | `3186bcb1abbbb6932a1cb2ec8911aac2de92d1be` | `3186bcb1abbbb6932a1cb2ec8911aac2de92d1be` | clean/clean | 0 | Pass | `6d9b0e260ceba0c8c161abcaf6c766730678869a4c579705e73200248e11be48` | test result suites=1; passed=10; failed=0; ignored=0; filtered_out=0 |
| test-project-undo | `mise run test synvelis-project --test tim04_undo_history_provenance` | dispatch worktree canonical | windows/x86_64 | `3186bcb1abbbb6932a1cb2ec8911aac2de92d1be` | `3186bcb1abbbb6932a1cb2ec8911aac2de92d1be` | clean/clean | 0 | Pass | `6acf493269224bc0feaceefd254aca8b213e1683424125dd19277b20ea504f55` | test result suites=1; passed=8; failed=0; ignored=0; filtered_out=0 |
| test-project-full | `mise run test synvelis-project` | dispatch worktree canonical | windows/x86_64 | `3186bcb1abbbb6932a1cb2ec8911aac2de92d1be` | `3186bcb1abbbb6932a1cb2ec8911aac2de92d1be` | clean/clean | 0 | Pass | `ce6f0b9b3cfc1a8e0769d016410d1acf9813ec49618ac9bcea27609c59b45e1c` | test result suites=73; passed=800; failed=0; ignored=3; filtered_out=0 |
| check-app | `mise run check synvelis-app` | dispatch worktree canonical | windows/x86_64 | `3186bcb1abbbb6932a1cb2ec8911aac2de92d1be` | `3186bcb1abbbb6932a1cb2ec8911aac2de92d1be` | clean/clean | 0 | Pass | `2a5cc6dc89bce287573a225dfc44d472e389174b7750f296672e9d3da3f06814` | [check] $ cargo check --locked --all-targets -p synvelis-app / Finished `dev` profile [unoptimized + debuginfo] target(s) in 1.31s / mbx[savings]: rustc believes it compiled everything. it is down 7d 12h across 14627 builds. let it believe. |
| lint-app | `mise run lint synvelis-app` | dispatch worktree canonical | windows/x86_64 | `3186bcb1abbbb6932a1cb2ec8911aac2de92d1be` | `3186bcb1abbbb6932a1cb2ec8911aac2de92d1be` | clean/clean | 0 | Pass | `5bb302c645edf05baffcc97143cba68e4cdd9f20182900d93eaf5f5d6aa2f0da` | Finished `dev` profile [unoptimized + debuginfo] target(s) in 49.81s / mbx[cache]: 2 hits, 12 misses, 88 not looked up, 90 incremental; 0 B downloaded, 0 B uploaded, 30.1 MiB stored locally / mbx[savings]: rustc believes it compiled everything. it is down 7d 12h across 14630 builds. let it believe. |
| test-app-restore | `mise run test synvelis-app --test tim04_restore_at_attach` | dispatch worktree canonical | windows/x86_64 | `3186bcb1abbbb6932a1cb2ec8911aac2de92d1be` | `3186bcb1abbbb6932a1cb2ec8911aac2de92d1be` | clean/clean | 0 | Pass | `dd17a5c703694219df0e4f5c31a0bf5197042d25bc60e06cfd5bf00ea1e8c748` | test result suites=1; passed=9; failed=0; ignored=0; filtered_out=0 |
| test-app-reattach | `mise run test synvelis-app --test tim04_project_switch_reattach` | dispatch worktree canonical | windows/x86_64 | `3186bcb1abbbb6932a1cb2ec8911aac2de92d1be` | `3186bcb1abbbb6932a1cb2ec8911aac2de92d1be` | clean/clean | 0 | Pass | `2ae348625ef8f8b4ce2b90cc52420670e61bf70bfe11b718ae11e18774159c0b` | test result suites=1; passed=8; failed=0; ignored=0; filtered_out=0 |
| test-app-save | `mise run test synvelis-app --test tim04_save_path_wiring` | dispatch worktree canonical | windows/x86_64 | `3186bcb1abbbb6932a1cb2ec8911aac2de92d1be` | `3186bcb1abbbb6932a1cb2ec8911aac2de92d1be` | clean/clean | 0 | Pass | `cfb0033979901474708d852a94475d7f8e60ccb1a3ddd221075c837b7dcc900d` | test result suites=1; passed=9; failed=0; ignored=0; filtered_out=0 |
| test-app-undo | `mise run test synvelis-app --test tim04_undo_history_provenance` | dispatch worktree canonical | windows/x86_64 | `3186bcb1abbbb6932a1cb2ec8911aac2de92d1be` | `3186bcb1abbbb6932a1cb2ec8911aac2de92d1be` | clean/clean | 0 | Pass | `8c7e139d2732809f68690c76859183968e0764d6eaf7f3cf1b06943c2f9e0fcc` | test result suites=1; passed=4; failed=0; ignored=0; filtered_out=0 |
| test-app-pc | `mise run test synvelis-app --test pc_c4_webview_composition` | dispatch worktree canonical | windows/x86_64 | `3186bcb1abbbb6932a1cb2ec8911aac2de92d1be` | `3186bcb1abbbb6932a1cb2ec8911aac2de92d1be` | clean/clean | 0 | Pass | `cf92b2552869aab65c0c78a2b86ee015c943b0b1586ba6537c472703ad309dca` | test result suites=1; passed=3; failed=0; ignored=0; filtered_out=0 |
| test-app-sf | `mise run test synvelis-app --test sf03_session_engine` | dispatch worktree canonical | windows/x86_64 | `3186bcb1abbbb6932a1cb2ec8911aac2de92d1be` | `3186bcb1abbbb6932a1cb2ec8911aac2de92d1be` | clean/clean | 0 | Pass | `504134858bd1b90322f301e4a95e391511ac34e65e206bbf627f6d35d8f5c833` | test result suites=1; passed=5; failed=0; ignored=0; filtered_out=0 |
| test-app-full | `mise run test synvelis-app` | dispatch worktree canonical | windows/x86_64 | `3186bcb1abbbb6932a1cb2ec8911aac2de92d1be` | `3186bcb1abbbb6932a1cb2ec8911aac2de92d1be` | clean/clean | 0 | Pass | `ac7bc9fc5cea582cee298d791480cd0be5e6c7ec00aa41d2f5c28138774ac6ec` | test result suites=90; passed=589; failed=0; ignored=51; filtered_out=0 |
| test-project-real-fs | `mise run test-project-real-fs` | dispatch worktree canonical | windows/x86_64 | `3186bcb1abbbb6932a1cb2ec8911aac2de92d1be` | `3186bcb1abbbb6932a1cb2ec8911aac2de92d1be` | clean/clean | 0 | Pass | `31e26077c9b541d716616a0dc64ad160117ef7626a522ce010e2b5a3a2f80211` | test result suites=1; passed=3; failed=0; ignored=0; filtered_out=0 |
| test-rt | `mise run test-rt` | dispatch worktree canonical | windows/x86_64 | `3186bcb1abbbb6932a1cb2ec8911aac2de92d1be` | `3186bcb1abbbb6932a1cb2ec8911aac2de92d1be` | clean/clean | 0 | Pass | `eb2266c192d3ec7c637cc65c4ec9fa87e0c12b18ae611464a7a128dfe2c4167e` | test result suites=402; passed=194; failed=0; ignored=14; filtered_out=3931 |
| check-headless-deps | `mise run check-headless-deps` | dispatch worktree canonical | windows/x86_64 | `3186bcb1abbbb6932a1cb2ec8911aac2de92d1be` | `3186bcb1abbbb6932a1cb2ec8911aac2de92d1be` | clean/clean | 0 | Pass | `90cd09b9d6effc2bd80d1574bdf775a515d39214b5856d1b4e77511e0ac1ff2c` | [check-headless-deps] $ node tools/check-headless-deps.mjs / Blocking waiting for file lock on package cache / check-headless-deps: no GUI framework deps in 12 headless crates |

## fmt mirror identity and cleanup

dispatch path の `mise run fmt-check` は Windows `os error 206` で rustfmt 実行前に失敗した。製品コードの formatting failure とは分離し、InfrastructureFailure とした。短パス mirror は measurement HEAD と tracked content を照合してから `mise run fmt-check` を実行し、exit 0 を得た。完了後に mirror worktree は除去した。identity record は次のとおりである。

```text
measurement_head=3186bcb1abbbb6932a1cb2ec8911aac2de92d1be
pre_reset_mirror_head=66877c00f13a9ebd8d23482caa8f32415c8a54a0
pre_reset_mirror_status:
## HEAD (no branch)
 M crates/synvelis-app/src/composition.rs
 M crates/synvelis-app/tests/tim04_restore_at_attach.rs
 M crates/synvelis-project/src/plugin_state.rs
 M crates/synvelis-project/tests/tim04_restore_at_attach.rs
 M docs/designs/tim04-restore-at-attach.md
 M docs/specs/tim04-restore-at-attach.md
 M docs/test-specs/tim04-restore-at-attach.md
pre_reset_mirror_diff_sha256=a2adfda7196898d1dae151aebf3fcdfdd0ecb05234b005c63645f5ae4cda40ab
pre_reset_target_hash_identity:
crates/synvelis-app/src/composition.rs mirror=5496136ab008039194abbece4bf8dba5e19ed500 dispatch_head=5496136ab008039194abbece4bf8dba5e19ed500
crates/synvelis-app/tests/tim04_restore_at_attach.rs mirror=c5740157f6cbce316f03121d0a7397b9a388668f dispatch_head=c5740157f6cbce316f03121d0a7397b9a388668f
crates/synvelis-project/src/plugin_state.rs mirror=71c6e89aac707ef73a63ac1d5c8bc86ebb8be5d8 dispatch_head=71c6e89aac707ef73a63ac1d5c8bc86ebb8be5d8
crates/synvelis-project/tests/tim04_restore_at_attach.rs mirror=3058d519f906f78c4841a431557d1365a5abaa80 dispatch_head=3058d519f906f78c4841a431557d1365a5abaa80
docs/designs/tim04-restore-at-attach.md mirror=ca633bc61a423fca311d06774d8cca4452f4123f dispatch_head=ca633bc61a423fca311d06774d8cca4452f4123f
docs/specs/tim04-restore-at-attach.md mirror=794f53435c2929400fdaaadc326b6095171e39ba dispatch_head=794f53435c2929400fdaaadc326b6095171e39ba
docs/test-specs/tim04-restore-at-attach.md mirror=e2fc524718f4e9b2139b0afc3825a0abaf995df7 dispatch_head=e2fc524718f4e9b2139b0afc3825a0abaf995df7
reset_exit=0
post_reset_mirror_head=3186bcb1abbbb6932a1cb2ec8911aac2de92d1be
post_reset_mirror_status:
## HEAD (no branch)
post_reset_mirror_diff_sha256=e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855
post_fmt_target_hash_identity:
crates/synvelis-app/src/composition.rs mirror=5496136ab008039194abbece4bf8dba5e19ed500 dispatch_head=5496136ab008039194abbece4bf8dba5e19ed500
crates/synvelis-app/tests/tim04_restore_at_attach.rs mirror=c5740157f6cbce316f03121d0a7397b9a388668f dispatch_head=c5740157f6cbce316f03121d0a7397b9a388668f
crates/synvelis-project/src/plugin_state.rs mirror=71c6e89aac707ef73a63ac1d5c8bc86ebb8be5d8 dispatch_head=71c6e89aac707ef73a63ac1d5c8bc86ebb8be5d8
crates/synvelis-project/tests/tim04_restore_at_attach.rs mirror=3058d519f906f78c4841a431557d1365a5abaa80 dispatch_head=3058d519f906f78c4841a431557d1365a5abaa80
docs/designs/tim04-restore-at-attach.md mirror=ca633bc61a423fca311d06774d8cca4452f4123f dispatch_head=ca633bc61a423fca311d06774d8cca4452f4123f
docs/specs/tim04-restore-at-attach.md mirror=794f53435c2929400fdaaadc326b6095171e39ba dispatch_head=794f53435c2929400fdaaadc326b6095171e39ba
docs/test-specs/tim04-restore-at-attach.md mirror=e2fc524718f4e9b2139b0afc3825a0abaf995df7 dispatch_head=e2fc524718f4e9b2139b0afc3825a0abaf995df7
post_fmt_mirror_status:
## HEAD (no branch)
post_fmt_mirror_diff_sha256=e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855
worktree_remove_exit=0
worktree_remove_output:
mirror_exists_after_remove=no
```

evidence commit によって full tree hash は fixed-point 問題で必ず進む。post-reset mirror は measurement HEAD で status clean だったため、mirror 内の tracked content は measurement HEAD tree と一致していた。round-3 evidence commit は `crates/**/*.rs` とこれら 7 file を変更しない。したがって rustfmt が読む formatting-relevant file content は final evidence commit tree と measurement HEAD で byte 一致であり、`git hash-object` の対応も上記のとおりである。

## Lease / deviation / verification boundary

- lease deviation: なし。round-3 で編集した repository file は `evidence/sv128/tim04-restore-at-attach.md` と `evidence/sv128/tim04_restore_at_attach.jsonl` に限る。`origin/main` merge は検証前取り込みであり、TIM-04 lease外 file の手動編集ではない。
- fmt mirror deviation: dispatch spec が事前承認した short-path mirror手順を使用した。mirror cleanup は完了し、残存 mirror はない。
- docs index: 編集していない。Coordinator が統合時に整備する。
- local/integration の区別: 上表は local verification であり、merge後 main の integration verification ではない。branch CI checks は PR 本文で別途開示する。
- pstack verification plane: Runtime Verification は canonical lanes と focused negative oracleで実施。Formal Verification、session-subagent review、独立 reviewer は実施していない。round-2 gate の independent review は存在するが、この worker が新たに実行した review ではない。

## Raw output handling

full logs は lease外へ恒久 evidence file を作らない方針に従い、一時 directory `C:/Users/akiyoshi/AppData/Local/Temp/tim04-round3-lanes` にだけ保存した。この path は再現証拠ではない。ledger と JSONL は command、execution shape、OS/Arch、start/end HEAD、worktree status、exit code、verdict、output SHA-256、要点を残し、未記録 laneを残さない。timeout/inconclusive/skip/artifact absent を実行済み coverage へ数えていない。ignored count は各 lane summary で開示し、ignored だけの対象を実走 Pass へ数えていない。test count は JSONL row の `summary` に aggregate されている。
