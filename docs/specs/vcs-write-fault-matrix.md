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

#760 の既存 [W06 仕様](vcs-w06-integration.md) の Case ID を維持する。新しい番号空間は作らない。本 slice は既存実装を変更せず、push の公開前キャンセルと公開後 deadline の観測を補う。

`VCSW-FAULT-02-A` は既存の公開後キャンセル、`02-B` は公開前キャンセル、`02-C` は公開後 deadline とする。公開時点を確認できない Receipt は `UnknownOutcome` とし、再照合で `RemoteAtExpected` と `RemoteAtTarget` を区別する。再照合は読み取りのみであり、公開済みの承認対象を再試行しても受信回数を増やしてはならない。

`02-C` は本番の 60 秒 deadline を変更せず実行する。外部ネットワーク、HTTP/SSH、実 credential の検証は含めない。file transport の hook 待機を外部 transport の Pass へ昇格させない。

各 Case の現在の証拠は [今回の台帳](../../evidence/vcs-write/ledger.md) に記録する。旧 `evidence/sv760/` の記録と対象 SHA を区別し、#97 の read-only 証拠を転用しない。Required の NotRun または Fail が残る限り #760 は未受入であり、本 slice だけでは close しない。
