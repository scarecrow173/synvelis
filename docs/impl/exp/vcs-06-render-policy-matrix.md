---
id: "EXP-Vcs06RenderPolicyMatrix01"
type: "impl"
status: "approved"
title: "VCS-06 render_policy matrix experiment record"
created: "2026-12-03"
updated: "2026-12-03"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/97"
    - "docs/designs/vcs-06-render-policy-matrix.md"
---

# VCS-06 render_policy matrix experiment record

## 観測した判断

- nested opaque JSON を持つ before/after snapshot では、render policy だけを変えても `ProjectMetaAdapter` の compare view が同じままだった。snapshot digest は異なり、AB/BA の comparison は adapter path を通るにもかかわらず、0 changes・0 unresolved・`Equal`/`Complete` だった。
- 同一 snapshot の AA comparison も `Equal` だったが、これは同一 bytes に対する fast path であり、AB/BA の coverage gap とは区別する必要があった。
- `restore_as_copy` は published copy の envelope readback で `render_policy` を保持し、project copy は `project_id` 以外 source projection と一致した。source controller の live project、revision、history、saved state は変わらなかった。
- real diff output には render-policy change がなかった。公開型で synthetic evidence を作ると、apply は mutation 前に `ApplyError::UnsupportedField { kind: Project, field: render_policy }` で拒否し、journal は terminal `Failed` になった。

## 失敗・修正

実装前の懸念は、after endpoint を手作り snapshot にすると digest 材料や `id_watermark` が before とずれ、render policy だけの差分を証明できないことだった。before projection clone を `capture_project` へ渡す形にすることで、canonical envelope path を保ちながら authored delta を `render_policy` に限定した。

apply fixture では、zero-change `Equal` の ChangeSet をそのまま使うと `apply_selected` が `NotApplicable` で先に拒否する。観測対象は field gate なので、公開型で synthetic change を足した ChangeSet を `Different` として構成し、この合成であることを test と docs に明記した。

## 残件

VCS-02 compare coverage、render-policy apply capability、merge guard の整理は未実装である。real GUI/plugin/render/provider/consumer lane、OS matrix、MSRV、`*-full` は本 slice では NotRun。最終検証表は `evidence/sv97/vcs-06-render-policy-matrix-verification.md` を参照する。docs index は統合時に整備する。
