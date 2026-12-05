---
id: "PLAN-Rcp05DependencyPrecision01"
type: "plan"
status: "approved"
title: "RCP-05 dependency precision implementation plan"
created: "2026-12-05"
updated: "2026-12-05"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/294"
    - "docs/designs/rcp-05-dependency-precision.md"
  derives-from:
    - "docs/designs/rcp-05-dependency-precision.md"
---

# RCP-05 dependency precision implementation plan

1. 最新 main `4b9e28ec5b98591f3e8f72ec367afb81b4e7d4d1` 相当で RCP-01 closure、RCP-02 lookup、RCP-05 projection、RCP-07 gate、project render-input pin の既存被覆を診断する。
2. broad `BranchRenderPin` を conservative provenance として残し、canonical recipe key input では broad scope/shared digestを射影して typed closureを authoritative identityにする設計を確定する。
3. `synvelis_project::variant::scope_objects` を additive に公開し、BranchRenderView projectionで closure nodeを scope/shared に partition する。`CANONICALIZATION_VERSION` は encoding/layout不変のため 1 に維持し、derivation semantics変更を fail-closed に記録する。
4. `BranchRenderContextIdentity` を boundary-dependent closure partition identity へ再定義し、`Unknown`/`Unsupported` で `None` にする。
5. render/project tests に false-positive、false-negative、closure membership fail-closed、canonicalization-version fail-closed、read-only oracle を追加する。lease 外 test は変更しない。
6. docs chain を日本語で作る。docs index/README は更新しない。
7. 規定 mise lane を実行し、結果を `evidence/sv294/` に記録する。失敗は scope 内なら修正し、scope 外/infra は分類する。
8. branch を push し、`Refs #294`（close keyword なし）の PR を作る。

## 検証計画

canonical 証拠は mise taskとし、cargo 直接実行は補助証拠と明記する。`*-full`、MSRV、3OS、実 Plugin/実 OS GUI/実 PCM/AudioLens/remote share/VCS provider lane は Daily/手動 Full CI または後続 gate へ委譲し NotRun/Deferred と記録する。headless pass を GUI/RT/consumer pass に昇格しない。
