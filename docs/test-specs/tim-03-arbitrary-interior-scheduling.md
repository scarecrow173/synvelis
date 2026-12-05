---
id: "TESTSPEC-aiT127rW9Ln5KrTzVmXw"
type: "test-spec"
status: "approved"
title: "TIM-03 arbitrary interior scheduling"
created: "2026-12-05"
updated: "2026-12-05"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/127"
  changes:
    added: []
    modified: []
    deleted: []
    renamed: []
    moved: []
    generated: []
  implements: []
  implemented-by: []
  depends-on: []
  blocks: []
  supersedes: []
  superseded-by: []
  related: []
  refines: []
  refined-by: []
  derives-from: []
  derived-by: []
  verifies:
    - "docs/specs/tim-03-arbitrary-interior-scheduling.md"
    - "docs/designs/tim-03-arbitrary-interior-scheduling.md"
  verified-by: []
  references: []
  defers: []
  deferred-by: []
---

# TIM-03 arbitrary interior scheduling — Test Spec

## 目的と判定原則

後続 implementation slice が arbitrary interior scheduling を production real ABI evidence へ昇格するときの matrix、oracle、negative rows、evidence schema、verification verdict を定義する。本書自体は design-only slice の検証計画であり、現行コードがこの検証を通過したと主張しない。

原則は次のとおり。

- production composition → `PluginNode` → out-of-process L1 runner → pinned ruviform `test_instrument`/`test_gain` を使う。
- direct endpoint process API、caller-supplied `TransportInfo`、test-only seeding、fake plan direct install、direct endpoint injection、runner bypass、fake-only pass を production ABI evidence に昇格しない。
- independent law と production output cross-check を分ける。production report、runner自身の期待値、plugin reported値、観測PCMからの逆算を expectation にしない。
- upstream contract diff 未解決の間は interior positive rows を Pass にしない。Unsupported とし、fake evidenceで埋めない。
- unsupported/negative rows を positive implementation の副作用で緩めない。out-of-window clamp、partial staging success、stale delivery、fake successは Fail とする。

## 検証レベルと verdict

本 design-only slice では Runtime Verification と Formal Verification を実施しない。理由は製品実行コード、検証 harness、形式証明 artifact を変更しないためであり、verdict は `NotApplicable` とする。実施した docs/evidence の整形・構成検査は Runtime/Formal ではなく structural check として記録する。

implementation slice では少なくとも次を記録する。

| verdict | 意味 |
| --- | --- |
| Pass | 対象 row を production real ABI と independent oracle で検証した |
| Fail | product/fixture/oracle/evidence が契約に反した |
| NotRun | 実行しなかった。理由を残す |
| Unsupported | production/upstream/fixture contractが row を表現できない。境界と理由を残す |
| InfrastructureFailure | artifact/toolchain/OS/runnerの失敗で product verdictを構成できない |
| NotApplicable | 対象外の verification plane。skipや未実行と混同しない |

## matrix rows

window `W ∈ {100,128,256}`、boundary `B ∈ {0,1,100,last}`、`last = W - 1` とする。`W=100/B=100` は valid cell へ clamp せず invalid negative とする。valid interior は `0 < B < W`、head は `B=0` とする。

### positive promotion matrix

| row key | scenario | W/B | implementation後の期待 verdict | oracle |
| --- | --- | --- | --- | --- |
| `seek-single/W{W}/B{B}` | single seek | valid Bすべて | Pass | `test_instrument` click positionsと transport generation/position evidenceが independent timeline lawと一致 |
| `tempo-plan-install/W{W}/B{B}` | project tempo revisionを含む musical plan install | valid Bすべて | Pass | install boundary前後で plan generation/tempo revision/current musical sourceが変わり、click positionsが新しいlawへ exact frame で切り替わる |
| `param-arbitrary-frame-offset/W{W}/B{B}` | scheduled param/automation batchと arbitrary event frame offset | valid Bすべて | Pass | `test_gain` sample lawまたは `test_instrument` event positionsが `call_start + frame_offset` と一致 |
| `natural-loop-wrap/W{W}` | natural loop wrap | 全W | Pass | loop discontinuityは staged interior commandではなく transport geometryとして再現。post-wrap position/occurrence/PCMを独立lawで確認 |

head `B=0` rows は backward compatibility evidenceとして positive を維持するが、interior implementationの証拠と区別する。interior positive row は少なくとも `B ∈ {1,100,last}` の valid cellを含める。

