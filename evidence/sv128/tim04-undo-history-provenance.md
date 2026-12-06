# sv128 TIM-04 undo/history provenance 検証記録

- 対象 Issue: `scarecrow173/synvelis#128`
- 対象ブランチ: `feat/128-tim04-undo-history-provenance`
- OS/Arch: Windows x86_64（MINGW64_NT-10.0-26300）
- Rust/Cargo: rustc 1.99.1 / cargo 1.99.1
- Base SHA: `49687e94a97fe90513c143a30ba1770ae2072a53`（最終検証前に fetch/rebase した `origin/main` と同一。slice1 ordering migration `22699b62` を含む）
- 対象 SHA: `eebb35575db6e824a34082f1a48358895d1f8e5c`（implementation/test/docs commit。evidence commit はこの記録だけを追加する）

ローカル検証は変更範囲の検証であり、統合検証は merge 後の対象 SHA に対する必須 CI 結果が証拠である。本記録は Issue #128 全体の製品受入ではなく、TIM-04 undo/history provenance metadata foundation slice の headless 検証である。

なお、canonical lane 開始後に `64272698` から `eebb3557` へ oracle wording の docs-only correction を追加した。この差分は `docs/specs/tim04-undo-history-provenance.md` と `docs/test-specs/tim04-undo-history-provenance.md` のみで、Rust source/test/Cargo/mise input は同一である。fmt mirror は最終 target SHA `eebb3557` の exact archive で実行した。

## canonical lane

| command | verdict | exit | observed |
| --- | --- | ---: | --- |
| `mise run fmt-check` | InfrastructureFailure | 1 | Dispatch worktree は Windows `os error 206`。rustfmt violation ではない。 |
| `mise run fmt-check`（mirror） | Pass | 0 | pre-approved verification-only mirror `C:\sv128uh-eebb35`。`git archive` で exact target SHA を展開し diff なし。 |
| `mise run check synvelis-project` | Pass | 0 | Finished `dev` profile [unoptimized + debuginfo] target(s) in 6.86s |
| `mise run lint synvelis-project` | Pass | 0 | Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.71s |
| `mise run test synvelis-project --test tim04_undo_history_provenance` | Pass | 0 | 8 passed; 0 failed; 0 ignored |
| `mise run test synvelis-project --test controller_store` | Pass | 0 | 11 passed; 0 failed; 0 ignored |
| `mise run test synvelis-project --test plugin_state` | Pass | 0 | 46 passed; 0 failed; 0 ignored |
| `mise run test synvelis-project --test tim04_vcs_history_manifest_correlation` | Pass | 0 | 10 passed; 0 failed; 0 ignored |
| `mise run test synvelis-project` | Pass | 0 | 795 passed; 0 failed; 3 ignored across 72 test result groups |
| `mise run check synvelis-workspace` | Pass | 0 | Finished `dev` profile [unoptimized + debuginfo] target(s) in 24.90s |
| `mise run lint synvelis-workspace` | Pass | 0 | Finished `dev` profile [unoptimized + debuginfo] target(s) in 26.44s |
| `mise run test synvelis-workspace --test tim04_undo_history_provenance` | Pass | 0 | 2 passed; 0 failed; 0 ignored |
| `mise run test synvelis-workspace` | Pass | 0 | 548 passed; 0 failed; 1 ignored across 46 test result groups |
| `mise run check synvelis-app` | Pass | 0 | Finished `dev` profile [unoptimized + debuginfo] target(s) in 38.52s |
| `mise run lint synvelis-app` | Pass | 0 | Finished `dev` profile [unoptimized + debuginfo] target(s) in 42.85s |
| `mise run test synvelis-app --test tim04_undo_history_provenance` | Pass | 0 | 4 passed; 0 failed; 0 ignored |
| `mise run test synvelis-app --test tim04_save_path_wiring` | Pass | 0 | 9 passed; 0 failed; 0 ignored |
| `mise run test synvelis-app --test tim04_project_switch_reattach` | Pass | 0 | 8 passed; 0 failed; 0 ignored |
| `mise run test synvelis-app --test ui_ops` | Pass | 0 | 13 passed; 0 failed; 0 ignored |
| `mise run test synvelis-app` | Pass | 0 | 580 passed; 0 failed; 49 ignored across 88 test result groups |
| `mise run test-project-real-fs` | Pass | 0 | 3 passed; 0 failed; 0 ignored |
| `mise run test-rt` | Pass | 0 | 193 passed; 0 failed; 14 ignored across 399 test result groups |
| `mise run check-headless-deps` | Pass | 0 | check-headless-deps: no GUI framework deps in 12 headless crates |

詳細な 1 行 1 event 記録は `tim04_undo_history_provenance.jsonl` にある。ignored/filtered test は Pass 件数へ算入していない。timeout/inconclusive は発生せず、発生した場合も Pass/coverageへ算入しない。直接 cargo 実行は補助証拠とし、canonical mise lane と混同しない。`mise run fmt-check` は Dispatch worktree で InfrastructureFailure、事前承認済み short-path mirror で Passであり、mirror実行を Dispatch worktree実行とは偽らない。

## pstack Verification

- Runtime Verification: Pass（required headless executable scope）。上表の project/workspace/app focused test、consumer regression、package full test、real-FS lane、rt-filtered lane、headless dependency checkが exit 0。GUI runtime drive、real ABI、production host、offline render は本 slice の non-goal で NotRun。artifact-dependent real ABI/EXT-L3 lane は本 slice acceptanceへ使用しない。
- Formal Verification: NotRun。本 slice は Kani/TLA+/model checking/proof artifact を追加・変更していない。executable oracle を formal proof と主張しない。
- pstack session subagent review: NotRun。Dispatch は新たな Orca Worker sub-dispatch を禁止し、本作業は親セッションで直接実施した。未実行 review を実行済みとは記録しない。

## branch CI

branch CI は NotRun。synvelis `ci.yml` は workflow_dispatch 専用で pull_request/push trigger がなく、manual dispatch を routine gate にしないためである。empty checks を Pass と読み替えない。統合検証は merge 後の対象 SHA に対する CI/Daily CI 証拠として Coordinator が確認する。

## 残件と非主張

provenance status は manifest correlation の監査 evidence であり、project save成功、plugin-state exactness、BitExact、runtime restoration、RT active、capture quality の証拠ではない。slice1 ordering migrationの canonical parser/ordering key contractを消費するが、複数一致を ordering keyで unique undo/history content correlationへ昇格しない。runtime restore execution、VCS/copy runtime continuity、wire/API/UX、real ABI/EXT-L3、docs index 整備は後続である。docs index は Coordinator が統合時に整備する。
