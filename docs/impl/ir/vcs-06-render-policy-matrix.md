---
id: "IR-Vcs06RenderPolicyMatrix01"
type: "impl"
status: "approved"
title: "VCS-06 render_policy matrix implementation record"
created: "2026-12-03"
updated: "2026-12-03"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/97"
    - "docs/designs/vcs-06-render-policy-matrix.md"
  implements:
    - "docs/designs/vcs-06-render-policy-matrix.md"
---

# VCS-06 render_policy matrix implementation record

## Implementation boundaries

本 slice は test/evidence-only であり、`crates/synvelis-project/src/` を変更していない。追加した production-adjacent artifact は `crates/synvelis-project/tests/vcs06_render_policy_matrix.rs` だけである。diff adapter、apply、merge、restore、schema、snapshot implementation、依存関係、`Cargo.lock` は変更していない。

## Implemented fixture shape

`render_policy_pair` は alpha policy を持つ live controller から canonical before snapshot を作り、before projection clone の `render_policy` だけを beta policy へ置き換えて canonical after snapshot を作る。before/after の digest差と、`render_policy` を除いた project equalityを test 内で確認する。

diff test は AB/BA の両方向で `Equal`/`Complete`・0 changes・0 unresolved を pin する。AA test は同一 bytes の comparison が `Equal` であることを別に確認する。これにより coverage gap と fast path を区別する。

restore test は temp dir へ `restore_as_copy` を実行し、HEAD → snapshot → envelope readback で `render_policy` の JSON equality、serialized bytes equality、project copy identity を確認する。source controller の live project、revision、history、saved state が変わらないことも assert する。

apply test は、まず real diff output が zero-change であることを確認する。そのうえで公開型だけで Project singleton `render_policy` field evidence を持つ synthetic change を構成し、`apply_selected` が `ApplyError::UnsupportedField` を返すことを確認する。live project/revision/history は不変で、journal は terminal `Failed` になる。

## Data/control flow added

追加した制御経路は test binary 内に閉じる。`compare_snapshots` は immutable snapshot を読むだけで、`restore_as_copy` は source snapshot を読んで copy destination を作り、`apply_selected` は synthetic ChangeSet selection を live controller へ適用しようとして plan 境界で拒否される。RT thread、plugin host、render pipeline、Git provider、GUI は通らない。

## Validation boundary

`render_policy` の意味は検証していない。fixture の key は opaque fixture 専用で、render crate の `PolicyPatch` schema への適合を主張しない。JSON equality と serialized bytes equalityだけを検証した。

apply の synthetic change は現行 diff engine が emit する change ではない。公開型で selection evidence を構成し、singleton field gate の rejection を観測するための fixture である。ledger verdict を `Unsupported` とし、capability 実装と混同しないようにした。

## Residual limitations

- VCS-02 semantic diff は `render_policy` を compare surface に含めない。
- render-policy apply capability はない。
- merge engine の render-policy guard は downstream compensation であり、diff coverage の代替ではない。
- real GUI/plugin/render/provider/consumer lane、OS matrix、MSRV、`*-full` は本 slice では NotRun。
- VCS-02 implementation owner による opaque exact comparison、policy version bump、apply surface design が後続で必要である。
