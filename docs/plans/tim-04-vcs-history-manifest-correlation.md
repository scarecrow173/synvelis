---
id: "PLAN-Tim04VcsHistoryManifestCorrelation01"
type: "plan"
status: "approved"
title: "TIM-04 VCS history manifest correlation implementation plan"
created: "2026-12-05"
updated: "2026-12-05"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/128"
---

# TIM-04 VCS history manifest correlation implementation plan

## Why this plan exists

現行 main では Live/Saved/Recovery copy restore の historical manifest correlation は実装済みだが、VcsStaged/VcsCommitted は stable revision/head metadataがないとして一律 unsupportedである。VCS project bytes自体には immutable な `SnapshotEnvelope.revision` があるため、この sliceはその metadataを resolver経由で保持し、copy restore selectionへ接続する。

## Approach

1. 現行 mainの resolver、immutable snapshot、restore selection、plugin-state store seamを診断し、既存 historical correlationを重複実装しない。
2. public struct shapeを壊さない additiveな方法で envelope revision metadataを immutable snapshotへ保持する。
3. VCS copy envelope revisionと plugin-state correlationを authoritative helperへ接続する。mutable VCS metadataへの fallbackは作らない。
4. committed/staged positive、negative oracle、migrated/legacy boundary、source HEAD不変、verbatim copy、plugin instance identityを test-firstで固定する。
5. `vcs06_restore_matrix` の unsupported pinを intentional behavior changeとして更新する。
6. canonical mise laneを実行し、evidenceとPR本文へ結果を記録する。

## Task breakdown

| # | Task | Depends on | Parallelizable |
|---|---|---|---|
| T1 | docs chain確定 | なし | No |
| T2 | resolver metadata保持 | T1 | No |
| T3 | VCS correlationと copy revision接続 | T2 | No |
| T4 | positive/negative oracleと pin更新 | T3 | No |
| T5 | canonical verification/evidence/PR | T4 | No |

## Proof obligations

- VCS fixed revision、index generation、repository id、project pathを project revision/headに混同しない。
- committed/staged positive copyが source HEAD進行後も historical manifestを選ぶ。
- no-match/ambiguous/corrupt/invalid/missing blob/digest mismatch/foreign only/metadata不在で publishしない。
- project_head不在と VCS head不可導の意味論が spec/design/test/evidenceで一致する。
- supported migrated snapshotは source bytes revisionで correlationし、unsupported legacy schemaは resolver fail-closedである。
- source HEAD不変、verbatim manifest/blob copy、stable plugin instance identity、existing restore semanticsの非回帰。

## Verification targets

canonical laneは task specが指定する `mise run fmt-check`、`mise run check synvelis-project`、`mise run lint synvelis-project`、focused test群、`mise run test synvelis-project`、`mise run test-project-real-fs`、`mise run test-rt`、`mise run check-headless-deps` とする。直接 cargo/rustfmt を使う場合は補助証拠と明記する。`*-full`、Feature Matrix、MSRV、3OS横断、GUI/EXT-L3は本 sliceの日常必須検証に含めない。
