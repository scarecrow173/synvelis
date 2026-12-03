---
id: "IMPL-vcs-git-large-history"
type: "impl"
status: "in-progress"
title: "VCS-GIT large-history bounded-resource implementation report"
created: "2026-12-04"
updated: "2026-12-04"
owners: ["scarecrow173"]
relations:
  source:
    - "SPEC-vcs-git-large-history"
    - "DESIGN-vcs-git-large-history"
    - "TSPEC-vcs-git-large-history"
  changes:
    added: []
    modified:
      - type: "file"
        path: "crates/synvelis-library/src/git/vcs.rs"
      - type: "file"
        path: "crates/synvelis-library/tests/common/vcs_git_fixture.rs"
      - type: "file"
        path: "crates/synvelis-library/tests/vcs06_git_matrix.rs"
      - type: "file"
        path: "docs/specs/vcs-git-large-history.md"
      - type: "file"
        path: "docs/designs/vcs-git-large-history.md"
      - type: "file"
        path: "docs/test-specs/vcs-git-large-history.md"
      - type: "file"
        path: "evidence/sv97/git-large-history.md"
  supersedes: []
  superseded_by: []
---

# VCS-GIT large-history bounded-resource implementation report

## Implemented

- `GitVcsProvider::list_history` の page metadata read を、commit ごとの
  `cat-file commit` と parent ごとの `cat-file -e` から、page 単位の
  `cat-file --batch` と unique parent の `cat-file --batch-check` へ変更した。
- batch parser は header-declared object size に従って frame を切り出し、
  malformed framing / non-commit / truncation を partial history ではなく
  `Unavailable` にする。
- parent presence map は missing / non-commit を区別し、completeness の
  `Partial` 判定に使う。既存の fixed revision ordering、cursor format、
  fingerprint、path scope、limit clamp、zero-limit rejection は変更していない。
- fixture helper `import_linear_history` は deterministic linear history を
  `git fast-import` で作り、HEAD commit hash を返す。8192 commit の test fixture
  では file content も deterministic である。
- `read_only_oracle` は index bytes hash、porcelain status、HEAD commit/ref、
  staged entries を比較対象にする。
- `vcs06_git_matrix` に 8192 commit lane を追加し、page boundedness、
  baseline-derived wall envelope、parent-process RSS tripwire、cancellation、
  read-only oracle を検証する。

## Incident found and fixed during implementation

初期測定では implementation 変更前の first/middle page が約 9〜10 秒で、
raw `rev-list` 約 0.1 秒に対して 100 倍近かった。fixture を通すために sleep
や大きい静的閾値で誤魔化すのではなく、原因である per-commit process spawn
を batch metadata read に修正した。修正後の 5 回計測では provider page が
178〜265 ms、raw baseline が 65〜103 ms だった。

## Remaining limitations

- RSS は parent test process peak working set であり、短命な child git process
  の独立 peak RSS は未計測。
- cancellation は公開 cancellation seam で観測した lane であり、child process
  race を強制する専用 fault injector による timing matrix ではない。
- local real git object store のみ。real network remote、GUI、RT audio、OS crash
  durability、consumer acceptance は本 slice 外。
- docs index は本 worker の scope 外なので更新していない。
