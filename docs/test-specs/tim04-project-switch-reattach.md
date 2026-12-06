---
id: "TSPEC-Sv128Tim04ProjectSwitchReattach01"
type: "test-spec"
status: "approved"
title: "sv128 TIM-04 project-switch engine re-attach test spec"
created: "2026-12-06"
updated: "2026-12-06"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/128"
  verifies:
    - "docs/specs/tim04-project-switch-reattach.md"
    - "docs/designs/tim04-project-switch-reattach.md"
---

# sv128 TIM-04 project-switch engine re-attach test spec

## Purpose

TIM04-UH-B00 の前半として、project switch後に production composition が fresh engine/host/pairingを再装着し、typed re-attach receiptを返すことを検証する。plugin state bytesの restore-at-attachは検証しない。driverは `crates/synvelis-app/tests/tim04_project_switch_reattach.rs` とし、`pc_c4_webview_composition.rs` は webview compatibility contract、`sf03_session_engine.rs` は session engine既存意味論の非回帰である。

## Rules

- R1: `project.new` / `project.open` / `project.reload` はそれぞれ区別可能な `engine_reattach.operation` を返す。
- R2: re-attach後の receiptは engine attach、catch-up publish、endpoint state/count、drain/capture/editor pairingを分けて報告する。
- R3: publishは non-RT evidenceであり、RT observation前に endpoint/generationを activeと主張しない。
- R4: rebuildable registry policyは project switchごとに再度呼ばれ、fresh composition inputを供給する。
- R5: registry rebuild failureと media root unavailableは typed `not_attached` receiptになり、stale/partial pairingを残さない。composition failureも同じであり、editor host pairingの receipt値は実状態に一致する。
- R6: 空 registryは plugin endpointを捏造せず、plugin registryがある場合だけ endpoint countが増える。
- R7: project operation成功と runtime re-attach成功を boolean successへ潰さない。
- R8: 既存 session engineの publish/active分離、webview boot composition、drain evidence resetを退行させない。
- R9: plugin dock logical restoreは fresh re-attach generationの editor hostに対して検証し、前 generation hostでacceptしない。
- R10: activation `failed` / `blocked` / typed prepare errorは `revision_publish=failed` と `outcome=degraded` に分類し、単なる `not_published` と混同しない。

## Cases

| case | driver/oracle |
| --- | --- |
| TIM04-UH-B00-NEW | `project.new` が `operation=new`、media root available、engine attached、catch-up publish、pairing installedを返す |
| TIM04-UH-B00-OPEN | `project.open` が `operation=open` で同じ契約を返す |
| TIM04-UH-B00-RELOAD | `project.reload` が open pathで `operation=reload` を返す |
| TIM04-UH-B00-REBUILD | rebuildable policyが boot/new/openで複数回呼ばれる |
| TIM04-UH-B00-REGISTRY-FAIL | 2回目以降の rebuild failureが `registry_rebuild_failed` となり、engine/status/drainが残らない |
| TIM04-UH-B00-MEDIA-FAIL | bundle直下 `media` が fileの場合 `media_root_unavailable` となり、stale pairingが残らない |
| TIM04-UH-B00-ENDPOINT | plugin processorを保存した projectを openすると fresh generationで endpoint count=1、stateは `published_inactive` |
| TIM04-UH-B00-DOCK-FRESH-HOST | 旧generationではresolveできるが新generationではresolveできない状況で、dock restoreが `unknown_instance` rejectとなる |
| TIM04-UH-B00-DEGRADED-PUBLISH | publish/build failureが `outcome=degraded`、`revision_publish=failed`、engine attached/pairing installedを返す |
| PC-C4-WEBVIEW-REATTACH | `compose_product_routing` の empty policyでも project recreate後に engine/control surfaceが再装着される |
| SF03-NONREGRESSION | `sf03_session_engine` の既存 generation publication/session接続 semanticsが変わらない |

## Evidence schema

machine-readable evidenceは `evidence/sv128/tim04_project_switch_reattach.jsonl`、人間向け summaryは `evidence/sv128/tim04-project-switch-reattach.md` とする。各行は `case`、`driver`、`verdict`、`observed`、`environment`、`canonical` を持ち、Pass/Fail/NotRun/Unsupported/InfrastructureFailureを区別する。cargo直接実行は canonical mise laneと混同しない。

## Verification lanes

```sh
mise run fmt-check
mise run check synvelis-app
mise run lint synvelis-app
mise run test synvelis-app --test tim04_project_switch_reattach
mise run test synvelis-app --test pc_c4_webview_composition
mise run test synvelis-app --test sf03_session_engine
mise run test synvelis-app
mise run test-rt
mise run check-headless-deps
```

`*-full`、Feature Matrix、MSRV、3OS、GUI/EXT-L3、real ABI laneは本 sliceの日常必須検証に含めない。
