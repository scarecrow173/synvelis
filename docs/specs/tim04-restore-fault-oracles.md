---
id: "SPEC-Sv128Tim04RestoreFaultOracles01"
type: "spec"
status: "approved"
title: "sv128 TIM-04 restore fault oracles"
created: "2026-12-07"
updated: "2026-12-07"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/128"
---

# sv128 TIM-04 restore fault oracles

## What Should Be Built

TIM-04 restore-at-attach receipt hardening後に残った headless fault-injection oracleを完成する。本仕様は Issue #128 全体の完了ではなく、parameter enumeration、coverage gap、activate/start lifecycle failure、store read filesystem faultの 4 系統を非 vacuousに検証する partial sliceを対象とする。

対象 oracleは実 faultを注入し、faultが発生したこと、restore hookや独立 lifecycle logへ及んだ影響、receiptの typed分類を実測で照合しなければならない。mock型や私有fieldの存在だけを assertする test、fault未発生の test、positive controlのない test、receipt self-reportだけの順序証拠を Passにしない。

## Enumeration requirement

post-restore enumerationの非 current状態を個別に検証する。

- `Invalidated` は pinned ruviformの実 variantを `last_generation` と `reason` 付きで返し、byte application後に record receiptと top-level degradationへ反映されることを示す。
- `Unknown` は実 variantを返し、`Invalidated` とまとめず個別に同じ degradation境界を示す。
- `Unsupported` の既存 oracleを regressさせない。
- pinned ruviformには `ParameterEnumerationStatus::Failed` が存在しない。receipt側 `Failed` は re-enumerate Errによる lifecycle failureだけを意味し、status variantを捏造しない。Err注入時は lifecycle stage `ReenumerateParameters`、record enumeration `Failed`、activate/start未到達を示す。
- positive controlでは current enumerationが degradedにならないことを示す。

## Coverage requirement

endpoint absentや stale/control generation mismatchと混ざらない coverage mismatchだけを発生させる。coverage-only faultは `coverage_issue_count`、coverage issue stream、additive `failure_causes`、top-level degradationへ反映されなければならない。coverage gapを持つ receiptを `restored` や empty successへ昇格しない。

本 sliceの coverage-only oracleは `EndpointWithoutProjectProcessor` を対象とし、project内 recordの byte applicationが成功しても verdictは degradedになることを示す。coverage mappingの authoritative ruleは composition/receipt aggregation 1箇所に置き、testやdocsへ変換表を複製しない。

## Lifecycle prefix requirement

restore phaseで `activate` または `start_processing` を実際に失敗させる。initial attachを壊すだけの faultではなく、同じ instanceが `restore_state` を通過した後だけ失敗する phase markerを使う。

- activate failureでは independent lifecycle logが成功順序の prefix `stop_processing` → `deactivate` → `restore_state` → `enumerate_parameters` → `activate` で止まり、`start_processing` へ進まない。
- start failureでは logが `activate` まで進み `start_processing` で止まる。
- receiptは `lifecycle_stage`、`rollback=unavailable`、atomicity、top-level typed failureを示す。

## Store filesystem fault requirement

store read failureを mock store denialだけでなく実 filesystem faultで検証する。

- `DirectoryPluginStateStore` の positive controlで blob publish後の readbackが成功する。
- blob fileを除去し同じ pathへ directoryを作る OS非依存 faultを注入し、`fs::read` が失敗する。
- project側 `plan_record` が `StoreFailed { operation: BlobRead, .. }` へ分類し、missing blobの `Failed { kind: Missing }` と区別される。
- production open/reload経路では bundle内の実 blobへ faultを入れ、per-record exact cause/top-level `StoreFailed`、restore hook未到達を示す。
- OSによる `ErrorKind` 差を無理に固定しない。再現できない場合は Passにせず Unsupported/NotRunと理由を残す。

## Scope boundary

real ABI/EXT-L3製品受入、undo/redo runtime re-apply、VCS/copy destination runtime restore、offline recipe consumer接続、恒久 wire/API shape、UX surface、GUI、外部プロセス、ruviform本体変更、ruviform pin更新は本 sliceに含めない。restoreは非RT control planeで行い、RT callbackから filesystem IOや plugin state restoreを呼ばない。
