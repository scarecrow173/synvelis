---
id: "SPEC-036Sv97CloseoutEval01"
type: "spec"
status: "implemented"
title: "sv#97 closeout evaluation — VCS-06 case evidence 照合と close 判定材料"
created: "2026-12-04"
updated: "2026-12-04"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/97"
  changes:
    added:
      - type: "file"
        path: "docs/specs/sv97-closeout-evaluation.md"
      - type: "file"
        path: "docs/designs/sv97-closeout-evaluation.md"
      - type: "file"
        path: "docs/test-specs/sv97-closeout-evaluation.md"
      - type: "file"
        path: "docs/impl/ir/sv97-closeout-evaluation.md"
      - type: "file"
        path: "evidence/sv97/closeout-evaluation.md"
    modified: []
    deleted: []
    renamed: []
    moved: []
    generated: []
  implements: []
  implemented-by:
    - "docs/designs/sv97-closeout-evaluation.md"
  depends-on: []
  blocks: []
  supersedes: []
  superseded-by: []
  related:
    - "docs/specs/vcs-01-immutable-snapshot-resolver.md"
    - "docs/specs/vcs-02-semantic-diff-changeset.md"
    - "docs/specs/vcs-03-git-read-provider.md"
    - "docs/specs/vcs-04-history-visual-diff-ui.md"
    - "docs/specs/vcs-05-apply-restore-headless.md"
    - "docs/specs/vcs-06-fixture-fault-matrix.md"
    - "docs/specs/vcs-06-evidence-completion.md"
    - "docs/specs/render-policy-vcs-diff.md"
    - "docs/specs/render-policy-vcs-apply.md"
  refines: []
  refined-by: []
  derives-from:
    - "https://github.com/scarecrow173/synvelis/issues/97"
  derived-by: []
  verifies: []
  verified-by:
    - "docs/test-specs/sv97-closeout-evaluation.md"
  references:
    - "evidence/sv97/closeout-evaluation.md"
    - "evidence/reports/vcs-06-fixture-matrix-ledger.md"
    - "evidence/reports/vcs-06-compat-evidence.md"
    - "evidence/sv7/vcs-integration-case-ledger.md"
  defers: []
  deferred-by: []
---

# sv#97 closeout evaluation — VCS-06 case evidence 照合と close 判定材料

## What Should Be Built

synvelis Issue #97（VCS-06 Semantic Diff / History / Safe Restore integration matrix）の closeout 判定材料を作成する docs/evidence-only slice を定義する。成果物は、受入条件 VCS-SNAP-01〜06・VCS-DIFF-01〜08・VCS-GIT-01〜06・VCS-UI-01〜05・VCS-APPLY-01〜06・VCS-RESTORE-01〜06・VCS-COMPAT-01〜04 の 41 case について、現行 main・既存 evidence・ledger・test fixture・PR 記録を照合した verdict 記録である。

本 slice は実装 slice ではない。production code、test fixture、Git/VCS provider、CI、docs index、Issue の状態は変更しない。既存 evidence を上書きせず、`evidence/sv97/` に新規記録を追加する。

## Background

VCS-01〜05 の実装 Issue は close 済みで、#97 が統合証拠の owner として残っている。PR #805 で render_policy compare coverage、PR #811 で render_policy Safe Apply capability が main に入り、旧 evidence に残る VCS-DIFF-12 Blocked / VCS-APPLY-11 Unsupported は時点依存の履歴となった。一方で、実 GUI・実 OS durability・実 plugin host・実 Git provider remote・RT・consumer・performance baseline は fixture/headless evidence に換算できない。

また、既存 ledger の `VCS-COMPAT-01..04` は Issue #97 本文の固定 matrix と語の対応がずれている。close 判定では ledger の label を機械的に転記せず、Issue 本文を正本として再解釈する必要がある。

## Requirements

### Functional Requirements

- **FR1 case 照合表**: Issue #97 の 41 case をすべて列挙し、case ごとに fixture evidence、lane、closeout verdict、残存外部 gateを記録する。
- **FR2 render_policy gap 判定**: PR #805/#811 統合後に read-only compare/apply surface へ残る implementation gap の有無を判定する。特に VCS-APPLY-11 が capability implemented の実測 verdict に更新されているかを確認する。
- **FR3 lane 分離**: headless/local fixture で閉じられる残検証と、real GUI/real Git/provider/OS/RT/consumer/performance baseline/plugin host に残る external gate を分離する。
- **FR4 close 判定**: close 可否を判定し、close 不可なら blocking rows を最小単位で列挙する。owner issue がない外部 gate は owner 未定と正直に記録する。
- **FR5 次 slice 提案**: 次に dispatch 可能な implementation/evidence slice があれば、scope と閉じる blocking row を明示する。

### Non-Functional Requirements

- **NFR1 honesty**: 実行していない検証を Pass と書かない。Mock/headless Pass を実 GUI/実 OS/consumer 成功へ換算しない。
- **NFR2 no lane promotion**: `Pass*` 等の lane 限定 verdict は lane を明示し、Required lane の NotRun/Unsupported/Deferred を隠さない。
- **NFR3 immutable evidence**: 既存 evidence を書き換えず、本 slice の評価は `evidence/sv97/closeout-evaluation.md` に新規追加する。
- **NFR4 acceptance preservation**: Issue #97 の受入条件を削除・緩和しない。writer/3-way merge は #97 read-only gate の外として扱うが、read-only gate の欠落を writer 側へ移管しない。
- **NFR5 storage boundary honesty**: `Some(Value::Null)` が persistence で `None` に collapse する境界は compare/apply capability の保証として扱わない。

## Non-Goals

- production/test fixture の変更。
- VCS Writer/3-way Merge の実装。
- real GUI、実 Git provider remote、実 OS crash/power-loss、実 plugin host、consumer performance の実行。
- Issue #97 の close。
- docs index（`docs/**/README.md`）の編集または再生成。

## Acceptance Criteria

- AC1: Issue #97 受入条件の case 別 evidence 照合表が `evidence/sv97/closeout-evaluation.md` に残る。
- AC2: render_policy compare/apply 統合後の残 implementation gap 有無が判定される。
- AC3: close 可否、blocking rows、external gate owner が根拠付きで記録される。
- AC4: 41 case すべてが Pass/Fail/NotRun/Unsupported/Deferred（必要に応じ lane 限定の Pass* 注記）で分類され、 verdict が lane を越えて昇格していない。
- AC5: 本 slice で実行した検証と実行していない検証が区別され、docs/evidence-only の範囲を越えない。