### invalid/unsupported/negative rows

| row key | 期待 verdict | 確認点 |
| --- | --- | --- |
| `invalid-out-of-window/W100/B100/*` | NotRun + typed invalid evidence | `ScheduleOutOfWindow`。clampしない |
| `schedule-window-end/W{W}/B{W}` | NotRun + typed invalid evidence | half-open window endを reject。headへ寄せない |
| `schedule-late/*` | Pass negative | control drain時に過去になった absolute applyが callback headへ quantizeされず receipt/traceで late rejectになる |
| `inactive-generation/*` | Pass negative | foreign/RT-inactive generationでは何も stageされない |
| `clock-epoch-restart/*` | Pass negative | restart後の stale epoch/未freshness stagingを rejectし、explicit post-restart stagingでのみ成功する |
| `transport-generation-stale-param/*` | Pass negative | generation-bound param eventが seek後の旧 generationへ誤配送されない |
| `plan-generation-stale/*` | Pass negative | replaced/stale plan generationの eventを deliveryしない |
| `capability-stale/*` | Pass negative | stale capability stampの param install/eventを reject/dropする |
| `graph-or-binding-stale/*` | Pass negative | instance/node/plugin/capability/graph/frame-base mismatchで batch全体が atomic rejectになる |
| `queue-full-or-group-too-large/*` | Pass negative | partial enqueue/drainを success にしない。mirror/ledger/traceを進めない |
| `vault-exceeded/*` | Pass negative | upstream vault overflowを typed drop/rejectとして記録する |
| `control-drain-cap/*` | Pass negative | groupが drain capをまたぐ場合は atomic拒否または defined non-successになる |
| `degraded-consent-required/*` | Pass negative | illegal exact boundaryで consentなし successにしない |
| `offline-exact-uncertified/*` | Pass negative | Offline Exactで fail-closed。consentで救済しない |
| `upstream-contract-missing/*` | Unsupported | absolute-due/late-reject/atomic-group/correlation tokenのどれが欠けるかを記録する |

## oracle design

### seek-single

1. production project/compositionを構築し、public seamから beat-domain seekを `WindowSchedule(B)` で stageする。
2. `test_instrument` の click lawを project tempo/PPQNと seek/loop geometryから独立計算する。
3. boundary前は pre-command click/position law、boundary以降は post-seek lawが観測されることを確認する。
4. exact physical process lengths、no duplicate click、no missing click、no stale generation deliveryを確認する。
5. target seek `307` が post-seek loop position `7` に collapse する既存 geometry rowを残し、interior schedulingによる同一点への command適用と混同しない。

### tempo-plan-install

1. non-default project PPQNと non-default tempo mapを使う。fixed 960 fallbackや default tempo補完を禁止する。
2. tempo revisionを進めた project snapshotから production musical refresh planを mintし、`WindowSchedule(B)` で installする。
3. boundary前後の click positionsが plan-owned musical sourceの revision切替と一致することを independent click lawで確認する。
4. event positions、source sequence、payload、optional transport generation binding、staged MIDIが refreshで失われないことを ledger/trace snapshotで確認する。
5. `TransportInfo` は plugin process内で active plan sourceから構成されることを adapter projectionと独立に確認し、caller-supplied値を使わない。

### param-arbitrary-frame-offset

1. automation/fast-control inputは production project/control pathだけを使う。
2. param planの install scheduleと event content positionを区別して記録する。
3. ledger `Dispatched { call_start, frame_offset }` は host-side deterministic projectionとして記録し、plugin acknowledgementと混同しない。
4. plugin内部適用は independent behavioral evidenceで判定する。`test_gain` では gain lawに従う PCM step位置、`test_instrument` では event-sensitive output/click evidenceを使う。
5. report channelがない fixtureでは plugin reportを `Unavailable` とし、host projectionだけを plugin application evidenceに昇格しない。

### simultaneous ordering rows

implementation sliceでは少なくとも次の same-window rowsを追加する。

