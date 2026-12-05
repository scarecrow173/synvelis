---
id: "DISC-sv28pin437aaa8a001"
type: "discovery"
status: "resolved"
title: "SV#28 Ruviform pin 437aaa8a 差分調査"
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
  implements: []
  implemented-by: []
  depends-on: []
  blocks: []
  supersedes: []
  superseded-by: []
  related: []
  refines: []
  refined-by: []
  derives-from: []
  derived-by:
    - "docs/specs/sv28-ruviform-pin-437aaa8a.md"
    - "docs/designs/sv28-ruviform-pin-437aaa8a.md"
    - "docs/test-specs/sv28-ruviform-pin-437aaa8a.md"
  verifies: []
  verified-by: []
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
- `5d894eaf..437aaa8a`: upstream docs index 3 files / +6 のみ。target を implementation commit ではなく current main `437aaa8a` に固定する根拠は、この差分が semantic を持たない upstream index 更新だけであること

## 調査結果

この bump は cadence-keeping ではなく、rf#1200 scheduled-control contract implementation を含む feature-bearing bump である。range 内の Rust crate diff は 0 ではなく、`ruviform-media-core` と `ruviform-audio-plugin-bridge` に absolute-due scheduled control item、atomic group、fail-closed late rejection、correlation token echo が追加される。Synvelis の locked dependency graph でこれらの upstream API が利用可能になり、sv#127 TIM-03 consumer implementation S1 を unblock することが consumer 上の意味である。ただし本 slice は `schedule_control_group` 等を呼ぶ consumer implementation、TIM-03 S1、adapter、production seam、test oracle を実装しない。

crate diff 以外は upstream docs/evidence/index の更新である。`6b73dd3f`、`b4086fa1`、`3fcdc3ed` は rf#251/rf#1118 の closeout evidence/index であり、consumer 採用や製品解釈変更をしない。`437aaa8a` は rf#1200 docs index のみであり、implementation commit `5d894eaf` から target までの semantic diff はない。

`crates/` diff review では、公開 API の追加、既存 struct への field 追加、legacy behavior の保持、receipt path/drain order の residual risk を分けた。`NodeReport` は target で `#[non_exhaustive]`、Synvelis `crates/synvelis-player/src/dispatch.rs` の match には wildcard arm `_` がある。`AppliedReceipt` は `Copy` derive を維持しつつ `correlation: Option<ScheduleCorrelationToken>` が追加された。Synvelis は upstream `ruviform_media_core::AppliedReceipt` / `ScheduleFault` を struct literal で construction しない（grep 0）。これらは compile-neutral の根拠だが、最終判定は canonical lane 実測で行う。

詳細は `evidence/sv28/sv28-ruviform-pin-437aaa8a-diff-review.md` と raw evidence `evidence/sv28/sv28-ruviform-pin-437aaa8a-range-raw.txt` に記録した。
