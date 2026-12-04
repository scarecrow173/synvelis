---
id: "DISC-SV28ObsNoninterference01"
type: "discovery"
status: "resolved"
title: "SV28 OBS non-interference oracle discovery"
created: "2026-12-04"
updated: "2026-12-04"
owners: ["scarecrow173"]
relations:
  source: ["https://github.com/scarecrow173/synvelis/issues/28"]
---

# SV28 OBS non-interference oracle discovery

## Summary

ruviform 側 consumer-verify wiring は完了済みだが、Synvelis 側には PCM/RT/Project non-interference の canonical oracle がなく、static owner not_run で固定されていた。現行 main では `synvelis_app::logging` が scoped dispatch と degraded sink health を public に提供し、rf628 系 test が deterministic scripted backend、`InputSession`、`StreamWriter`、commit、save/reload を既に合成している。したがって production src を変更せず、`crates/synvelis-app/tests/obs_noninterference.rs` の integration test だけで本 slice を実装できる。

## Key Findings

- `build_logging` は explicit degraded sink record と cloneable health handle を返す。global install は process 単位で一度だけなので、3 状態比較は scoped `tracing::dispatcher::with_default` が適切である。
- rolling file sink は writer worker を持ち、health counter は guard drop 後に観測する。sink 構築失敗は best-effort sink では panic せず degraded として返る。
- rf628 oracle の record→stage→finalize→commit→save/reload 経路は public API で再現できる。fixture 生成器を正解にせず、logging OFF を baseline に媒体 bytes、journal bytes、project snapshot bytes、commit report、reload 結果を比較する。
- RT callback 測定は既存 rf628_oracle_rt_alloc と同じく `stats_alloc` の process-local measurement window で行う。scripted backend の `pump_input_next` だけを測り、non-RT drain は window の外に置く。

## Alternatives

| Option | 判断 |
| --- | --- |
| scoped dispatch で 3 状態を同一 test binary 内で比較 | 採用。global install の一度きり制約に抵触しない |
| 状態ごとに別 process を起動して global install を使う | 不採用。製品起動経路の証拠にはなるが、この slice の比較制御が複雑になる |
| ruviform pin 更新や未 pin API の利用 | 不採用。pin `29ee7958` の既存 API で実装できた |

## Evidence Boundary

deterministic backend 上の headless OS-L1 証拠であり、GUI-L2、EXT-L3、physical device、real plugin、実 OS audio backend の受入証拠ではない。Issue #28 は継続 tracking Issue であり、この slice で close しない。
