# sv128 TIM-04 VCS history manifest correlation 検証記録

- 対象 Issue: `scarecrow173/synvelis#128`
- 対象ブランチ: `fix/128-tim04-vcs-state-correlation`
- 記録日: 2026-12-04 UTC（作業環境のローカル日付は 2026-12-05）
- OS/Arch: Windows x86_64（MINGW64_NT-10.0-26300）
- Rust/Cargo: rustc 1.99.1 / cargo 1.99.1
- ruviform resolved rev: `29ee79587b4c80327e7a6532722a7a519a976c52`
- Base SHA: `dc932999f0a6c55d7b5a60a92be02afd26bef188`（最終検証前に確認した `origin/main`）
- 対象 SHA: `64fb6f31207eb5db79ea2e6964694ced28236ff1`（implementation/test/docs commit。evidence commit はこの記録だけを追加する）

ローカル検証は変更範囲の検証であり、統合検証は merge 後の対象 SHA に対する必須 CI 結果が証拠である。この記録は Issue #128 全体の製品受入ではなく、headless `synvelis-project` の VcsStaged/VcsCommitted copy restore correlation slice の検証である。

## 変更境界

変更は `synvelis-project`、同 crate の headless tests、TIM-04 VCS history manifest correlation の docs chain、この evidence に限定した。`PluginStateManifest` schema version、Project schema、canonical render recipe shape、RT callback/state-save path の filesystem IO、`Cargo.lock`、mise/CI 設定、real ABI fixture、docs index は変更していない。

`SnapshotResolver` は source bytes の `SnapshotEnvelope.revision` を immutable metadata として snapshot projection に保持する。VCS copy restore は VCS commit id、branch/ref、repository id、project path、index generation、capture generation を project revision/head に使わず、この source revision と owning `project_id` に相関する一意な immutable manifestを選ぶ。VCS bytes から saved HEAD 名は導けないため `project_head` は照合しない。複数一致は ordering を推測せず ambiguous failure にする。

## canonical lane

| command | verdict | exit | observed |
| --- | --- | ---: | --- |
| `mise run fmt-check` | InfrastructureFailure | 1 | `cargo fmt --all -- --check` の起動時に Windows `os error 206`（ファイル名または拡張子が長すぎます）。rustfmt violation とは切り分ける。 |
| `cargo fmt -p synvelis-project -- --check` | Pass | 0 | 補助証拠（canonical = mise）。workspace-wide fmt の環境失敗を切り分ける package-scoped rustfmt。 |
| `mise run check synvelis-project` | Pass | 0 | `cargo check --locked --all-targets -p synvelis-project` が完了。 |
| `mise run lint synvelis-project` | Pass | 0 | `cargo clippy --locked --all-targets -p synvelis-project -- -D warnings` が完了。 |
| `mise run test synvelis-project --test vcs01_snapshot` | Pass | 0 | 28 passed / 0 failed / 0 ignored。Live/VCS/migrated snapshot が source revision metadata を保持し、invalid/unsupported bytes の fail-closed 非回帰。 |
| `mise run test synvelis-project --test vcs06_restore_matrix` | Pass | 0 | 15 passed / 0 failed / 0 ignored。unsupported pin 更新後も Live/Saved copy、no-match、ambiguity、corrupt candidate、invalid/blob failure、publish atomicity、staging/resume 非回帰。 |
| `mise run test synvelis-project --test vcs06_plugin_instance_matrix` | Pass | 0 | 9 passed / 0 failed / 0 ignored。plugin instance identity/stable ID preservation 非回帰。 |
| `mise run test synvelis-project --test plugin_state` | Pass | 0 | 27 passed / 0 failed / 0 ignored。manifest seam、restore admission、indeterminate/permission 非回帰。 |
| `mise run test synvelis-project --test tim04_vcs_history_manifest_correlation` | Pass | 0 | 8 passed / 0 failed / 0 ignored。committed/staged positive、migrated positive、negative oracle、metadata 不在、unsupported legacy schema、Saved project_head mismatch 非回帰。 |
| `mise run test synvelis-project` | Pass | 0 | 68 test suites、740 passed / 0 failed / 3 ignored。package 全 test binary exit 0。 |
| `mise run test-project-real-fs` | Pass | 0 | 3 passed / 0 failed / 0 ignored。real-FS crash/recovery lane。 |
| `mise run test-rt` | Pass | 0 | workspace rt-filtered lane exit 0。386 test suites で 191 passed / 0 failed / 14 ignored（3813 filtered out）。 |
| `mise run check-headless-deps` | Pass | 0 | `no GUI framework deps in 12 headless crates`。 |

`mise run fmt-check` の失敗地点は rustfmt の rule evaluation ではなく workspace-wide cargo fmt process の起動である。package-scoped check は補助証拠であり、canonical failure を Pass と置き換えない。

## pstack Verification

