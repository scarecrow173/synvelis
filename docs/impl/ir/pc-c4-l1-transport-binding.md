---
id: "IMPL-pcC4L1TransportBinding01"
type: "impl-ir"
status: "approved"
title: "PC-C4 L1 transport binding consistency implementation record"
created: "2026-12-11"
updated: "2026-12-11"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/101"
  references:
    - "evidence/sv101/pc-c4-l1-transport-binding.jsonl"
---

# PC-C4 L1 transport binding consistency implementation record

## 変更

- `crates/synvelis-app/tests/pc_c4_l1_transport_binding.rs`: 新規 real-L1 test。
  `compose_routing_engine_with_out_of_process_and_boundaries` の production seam
  に ruviform#630 `test_gain` VST3/CLAP fixture を typed L1 route として attach し、
  `control_apply_transport` の `SetLoop`/`Seek`/`Play`/`Stop`/`ClearLoop` 変異を
  automation evaluate・manual fast write と交差させながら、verified
  `PluginParameterBinding` の record equality・control generation 安定・
  transport generation 単調性・wrong-target observation 0 件・PCM gain
  progression を assert する。production code の変更はない。
- `mise.toml`: `test-pc-c4-l1-transport` task を追加。runner build 後に
  `--ignored --test-threads=1` で当該 test target のみを実行する。
- `evidence/sv101/pc-c4-l1-transport-binding.jsonl` / `-verification.md` を追加。

## 実測に基づく判断

- fast write の `position` は folded loop domain で stamp する必要がある。
  upstream `loop_events_fire_once_per_occurrence`（ruviform
  `transport_schedule.rs`）が示すとおり、loop 有効中の event position は
  `[loop_start, loop_end)` の loop-relative domain にあり、occurrence ごとに
  一度だけ発火する。unfolded 位置を stamp すると配信されないため、
  `last_observed_span` の `loop_ticks`/`position_ticks` から folded 位置を
  計算する `fast_write_position` helper を test 内に置いた。
- 5 phase（loop/seek/play+automation → fast write → stop → in-loop seek/play →
  clear loop）の全てで binding record は publish 時 baseline と `PartialEq`
  全 field 一致、`control_generation` は 1 で不変、observed
  `transport_generation` は 0→3→4→5→7 と単調増加した。
- PCM oracle は baseline `input*1.0` block の存在と、`input*0.75`
  （automation）→ `input*0.5`（fast write）の gain stage が block index
  順に単調に並ぶことを sample 値の gain 比照合で assert し、normalized
  値の plain gain 誤認（`input*0.25`/`input*0.375`）は 0 block。

## 残件

plugin-side transport consumption（TIM-03 instrument lane）、plugin
restart/re-attach、offline parity、GUI/EXT-L3、provisioned endpoint、
macOS/Linux runtime は NotRun のまま。docs index は Coordinator 統合時に整備する。
