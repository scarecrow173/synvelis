---
id: "TASK-036RnH2xWqNv7mRf4sZcKp"
type: "task"
status: "done"
title: "render_policy VCS semantic diff compare coverage tasks"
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
    - "docs/plans/render-policy-vcs-diff.md"
  implemented-by:
    - "docs/impl/ir/render-policy-vcs-diff.md"
  depends-on: []
  blocks: []
  supersedes: []
  superseded-by: []
  related:
    - "docs/test-specs/render-policy-vcs-diff.md"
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

# render_policy VCS semantic diff compare coverage tasks

## 完了

- [x] base `d3d23477`（branch 分岐点）と ruviform pin `c6d87d19167aa56f23d9eaa46f02e85f2faf1fa7` を確認。
- [x] `write_canonical_json` / `render_policy_leaf` を `adapters.rs` に追加し、Project singleton compare view に presence-aware opaque leaf を追加。
- [x] `DIFF_POLICY_VERSION` を 4→5 へ bump し `vcs02_diff.rs` pin を更新。
- [x] 旧 gap pin test が実測 `Different` へ flip して失敗することを確認（Red）。
- [x] `vcs06_render_policy_matrix.rs` の 2 diff pin を typed-change contract へ flip、apply test を real emitted change の `UnsupportedField` 観測へ更新。
- [x] `vcs02_render_policy_diff.rs` 新規 6 test を追加し全 pass（Green）。
- [x] `Some(Value::Null)` が persistence round-trip で `None` へ collapse することを実測で確認し、encoding-level 契約と persistence boundary pin に分離して正直に記録。
- [x] `mise run test synvelis-project` 全 test pass を確認。
- [x] docs chain（spec/design/test-spec/plan/tasks/ir/exp）を更新。docs index は未同期のまま（Coordinator が統合時に整備）。

## 残件

- [ ] ledger `VCS-DIFF-12` flip・環境 header 更新。
- [ ] `evidence/sv97/render-policy-vcs-diff-verification.{md,jsonl}` 作成。
- [ ] 最新 main 取り込み後の canonical lane 最終検証。
