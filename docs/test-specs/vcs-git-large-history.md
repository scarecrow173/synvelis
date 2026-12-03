---
id: "TSPEC-vcs-git-large-history"
type: "test-spec"
status: "approved"
title: "VCS-GIT large-history bounded-resource tests"
created: "2026-12-04"
updated: "2026-12-04"
owners: ["scarecrow173"]
relations:
  source:
    - "SPEC-vcs-git-large-history"
    - "DESIGN-vcs-git-large-history"
  verifies:
    - "IMPL-vcs-git-large-history"
  supersedes: []
  superseded_by: []
---

# VCS-GIT large-history bounded-resource tests

## Feature: real local git large-history lane

- **Rule VCS-GIT-LH-01** fixture は `git fast-import` で deterministic な
  8192 commit linear history を作り、commit count と HEAD が一致する。
  Helper: `import_linear_history`.
- **Rule VCS-GIT-LH-02/03** first page と middle page が configured cap 100
  ちょうどを返し、cursor、commit ordering、fixed revision identity を保つ。
  wall time は同 fixture の scoped `rev-list` baseline 由来 envelope 内。
  Example: `large_history_pages_stay_bounded_and_leave_repo_unmodified`.
- **Rule VCS-GIT-LH-04/06** page 呼び出し前後で read-only oracle（index hash、
  porcelain status、HEAD、ref、staged entries）が一致し、index lock が残らない。
  parent process RSS delta は 64 MiB 以下。child git process RSS は unsupported
  measurement として扱う。Example:
  `large_history_pages_stay_bounded_and_leave_repo_unmodified`.
- **Rule VCS-GIT-LH-05** cancel は `VcsError::Cancelled` で返り、wall time が
  1 秒未満で、partial page/cursor を返さない。同じ provider で新規 request が
  100 node page を返し、oracle が変わらない。
  Example: `large_history_cancellation_leaves_no_partial_state`.
- **Rule VCS-GIT-LH-07** remote credential non-disclosure、page clamp、
  linked worktree、pack/repack、force push など既存 matrix は regression として
  `vcs06_git_matrix` 全体で保持する。

## Negative framing

この test spec は product performance baseline を定義しない。Windows local
fixture lane での regression tripwire と bounded-resource evidence に限定し、
 Required performance/GUI/RT/remote/consumer lanes を Pass にしない。
