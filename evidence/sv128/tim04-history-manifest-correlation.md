# sv128 TIM-04 history manifest correlation 検証記録

対象 Issue: `scarecrow173/synvelis#128`  
対象ブランチ: `fix/128-tim04-history-state-correlation`  
記録日: 2026-11-29 UTC（作業環境のローカル日付は 2026-11-29）  
OS/Arch: Windows x86_64（MINGW64_NT-10.0-26300）  
Rust/Cargo: rustc 1.99.1 / cargo 1.99.1  
ruviform resolved rev: `511e1a7944c35797942ba065c092b9263067c48a`  
Base SHA: `37b3b4c58a1c0431c3e32c6ad72d9e23c8bf2cb8`（最終検証前に取り込んだ `origin/main`）  
対象 SHA: `05e5cc949c0db2f5d1883a44487de011e336c83b`（implementation/test-oracle commit。evidence commit はこの記録だけを追加する）

ローカル検証は変更範囲の検証であり、統合検証は merge 後の対象 SHA に対する必須 CI 結果が証拠である。この記録は Issue #128 全体の製品受入ではなく、headless copy restore の historical plugin-state manifest selection slice の検証である。

## 変更境界

変更は `synvelis-project`、同 crate の headless tests、TIM-04 history manifest correlation の docs chain、この evidence に限定した。`PluginStateManifest` schema version、Project schema、canonical render recipe shape、RT callback/state-save path の filesystem IO、`Cargo.lock`、mise/CI 設定、real ABI fixture、docs index は変更していない。

`PluginStateStore` / `RestorePluginStateSource` には immutable manifest enumeration/read の additive seam を追加した。copy restore は source HEAD を無条件にコピーせず、owning `project_id`、manifest `project_revision`、locator から導いた revision、`Saved` locator では `project_head` に相関する一意の immutable manifest を選ぶ。`host_runtime_instance` / `graph_generation` は correlation key に使わない。

## canonical lane

| command | verdict | exit | observed |
| --- | --- | ---: | --- |
| `mise run fmt-check` | InfrastructureFailure | 1 | `cargo fmt --all -- --check` の起動時に Windows `os error 206`（ファイル名または拡張子が長すぎます）。rustfmt violation とは切り分ける。 |
| `cargo fmt -p synvelis-project -- --check` | Pass | 0 | 補助証拠（canonical = mise）。workspace-wide fmt の環境失敗を切り分ける package-scoped rustfmt。 |
| `mise run check synvelis-project` | Pass | 0 | `cargo check --locked --all-targets -p synvelis-project` が完了。 |
| `mise run lint synvelis-project` | Pass | 0 | `cargo clippy --locked --all-targets -p synvelis-project -- -D warnings` が完了。 |
| `mise run test synvelis-project --test plugin_state` | Pass | 0 | 27 passed / 0 failed / 0 ignored。manifest enumeration、save/restore admission、indeterminate/permission 非回帰。 |
| `mise run test synvelis-project --test vcs06_restore_matrix` | Pass | 0 | 15 passed / 0 failed / 0 ignored。historical Live/Saved copy、no-match、foreign project、ambiguity、corrupt candidate、unsupported VCS locator、invalid manifest/name-digest/schema、missing/corrupt blob、staging/resume 非回帰。 |
| `mise run test synvelis-project --test vcs06_plugin_instance_matrix` | Pass | 0 | 9 passed / 0 failed / 0 ignored。plugin instance identity/stable ID preservation 非回帰。 |
| `mise run test synvelis-project` | Pass | 0 | package の全 test binary が exit 0。 |
| `mise run check synvelis-render` | Pass | 0 | downstream render crate compile 非回帰。 |
| `mise run check synvelis-player` | Pass | 0 | downstream player crate compile 非回帰。 |
| `mise run test-rt` | Pass | 0 | workspace の rt-filtered test binaries が exit 0。 |
| `mise run check-headless-deps` | Pass | 0 | `no GUI framework deps in 12 headless crates`。 |

`mise run fmt-check` の失敗地点は rustfmt の rule evaluation ではなく workspace-wide cargo fmt process の起動である。package-scoped check は補助証拠であり、canonical failure を Pass と置き換えない。

## artifact-dependent lane

| command | verdict | reason |
| --- | --- | --- |
| `mise run test-tim04-l1` | NotRun | artifact-dependent な任意の非 blocking regression evidence であり、本 slice の必須 lane に含めない。 |
| `mise run test-tim04-real-abi` | NotRun | real ABI/app L1/EXT-L3 product acceptance は本 slice の残件である。 |
| Feature Matrix / MSRV / 3OS / GUI/EXT-L3 | NotRun | 本 slice の日常必須検証に指定されていない。 |

## slice 受入条件との対応

| slice acceptance | verdict | evidence |
| --- | --- | --- |
| stable correlation 意味論を定義し、docs chain・実装・evidence を一致させる | Pass | docs chain と branch commits `2dad1063` / `05e5cc9`。volatile runtime identity は correlation key ではない。 |
| additive seam で source HEAD と独立に immutable historical manifest を候補取得・検証・選択できる | Pass | `manifest_names` / `read_manifest` / `manifest_candidates`。`stores_enumerate_immutable_manifests_after_head_advances`。 |
| `restore_as_copy` が対象 snapshot revision/head に相関する manifest を選ぶ | Pass | `copy_restore_selects_historical_manifest_not_advanced_head` と `copy_restore_saved_head_correlation_is_required`。 |
| no-match / ambiguous / corrupt / missing blob / unsupported locator を成功にしない | Pass | `copy_restore_rejects_missing_ambiguous_corrupt_and_unsupported_candidates` と copy publish direct oracle `copy_restore_rejects_invalid_candidates_and_blob_failures_fail_closed`。後者が invalid manifest name、content-derived digest mismatch、unsupported schema、referenced blob missing、blob digest mismatch を copy restore publish path で直接観測する。Standard restore の blob corruption/missing test は copy publish evidence として転用しない。 |
| manifest/blob bytes を verbatim copy し、staged bundle HEAD が selected historical manifest を指し、source HEAD を変更しない | Pass | historical copy test が copied manifest/blob bytes と source HEAD を観測。 |
| headless seam と oracle を示し、production Undo/History UI 本体は実装しない | Pass | `vcs06_restore_matrix` / `plugin_state` / `vcs06_plugin_instance_matrix` が pass。production UI は残件。 |
| schema / Project / render recipe / RT filesystem IO を変更しない | Pass | diff に schema/recipe/RT path 変更なし。`test-rt` exit 0。 |
| PR #711 stable identity semantics を保つ | Pass | `strict_restore_accepts_exact_identity_and_ignores_volatile_runtime_identity` など既存 27 plugin_state tests が pass。 |

## 残件と非主張

この slice は production composition-root への historical restore/copy policy exposure、Undo/History production UI、VCS creative branch/Adopt/GC semantics、real ABI/offline render、real plugin capability、GUI/Native Editor、AudioLens cross-gate、commercial plugin、physical equipment、最終 3OS acceptance を実装・検証していない。schema v1 には同一 revision 内 ordering がないため、同一 project/revision/head に相関する distinct manifest が複数ある場合は順序を推測せず ambiguity として fail-closed にする。