- Runtime Verification: Pass（required headless executable scope）。pstack GUI runtime drive は NotApplicable（本 slice は GUI/product host ではなく headless `synvelis-project` resolver/copy restore 境界）。実行済み runtime evidence は `vcs01_snapshot`、`vcs06_restore_matrix`、`vcs06_plugin_instance_matrix`、`plugin_state`、`tim04_vcs_history_manifest_correlation`、package 全 test、real-FS lane、workspace rt-filtered lane の exit 0 である。`check-headless-deps` は dependency boundary check、`check`/`lint` は static verification であり runtime proof へ昇格しない。`mise run fmt-check` は Windows `os error 206` の InfrastructureFailure であり Pass に計上しない。
- Formal Verification: NotRun。本 slice は Kani/TLA+/model checking/proof artifact、journal wire codec、authorization boundary、concurrency/model proof target を追加・変更していない。schema ordering migration も実装していない。canonical tests は executable oracle であり formal proof とは主張しない。
- pstack session subagent review: NotRun。original implementation dispatch は単独作業を指定し、independent reviewer lane を割り当てなかった。実装と検証は親セッションで直接行い、helper worker / pstack session subagent は起動していない。この follow-up は verification documentation の同期であり、未実行の review を後付けで実行済みとは記録しない。

## branch CI

| check | verdict | observed |
| --- | --- | --- |
| branch CI for `fix/128-tim04-vcs-state-correlation` | NotRun | PR #850 作成後に `gh run list --branch fix/128-tim04-vcs-state-correlation --limit 10` は `[]`、`gh pr checks 850` は `no checks reported` を返した。empty checks を Pass と読み替えない。main の統合検証は Daily CI が担う。 |

## artifact-dependent lane

| command / gate | verdict | reason |
| --- | --- | --- |
| real ABI / offline render / production host | NotRun | 本 slice の non-goal。headless evidence を製品受入と混同しない。 |
| GUI/EXT-L3 / Feature Matrix / MSRV / 3OS 横断 | NotRun | 本 slice の日常必須検証に指定されていない。 |
| production Undo/History UI / composition-root wiring | Unsupported | 本 slice では implementation surface がない。後続 lane。 |

## slice 受入条件との対応

| slice acceptance | verdict | evidence |
| --- | --- | --- |
| 最新 main から開始し、base/head/OS/ruviform rev を記録する | Pass | base `dc932999`、implementation target `64fb6f31`、Windows x86_64、ruviform `29ee7958`。 |
| VCS source bytes の envelope revision を immutable metadata として保持・利用する | Pass | `vcs01_snapshot` と `tim04_vcs_history_manifest_correlation` の resolver metadata assertions。fixed revisionや index generation は revision に使わない。 |
| project_head 不在、migrated/legacy snapshot の意味論を docs で確定する | Pass | `docs/specs/` と `docs/designs/` の VCS chain。VCS は head-insensitive、複数一致は ambiguous、supported migration は source bytes revision、unsupported legacy は resolver fail-closed。 |
| authoritative な selection を `synvelis-project` 内 1 箇所に保つ | Pass | `restore/mod.rs` の selection helper に集約。test は externally observable behavior を検証する。 |
| VcsStaged/VcsCommitted copy が一意な immutable manifestを選択し、unsupported 一律拒否をやめる | Pass | `committed_copy_selects_unique_historical_manifest_by_envelope_revision` / `staged_copy_selects_unique_manifest_without_saved_head_metadata`。 |
| no-match / ambiguous / corrupt / missing blob / digest mismatch / foreign / metadata不在 / legacy boundary で fail-closed | Pass | `vcs_copy_negative_candidates_fail_closed`、`vcs_copy_invalid_manifest_and_blob_failures_do_not_publish`、`vcs_copy_without_resolver_revision_metadata_fails_closed`、`unsupported_legacy_vcs_schema_fails_before_manifest_selection`。 |
| project_head mismatch を確認する | Pass | VCS には期待 head がないため mismatch を適用しない設計を固定し、head を持つ `Saved` locator の mismatch は `saved_project_head_mismatch_remains_fail_closed` で非回帰を確認。 |
| verbatim manifest/blob copy、destination HEAD、source HEAD 不変、identity preservation | Pass | positive tests が copied bytes、digest、destination plugin-state HEAD、source HEAD、plugin instance identity/stable IDs を観測。 |
| unsupported pin の intentional behavior change を説明する | Pass | `vcs06_restore_matrix` の pin 更新、impl-ir、この evidence。write/merge gate fixture と `evidence/sv7` / `evidence/reports/vcs-06-*` は未変更。 |
| schema / Project / render recipe / RT filesystem IO を変更しない | Pass | diff に schema/recipe/RT path 変更なし。`test-rt` exit 0。 |

## 残件と非主張

この slice は production composition-root への VCS historical restore/copy policy exposure、Undo/History production UI、destination plugin rebind/restore execution、real ABI/offline render、real plugin capability、GUI/Native Editor、creative branch/Adopt/GC semantics、AudioLens cross-gate、commercial plugin、physical equipment、最終 3OS acceptance を実装・検証していない。schema v1 には同一 revision 内 ordering がないため、同一 project/revision に相関する distinct manifest が複数ある場合は順序を推測せず ambiguity として fail-closed にする。
