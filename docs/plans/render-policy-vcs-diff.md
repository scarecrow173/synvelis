---
id: "PLAN-036RnG9wTyMv5kQd8sXcHp"
type: "plan"
status: "approved"
title: "render_policy VCS semantic diff compare coverage plan"
created: "2026-12-03"
updated: "2026-12-03"
owners: []
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/97"
  changes:
    added:
      - type: "file"
        path: "crates/synvelis-project/tests/vcs02_render_policy_diff.rs"
      - type: "file"
        path: "docs/specs/render-policy-vcs-diff.md"
      - type: "file"
        path: "docs/designs/render-policy-vcs-diff.md"
      - type: "file"
        path: "docs/plans/render-policy-vcs-diff.md"
      - type: "file"
        path: "docs/test-specs/render-policy-vcs-diff.md"
      - type: "file"
        path: "docs/tasks/render-policy-vcs-diff.md"
      - type: "file"
        path: "docs/impl/ir/render-policy-vcs-diff.md"
      - type: "file"
        path: "docs/impl/exp/render-policy-vcs-diff.md"
      - type: "file"
        path: "evidence/sv97/render-policy-vcs-diff-verification.md"
      - type: "file"
        path: "evidence/sv97/render-policy-vcs-diff-verification.jsonl"
    modified:
      - type: "file"
        path: "crates/synvelis-project/src/diff/adapters.rs"
      - type: "file"
        path: "crates/synvelis-project/src/diff/types.rs"
      - type: "file"
        path: "crates/synvelis-project/tests/vcs02_diff.rs"
      - type: "file"
        path: "crates/synvelis-project/tests/vcs06_render_policy_matrix.rs"
      - type: "file"
        path: "evidence/reports/vcs-06-fixture-matrix-ledger.md"
    deleted: []
    renamed: []
    moved: []
    generated: []
  implements:
    - "docs/specs/render-policy-vcs-diff.md"
    - "docs/designs/render-policy-vcs-diff.md"
  implemented-by:
    - "docs/tasks/render-policy-vcs-diff.md"
    - "docs/impl/ir/render-policy-vcs-diff.md"
  depends-on:
    - "docs/designs/render-policy-vcs-diff.md"
  blocks: []
  supersedes: []
  superseded-by: []
  related: []
  refines: []
  refined-by: []
  derives-from: []
  derived-by: []
  verifies: []
  verified-by: []
  references:
    - "evidence/sv97/render-policy-vcs-diff-verification.md"
    - "evidence/sv97/render-policy-vcs-diff-verification.jsonl"
  defers: []
  deferred-by: []
---

# render_policy VCS semantic diff compare coverage plan

1. base SHA・ruviform pin・既存 gap pin（`VCS-DIFF-12` Blocked）を確認する。
2. `adapters.rs` に `write_canonical_json`（再帰 canonical serializer）と `render_policy_leaf`（presence-aware encoding）を追加し、Project singleton compare view に leaf を足す。
3. `DIFF_POLICY_VERSION` を 4→5 へ bump し、`vcs02_diff.rs` の current-version pin を更新する。
4. 既存 gap pin test が実測で失敗（behavior flip）することを確認してから、`vcs06_render_policy_matrix.rs` を typed-change contract へ書き換える。
5. `vcs02_render_policy_diff.rs` を新規作成し、AB/BA deterministic・presence/null encoding・opaque exact leaf・pre-v15 migration ladder・domain exclusion・persistence boundary pin を検証する。
6. `vcs06_render_policy_matrix.rs` の apply test を real emitted change による fail-closed `UnsupportedField` 観測へ更新する。
7. docs chain・ledger・sv97 evidence を更新する。docs index は更新しない。
8. 最新 main を取り込み、canonical mise lane を実行し、JSONL evidence を抽出する。

## 検証計画

正規証拠は mise task とする。`fmt-check` が Windows `os error 206` で起動不能な場合は Pass にせず、package-scoped rustfmt check を補助証拠として区別する。`test-msrv`・`*-full`・3OS 横断は Daily Full CI へ委譲（POLICIES §5・NotRun）。
