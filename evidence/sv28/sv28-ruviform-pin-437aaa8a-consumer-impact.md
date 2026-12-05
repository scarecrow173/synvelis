# sv28 ruviform pin 437aaa8a consumer impact classification

- 記録日: 2026-12-06
- fixed target: `437aaa8ab81a23c92915573dcd56c50fbb817899`

## 分類

この bump は feature-bearing であり、cadence-keeping/no-op ではない。consumer 上の意味は、rf#1200 scheduled-control contract API を Synvelis の locked dependency graph で利用可能にし、sv#127 TIM-03 consumer implementation S1 を unblock することにある。

本 slice では新 API を呼ぶ consumer implementation、TIM-03 S1、adapter、production seam、test oracle を実装しない。pin が API を利用可能にすることと、Synvelis がその API を採用済みであることは別である。

## 新 API の利用可能性

lockfile 更新後、Synvelis workspace の同じ locked graph には次の upstream contract が入る。

- absolute-due scheduled control item（epoch つき `EngineFrame`、callback-relative `due_frames` ではない）
- atomic scheduled control group
- fail-closed late rejection（`ApplyInPast`、scheduler epoch mismatch の `InvalidEpoch`）
- caller-owned correlation token echo（`ScheduleCorrelationToken`、receipt/report への echo）
- bridge/node API（`ScheduledControlItem` / `ScheduledControlGroup` / `PluginNodeControl::schedule_control_group` / `NodeReport::ScheduledControlAccepted` / `ScheduledControlRejected`）

これらは sv#127 S1 で必要な upstream API surface であるが、本 slice で呼び出し・投影・oracle 実装は行わない。

## 既存 consumer への影響評価

- `NodeReport` は upstream で `#[non_exhaustive]`、Synvelis の report match には wildcard `_` がある。新 variant 追加だけでは compile break の見込みは低い。
- upstream ledger は scheduled-control report を no-op として扱う。新 API 未使用時にはこれらの report は発生しない。
- `AppliedReceipt` / `ScheduleFault` への `correlation` field 追加は struct literal construction にだけ破壊的であり得るが、Synvelis は upstream これらを struct literal で construction しない。`AppliedReceipt` は `Copy` derive を維持する。
- legacy `request` / `install_plan` path は `correlation=None` / `fail_closed_late=false` として残り、strict late rejection は scheduled item に限られる。legacy pending entries の callback-head clamp/apply path は維持される設計である。
- wire protocol、TIM fixture contract、vendor 対象 UI package、upstream `Cargo.lock` / manifest diff は range 内で確認されなかった。

## residual risk

compile-neutral/behavior-neutral の初期評価は lane 実測で確認する。残るリスクは receipt ordering、node drain/report flush order、scheduled report wildcard projection、および optional production feature graph への compile 影響である。TIM-04 real ABI/L1、TIM-03 L1、PC-C4 L1、workspace-wide verify、native/gpui/real-device compile-lint lane で観測する。skip/ignored/artifact absent を Pass にしない。

## 採用しない seam

`schedule_control_group`、`request_scheduled`、`install_plan_scheduled`、`stage_scheduled_group` を呼ぶ production seam、TIM-03 S1/S2/S3、cross-consumer exact tuple、rf#1200 upstream acceptance 転用、provisioned endpoint/実 GUI/実 device acceptance は本 slice の scope 外である。

最終採否は lane 実測を集約した `sv28-ruviform-pin-437aaa8a-validation-summary.md` を正とする。
