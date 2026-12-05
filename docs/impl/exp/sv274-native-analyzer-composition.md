---
id: "IMPL-Sv274NativeAnalyzerCompositionExp01"
type: "impl"
status: "approved"
title: "sv274-native-analyzer-composition — experiment record"
created: "2026-12-05"
updated: "2026-12-05"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/274"
  implements:
    - "docs/specs/sv274-native-analyzer-composition.md"
---

# sv274-native-analyzer-composition — experiment record

## 観測した判断

- `compose_app` は通常 native path と `rvf.uitest.v1` path の両方で共有されていた。
  このため authority injection を `compose_app` に置けば、uitest seam に別実装を
  作らず済む。
- `ui_ops.rs` は optional authority を既に open/analyze path へ通していた。不足は
  UI plumbing ではなく production injection と truth source だった。
- `boot_discovery` は discovery registry を組み立てる一方、CLI session store を
  開く。native composition がこれをそのまま呼ぶと durable user state の read failure
  に analyzer composition が依存するため、capture-only seam の分離が必要だった。
  初回は seam を CLI に残したが、needs-fix review で app -> CLI production dependency
  が layer violation と確定したため、engine assembly/capture pipeline を automation
  production API へ MOVE した。
- 初回 regression test は native completion を `generated-function` kind と仮定して
  失敗した。実 native analyzer は generated definitions を Luau binding completion
  として返すため、kind ではなく `synvelis*` label 集合を public invocable rows と
  比較する oracle に修正した。これは test を通すための緩和ではなく、native analyzer
  の実 provenance/kind 契約に合わせた修正である。

## 失敗と修正

- 初回 compile では analyzer ready closure と connect-error closure が別 closure type
  になり、`match` arms incompatible types となった。`Box<dyn Fn(...)>` に統一した。
- completion oracle の初回 failure では、native analyzer が `synvelisClipMove` など
  live registry 由来の候補を返していることを確認できた。失敗は analyzer 未接続では
  なく kind 仮定の誤りだった。
- relocation 実装で `synvelis-automation` が空 discovery oracle の concrete
  `Project` type を直接構成する必要があることを確認し、gateway/session/project write
  ownership を移さない最小の内部 edge として `synvelis-project` のみ追加した。
  外部依存は追加していない。

## pstack Verification 分類

- Runtime Verification: canonical `mise run` lane の実走結果を evidence ledger と
  PR 本文に記録する。focused regression test は `mise run test synvelis-app --test
  sv274_native_analyzer_composition` で反復した。
- Formal Verification: NotRun/NotApplicable。本 slice は type/contract invariant を
  executable regression test で検証するものであり、形式的証明を実施していない。
- pstack GUI runtime drive: NotRun。本 slice の受入は production composition の
  headless regression evidence であり、real GUI/pixel/IME を偽装しない。
- independent review: NotRun。Worker self-validation では独立レビューを代替せず、
  最終 head の Completion Gate / review は Coordinator 側の受入で実施する。
