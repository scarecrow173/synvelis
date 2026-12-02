---
id: "DESIGN-Vcs06RenderPolicyMtx01"
type: "design"
status: "approved"
lifecycle: "current"
title: "VCS-06 render_policy matrix — fixture 設計"
created: "2026-12-03"
updated: "2026-12-03"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/97"
    - "docs/specs/vcs-06-render-policy-matrix.md"
    - "docs/discovery/render-policy-vcs-diff-gap.md"
  realizes:
    - "docs/specs/vcs-06-render-policy-matrix.md"
---

# VCS-06 render_policy matrix — fixture 設計

## Context

`Project::render_policy` は schema v15 の opaque JSON である。`synvelis-project` は render crate に依存できないため、この crate は値の意味、key、default、validation を扱わない。fixture は serde JSON 値の永続化と比較境界だけを観測する。

現行 VCS-02 policy v4 の `ProjectMetaAdapter` は `name`、`ppqn`、`tempo_map` の view だけを比較する。`render_policy` を含まないため、digest が異なる render-policy-only pair でも typed change/unresolved issue は出ない。設計の中心は、この誤った `Equal` を Pass へ繰り上げず、flip すべき coverage gap として pin することにある。

## Decisions

### D1: canonical envelope capture を使う

diff fixture は live controller から `capture_live` で before snapshot を作り、その projection clone の `render_policy` だけを書き換えて `capture_project` で after snapshot を作る。`capture_project` は `capture_live` と同じ envelope/digest/manifest path を通る公開 API なので、手作り digest ではなく canonical snapshot pair を使える。

after projection は before projection を起点にする。これにより `id_watermark` などの envelope bookkeeping を揃え、projection 間の authored delta を `render_policy` だけに限定する。

### D2: opaque JSON は意味を持たせて解釈しない

fixture value は nested object、array、number、string、boolean を含む `serde_json::json!` 値とする。`opaque-schema` という fixture 専用 key を使い、render crate の schema 適合性を主張しない。意味は検証せず、JSON equality と serialized bytes の一致だけを見る。

### D3: diff gap は AB/BA と AA を分ける

AB/BA は digest が異なる pair であり、adapter が走っても render policy を見ない coverage gap である。AA は同一 bytes に対する既存 fast path であり、正しく `Equal` になる。両者を別 test に分け、ledger と discovery で混同しない。

### D4: restore verdict は実測に従う

restore fixture は既存 matrix と同じく temp dir、`RestorePorts`、HEAD → snapshot → envelope readback を使う。`render_policy` が JSON 等価に保持され、project が `project_id` の再採番を除いて source projection と一致するなら Pass とする。観測が違えば Fail とする。本 slice は Pass を前提にしない。

### D5: apply は synthetic evidence と capability verdict を分ける

現行 diff は render-policy change を emit しない。apply の rejection boundary を観測するには、公開されている `SemanticChange`、`SemanticObjectRef`、`SemanticFieldDiff` で Project singleton の synthetic change を構成する。change ID は VCS-02 の公開型に乗る deterministic shape に合わせるが、これは product diff output ではないと test コメントに明記する。

この synthetic change を使う理由は、field gate が `render_policy` evidence を受けた場合の fail-closed 境界を、apply implementation へ依存せず外部公開型だけで確認するためである。ledger verdict は capability 未実装の `Unsupported` とし、apply が実装済みであるかのような表現を避ける。

### D6: merge guard は evidence として参照するだけ

merge engine の `render-policy-not-in-vcs02-projection` guard は現行 gap の downstream compensation として discovery に記録する。本 slice は merge の仕様、実装、contract test を変更しない。

## Components and Boundaries

新規 test file は `vcs06_variant_matrix.rs`、`vcs06_plugin_instance_matrix.rs`、`vcs06_monitoring_matrix.rs` と同じ構成を踏襲する。共通 helper は controller 構築、snapshot capture、compare、restore blob source、temp dir、request、apply source、journal key である。fixture 固有 helper は render-policy JSON builder、pair builder、synthetic render-policy change builder だけに限定する。

編集境界は test file、docs、ledger、`evidence/sv97/` に限る。`crates/synvelis-project/src/`、既存 test file、active lease 配下、docs index、workflow、root manifest は変更しない。

## Data and Control Flow

1. `render_policy_pair` が alpha policy を持つ live controller から canonical before snapshotを作る。
2. before projection clone の `render_policy` だけを beta policyへ置き換え、canonical after snapshotを作る。
3. diff test は digest差と render-policy-only差を確認し、AB/BA の zero-change `Equal`/`Complete` を記録する。
4. restore test は before 相当の snapshot を `restore_as_copy` へ渡し、published copy の envelope readback で verbatim を確認する。
5. apply test は real compare の zero-change result を確認してから、synthetic Project/`render_policy` change を足した ChangeSet を作り、`apply_selected` の typed rejection を観測する。

## Measured Contract

期待する現行観測は次のとおりである。

- diff: `identity.digest` 差あり、AB/BA `Equal`/`Complete`、0 changes、0 unresolved。coverage gap のため verdict は `Blocked`。
- restore: `Published`、envelope `render_policy` JSON 等価、project copy は `project_id` だけ変更。実測どおりなら verdict は `Pass`。
- apply: `ApplyError::UnsupportedField { kind: Project, field: render_policy }`、live/revision/history 不変、journal terminal `Failed`。capability は `Unsupported`。

## Risks

最大の誤読は、headless test が green であることを render-policy diff/apply capability の Pass と読むことである。test 名、module doc、ledger、discovery のすべてで diff gap と apply capability 未実装を明示する。もう一つの誤読は、opaque JSON fixture を render schema の valid sample と読むことである。fixture key を専用化し、意味解釈を行わないことを設計へ明記する。
