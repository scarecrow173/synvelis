# sv128 TIM-04 restore admission 検証記録

対象 Issue: `scarecrow173/synvelis#128`  
対象ブランチ: `fix/128-tim04-restore-admission`  
記録日: 2026-11-28 UTC（作業環境のローカル日付は 2026-11-29）  
OS/Arch: Windows x86_64（MINGW64_NT-10.0-26300）  
Rust/Cargo: rustc 1.99.1 / cargo 1.99.1  
ruviform resolved rev: `511e1a7944c35797942ba065c092b9263067c48a`  
Base SHA: `240aaf0f262b13c27d62030f82a3843412f0cc37`（最終検証前に取り込んだ `origin/main`）  
対象 SHA: `4b332926e15f81139efbdbcff21262467cf4366b`（implementation commit。evidence commit はこの記録だけを追加する）

ローカル検証は変更範囲の検証であり、統合検証は merge 後の対象 SHA に対する必須 CI 結果が証拠である。この記録は Issue #128 全体の製品受入ではなく、headless mock port/store を使う restore admission slice の検証である。

## 変更境界

変更は `synvelis-project` の plugin-state session、同 crate の mock-port テスト、TIM-04 restore admission の docs chain、この evidence に限定した。`PluginStateManifest` schema version、Project schema、canonical render recipe shape、RT callback/state-save path の filesystem IO、`Cargo.lock`、mise/CI 設定、real ABI fixture、docs index は変更していない。

`restore` は既存どおり `Standard` 意味論を持ち、追加した `restore_with_policy` へ `Standard` で委譲する。`Strict` は manifest 全体を preflight してから restore loop に入る。identity admission は captured binding の `descriptor` / `version` / `capability_revision` を、現在 project の `ProcessorBinding::Resolved` と live `PluginStatePort::describe` の両方と照合する。`host_runtime_instance` と `graph_generation` は volatile なので照合しない。

## canonical lane

| command | verdict | exit | observed |
| --- | --- | ---: | --- |
| `mise run fmt-check` | Fail（環境失敗） | 1 | `cargo fmt --all -- --check` の起動時に Windows `os error 206`（ファイル名または拡張子が長すぎます）。rustfmt violation とは切り分ける。 |
| `cargo fmt -p synvelis-project -- --check` | Pass | 0 | 補助証拠（canonical = mise）。workspace-wide fmt の環境失敗を切り分ける package-scoped rustfmt。 |
| `mise run check synvelis-project` | Pass | 0 | `cargo check --locked --all-targets -p synvelis-project` が完了。 |
| `mise run lint synvelis-project` | Pass | 0 | `cargo clippy --locked --all-targets -p synvelis-project -- -D warnings` が完了。 |
| `mise run test synvelis-project --test plugin_state` | Pass | 0 | 26 passed / 0 failed / 0 ignored。restore admission と既存 plugin-state 非回帰。 |
| `mise run test synvelis-project` | Pass | 0 | 58 result lines、667 passed / 0 failed / 3 ignored。 |
| `mise run check synvelis-player` | Pass | 0 | downstream caller の compile 非回帰。 |
| `mise run lint synvelis-player` | Pass | 0 | downstream caller の lint 非回帰。 |
| `mise run test synvelis-player --test tim04_plugin_state` | Pass | 0 | 10 passed / 0 failed / 0 ignored。session 経由 save/restore roundtrip を含む。 |
| `mise run test-rt` | Pass | 0 | 342 test binaries、cargo filter `rt_` に一致した 173 passed / 0 failed / 6 ignored / 3522 filtered out。 |
| `mise run check-headless-deps` | Pass | 0 | `no GUI framework deps in 12 headless crates`。 |

`mise run fmt-check` のみ失敗したが、失敗地点は rustfmt の rule evaluation ではなく workspace-wide cargo fmt process の起動である。同じ failure は直近の sv706 / sv122 evidence でも観測されている既知の Windows 環境制約である。package-scoped check は補助証拠であり、canonical failure を Pass と置き換えない。

## artifact-dependent lane

| command | verdict | reason |
| --- | --- | --- |
| `mise run test-tim04-l1` | NotRun | artifact-dependent な任意の非 blocking regression evidence であり、本 slice の受入条件に含めない。restore admission の authoritative 検証は headless mock port/store で完結する。 |
| `mise run test-tim04-real-abi` | NotRun | artifact-dependent な任意の非 blocking regression evidence であり、real ABI/app L1/EXT-L3 product acceptance は本 slice の残件である。 |

## slice 受入条件との対応

| slice acceptance | verdict | evidence |
| --- | --- | --- |
| additive Strict/Exact restore path を追加し、Standard restore behavior と現在 caller の API compatibility を保つ | Pass | `restore` は `restore_with_policy(..., Standard)` へ委譲。`test-player-tim04` と既存 `plugin_state` tests が pass。 |
| Strict が BestEffort / Unsupported / Failed / missing coverage / duplicate / count inconsistency を typed session failure にし、restore 呼出し前に止める | Pass | `strict_restore_rejects_non_exact_quality_before_any_restore` と `strict_restore_rejects_coverage_count_and_duplicate_inconsistency_before_mutation`。mock `restored` は 0 件。 |
| Captured record の stable identity を project binding と live describe の両方へ照合してから blob bytes を渡す | Pass | `standard_restore_detects_each_stable_identity_mismatch_before_blob_bytes`、`strict_restore_accepts_exact_identity_and_ignores_volatile_runtime_identity`。 |
| missing binding / removed processor / unresolved binding / absent live binding / descriptor-version-capability mismatch を typed outcome/error にし、その record へ `port.restore` を呼ばない | Pass | `standard_restore_identity_admission_is_fail_closed_per_record`、strict identity preflight tests。 |
| capture A → plugin B または changed identity へ rebind → bytes 未適用 → original identity へ戻した場合だけ restore 可能 | Pass | `rebind_blocks_bytes_until_original_identity_matches_again`。 |
| `host_runtime_instance` / `graph_generation` の差だけで通常 reload を拒否しない | Pass | volatile field だけを変えた Strict restore が `Restored`。 |
| blob corruption / missing blob / store denial / Unsupported / NotCaptured / missing_states / Standard conditional restore の既存 typed behavior を維持する | Pass | 既存 `restore_detects_blob_corruption_and_missing_blob`、`permission_denied_restore_matrix_is_typed_and_fail_closed`、`restore_reports_missing_states_for_processors_absent_from_manifest` などを含む 26/26 tests pass。 |
| manifest schema / Project schema / render recipe shape を変えず、RT callback/state-save path に filesystem IO を追加しない | Pass | diff に schema/recipe/RT path の変更なし。`test-rt` pass。 |

## 残件と非主張

この slice は production composition-root への Strict restore policy exposure、cross-project/copy/HEAD correlation、Undo/History の historical manifest selection、real offline render、real ABI/app L1/EXT-L3、GUI/Native Editor、commercial plugin、physical equipment、最終 3OS acceptance を実装・検証していない。Plugin-originated PermissionDenied は現行 ruviform fixture/HostError capability では Unsupported のままである。
