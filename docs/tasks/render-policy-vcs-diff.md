---
id: "TASK-036RnH2xWqNv7mRf4sZcKp"
type: "task"
status: "approved"
title: "render_policy VCS semantic diff compare coverage tasks"
created: "2026-12-03"
updated: "2026-12-03"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/97"
    - "docs/plans/render-policy-vcs-diff.md"
  derives-from:
    - "docs/plans/render-policy-vcs-diff.md"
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

## 残件（slice 完了時点）

- [x] ledger `VCS-DIFF-12` flip・VCS-APPLY-11 更新・環境 header 更新。
- [x] `evidence/sv97/render-policy-vcs-diff-verification.{md,jsonl}` 作成。
- [x] 最新 main（`e7096a10`）取り込み後の canonical lane 最終検証（fmt-check は既知の環境 Fail、他 Pass — evidence 参照）。
