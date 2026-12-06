# TIM-04 restore-at-attach evidence

- measurement/artifact generation HEAD: `c524208ab4380d2ea34c32fd0e08815c60497a3f`; OS/Arch: Windows/x86_64
- lane は implementation commit と同一内容の working tree で実行し、commit 後の差分は evidence-only。final head は evidence commit で進む固定点問題があるため PR 本文で開示する。
- restore matrix: open/reload/boot=restored、project_new=no_op、missing=skipped(no_candidates)、empty registry=unavailable(artifact_unavailable)、corrupt blob=failed pre-execution、restore hook failure=failed(restore_state, rollback unavailable)。
- fmt: dispatch path は os error 206 InfrastructureFailure、mirror G:/sv128tim04fmt は HEAD/tracked diff hash d61e9dcf0bad3abbe05645ba0f1898150676fe6762920eac2451363832162dad と file byte一致を確認して Pass。

## Lane ledger

| lane | exit | verdict | start/end HEAD | output sha256 | shape/note |
|---|---:|---|---|---|---|
| fmt-check | 1 | InfrastructureFailure | 8159ab29/8159ab29 | 329a4a5c90936b | dispatch path; os error 206 |
| fmt-check | 0 | Pass | 8159ab29/8159ab29 | d9e30b38ec3f | mirror canonical equivalent |
| check-project | 0 | Pass | 8159ab29/8159ab29 | 6067cce9cc4c9783 | dispatch worktree |
| lint-project | 0 | Pass | 8159ab29/8159ab29 | 812cb8b37f785e2b | dispatch worktree |
| test-project-restore | 0 | Pass | 8159ab29/8159ab29 | bfa3d5b77a562010 | dispatch worktree |
| test-project-plugin-state | 0 | Pass | 8159ab29/8159ab29 | efc91dd4aa523a44 | dispatch worktree |
| test-project-vcs | 0 | Pass | 8159ab29/8159ab29 | dcd8c7598ae5068b | dispatch worktree |
| test-project-undo | 0 | Pass | 8159ab29/8159ab29 | 6bd81aa28f7c6e61 | dispatch worktree |
| test-project-full | 0 | Pass | 8159ab29/8159ab29 | f4dcecc556a7d526 | dispatch worktree |
| test-project-real-fs | 0 | Pass | 8159ab29/8159ab29 | d7e1479e46f0f01c | dispatch worktree |
| check-headless-deps | 0 | Pass | 8159ab29/8159ab29 | 4e143811d9c9e7df | dispatch worktree |
| check-app | 0 | Pass | 8159ab29/8159ab29 | ba0c4084ecaa370e | dispatch worktree |
| lint-app | 0 | Pass | 8159ab29/8159ab29 | 5f7581c7ac314f24 | dispatch worktree |
| test-app-restore | 0 | Pass | 8159ab29/8159ab29 | adab1eb6bdb0edb9 | dispatch worktree |
| test-app-reattach | 0 | Pass | 8159ab29/8159ab29 | 99a8f7f67e80a654 | dispatch worktree |
| test-app-save | 0 | Pass | 8159ab29/8159ab29 | 8feed166c9ead2fa | dispatch worktree |
| test-app-undo | 0 | Pass | 8159ab29/8159ab29 | bda0cda7c86ef17b | dispatch worktree |
| test-app-pc | 0 | Pass | 8159ab29/8159ab29 | 8d25ec645240ef3d | dispatch worktree |
| test-app-sf | 0 | Pass | 8159ab29/8159ab29 | fd391e4703621dc3 | dispatch worktree |
| test-app-full | 0 | Pass | 8159ab29/8159ab29 | b5fde0947e8e6219 | dispatch worktree |
| test-rt | 0 | Pass | 8159ab29/8159ab29 | 913e98fbc9df | pre-refactor execution; RT callback surface unchanged by the control-plane refactor |
| check-headless-deps | 0 | Pass | 8159ab29/8159ab29 | 4e143811d9c9 | dependency shape unchanged |

Canonical commands are those in the task specification. Full logs were transient; digests above are SHA-256 of complete captured output. timeout/inconclusive rows are absent.
