---
id: "DESIGN-036Sv97CloseoutEval01"
type: "design"
status: "approved"
title: "sv#97 closeout evaluation — evidence 照合・lane 分離・close 判定の設計"
created: "2026-12-04"
updated: "2026-12-04"
owners: ["scarecrow173"]
relations:
  source:
    - "docs/specs/sv97-closeout-evaluation.md"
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
  implements:
    - "docs/specs/sv97-closeout-evaluation.md"
  implemented-by:
    - "docs/impl/ir/sv97-closeout-evaluation.md"
  depends-on: []
  blocks: []
  supersedes: []
  superseded-by: []
  related:
    - "docs/designs/vcs-01-immutable-snapshot-resolver-design.md"
    - "docs/designs/vcs-02-semantic-diff-engine-design.md"
    - "docs/designs/vcs-03-git-read-provider-design.md"
    - "docs/designs/vcs-04-history-visual-diff-ui-design.md"
    - "docs/designs/vcs-05-apply-restore-headless-design.md"
    - "docs/designs/vcs-06-evidence-completion-design.md"
    - "docs/designs/render-policy-vcs-diff.md"
    - "docs/designs/render-policy-vcs-apply.md"
  refines: []
  refined-by: []
  derives-from:
    - "docs/specs/sv97-closeout-evaluation.md"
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

# sv#97 closeout evaluation — evidence 照合・lane 分離・close 判定の設計

## Context

VCS-06 の fixture/fault matrix ledger には大量の実測 verdict があるが、そのまま Issue #97 の close 判定へ使うには 3 つの問題がある。

1. ledger row と Issue 本文の固定 case 番号が完全には一致しない。
2. 一部 verdict は PR #805/#811 以前の時点のもので、render_policy compare/apply の最新能力を反映していない。
3. `Pass`/`Pass*` が headless lane の実測であるのに対し、Issue #97 には GUI/OS/RT/Consumer を含む統合受入がある。

本設計は、これらを混ぜずに close 判定材料へ変換する方法を定める。

## Design Decisions

### D1: Issue 本文を normative matrix、ledger を evidence source として扱う

closeout verdict の正本は Issue #97 本文の固定 matrix とする。ledger の row ID が一致する場合でも、label が Issue 本文と異なる場合は ledger label を採用しない。特に COMPAT-01〜04 は ledger の operational label（schema compat / RT performance / CI / other OS）ではなく、Issue 本文の Gate A、RT/noalloc/performance baseline、ALIB byte/schema interop、Ruviform/Synvelis/AudioLens consumer precision/performance を正本とする。

### D2: fixture verdict と closeout verdict を分ける

各 case で 2 軸を記録する。

- `fixture evidence / verdict`: 実測された headless/local/real-local-git lane。
- `closeout verdict`: Issue #97 の受入 lane まで含めた verdict。

これにより、例えば semantic diff の fixture Pass を消さずに、real GUI や consumer lane の NotRun を同時に保持できる。`Pass*` は lane 限定の注記であり、最終 closeout verdict ではない。

### D3: 実測のない lane を推測で埋めない

実 GUI、physical input、IME、accessibility、実 plugin host、OS crash/power-loss durability、認証付き remote、RT callback allocation、consumer performance baseline は、実測記録がなければ `NotRun` とする。環境または能力が提供されないことが実測・設計上明確な場合のみ `Unsupported` とする。利用条件成立まで保留できる lane だけを `Deferred` とする。

### D4: render_policy は implementation evidence を現在時点で再評価する

PR #805/#811 を merge 済みの現行 main とし、旧 evidence の VCS-DIFF-12 `Blocked` / VCS-APPLY-11 `Unsupported` を現在 verdict として扱わない。現行 ledger・test fixture・PR merge SHA に基づき、render_policy compare/apply の headless implementation gap はないと判定する。`Some(Value::Null)` persistence collapse は storage representation boundary であり、capability gap に昇格しない。

### D5: writer/3-way merge は close blocker に数えない

VCS Writer/3-way Merge は #755〜#760 に分解済みで、#97 の read-only gate 実装ではない。したがって writer/merge の未完成本体は #97 close blocking row にしない。ただし、writer/merge の存在を理由に read-only gate の evidence を緩めない。

### D6: owner issue がない gate は owner 未定と記録する

real GUI、plugin dock、consumer、ALIB 等は既存 owner issue へ対応づける。認証付き real Git/provider remote E2E、OS crash durability の一部は明確な owner issue がないため、owner 未定として次 slice または新規 Issue を提案する。owner を推測で割り当てない。

## Evidence Flow

1. Issue #97 本文から 41 case を抽出する。
2. 現行 ledger、compat evidence、sv7 case ledger、test fixture、PR #805/#811、GitHub Actions 記録を照合する。
3. case ごとに fixture verdict と closeout verdict を `evidence/sv97/closeout-evaluation.md` に記録する。
4. headless で閉じられる残検証と external gate を分ける。
5. blocking rows B-01〜B-10 と owner/次 slice を作成する。
6. close 可否を判断する。現時点では外部 gate と現行 SHA の統合 CI 証拠が欠けるため close 不可とする。

## Interface / Output Contract

出力は次の 5 ファイルのみ。

- `docs/specs/sv97-closeout-evaluation.md`
- `docs/designs/sv97-closeout-evaluation.md`
- `docs/test-specs/sv97-closeout-evaluation.md`
- `docs/impl/ir/sv97-closeout-evaluation.md`
- `evidence/sv97/closeout-evaluation.md`

docs index は編集しない。production code、test fixture、CI、Issue 状態も変更しない。

## Risks and Mitigations

| Risk | Mitigation |
| --- | --- |
| ledger verdict をそのまま転記して lane を誤昇格する | fixture verdict と closeout verdict を分離し、lane を各行へ記録する |
| COMPAT row の意味違いを見落とす | Issue 本文を normative とし、ledger label の不一致を evidence に明示する |
| 旧 render_policy verdict を現在 verdict と混同する | PR #805/#811 merge 後の現行 ledger/test fixtureを優先する |
| writer/3-way merge を #97 blocker に混入する | read-only gate と writer/merge workstream を分離する |
| owner のない external gate を既存 Issueへ無理に割り当てる | owner 未定を明示し、次 evidence slice/新規 Issue を提案する |
