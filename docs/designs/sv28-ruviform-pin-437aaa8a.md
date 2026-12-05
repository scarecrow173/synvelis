---
id: "DESIGN-sv28pin437aaa8a001"
type: "design"
status: "approved"
title: "SV#28 Ruviform pin 437aaa8a 適応設計"
created: "2026-12-06"
updated: "2026-12-06"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/28"
  changes:
    added:
      - type: "file"
        path: "docs/discovery/sv28-ruviform-pin-437aaa8a.md"
      - type: "file"
        path: "docs/specs/sv28-ruviform-pin-437aaa8a.md"
      - type: "file"
        path: "docs/designs/sv28-ruviform-pin-437aaa8a.md"
      - type: "file"
        path: "docs/test-specs/sv28-ruviform-pin-437aaa8a.md"
      - type: "file"
        path: "evidence/sv28/"
    modified:
      - type: "file"
        path: "Cargo.lock"
    deleted: []
    renamed: []
    moved: []
    generated:
      - type: "file"
        path: "ui/vendor/ruviform"
      - type: "file"
        path: "crates/synvelis-app/frontend/dist"
  implements:
    - "docs/specs/sv28-ruviform-pin-437aaa8a.md"
  implemented-by: []
  depends-on:
    - "docs/specs/sv28-ruviform-pin-437aaa8a.md"
  blocks: []
  supersedes: []
  superseded-by: []
  related: []
  refines: []
  refined-by: []
  derives-from:
    - "docs/discovery/sv28-ruviform-pin-437aaa8a.md"
    - "docs/specs/sv28-ruviform-pin-437aaa8a.md"
  derived-by:
    - "docs/test-specs/sv28-ruviform-pin-437aaa8a.md"
  verifies: []
  verified-by:
    - "docs/test-specs/sv28-ruviform-pin-437aaa8a.md"
  references:
    - "Cargo.lock"
    - "tools/check-ruviform-rev.mjs"
    - "evidence/sv28/sv28-ruviform-pin-437aaa8a-diff-review.md"
    - "evidence/sv28/sv28-ruviform-pin-437aaa8a-pin-lock.md"
    - "evidence/sv28/sv28-ruviform-pin-437aaa8a-consumer-impact.md"
    - "evidence/sv28/sv28-ruviform-pin-437aaa8a-validation-summary.md"
    - "evidence/sv28/sv28-ruviform-pin-437aaa8a-rollback.md"
    - "evidence/sv28/sv28-ruviform-pin-437aaa8a-canonical-validation.tsv"
    - "evidence/sv28/sv28-ruviform-pin-437aaa8a-short-path.md"
    - "evidence/sv28/sv28-ruviform-pin-437aaa8a-tim04-permission-state-matrix.md"
  defers: []
  deferred-by: []
---

## 固定条件

- before pin: `543dced72218c93df510896a618024fe4eb80748`（dispatch 時の Cargo.lock 実測、36 sources 単一 SHA）
- after pin / fixed target: `437aaa8ab81a23c92915573dcd56c50fbb817899`（2026-12-05T20:07Z の `git ls-remote` で upstream main と一致。freeze 時点の post-target drift なし）
- synvelis dispatch base: `76656f134f83e358da5c645fb9c4bac856392c62`（実作業前に fetch し、HEAD と一致）
- final integrated `origin/main`: `6dd97f39bf36e8229d048383cd259389568aa763`（canonical lane 実施前に fast-forward 取込み。 upstream diff は TIM-04 save-path wiring PR #883/#886 で、Cargo.lock diff 0）
- candidate range: `543dced7..437aaa8a` は線形 5 commits / 27 files / +6,226 / -190、merge commit 0
- `crates/` source diff: 7 files / +2,670 / -39。rf#1200 implementation `5d894eaf8d42f059deb4c5604a25608629770a1c` が本体
- upstream `Cargo.lock` diff: 0 files。Cargo.toml / feature diff: 0 files。vendor 対象 `ui/core` / `ui/components` / `ui/binding` / `ui/viz` / `ui/guitest` diff: 各 0 files
- `5d894eaf..437aaa8a`: upstream docs index 3 files / +6 のみ

## 設計

この slice は consumer 実装を追加せず、lockfile 上の ruviform revision だけを更新する。rf#1200 の scheduled-control contract API は locked dependency graph に入るが、Synvelis の production control surface には接続しない。pin 追従と機能採用の責務を分けるためである。これにより sv#127 TIM-03 consumer implementation S1 は upstream API の存在を前提にできるが、S1 自体は後続 slice の責務となる。

rf#1200 の中心は、`ruviform-media-core` の `TransportScheduler::request_scheduled` / `install_plan_scheduled` / `stage_scheduled_group` / `ScheduleCorrelationToken` と、`ruviform-audio-plugin-bridge` の `ScheduledControlItem` / `ScheduledControlGroup` / `ScheduledControlError` / `ScheduledControlRejectionKind` / `PluginNodeControl::schedule_control_group`、および `NodeReport::ScheduledControlAccepted` / `ScheduledControlRejected` である。absolute frame は epoch つき `EngineFrame` として扱われ、callback-relative `due_frames` へ再解釈しない。late item は fail-closed に `ApplyInPast` で reject され、atomic group は一部だけ vault/stamp/scheduler へ commit しない。receipt/report は caller-owned correlation token を echo する。

既存 consumer との互換は次の境界で確認する。`NodeReport` は upstream で `#[non_exhaustive]` であり、Synvelis `dispatch.rs` の report match には wildcard arm がある。upstream `ParamDispatchLedger` は新しい scheduled-control report を no-op として扱う。`AppliedReceipt` / `ScheduleFault` への `correlation` field 追加は direct construction を破壊し得るが、Synvelis はこれらの upstream struct literal を construction しない。`AppliedReceipt` は `Copy` derive を維持するため `*receipt` copy も変わらない見込みである。これらは compile-neutral hypothesis であり、lane 実測をもって判定する。

legacy path では、`fail_closed_late=false` の pending entry に従来どおり callback-head clamp/apply を使う。`apply_due_through` は `fail_closed_late=true` の scheduled item だけを strict late rejection へ分岐する。device restart でも legacy pending は `StaleGeneration`、scheduled pending は `InvalidEpoch` と分かれる。したがって既存 consumer の legacy control observable behavior は変わらない設計だが、receipt ordering、drain order、report projection の subtle な変化は residual risk として TIM-03/PC-C4 lane で観測する。

wire protocol や TIM fixture contract の変更は range 内で確認されていないが、rf#1200 は plugin bridge/node/receipt path に触れる。36 ruviform packages の rev bump で host、runner、fixture cdylib が同一 locked graph から再 build されるため、TIM-04 real ABI/L1、TIM-03 L1、PC-C4 L1 で実走非回帰を確認する。skip/ignored/artifact absent を Pass にしない。

compile/test 破壊が観測された場合、upstream API/behavior 変更由来か既存問題かを切り分ける。adapter fix が必要に見えても、本 slice の編集 lease には crates 配下の source/test file が含まれないため、修正前に Coordinator へ escalate する。lease を勝手に広げない。
