---
id: "TSPEC-Sv128Tim04SavePathWiring01"
type: "test-spec"
status: "approved"
title: "sv128 TIM-04 plugin-state save-path wiring test spec"
created: "2026-12-06"
updated: "2026-12-06"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/128"
  verifies:
    - "docs/specs/tim04-save-path-wiring.md"
    - "docs/designs/tim04-save-path-wiring.md"
---

# sv128 TIM-04 plugin-state save-path wiring test spec

## Purpose

production の `syn.project.save` pathが、composition-owned live hostから plugin stateを captureし、bundleの `plugin-state/` subtreeへ保存し、landed project revision/headと receiptを整合させることを検証する。driverは `crates/synvelis-app/tests/tim04_save_path_wiring.rs` とし、test-only capture seam `StatefulRoutingComposition::capture_plugin_state` を直接呼ばず、appの production project save APIを通して観測する。

## Rules

- R1: live capture-capable compositionがある saveでは、manifest entries、blob bytes/digest、quality summary、receipt JSON、bundle layout、project revision/head correlationが一致する。
- R2: no capture composition、no active generation、plugin processorなしは `not_captured` の typed reasonで区別し、project save成功と混同しない。
- R3: unresolved binding、unsupported plugin、endpoint欠落、identity mismatchは exact にしない。endpoint欠落や孤立 endpointは coverage issueとして観測する。
- R4: project save失敗、CAS conflict、sidecar/project file refresh失敗では、着陸していない headを主張する manifestや `plugin-state/HEAD` を新たに publishしない。
- R5: plugin-state publish/readback failureは project save成功とは分離した typed receipt failureとする。indeterminate reconcileを成功/失敗と混同しない。
- R6: `Coordinated`/`Quiescent`/`BestEffort`/`Unsupported`/failureを receiptで区別し、`BestEffort`を exact eligibleへ昇格しない。Strict quality rejectの fail-closed semanticsは既存 `synvelis-project` testを authoritative evidenceとして参照する。
- R7: plugin dock sidecar、library jobs sidecar、project info既存fields、stable plugin identity、generation stale handle rejection、Strict restore blob preflightの意味論を壊さない。
- R8: RT callback/state-save pathから filesystem IOを追加しない。canonical `test-rt` laneを非回帰として記録する。
- R9: artifact-dependent real ABI caseを追加する場合は `#[ignore]` で分離し、artifact unavailableを Passにしない。

## Cases

| case | oracle |
| --- | --- |
| live composition save with state-capable plugin | `status=published`、manifest name/digest、summary counts、blob bytes、project revision/head、bundle `plugin-state/HEAD` readbackが一致する |
| repeated save after project mutation | 新しい landed revision/headに manifestが相関し、古い manifestを revision/headで誤認しない |
| save without capture composition | project saveは成功し、`plugin_state.status=not_captured` / `reason=composition_unavailable`。新規 plugin-state HEADを作らない |
| save before active generation | capture compositionがあっても active generationがなければ `reason=generation_inactive` |
| save with no plugin processors | `reason=processors_empty`。empty manifestを exact evidenceとして publishしない |
| unresolved binding | project saveは成功し、recordは blob-less `failed/unavailable`。`summary.exact=0` |
| stateless plugin | recordは `unsupported`。exactに昇格しない |
| endpoint/project mismatch | coverage issueが typed enumで現れ、孤立 endpointを captureしない |
| project save failure | 既存 plugin-state HEAD/manifestが新しい landed headを偽って主張しない |
| published receipt readback | receiptの manifest name/digest、blob digest/bytesが bundle内 readbackと一致する |

## Evidence schema

machine-readable evidenceは `evidence/sv128/tim04_save_path_wiring.jsonl` とする。各行は `case`、`driver`、`verdict`、`observed`、`environment`、`canonical` を持ち、`Pass`/`Fail`/`NotRun`/`Unsupported`/`InfrastructureFailure` を区別する。人間向け summaryは `evidence/sv128/tim04-save-path-wiring.md` に記録する。real ABI caseを実行した場合は artifact path/hashを行へ追加し、未実行なら NotRunと理由を記録する。

## Verification lanes

canonical laneは次のとおりであり、cargo直接実行は補助証拠と区別する。

```sh
mise run fmt-check
mise run check synvelis-project
mise run lint synvelis-project
mise run test synvelis-project --test plugin_state
mise run test synvelis-project
mise run test-project-real-fs
mise run check synvelis-app
mise run lint synvelis-app
mise run test synvelis-app --test tim04_save_path_wiring
mise run test synvelis-app
mise run test-rt
mise run check-headless-deps
mise run check-ruviform-rev
```

artifact-dependent real ABI caseを追加した場合は、fixture build後に次を canonical laneとして実行する。

```sh
mise run test synvelis-app --test tim04_save_path_wiring -- --ignored --test-threads=1 --nocapture
```

ローカル検証は変更範囲の検証であり、merge後の main SHAに対する統合検証とは区別する。headless Passを、実 plugin ABI、Windows virtual-first製品受入、3OS final acceptance、GUI/EXT-L3の Passと読み替えない。

## 実施結果（実装後同期）

`crates/synvelis-app/tests/tim04_save_path_wiring.rs` 9 case すべて Pass。

- 直接観測 (production path): R1 (capture/correlation/readback — receipt `manifest_digest` と readback bytes digest の一致、blob bytes digest 一致を含む)、R2 のうち no capture composition / no active generation / no plugin processors、R3 のうち stateless plugin の unsupported と unresolved binding が exact/captured にならないこと、R4 (CAS conflict で false manifest/HEAD を publishしない)、readback correlation、repeated save correlation。
- 未観測 (残件): R3 の endpoint/project mismatch coverage issue は typed evidence として実装済みだが、production path から孤立 endpoint を構成する test は未整備。R5 の plugin-state publish/readback failure は fault-injected store を production path に注入する手段が lease 内にないため production test では未観測 — indeterminate/readback reconcile の authoritative semantics は `synvelis-project` の既存 `plugin_state` test (fault-injected store) が担保し、本 slice はその意味論を変更していない。
- 参照 evidence: R6 の Strict fail-closed は `synvelis-project` 既存 test を authoritative evidence として非退行を確認、R7/R8 は `mise run test synvelis-app`（full）と `test-rt` の Pass で確認。
- R9: artifact-dependent real ABI case は未追加のため NotRun。直接観測には含めない。
