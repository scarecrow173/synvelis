---
id: "TSPEC-036Sv97CloseoutEval01"
type: "test-spec"
status: "approved"
title: "sv#97 closeout evaluation — evidence 照合表と close 判定材料の検証仕様"
created: "2026-12-04"
updated: "2026-12-04"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/97"
  changes:
    added: []
    modified: []
    deleted: []
    renamed: []
    moved: []
    generated: []
  implements: []
  implemented-by: []
  depends-on:
    - "docs/specs/sv97-closeout-evaluation.md"
    - "docs/designs/sv97-closeout-evaluation.md"
  blocks: []
  supersedes: []
  superseded-by: []
  related:
    - "docs/test-specs/vcs-integration.md"
  refines: []
  refined-by: []
  derives-from:
    - "docs/specs/sv97-closeout-evaluation.md"
  derived-by: []
  verifies:
    - "docs/specs/sv97-closeout-evaluation.md"
  verified-by:
    - "docs/impl/ir/sv97-closeout-evaluation.md"
  references:
    - "evidence/sv97/closeout-evaluation.md"
    - "evidence/reports/vcs-06-fixture-matrix-ledger.md"
    - "evidence/reports/vcs-06-compat-evidence.md"
  defers: []
  deferred-by: []
---

# sv#97 closeout evaluation — evidence 照合表と close 判定材料の検証仕様

## Purpose

sv#97 closeout evaluation slice が、Issue #97 の受入条件を緩めず、headless/fixture evidence と外部 lane を区別し、close 判定材料として誠実であることを保証する。新規 production test は追加しない。検証対象は docs/evidence の構造・完全性・verdict の誠実さである。

## Feature

Issue #97 の 41 case 照合、render_policy compare/apply の現行実装 gap 判定、headless で閉じられる残検証と external gate の分離、close 不可判定と blocking rows の記録。

## Rules

- **R1 complete case coverage**: VCS-SNAP-01〜06（6）、VCS-DIFF-01〜08（8）、VCS-GIT-01〜06（6）、VCS-UI-01〜05（5）、VCS-APPLY-01〜06（6）、VCS-RESTORE-01〜06（6）、VCS-COMPAT-01〜04（4）の合計 41 case が漏れなく表に存在する。
- **R2 verdict vocabulary**: 各 case は Pass/Fail/NotRun/Unsupported/Deferred の語で分類する。`Pass*` は lane 限定の注記としてのみ使い、closeout verdict の正格な代替にしない。
- **R3 lane honesty**: fixture/headless Pass を実 GUI、実 OS durability、認証 remote、real plugin host、RT callback、consumer precision/performance の証拠へ昇格しない。
- **R4 render_policy freshness**: PR #805/#811 統合後の現行 main を基準に、VCS-DIFF-12/VCS-APPLY-11 の旧 Blocked/Unsupported verdict を現在 verdict として扱わない。render_policy compare/apply の headless implementation gap 有無を明示する。
- **R5 COMPAT normative mapping**: COMPAT-01〜04 は ledger operational label ではなく Issue #97 本文の固定 matrix に従って解釈する。ledger の label 不一致を記録する。
- **R6 close decision evidence**: close 可否だけでなく、blocking rows、owner、次に dispatch 可能な slice を根拠付きで記録する。Issue close は行わない。
- **R7 evidence immutability**: 既存 evidence/report/ledger を上書きしない。本 slice の評価は `evidence/sv97/closeout-evaluation.md` に新規追加する。
- **R8 docs index non-contact**: `docs/**/README.md` を編集・再生成しない。index 未同期は Coordinator 統合時に処理する。
- **R9 no fabricated verification**: docs/evidence-only slice で実行していない build/test/CI/GUI/OS/consumer 検証を Pass と書かない。実行した軽量検査だけを IR に記録する。
- **R10 scope compliance**: 編集対象は worker spec で許可された 4 docs chain file と `evidence/sv97/` のみ。`crates/`、`ui/`、CI、workflow、docs index、Issue 状態を変更しない。

## Acceptance Criteria Mapping

| Spec AC | 検証方法 | Expected |
| --- | --- | --- |
| AC1 case 別 evidence 照合表 | `evidence/sv97/closeout-evaluation.md` の case 表を確認 | 41 case が存在し、fixture verdict/closeout verdict/lane/根拠が記録される |
| AC2 render_policy gap 判定 | render_policy 判定表を確認 | PR #805/#811 後の現行 verdict と `Some(Value::Null)` storage boundary が区別される |
| AC3 close 可否/blocking rows/owner | close 判定材料表を確認 | close 不可の結論、B-01〜B-10、owner/owner未定、次 slice が記録される |
| AC4 verdict 分類 | verdict vocabulary を確認 | lane 越えの昇格がなく、NotRun/Unsupported/Deferred が隠れない |
| AC5 実行検証の区別 | IR verification を確認 | 実施した Markdown/front matter/リンク確認と未実施の full build/test/CI が区別される |

## Light Verification Contract

本 slice は docs/evidence-only なので、workspace 全体の build/test は必須ではない。実行する確認は次の範囲に限定する。

1. 変更ファイルが許可範囲内であること。
2. 新規 docs chain Markdown の front matter が存在し、docs/evidence 内のリンク先 path が実在または明示的な外部 URL であること。
3. `evidence/sv97/closeout-evaluation.md` に 41 件の `| VCS-...` case row があること。
4. docs index を変更していないこと。
5. `mise run fmt-check` は変更範囲に比例した補助確認として試行してよい。Windows の既知 `os error 206` が再発した場合は失敗理由を IR に記録し、未実行または失敗と正直に扱う。必要なら package-scoped rustfmt を補助証拠として記録するが、本 slice は Rust ソースを変更しないため fmt の成功を製品検証とはみなさない。
