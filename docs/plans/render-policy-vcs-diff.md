---
id: "PLAN-036RnG9wTyMv5kQd8sXcHp"
type: "plan"
status: "approved"
title: "render_policy VCS semantic diff compare coverage plan"
created: "2026-12-03"
updated: "2026-12-03"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/97"
    - "docs/designs/render-policy-vcs-diff.md"
  derives-from:
    - "docs/designs/render-policy-vcs-diff.md"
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
