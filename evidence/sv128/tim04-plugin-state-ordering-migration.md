# sv128 TIM-04 plugin-state ordering migration 検証記録

- 対象 Issue: `scarecrow173/synvelis#128`
- 対象ブランチ: `fix/128-tim04-manifest-ordering`
- OS/Arch: Windows x86_64（MINGW64_NT-10.0-26300）
- Rust/Cargo: rustc 1.99.1 / cargo 1.99.1
- Base SHA: `a83479559b05b3596395ddcbbee404799eee709a`（最終検証前に fetch した `origin/main` と同一）
- 対象 SHA: `9a44d4030270b9dd6fc96648f3214b799606f6e5`（implementation/test/docs commit。evidence commit はこの記録だけを追加する）

ローカル検証は変更範囲の検証であり、統合検証は merge 後の対象 SHA に対する必須 CI 結果が証拠である。本記録は Issue #128 全体の製品受入ではなく、TIM04-CM-O01/O02 ordering migration slice の headless 検証である。

## canonical lane

| command | verdict | exit | observed |
| --- | --- | ---: | --- |
| `mise run fmt-check` | InfrastructureFailure | 1 | Dispatch worktree では Windows `os error 206` で cargo fmt process が起動できない。rustfmt violation ではない。 |
| `mise run fmt-check`（mirror） | Pass | 0 | pre-approved verification-only short-path mirror `C:\sv128fmt`。base `a8347955` に `git diff --binary a8347955..HEAD` を `git apply` で再適用し、HEAD/diff 同一性を確認した。implementation/commit は Dispatch worktree に残す。 |
| `mise exec -- cargo fmt -p synvelis-project -p synvelis-render -- --check` | Pass | 0 | 補助証拠（canonical = mise）。workspace fmt failure を置き換えない。 |
| `mise run check synvelis-project` | Pass | 0 | final lane exit 0。 |
| `mise run lint synvelis-project` | Pass | 0 | final lane exit 0。 |
| `mise run test synvelis-project --test plugin_state` | Pass | 0 | 46 passed / 0 failed / 0 ignored。ordered roundtrip、legacy/ordered schema、malformed key、allocation scope/poison、old reader reject、Strict/Standard 非回帰。 |
| `mise run test synvelis-project --test recipe_eligibility` | Pass | 0 | final lane exit 0。slice0 consumer regression。 |
| `mise run test synvelis-project --test tim04_vcs_history_manifest_correlation` | Pass | 0 | 10 passed / 0 failed / 0 ignored。ordered deterministic selection、duplicate/mixed/malformed fail-closed、VCS correlation 非回帰。 |
| `mise run test synvelis-project --test vcs06_restore_matrix` | Pass | 0 | 15 passed / 0 failed / 0 ignored。legacy ambiguity、verbatim copy、atomicity 非回帰。 |
| `mise run test synvelis-project --test vcs06_plugin_instance_matrix` | Pass | 0 | final lane exit 0。 |
| `mise run test synvelis-project` | Pass | 0 | package 全 test final lane exit 0。 |
| `mise run check synvelis-render` | Pass | 0 | final lane exit 0。 |
| `mise run lint synvelis-render` | Pass | 0 | final lane exit 0。 |
| `mise run test synvelis-render --test tim04_rcp01_state_projection` | Pass | 0 | 12 passed / 0 failed / 0 ignored。ordered/legacy projection、malformed key、non-promotion 非回帰。 |
| `mise run test synvelis-player --test tim04_plugin_state` | Pass | 0 | final lane exit 0。trait implementor required change なし。 |
| `mise run test-project-real-fs` | Pass | 0 | final lane exit 0。 |
| `mise run test-rt` | Pass | 0 | workspace rt-filtered final lane exit 0。 |
| `mise run check-headless-deps` | Pass | 0 | final lane exit 0。 |

詳細な 1 行 1 event 記録は `tim04_plugin_state_ordering_migration.jsonl` にある。ignored/filtered test は Pass 件数へ算入していない。直接 cargo/rustfmt 実行は補助証拠とし、canonical mise lane と混同しない。

## pstack Verification

- Runtime Verification: Pass（required headless executable scope）。上表の test lane、real-FS lane、rt-filtered lane が exit 0。GUI runtime drive、real ABI、production host、offline render は本 slice の non-goal で NotRun。
- Formal Verification: NotRun。本 slice は Kani/TLA+/model checking/proof artifact を追加・変更していない。executable oracle を formal proof と主張しない。
- pstack session subagent review: NotRun。Dispatch は sub-dispatch を禁止し、本作業は親セッションで直接実施した。未実行 review を実行済みとは記録しない。

## branch CI

branch CI は NotRun。synvelis `ci.yml` は workflow_dispatch 専用で pull_request/push trigger がなく、manual dispatch を routine gate にしないためである。empty checks を Pass と読み替えない。統合検証は merge 後の対象 SHA に対する CI/Daily CI 証拠として Coordinator が確認する。

## 残件と非主張

ordering key は選択順序だけを意味し、capture quality、external dependency exactness、BitExact、save completion、RT active の証拠ではない。独立 writer の同時採番 collision は writer 側で防止せず、restore で duplicate ordering key として fail-closed に検出する。undo/history runtime re-apply、project-switch reattach、restore execution orchestration、real ABI/EXT-L3、GUI、docs index 整備は後続である。docs index は Coordinator が統合時に整備する。
