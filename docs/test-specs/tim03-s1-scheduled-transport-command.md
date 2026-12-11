---
id: "TESTSPEC-aiT127s1Tm03Sched"
type: "test-spec"
status: "approved"
title: "TIM-03 S1 scheduled transport command"
created: "2026-12-05"
updated: "2026-12-07"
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
    - "docs/specs/tim03-s1-scheduled-transport-command.md"
    - "docs/designs/tim03-s1-scheduled-transport-command.md"
  verified-by: []
  references: []
  defers: []
  deferred-by: []
---

# TIM-03 S1 scheduled transport command — Test Spec

## 目的

commands-only scheduled transport seam を production composition → `PluginHostProcessors` → bridge attach → out-of-process L1 runner → pinned ruviform `test_instrument` real ABI で検証する。production composition が登録する L1 route は `l1.frame_indexed_pcm.v1` を explicit opt-in とし、consumer は unsupported 時に legacy PCM delivery へ黙って downgrade しない。fake plugin成功、direct endpoint process API、caller-supplied `TransportInfo`、runner自身の期待値、plugin reported値、upstream oracle の Pass を production ABI Pass に昇格しない。

## Positive matrix

- format: VST3/CLAP。
- window: `W ∈ {100,128,256}`。
- boundary: `B ∈ {0,1,100,last}`、`last = W-1`。`B=0` は backward compatibility positive。valid interior positive は `B ∈ {1,100,last}` かつ `B < W`。
- `W=100,B=100` は positive ではなく `ScheduleOutOfWindow` negative。
- `seek-single` row は `[Stop, Seek(position), Play]` を same-due atomic commands-only groupで stage し、independent click law oracleが算出する PCM click frameを観測する。`B=1` / `B=W-1` を含む全 positive row で、expected click frame と observed sink PCM click を quantization 例外なしに直接照合する。
- same-due receipt order は caller batch orderの correlation echoで確認する。これは commands-only ordering であり、plan/param/cross-kind orderingを主張しない。

## Negative rows

1. `invalid-out-of-window`: `B > W` または同等の範囲外を `ScheduleOutOfWindow` で拒否する。
2. `schedule-window-end`: `B = W` を `ScheduleOutOfWindow` で拒否する。clampしない。
3. `schedule-late`: drain cap raceで absolute apply が過去になった場合、`ApplyInPast` として receipt/evidenceに残し、head quantizationを観測しない。
4. `inactive-generation`: foreign/RT-inactive generationで何もstageせず、成功 evidence・mirror/ledger/trace進行を捏造しない。
5. `group-too-large`: fixed upstream group capacity超過を typed errorで拒否し、partial enqueueを成功にしない。
6. `control-drain-cap`: scheduled groupが1 control messageとして扱われ、`CTRL_DRAIN_MAX`で item分割されないことを evidenceで確認する。

## Evidence schema

schema は `tim03-arbitrary-interior-scheduling/v1`、1 row 1 JSON object の JSONL とする。各行は少なくとも row key、format、OS/arch、synvelis SHA、ruviform rev、fixture path/hash、window/boundary/absolute apply/clock epoch、consumer wiring（production composition L1 route と frame-indexed PCM opt-in）、conversion evidence、process length、observed/expected events、receipts、scheduled-control observations、verdict、unsupported reason、`fake_evidence_promoted=false`、`partial_staging_observed=false`、`late_quantization_observed=false` を持つ。negative rowは独立 oracle source、production output hash、重複/欠落/stale deliveryなしを記録する。

## Canonical lane

dedicated mise laneは lease外のため追加しない。canonical実行入口は format ごとの direct selector とする。

```sh
mise run test synvelis-app --test tim03_l1_arbitrary_interior_scheduling -- --ignored --test-threads=1 --nocapture vst3_arbitrary_interior_scheduling
mise run test synvelis-app --test tim03_l1_arbitrary_interior_scheduling -- --ignored --test-threads=1 --nocapture clap_arbitrary_interior_scheduling
```

各 format 35 rows の実走、ignored/skip/artifact absent 0、pass_rows=35 を期待する。既存 lanes `test-tim03-l1`、`test-tim03-transport`、`test-tim03-frame-boundary-matrix`、RT/MSRV/headless dependency lanesで非回帰を確認する。artifact missing、skip、ignored、NotRunは Passにしない。

## 判定

Passは実コマンドが exit 0で、artifact-dependent testが skip/ignored/artifact absent なしに実走した場合だけ記録する。環境失敗、artifact未解決、timeoutはそれぞれ InfrastructureFailure/Unsupported/NotRun とし、fake evidenceで埋めない。
