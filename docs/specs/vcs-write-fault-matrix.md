---
id: "SPEC-VCSWriteFaultMatrix760"
type: "spec"
status: "active"
title: "VCS write fault matrix の追加受入境界"
created: "2026-12-04"
updated: "2026-12-04"
owners: ["scarecrow173"]
relations:
  source: ["https://github.com/scarecrow173/synvelis/issues/760"]
  related: ["docs/specs/vcs-w06-integration.md"]
---

# VCS write fault matrix の追加受入境界

#760 の既存 [W06 仕様](vcs-w06-integration.md) の Case ID を維持する。新しい番号空間は作らない。既存実装を変更せず、push/commit の中断境界と Stage/merge/RCP/RT 補助の統合証拠を段階的に補う。

`VCSW-FAULT-02-A` は既存の公開後キャンセル、`02-B` は公開前キャンセル、`02-C` は公開後 deadline とする。公開時点を確認できない Receipt は `UnknownOutcome` とし、再照合で `RemoteAtExpected` と `RemoteAtTarget` を区別する。再照合は読み取りのみであり、公開済みの承認対象を再試行しても受信回数を増やしてはならない。

`02-C` は本番の 60 秒 deadline を変更せず実行する。外部ネットワーク、HTTP/SSH、実 credential の検証は含めない。file transport の hook 待機を外部 transport の Pass へ昇格させない。

各 Case の現在の証拠は [今回の台帳](../../evidence/vcs-write/ledger.md) に記録する。旧 `evidence/sv760/` の記録と対象 SHA を区別し、#97 の read-only 証拠を転用しない。Required の NotRun または Fail が残る限り #760 は未受入であり、本 slice だけでは close しない。

`VCSW-FAULT-03` の commit 部分には、公開前の三つの hook 実行中と公開後の `post-commit` 実行中のキャンセルを含める。公開前は `Cancelled` と永続状態の不変、公開後は `UnknownOutcome` と単一 commit を要求する。同じ provider が hook の正常終了を確認済みなら、再試行は保持した `Committed` を返せる。再起動相当の fresh provider は hook の成否を推定せず `UnknownOutcome` を維持する。両経路とも再公開と hook の再実行を禁止する。

この追加境界の証拠は [commit 中断台帳](../../evidence/vcs-write/commit-cancel/ledger.md) に分離する。Stage 実行途中の中断、merge apply、実 GUI、RT、本番 transport の受入は独立して残る。

既存 Stage / merge / composition テストを同じ SHA で実行する統合証拠は [統合台帳](../../evidence/vcs-write/integration/ledger.md) に記録する。Stage の index lock 取得後の取消し、Apply の Pending 後の取消し・再開、merge 入力の拒否、RCP の契約消費をそれぞれ独立して判定する。既存テストの再利用は Case ID の新設や製品契約の変更を意味しない。2Window の FakeWindowHost と RT ingress の headless 試験は、実 GUI と本番 audio callback の受入を充足しない。

## RT process と Apply process kill の追加 Case

Pending 永続化後の実 child kill（保存済み pre/postimage）と、本番 RtRuntime::process を headless で駆動する PCM/no-alloc Case を追加した。独立 Oracle・再実行方法・未保証範囲は [追加台帳](../../evidence/vcs-write/rt-process/ledger.md) を参照する。既存統合台帳は当時の証拠として保持する。
