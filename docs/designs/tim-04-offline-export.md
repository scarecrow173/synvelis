---
id: "DESIGN-Tim04OfflineExport01"
type: "design"
status: "approved"
title: "TIM-04 offline export decode budget design"
created: "2026-12-02"
updated: "2026-12-02"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/764"
---

# TIM-04 offline export decode budget design

旧実装は insert の宣言値だけで decode 終端を決めていた。chain processor の遅延が判明するのは compile 後だったため、有効な instance も予算不足として拒否された。比較だけを外すと、decode しなかった PCM が無音になる。

source の検証と semantic lowering の後、chain processor を `BuildMode::Offline` で一度だけ接続する。`Verified` を確認した instance は `pending` に格納し、lease・control・state handle は `held` に残す。decode 後に同じ instance を factory から compiler に移し、`PreparedRender` は `held` より先に drop する。

検証済み graph の runtime 順で audio edge をたどり、node ごとに `max(上流の累積遅延) + 自身の遅延` を求める。まだ構築していない clip renderer と boundary は遅延 0。全 node の累積遅延の最大値が予算となる。独立した枝の遅延は加算しない。PDC delay line の構築は compiler に任せる。

audio edge の遅延宣言、解決不能な上流、compiler の遅延上限超過は Compile 段階の Graph failure とする。decode 終端は checked 加算し、signed timeline に収まらない場合は `InvalidRange` とする。compile 後は大小どちらの不一致でも render 前に止める。decode と render は照合済みの同じ終端を使う。

全 node の単純合算は分岐で過剰な decode を要求するため採用しない。先に compile する方式は未 decode の clip renderer を載せてから PCM を供給する仕組みが要る。この slice ではそれを導入せず、予測を export 内に限定する。
