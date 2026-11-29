---
id: "IMPLIR-Tim04HistoryManifestCorrelation01"
type: "impl-ir"
status: "implemented"
title: "TIM-04 history manifest correlation implementation record"
created: "2026-11-29"
updated: "2026-11-29"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/128"
---

# TIM-04 history manifest correlation implementation record

## Implemented boundary

実装は `synvelis-project` の headless copy restore path に閉じる。production composition-root wiring、Undo/History UI、real ABI、GUI/EXT-L3、VCS creative branch semantics、RCP semantics 本体は実装していない。

## Additive seam

`PluginStateStore` に `manifest_names()` を追加した。in-memory store と directory store は保持する immutable manifest object の集合を返す。trait default は既存 HEAD-only implementor の source compatibility を保つため HEAD のみを返すが、これは互換 fallback であり、historical copy を成功させる根拠にはしない。

`RestorePluginStateSource` に `manifest_names()`、`read_manifest()`、composed `manifest_candidates()` を追加した。`InMemoryPluginStateStore` と `DirectoryPluginStateStore` は restore read port として immutable object を列挙・読込できる。default implementation は HEAD-only adapter が壊れないための互換実装であり、historical object を返せない場合は no-match で fail-closed になる。

## Authoritative selection

copy restore の candidate validation と correlation は `restore/mod.rs` の単一 helper に置く。caller や test に同じ判定を複製しない。

correlation key は次だけである。

- owning `project_id`（snapshot identity と manifest）
- manifest `project_revision` と locator から導いた revision
- `Saved` locator では canonical snapshot head と manifest `project_head`

`host_runtime_instance` と `graph_generation` は correlation key に含めない。PR #711 の stable identity enforcement は既存 restore admission semantics に残し、この slice は弱めない。

## Failure policy

candidate 0件、no unique match、ambiguous match、invalid manifest name、content-derived name mismatch、corrupt JSON、unsupported schema version は成功にしない。referenced blob の missing/digest mismatch は既存どおり materialize で fail-closed にし、不完全 bundle を Published にしない。`VcsStaged`/`VcsCommitted` と stable revision を導けない locator では typed `RestoreError::PluginStateSelection` を返す。

選択した manifest bytes と captured blob bytes は verbatim copy する。destination 用に owning project identity を書き換えない。source mutable HEAD は進めも巻き戻しもしない。staged destination の plugin-state HEAD は selected historical manifest を指す。

## Tests

追加・更新した oracle は次を観測する。

- HEAD が新しい manifest へ進んだ後の historical Live copy が古い correlated manifest/blob を選ぶ。
- 現在 HEAD と同じ revision の既存 copy が non-regression で成功する。
- no-match、ambiguous、candidate parse corruption、unsupported VCS locator が typed failure になる。
- in-memory/directory store が HEAD 更新後も複数 immutable manifest を列挙し、古い object を readback できる。
- plugin instance identity/stable ID preservation と既存 restore admission tests が非回帰である。

## Explicit limitation

schema v1 には同一 project revision 内の ordering がない。したがって同一 project/revision/head に相関する distinct immutable manifest が複数ある場合、時刻や名前から推測せず ambiguity として失敗する。schema migration、production Undo/History policy exposure、destination-side rebind execution は後続 lane の残件である。