| row key | 内容 | 期待 ordering |
| --- | --- | --- |
| `same-due/seek-then-plan` | seek command→musical/param plan installを same offsetで stage | command→install。generation-bound eventは post-seek generationで評価 |
| `same-due/plan-then-seek` | caller orderを逆にする | caller orderを保存。暗黙sortしない |
| `same-due/two-plan-installs` | 2つの content/refresh installを same offsetで stage | staged order。後続installが最終live plan。先行未配送eventsは PlanReplaced |
| `same-frame/natural-loop-wrap` | apply boundaryと natural loop wrapを同 frameに一致させる | apply優先。wrapは post-apply stateで再評価 |
| `same-position/param-events` | same position/same ParamId複数event | stable source order、last-wins |

## evidence schema

implementation sliceの canonical laneは 1 row 1 JSONL object とし、少なくとも次の keysを必須とする。schema versionを `1` とする。

```json
{
  "schema": "tim03-arbitrary-interior-scheduling/v1",
  "row_key": "seek-single/W128/B100",
  "format": "vst3",
  "os": "windows",
  "arch": "x86_64",
  "synvelis_sha": "<commit>",
  "ruviform_rev": "<Cargo.lock resolved rev>",
  "fixture_path": "<runner-or-fixture-path>",
  "fixture_sha256": "<hash>",
  "window_frames": 128,
  "requested_boundary": 100,
  "window_start_frame": 0,
  "absolute_apply_frame": 100,
  "clock_epoch": 0,
  "scenario": "seek-single",
  "schedule": {"offset_frames": 100},
  "conversion": [],
  "process_lengths": [],
  "observed_events": [],
  "expected_events": [],
  "plan_generation_before": 0,
  "plan_generation_after": 0,
  "tempo_revision_before": 0,
  "tempo_revision_after": 0,
  "transport_generation_before": 0,
  "transport_generation_after": 0,
  "receipts": [],
  "drops": [],
  "verdict": "Pass",
  "unsupported_reason": null,
  "fake_evidence_promoted": false
}
```

必須の negative fields:

- `oracle_source`: independent law identifier。
- `production_output_hash`: PCM/event output artifact hash。
- `no_duplicate_delivery` / `no_missing_delivery` / `no_stale_delivery`。
- `partial_staging_observed`: falseであること。trueなら Passにしない。
- `late_quantization_observed`: falseであること。trueなら Fail。

artifact missing、hash mismatch、zero test、全ignored、empty checks、runner crash、unsupported reasonなしの Unsupported は Passにしない。

## row promotion criteria

`tim03_l1_frame_boundary_matrix` の valid interior rowsを `unsupported-by-current-production-seam` から real production ABI evidenceへ昇格するには、次をすべて満たす。

1. upstream contract diffが pinned ruviform revに入り、Synvelis `Cargo.lock` resolved revがそれを含む。
2. production public seamが `WindowSchedule` APIを実装し、legacy head wrapperを残す。
3. generation/provenance gatesと future-install ledger semanticsが実装される。
4. VST3/CLAP 両 formatで対象 rowsが Pass。
5. canonical dedicated laneが exit 0。artifact/hash/metadata/schema validationが揃う。
6. negative rowsが維持され、out-of-window、late、stale generation、partial staging、unsupported exact transportを成功にしない。
7. independent PCM/Event oracleと production cross-checkが分離して記録される。
8. evidence JSONLに `unsupported_reason` が残らず、`fake_evidence_promoted=false`。
9. `NotRun/Unsupported/InfrastructureFailure`をPassと読み替えない。

## lane design

implementation sliceの lane例は次とする。現行リポジトリへの追加は本 design-only sliceでは行わない。

- `mise run test-tim03-arbitrary-interior-scheduling`: production composition/L1 runner/fixture artifact依存の dedicated integration lane。serial実行。
- `mise run test-tim03-frame-boundary-matrix`: 既存 matrix laneを拡張し、interior row keysを同じ evidence schemaで出す。
- RT no-alloc/no-blockは upstream/control-path変更を含むため、implementation sliceでは既存 RT laneに加えて少なくとも control drain/group enqueueの RT allocation guardを測る。

## design-only sliceの local verification

本 sliceで実行する canonical verificationは repository gateのみとする。

| verification | verdictの記録先 |
| --- | --- |
| `mise run fmt-check` | structural check。Runtime/Formalではない |
| `mise exec -- prek run --all-files` | structural check。Runtime/Formalではない |

失敗は `Fail`、環境/工具起因で product verdictを構成できない場合は `InfrastructureFailure`、未実行は `NotRun` とする。docs-onlyであることを理由に実行済み成功と偽らない。
