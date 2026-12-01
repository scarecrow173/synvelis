---
id: "TSPEC-Tim04Rcp01StateProjection01"
type: "test-spec"
status: "approved"
title: "TIM-04 RCP-01 persisted plugin-state projection test spec"
created: "2026-11-27"
updated: "2026-11-27"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/128"
  verifies:
    - "docs/specs/tim-04-rcp01-state-projection.md"
    - "docs/designs/tim-04-rcp01-state-projection.md"
---

# TIM-04 RCP-01 persisted plugin-state projection test spec

## Purpose

persisted TIM-04 plugin state が RCP-01 recipe resolution と RCP-02 artifact lookup eligibility へ fail-closed に投影されることを検証する。実 plugin を使う case は、L1 の VST3/CLAP `test_stateful` fixture baseline に限る。

## Candidate boundary

実 ABI case は `PluginHostProcessors` の attach、`BuildMode::Offline` の routing preflight、Ruviform `PreparedRender` から WAV の publish/readback までを通る。full Synvelis export、L0、callback 128 の sub-max split、全 ABI、市販 plugin、外部 asset determinism は対象外である。

## Rules

- R1: `Captured` + `Coordinated`/`Quiescent` は blob bytes の digest と長さを検証したうえで exact-eligible evidence となり、`RecipeResolution::Resolved` になる。closure の `PluginStateEvidence { digest, quality }` は manifest の値と一致する。
- R2: `Captured` + `BestEffort` は digest を捏造せず exact-ineligible となり、`PluginStateDegraded` の typed `Unknown` になる。closure に exact evidence を残さない。
- R3: `Unsupported` と `Failed` は digest を持たない outcome として typed `Unknown` になる。`Failed` kind は `UnknownCause::PluginStateDegraded.failure_kind` で `CaptureFailed`、`Timeout`、`PermissionDenied`、`Crashed`、`Corrupt`、`Unavailable`、`Missing` を区別できる。`Unsupported` と `Failed` も既存の typed `PluginStateDegraded` に写像し、下流の exhaustive match を壊す新しい `UnknownCause` variant は追加しない。
- R4: valid な manifest に対象 processor の record がない場合は `PluginStateUnknown` になる。projection error と混同しない。
- R5: malformed JSON、schema version mismatch、duplicate processor、manifest name/digest mismatch、missing/corrupt/unreadable blob は projection construction error となる。これらを成功、空 evidence exact、Quiescent/Coordinated evidence にしない。
- R6: store HEAD 経路と explicit manifest 経路の両方で projection を構築できる。HEAD absence と store read failure は fail-closed error である。
- R7: non-`Resolved` resolution を artifact `CacheLookup` へ渡した場合、verified artifact candidate が存在しても `LookupOutcome::Unknown` であり、`EligibleExact`/`EligiblePreview` に昇格しない。
- R8: `PluginStateEvidence { digest, quality }` の serialized shape、recipe schema version、canonicalization version、exact recipe key layout は変えない。
- R9: 状態操作は non-RT control path に限定する。RT callback から state save/restore/FS IO を呼ばない。
- R10: `Activated` で coordinated capture の exact echo を確認し、同一 state の `SaveState` と byte 比較する。bridge が `QueryProvenance` と attach geometry を照合し、別インスタンスへの流用や attestation 不在は `OfflineCapabilityMismatch` とする。
- R11: 実行する transport program digest を再計算する。digest が一致した場合だけ 8192-frame callback で実行する。独立 oracle は raw F32 PCM の全サンプルを `to_bits` で比較し、frame 137、2048、5000 で gain を切り替える。8192 frames の出力、524288-frame latency、`Known(4096)` tail、warmup pass-through 64 回、drop/failure 0 を確認する。
- R12: 実測 state と PCM digest を用いた artifact lookup が `EligibleExact` となり、同じ state を `BestEffort` とした場合は `Unknown` となる。

## Evidence schema

`evidence/sv128/tim04-offline-attestation.jsonl` と `evidence/sv128/tim04_rcp01_state_projection.jsonl` は、各行に `case`、`driver`、`verdict`、`detail`、`observed`、`environment` を持つ。`Pass`/`Fail`/`NotRun`/`Unsupported` を区別し、routing preflight だけの成功を実行証跡にしない。

## Cases

Windows x86_64 では VST3/CLAP の両 baseline で独立 PCM oracle と artifact lookup が Pass。別インスタンスの negative は `OfflineCapabilityMismatch` で停止し、offline capability の Pass に数えない。詳細と再実行順は [offline attestation 証跡](../../evidence/sv128/tim04-offline-attestation.md) を参照。
