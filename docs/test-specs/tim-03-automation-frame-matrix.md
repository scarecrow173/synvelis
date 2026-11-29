---
id: "TESTSPEC-afm127nQw7Ln9KrTyVzM3"
type: "test-spec"
status: "approved"
title: "TIM-03 automation/frame-offset finite matrix"
created: "2026-11-30"
updated: "2026-11-30"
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
  verifies: []
  verified-by: []
  references: []
  defers: []
  deferred-by: []
---

# TIM-03 automation/frame-offset finite matrix — Test Spec

## 行列

`crates/synvelis-app/tests/tim03_l1_automation_frame_matrix.rs` は VST3/CLAPの2 testを持つ。各 testは `W=100/128/256` について requested offset `0/1/100/last` を評価する。

- valid rows: W=100では `0/1/99(last)` の3件、W=128/256では `0/1/100/127または255(last)` の各4件。formatあたり11件。
- invalid row: W=100の offset=100は `offset == window` であり、次 block headを指す typed invalid/out-of-window negative として NotRun。validへclampしない。
- unsupported rows: same-instant duplicate、same-window ordered multi-eventを各geometryでUnsupportedとして記録。fake positiveにしない。

## positive row の進行

1. fresh project/engine/instanceを作る。production composition seamで real out-of-process `test_gain` を登録し、boundary declarationを供給する。
2. automation laneに `Step` pointを2件書く。第1 pointは media frame `first_offset`、第2 pointは media frame `W+second_offset` とする。初期 tempo 120 BPMでは `frame/24000` beatの exact rational変換を使う。
3. activation完了後、public commands `Seek(0)`/`Play` と第1 automation positionを同じ `control_apply_transport` batchへ入れる。これは head transport coexistence rowでもある。
4. 第1 measurement blockを1 block走らせ、bridge ledger observationを回収する。第2 automation applicationはその後にだけ行い、第2 measurement blockを走らせる。
5. さらに2 block走らせてL1 lookahead latency `2W`をflushし、activation以降のPCMを連結する。

## oracle

- control ledger: 各 eventについて `position_frame`、`call_start`、`frame_offset`、`reconstructed physical frame = call_start + frame_offset`、block indexを照合する。第1 control applicationが第1 window、第2 control applicationが第2 windowに対応することで ordering/ledger orderを判定する。
- plan snapshot: install済みplanの `position/source_sequence/param_id/normalized value/plan_generation` を read-only evidenceとして記録する。
- PCM: measurement tailの各 frameについて、第1 blockは `gain=1.0 → 0.5`、第2 blockは `gain=0.5 → 1.5` を独立計算する。event offset自身は新しいgain側である。比較は両 channelの全 measurement sampleで、toleranceは `1e-6`。
- exclusion: activation/lookahead/transport-chase prefixは対象外。measurement tail内の全sampleは比較し、transitionを除外しない。

## artifact/fail-closed

canonical taskは `cargo build --locked -p synvelis-plugin-test-l1-runner` の後、`cargo test --locked -p synvelis-app --test tim03_l1_automation_frame_matrix -- --ignored --test-threads=1 --nocapture` を実行する。runner/fixture/staged fixtureのpath/SHA-256をrow evidenceへ記録し、hash mismatch・missing artifact・zero test・filter mismatchをPassにしない。direct cargo実行は診断用の補助証拠にとどめ、canonical verdictはmise laneで取る。
