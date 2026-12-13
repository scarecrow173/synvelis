---
id: "SPEC-Vcs06RenderPolicyMtx01"
type: "spec"
status: "approved"
lifecycle: "current"
title: "VCS-06 render_policy matrix — schema v15 opaque JSON の正直記録証拠行"
created: "2026-12-03"
updated: "2026-12-03"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/97"
---

# VCS-06 render_policy matrix — schema v15 opaque JSON の正直記録証拠行

## What Should Be Built

`crates/synvelis-project/tests/vcs06_render_policy_matrix.rs` を追加し、schema v15 で永続化された `Project::render_policy` について、VCS-06 ledger の証拠行を現行実装のまま固定する。本 slice は test/evidence-only であり、`crates/synvelis-project/src/` を変更しない。

固定する観測は三系統である。diff では compare surface gap を `Blocked` として記録する。restore-as-copy では verbatim 保持を実測どおり判定する。apply では render-policy apply capability を実装済みとせず、Project singleton field gate の fail-closed rejection を `Unsupported` capability evidence として記録する。

## Why Now

`render_policy` は `SnapshotEnvelope` の serialized bytes と content digest を変える。しかし現行 VCS-02 policy v4 の `ProjectMetaAdapter` は name/ppqn/tempo map だけを比較するため、render policy だけが異なる snapshot pair を `Equal`/`Complete` と報告しうる。merge engine は downstream guard で silent success を防いでいるが、diff 本体の coverage は未実装である。Issue #97 の ledger に、この空白を再現可能な形で残す必要がある。

## Users and Value

- Issue #97 の受入担当者は、render policy の diff/apply/restore を個別 Case ID で追跡できる。
- VCS-02 implementation owner は、flip すべき観測と現行の fail-closed 境界を fixture から読める。
- render crate owner は、Synvelis-project 側が opaque JSON の意味を解釈していないことを確認できる。

## Scope

### In Scope

- `crates/synvelis-project/tests/vcs06_render_policy_matrix.rs` の新規追加。
- `evidence/reports/vcs-06-fixture-matrix-ledger.md` への VCS-DIFF-12、VCS-RESTORE-11、VCS-APPLY-11 行追加と環境情報の更新。
- [render-policy-vcs-diff-gap（当時）](https://github.com/scarecrow173/synvelis/blob/da0ed7d7abbbb594d4f5fa28e72678580c6ad317/docs/discovery/render-policy-vcs-diff-gap.md) と slug `vcs-06-render-policy-matrix` の docs chain。
- `evidence/sv97/` への machine-readable row と日本語 summary 追加。

### Out of Scope

- diff adapter、apply、merge、restore、schema、snapshot の実装変更。
- render policy の意味解釈、validation、render 実行、`synvelis-render` への依存追加。
- typed render-policy diff、render-policy apply transplant、3-way merge resolution、UI 表示。
- real GUI/plugin/render/provider/consumer lane、OS matrix、VCS Writer。
- GitHub Issue の起票・編集・close。docs index の編集・再生成。

## Requirements

- fixture は `Some(serde_json::Value)` のまま round-trip する nested object/array/number/string/boolean を含む opaque JSON を使う。`Null` や単純な presence-only fixture を使わない。
- render-policy-only difference では、snapshot identity digest が異なること、projection から `render_policy` を除いた project が一致することを先に assert する。
- AB/BA の両方向で現行 policy v4 の `Equal`/`Complete`・0 changes・0 unresolved を pin し、AA fast path と区別する。
- restore-as-copy では HEAD → snapshot → envelope readback を使い、`render_policy` の JSON 等価と `project_id` のみの独立コピーを検証する。
- apply fixture は現行 diff が render-policy change を emit しないことを先に pin し、公開型で構成した synthetic field evidence が `ApplyError::UnsupportedField` で拒否されることを検証する。
- compare/restore/apply の観測で source snapshot、source project、controller、revision/history、saved state、Git/Index/WorkTree receipt invariant を変更しない。
- ledger verdict は diff=`Blocked`、restore=実測 verdict、apply=`Unsupported` とする。headless test の Pass を capability Pass に昇格しない。

## Acceptance Criteria

- `vcs06_render_policy_matrix.rs` が compile し、4 tests が headless lane で Pass する。
- ledger と discovery が、現行 `Equal`/`Complete` を正しい semantic equality ではなく VCS-02 coverage gap と明記している。
- restore verdict が実測と一致し、apply verdict が capability 未実装の `Unsupported` になっている。
- 指定された canonical mise 検証が実行され、結果が `evidence/sv97/` に記録されている。
- 最終 diff が lease 内ファイルだけで構成される。
