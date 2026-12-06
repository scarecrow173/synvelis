---
id: "TESTSPEC-aiT127s2Tm03Plan"
type: "test-spec"
status: "approved"
title: "TIM-03 S2 scheduled plan control"
created: "2026-12-06"
updated: "2026-12-06"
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
    - "docs/specs/tim03-s2-scheduled-plan-control.md"
    - "docs/designs/tim03-s2-scheduled-plan-control.md"
  verified-by: []
  references: []
  defers: []
  deferred-by: []
---

# TIM-03 S2 scheduled plan control — Test Spec

## 目的と判定原則

scheduled plan install を production composition → `PluginNode` → out-of-process L1 runner → pinned ruviform `test_instrument`/`test_gain` の independent PCM/Event oracle で検証する。direct endpoint injection、fake-only evidence、runner/plugin reported expected valueを production ABI Pass に昇格しない。artifact missing、skip、ignored、全 Unsupported を Pass にしない。

## positive rows

window `W ∈ {100,128,256}`、boundary `B ∈ {0,1,100,last}`、`last = W-1` とする。valid interior は `0 < B < W` であり、`W=100/B=100` は positive ではなく window-end negative とする。

| row key | scenario | oracle |
| --- | --- | --- |
| `tempo-plan-install/W{W}/B{B}` | project tempo revisionを含む musical plan install | install boundary前後で plan generation/tempo revision/current musical sourceが変わり、click positionsが新しい lawへ exact frameで切り替わる |
| `param-arbitrary-frame-offset/W{W}/B{B}` | scheduled automation parameter batchと arbitrary event frame offset | `test_gain` sample lawまたは `test_instrument` event positionsが `call_start + frame_offset` と一致 |
| `midi-plan-install/W{W}/B{B}` | staged clip MIDI invariantを保つ scheduled MIDI plan install | install boundary以降の MIDI event positionが independent event lawと一致。report channelがない fixtureでは `Unavailable` を使う |
| `same-due/seek-then-plan` | seek command→plan installを same offsetで stage | caller orderを保存し command→install |
| `same-due/plan-then-seek` | plan install→seek commandを same offsetで stage | caller orderを保存し暗黙sortしない |
| `same-due/two-plan-installs` | 2つの installを same offsetで stage | staged order。後続 installが最終 live plan、先行未配送 eventsは `PlanReplaced` |
| `same-position/param-events` | same position/same ParamId複数 event | plan内部 orderingの範囲で stable source orderと last-wins |

`same-frame/natural-loop-wrap` と natural-loop-wrap positive rowは S2 scopeに含めない。S1 commands-only rowsは非回帰対象であり、再定義しない。

## verdict分類

`B=1`/`B=W-1` の positive sub-`max_frames` split tiny-edge PCM cellsは upstream documented limitation（rf#1206）として VST3/CLAP共通で Unsupportedに分類する。receipt exactnessや process-length exactnessを click oracle Passの代替にしない。未実施は `NotRun`、環境/artifact/toolchain failureは `InfrastructureFailure`、production/upstream/fixture contractが rowを表現できない場合は `Unsupported` とする。

## evidence schema

schema は `tim03-arbitrary-interior-scheduling/v1`、1 row 1 JSON object の JSONL とする。各行は少なくとも row key、format、OS/arch、synvelis SHA、ruviform rev、fixture path/hash、window/boundary/absolute apply/clock epoch、conversion evidence、plan install lifecycle、event lifecycle、correlation token、group identity、receipt requested/applied frame、independent oracle source、production output hash、process lengths、observed/expected events、receipts、drops、verdict、unsupported reasonを持つ。

次を行ごとに確認する。

- `fake_evidence_promoted=false`。
- `partial_staging_observed=false`。
- `late_quantization_observed=false`。
- duplicate delivery、missing delivery、stale deliveryがない。
- plugin report channelがない fixtureでは `Reported` ではなく `Unavailable` を使う。
- `ScheduledControlAccepted` を per-item apply evidenceに昇格しない。

## canonical lane

artifact-dependent testの前に runnerを buildする。

```sh
mise run build synvelis-plugin-test-l1-runner
mise run test synvelis-app --test tim03_l1_scheduled_plan_install -- --ignored --test-threads=1 --nocapture
```

既存 S1 laneは次で非回帰確認する。

```sh
mise run test synvelis-app --test tim03_l1_arbitrary_interior_scheduling -- --ignored --test-threads=1 --nocapture
```

通常の `check`、`lint`、`test`、RT、MSRV、headless dependency、TIM-03既存 lanes、PC-C4 laneは task Specの canonical verification tableに従う。skip/ignored/artifact absentを Passにしない。
