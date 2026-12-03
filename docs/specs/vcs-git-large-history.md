---
id: "SPEC-vcs-git-large-history"
type: "spec"
status: "approved"
title: "VCS-GIT large-history bounded-resource inquiry"
created: "2026-12-04"
updated: "2026-12-04"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/97"
    - "SPEC-vcs06-fixture-fault-matrix"
    - "docs/specs/vcs-03-git-read-provider.md"
  supersedes: []
  superseded_by: []
---

# VCS-GIT large-history bounded-resource inquiry

## Intent

`synvelis#97` closeout evaluation の blocking row B-02（large history /
resource / performance envelope）に対し、real local git object store を使う
headless fixture で history inquiry の bounded behavior を検証する。本仕様は
`VCS-GIT-06` のこの slice にだけ適用し、Issue #97 全体の close 判定ではない。

## Requirements

- **Rule VCS-GIT-LH-01** fixture は数千 commit 以上の deterministic な real
  local git history を持つ。生成は本番 provider に依存せず、fixture helper が
  git object store へ import する。
- **Rule VCS-GIT-LH-02** provider の history page は configured cap を超えず、
  `limit=0` を拒否し、cursor による後続 page を保持する。
- **Rule VCS-GIT-LH-03** page metadata の読み取りは commit 数ではなく page 件数に
  比例して bounded でなければならない。time envelope は同じ fixture 上で
  計測した `git rev-list` baseline との倍率で判定する。
- **Rule VCS-GIT-LH-04** memory measurement は取得可能な指標だけを使い、
  指標の意味と取得できない範囲を evidence に明記する。本 slice の RSS は
  テスト親プロセスの peak working set であり、短命な git child process の
  独立した envelope ではない。
- **Rule VCS-GIT-LH-05** cancellation は型付きで伝播し、partial page/cursor を
  返さず、git child を残さず、後続 request が通常通り動く。
- **Rule VCS-GIT-LH-06** history inquiry は checkout / index / worktree / HEAD /
  refs を変更しない。独立性のある oracle で before/after を比較する。
- **Rule VCS-GIT-LH-07** この lane の Pass は local headless fixture lane に限定される。
  GUI、RT audio callback、real remote provider、OS crash durability、consumer
  acceptance、plugin host を証明しない。

## Acceptance tie-in

`VCS-GIT-06` の acceptance row では、少なくとも commit identity、OS/FS/Git、
fixture capability、expected/observed、verdict、measurement、検証 command、
limitation、recovery/rollback を evidence ledger に記録する。測定 baseline と
比較しない恣意的な時間閾値を Pass 条件にしない。
