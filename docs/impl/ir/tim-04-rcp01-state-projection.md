---
id: "IMPL-Tim04Rcp01StateProjection01"
type: "impl"
status: "approved"
title: "TIM-04 RCP-01 persisted plugin-state projection implementation record"
created: "2026-11-27"
updated: "2026-11-27"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/128"
---

# TIM-04 RCP-01 persisted plugin-state projection implementation record

## 実装概要

`crates/synvelis-render/src/plugin_state.rs` に `PersistedPluginStateProjection` を追加した。projection は `synvelis-project::plugin_state::PluginStateStore` の HEAD または explicit manifest から manifest bytes を読み、manifest 名 digest、JSON decode、schema version、duplicate processor、`Captured` blob の存在・長さ・SHA-256 digestを construction 時に検査する。検査済み outcome は owned `BTreeMap` として保持し、RCP-01 `PluginStateProbe` へ非 RT control path から渡す。

`dependency.rs` では probe outcome を `Captured` / `Unsupported` / `Failed` の sum type へ拡張した。`Captured` だけが `PluginStateEvidence { digest, quality }` を持ち、`Coordinated` / `Quiescent` だけが exact-eligible closure に入る。`BestEffort`、`Unsupported`、`Failed` は exact-ineligible な typed `Unknown` になる。`Failed` kind は `PluginStateDegraded.failure_kind` に保持し、新しい `UnknownCause` variant は追加しない。これは `synvelis-workspace` の exhaustive match を壊さないための互換境界である。

## Test / evidence

`crates/synvelis-render/tests/tim04_rcp01_state_projection.rs` は次を headless に固定する。

- `Coordinated` / `Quiescent` captured state が Resolved になり、digest/quality を変更せず closure に入る。
- `BestEffort`、`Unsupported`、全 `Failed` kind、missing evidence が typed `Unknown` になる。
- HEAD absence、manifest/store read failure、malformed JSON、schema mismatch、duplicate processor、manifest digest mismatch、missing/corrupt/unreadable blob が projection error になる。
- verified artifact candidate が存在しても non-`Resolved` resolution は `LookupOutcome::Unknown` であり、`EligibleExact` / `EligiblePreview` に昇格しない。
- `PluginStateEvidence` serialized shape、`RECIPE_SCHEMA_VERSION`、`CANONICALIZATION_VERSION` が変わらない。

machine-readable rows は `evidence/sv128/tim04_rcp01_state_projection.jsonl`、日本語 summary は `evidence/sv128/tim04-rcp01-projection.md` にある。

## L1 offline adoption

`crates/synvelis-player/src/host.rs` に、offline connect の `Activated` 境界で attestation を受け取る seam を追加した。旧 attach と realtime connect は従来どおりであり、routing の capability gate は変更していない。`crates/synvelis-player/tests/tim04_l1_abi_state.rs` は VST3/CLAP の production host と `PreparedRender` を通して同一インスタンスを測定し、attestation 不在および別インスタンスへの流用を routing で拒否する。

`crates/synvelis-render/tests/tim04_rcp01_state_projection.rs` は実測 WAV と coordinated state を使い、独立 PCM digest と readback が合う artifact の `EligibleExact`、同じ blob の `BestEffort` record に対する `Unknown` を確認する。recipe と artifact の schema および key layout に変更はない。

## 残件 / non-claims

full Synvelis export、L0、sub-max split、製品 registry/discovery、GUI/Native Editor、AU/市販 plugin、外部 asset determinism、物理機材、AudioLens cross-gate、3OS final acceptance は対象外である。docs index は Coordinator が統合時に整備する。
