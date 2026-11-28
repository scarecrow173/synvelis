---
id: "PLAN-Tim04HistoryManifestCorrelation01"
type: "plan"
status: "approved"
title: "TIM-04 history manifest correlation implementation plan"
created: "2026-11-29"
updated: "2026-11-29"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/128"
---

# TIM-04 history manifest correlation implementation plan

## Why this plan exists

現行の restore-as-copy は project に routing processor があると source HEAD の manifest を無条件にコピーする。HEAD が新しい state へ進んだ後に古い snapshot を copy すると、snapshot が表す時点と違う plugin state が destination に入る。この plan は immutable manifest の時間相関を `synvelis-project` に閉じて実装し、headless oracle で証明する。

## Approach

1. `PluginStateStore` に immutable manifest enumeration の additive seam を追加し、in-memory/directory store で実装する。
2. `RestorePluginStateSource` に manifest enumeration/read の additive seam を追加し、既存 HEAD-only implementor の互換性を保つ。
3. snapshot locator から correlation key を導き、candidate validation、project/revision/head 照合、no-match/ambiguous/unsupported failure を一箇所に実装する。
4. copy restore の preflight/materialize を同じ selection helper に接続し、selected manifest と referenced blobs を verbatim copy する。
5. historical HEAD regression、current HEAD non-regression、mismatch/ambiguity/corruption/missing blob matrix、store enumeration non-regression を test-first で追加する。
6. canonical mise lane を実行し、Pass/Fail/NotRun/Unsupported と InfrastructureFailure を evidence に記録する。

## Task breakdown

| # | Task | Depends on | Parallelizable |
|---|---|---|---|
| T1 | docs chain の確定 | なし | No |
| T2 | store/source additive seam | T1 | No |
| T3 | correlation selection helper と restore 接続 | T2 | No |
| T4 | copy restore matrix と plugin-state seam tests | T3 | No |
| T5 | canonical verification/evidence/PR | T4 | No |

## Proof obligations

- HEAD が新しい manifest へ進んだ後、古い snapshot の copy が古い manifest bytes と blob bytes を選ぶ。
- 対象 snapshot が現在 HEAD と同じ revision/head に相関するときだけ、従来どおり HEAD manifest が選ばれる。
- project/revision/head mismatch、candidate 0件、ambiguous、candidate corruption、unsupported locator が成功にならない。
- source store の mutable HEAD と manifest bytes が copy によって変わらない。
- volatile runtime identity は correlation key に入らず、PR #711 の stable identity admission 非回帰は `plugin_state` focused suiteで示す。

## Verification targets

canonical lane は task spec が指定する `mise run fmt-check`、`mise run check synvelis-project`、`mise run lint synvelis-project`、`mise run test synvelis-project --test plugin_state`、`mise run test synvelis-project --test vcs06_restore_matrix`、`mise run test synvelis-project --test vcs06_plugin_instance_matrix`、`mise run test synvelis-project`、`mise run check synvelis-render`、`mise run check synvelis-player`、`mise run test-rt`、`mise run check-headless-deps` とする。直接 cargo/rustfmt を使う場合は補助証拠と明記する。`*-full`、Feature Matrix、MSRV、3OS 横断、GUI/EXT-L3 は本 slice の日常必須検証に含めない。
