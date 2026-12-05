# TIM-04 project-side plugin-state quality matrix evidence

本ファイルは `feat/128-tim04-plugin-state-quality` partial slice の local verification を記録する。対象は synvelis#128 の project-side headless matrix であり、Issue #128 全体の最終受入ではない。local verification は merge 後の統合 CI 証拠ではない。

## 環境

- base start: `a6b73aa427d01c880cc5bdeecf3d580bbe8bdc4b`
- verified head: `74c3ee52d526c249bd1f6b7ef7cb9632db9d4877`（`origin/main` `c906f3c35b96d7382c2b79175bb18f6399ed8c64` merge 後）
- OS/Arch: Windows / x86_64
- Rust: `rustc 1.99.1 (58cf8f9c3 2026-10-13)`
- ruviform resolved rev: `8ed7cd7dd8e5e42eb43fe9bc280ed77f1eabd677`

## 実装判断と intentional behavior change

- Strict restore は plugin mutation 前に全 captured blob の presence/digest を preflight し、`BlobCorrupt`/`BlobMissing` を他の admission failure と集約する。preflight 済み bytes だけを port へ渡す。これは Strict の exact/fail-closed 契約を強める intentional behavior change である。
- Standard restore は従来どおり conditional per-record semantics で、corrupt/missing/unreadable blob を plugin へ渡さない。
- Undo/History oracle は production wiring が存在しないため no-coupling smoke oracle に留まる。copy oracle は test-local immutable copy/readback であり、production `restore_as_copy` 本体の証拠ではない。

## Matrix oracle

machine-readable rows: `evidence/sv128/tim04_project_plugin_state_quality.jsonl`（matrix 42 rows + verification 14 rows）。save matrix は quality/failure 8 input × Standard/Strict、restore matrix は port/blob/store fault、Strict blob aggregation、copy/history、permission/indeterminate を型で区別する。全 matrix row は headless deterministic fault injection で Pass。実 OS permission、実 process crash、real timeout、real ABI capability の証拠ではない。

## Canonical verification lane

| command | verdict | observed |
| --- | --- | --- |
| `mise run fmt-check` | InfrastructureFailure | exit code 1: Windows command line length os error 206 |
| `mise run check synvelis-project` | Pass | exit code 0 |
| `mise run lint synvelis-project` | Pass | exit code 0 |
| `mise run test synvelis-project --test plugin_state` | Pass | exit code 0、36 passed / 0 failed |
| `mise run test synvelis-project --test store_publish` | Pass | exit code 0 |
| `mise run test synvelis-project --test head_cas` | Pass | exit code 0 |
| `mise run test synvelis-project --test vcs06_restore_matrix` | Pass | exit code 0 |
| `mise run test synvelis-project --test tim04_vcs_history_manifest_correlation` | Pass | exit code 0 |
| `mise run test synvelis-project --test recipe_eligibility` | Pass | exit code 0 |
| `mise run test synvelis-project` | Pass | exit code 0 |
| `mise run test-project-real-fs` | Pass | exit code 0 |
| `mise run test-rt` | Pass | exit code 0 |
| `mise run check-headless-deps` | Pass | exit code 0 |

`fmt-check` は Windows command line 長制約による InfrastructureFailure であり、rustfmt violation ではない。補助証拠 `mise exec -- cargo fmt -p synvelis-project -- --check` は exit code 0（canonical = mise）。

## pstack Verification

- Runtime Verification: Pass。headless executable tests（特に `mise run test synvelis-project --test plugin_state` 36 passed / 0 failed、package tests、real-fs、RT、headless dependency lane）が runtime evidence。fmt-check のみ InfrastructureFailure。
- Formal Verification: NotRun。Kani/TLA+/model checking/proof artifact は追加していない。本 slice は deterministic executable oracle の拡張であり、新しい形式検証対象の concurrency/model を導入しないため。
- pstack session subagent review: Pass。初回 review は Strict preflight が他 admission failure 成功へ条件付けられている問題を指摘し、修正後の再 review は blocking/high correctness finding なしを確認した。

## 主張しない範囲

production Undo/History UI、composition-root wiring、`restore_as_copy` 本体、render/player/app seam、offline render、GUI、AudioLens、real ABI/CLAP/VST3/OS plugin capability、commercial plugin、physical equipment、3OS final acceptance、Issue #128 close を主張しない。plugin-originated PermissionDenied の real ABI 観測は ruviform fixture capability が別途必要である。
