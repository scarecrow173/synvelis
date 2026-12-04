---
id: "TSPEC-Tim04VcsHistoryManifestCorrelation01"
type: "test-spec"
status: "approved"
title: "TIM-04 VCS history manifest correlation test spec"
created: "2026-12-05"
updated: "2026-12-05"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/128"
---

# TIM-04 VCS history manifest correlation test spec

## Purpose

`VcsStaged` / `VcsCommitted` snapshot の restore-as-copy が、mutable VCS metadata ではなく source bytes の `SnapshotEnvelope.revision` に相関する一意な immutable plugin-state manifestを選ぶことを検証する。mock/in-memory/directory store と VCS bytes port test doubleだけを使い、real ABI fixture、外部 process、GUI に依存しない。

## Rules

- R1: VCS staged/committed resolver は source bytes の envelope revisionを snapshot metadataとして保持する。fixed revision、index generation、repository id、project pathを project revisionへ混同しない。
- R2: committed positive copyと staged positive copyは独立に検証する。source HEADが後の manifestへ進んでいても、対象 revisionに相関する古い manifest bytesと blob bytesを選ぶ。
- R3: VCSでは project_headを照合しない。`project_head` を持たない manifestも positive candidateになりうるが、同一 project/revisionに複数一致すれば ambiguous failure にする。
- R4: no-match、ambiguous、corrupt manifest、invalid manifest name、content-derived name mismatch、unsupported schema、missing blob、blob digest mismatch、foreign project only は typed failureで、destination publishされない。
- R5: supported migrated snapshotは migration後 projectionと source bytes revisionを区別して positive correlationできる。unsupported legacy schemaは resolverが fail-closedにする。
- R6: resolver metadataを持たない手組み VCS snapshotは revision zeroや VCS locator文字列へ fallbackせず fail-closedになる。
- R7: source storeの mutable HEAD、manifest bytes、blob bytesは copy前後で不変である。destination plugin-state HEADと copied bytesは選択した immutable manifestと一致する。
- R8: destination用に manifest project identity/revision/headを書き換えない。copy project envelopeの revisionは source envelope revisionである。
- R9: plugin instance identity/stable ID preservationと既存 Live/Saved/Recovery copy restore semanticsを変えない。Saved project_head mismatchは従来どおり fail-closedである。
- R10: `vcs06_restore_matrix` の旧 unsupported pinは TIM-04 VCS correlationへの intentional behavior changeとして更新する。

## Cases

`crates/synvelis-project/tests/vcs01_snapshot.rs` では Live/VCS/migrated snapshotが source revision metadataを保持することを確認する。

`crates/synvelis-project/tests/tim04_vcs_history_manifest_correlation.rs` では次を観測する。

1. committed positive copy: canonical headを持つ manifestが唯一の revision matchであり、verbatim copyされる。
2. staged positive copy: project_headを持たない manifestが唯一の revision matchであり、verbatim copyされる。
3. migrated positive copy: schema v12 source bytesの revisionで correlationする。
4. no-match、ambiguous、foreign only、corrupt visible candidate。
5. invalid manifest name、content-derived digest mismatch、unsupported manifest schema、missing blob、blob digest mismatch。
6. resolver metadata不在の fail-closed。
7. unsupported legacy schemaの resolver fail-closed。
8. Saved project_head mismatchの非回帰。

`vcs06_restore_matrix` では unsupported pinを外した後も、no-match/ambiguous/corrupt candidate、publish atomicity、failure cleanup、existing Live/Saved copy restore matrixが非回帰であることを確認する。`vcs06_plugin_instance_matrix` と `plugin_state` は既存 semanticsの非回帰 laneとして実行する。

## Evidence schema

`evidence/sv128/tim04_vcs_history_manifest_correlation.jsonl` は JSONLとし、各行は `case`、`driver`、`command`、`exit`、`verdict`、`detail`、`observed`、`environment`、`evidence_kind` を持つ。canonical mise laneと補助 cargo/rustfmt証拠を混同しない。real ABI、GUI/EXT-L3、production Undo/History UI、最終製品受入は `NotRun` または `Unsupported` と理由を記録する。
