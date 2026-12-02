---
id: "IMPL-Cb06StripRenderCacheExp01"
type: "impl"
status: "approved"
title: "CB-06 Strip render cache identity — experiment record"
created: "2026-12-03"
updated: "2026-12-03"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/283"
---

# CB-06 Strip render cache identity — experiment record

## 観測した判断

- StripFields candidate は captured payload のまま保持され、`resolve_render_project` が live shared context へ scope entity を transplant した effective project を返す。candidate 内 fader 編集は composed project にだけ現れ、live project を汚染しなかった。
- 初期状態では candidate/adopted の acoustics が同じであるため recipe key も一致した。scope 内の意味差編集後だけ candidate key が分岐し、adopted/live key は初期値を保持した。
- no-op な fader 書き込みでは branch revision が進んでも recipe key が変わらず、verified artifact lookup の Exact eligibility が維持された。これは revision/payload digest provenance と acoustic recipe identity が分離されていることを示す。
- send tap 編集では新しい recipe key になり、旧 key の artifact は現在 resolution に対して `Stale`、新 key は publish 前なので `Missing` となった。`EligibleExact`/`EligiblePreview` への偽装は観測されなかった。
- scope 外 key strip は sidechain dependency として closure に入り、live 側 key fader 編集が candidate/adopted 双方の recipe key を同じ値へ動かした。scope digest は scoped strip contents のみを追い、shared context 変更で変わらなかった。

## 失敗・修正

fixture 初期版は return bus を ID 順ではなく `BusKind::Return` で選択する必要があり、また `AddSend` が SendLevel target を自動生成する契約だった。どちらも test fixture の誤りであり、production 契約の失敗ではない。修正後は production source 変更なしで全 test が green になった。

## 残件

RT render orchestration、実 PCM/実 plugin、GUI、3OS、CB-STRIP-05 RT/PCM oracle、RCP-05/#294 broad BranchRenderView は未検証または対象外。詳細な verdict は `evidence/sv283/strip-render-cache.md` を参照する。
