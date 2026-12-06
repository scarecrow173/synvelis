---
id: "SPEC-Sv128Tim04ProjectSwitchReattach01"
type: "spec"
status: "approved"
title: "sv128 TIM-04 project-switch engine re-attach"
created: "2026-12-06"
updated: "2026-12-06"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/128"
---

# sv128 TIM-04 project-switch engine re-attach

## What Should Be Built

TIM04-UH-B00 の前半として、`project.new` / `project.open` / `project.reload` で project session が再構成されたあと、production routing engine と、それに対応する control report drain、plugin-state capture composition、same-instance plugin editor host pairing を新しい project bundle の media root で再構成する。session 再構成後に engine が永久に `None` のまま残る状態を解消する。

本 slice は engine re-attach infrastructure のみを対象とする。plugin state bytes の attach-time re-apply、`restore_plugin_state_quiesced` 接続、undo/history provenance metadata、Strict/Standard policy surface、external dependency evidence、GUI/UX は対象外である。

## Registry policy requirement

plugin factory/registry は process boundary から注入される rebuildable policy とする。library/composition は環境変数を直接読まず、system-wide scan、暗黙 cache、fixture 探索を行わない。`ProductPlugin` は non-cloneable な factory を所有するため、各 project switch ごとに新しい factory/host/endpoint/drain/editor pairing を構築できることが必要である。

`synvelis-native` は `SYNVELIS_PLUGIN_ARTIFACTS` の解析だけを process boundary で行い、artifact spec を rebuildable input として保持する。artifact load/scan の fail-closed 意味論を弱めない。`synvelis` webview bin は現行どおり空 registry compatibility を使うが、その空 registry も rebuildable policyとして再構成可能でなければならない。

## Re-attach requirement

re-attach は workspace/store/bundle path の差替が有効になったあとに行う。media root は production composition の既定どおり bundle 直下の `media` とする。media path が存在しない場合は media import が lazy に作る運用に合わせて available とみなす。存在するが directory でない、または検査できない場合は unavailable とする。

再構成は fresh `PluginHost` / fresh factory / fresh engine / fresh endpoint を使い、旧 generation、旧 host cell、旧 drain、旧 editor pairing を残さない。composition-owned editor host pairingは project/session boundaryと engine attachで退役させ、新しい generationの pairingだけを installする。re-attach後は現在の committed project revision を新しい engineへ catch-up publishする。publish は non-RT evidenceであり、RT observation があるまで endpointを activeと主張しない。

## Receipt requirement

`project.new` / `project.open` / `project.reload` の成功応答には additive な `engine_reattach` object を含めてよい。receiptは少なくとも次を区別する。

- `operation`: `new` / `open` / `reload`。
- `outcome`: `attached` / `degraded` / `not_attached`。
- `registry_rebuild`: `not_attempted` / `empty` / `rebuilt` / `failed`。
- `media_root`: `not_evaluated` / `available` / `unavailable`。path文字列は含めない。
- `engine_attached`、catch-up publish の状態、generation、endpoint state/count。
- report drain、capture composition、plugin editor host pairing の有無。
- `failure_reason`: typed enum。

project operation の成功と runtime re-attach の成功を一つの boolean に潰さない。`capture_composition=true` は capture compositionの配線準備だけを意味し、state capture quality、save success、restore success、`Exact`、`BitExact` を意味しない。

## Plugin dock restore ordering requirement

`project.open` / `project.reload` の plugin dock logical restoreは、re-attach後の fresh same-instance editor host pairingに対して検証する。前 generationの hostが accept/rejectを決めることを禁止する。re-attach failureで fresh pairingがない場合は stale hostへ照合せず、通常どおり unknown/unavailableとして rejectする。runtime session/slot/lease identityを復元しない既存 PD-07契約は変更しない。

## Failure atomicity requirement

本 slice は project operation atomicity として「project operation は content/store の結果で判定し、runtime re-attach failure は project operation を失敗に変えず typed receiptで返す」を採用する。registry rebuild failure、media root unavailable、composition failureでは新しい engine/pairingを installせず、project boundaryで cleared 済みの状態を維持する。partial pairingや stale pairingを残さない。

catch-up publish failureだけが起きた場合は engine/pairing自体は存在するため `degraded` とし、成功扱いにしない。engine activation receiptの `failed` / `blocked` は未publishと区別し、receiptの revision publish状態も `failed` とする。open sidecar restoreなど project operation自体が失敗した場合は従来どおり error応答であり、receiptで成功を装わない。

## Non-goals

- plugin state bytes の restore-at-attach、boot attach-time restore、undo/history provenance metadata。
- external dependency evidence、schema migration、VCS/copy runtime continuity。
- plugin discovery/system scan/cache/browser、real ABI lane、GUI/UX。
- `synvelis-project`、`synvelis-player`、active sv#127 lease の変更。

## Acceptance mapping

本 slice の acceptance は re-attach infrastructure、typed receipt、pairing再構成、focused oracle、canonical lane、evidence記録である。Issue #128 全体の Windows Virtual-first製品受入、実 ABI受入、plugin state continuity の最終 Passを主張しない。
