---
id: "ADR-034T2SV928NONFINITE01C"
type: "adr"
status: "accepted"
title: "SYN-SV928 — realtime terminal output non-finite PCM policy"
created: "2026-12-09"
updated: "2026-12-09"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/928"
  changes:
    added: []
    modified: []
    deleted: []
    renamed: []
    moved: []
    generated: []
  implements: []
  implemented-by: []
  depends-on:
    - "https://github.com/scarecrow173/ruviform/issues/1171"
  blocks: []
  supersedes: []
  superseded-by: []
  related:
    - "crates/synvelis-player/src/nonfinite_output.rs"
    - "crates/synvelis-player/tests/nonfinite_output.rs"
    - "evidence/sv928/nonfinite-output-policy/README.md"
  refines: []
  refined-by: []
  derives-from:
    - "https://github.com/scarecrow173/ruviform/issues/1171"
  derived-by: []
  verifies: []
  verified-by:
    - "evidence/sv928/nonfinite-output-policy/README.md"
  references:
    - "https://github.com/scarecrow173/synvelis/issues/928"
    - "https://github.com/scarecrow173/ruviform/issues/1171"
  defers: []
  deferred-by: []
metadata:
  adr:
    decision-makers: ["scarecrow173"]
    consulted: []
    informed: []
---

# SYN-SV928 ADR — realtime terminal output non-finite PCM policy

## Status

Accepted (2026-12-09)

## Context and Problem Statement

ruviform#1171 は non-finite PCM の語彙と scan/policy 機構を提供するが、
DAW 製品として device output に何を意味づけるかは consumer の責務である。
Synvelis の realtime playback graph は、NaN または正負の無限大を含む
PCM をそのまま device output へ流すと、出力ドライバや後段機器の挙動を
製品仕様として定義できない。一方、frame を欠損させると transport、
playback position、hardware timing の意味が別の故障と混線する。

## Decision

**Realtime terminal output boundary に terminal non-finite policy node を
常設し、製品既定 policy は `Replace`、replacement は positive zero
(`+0.0`) とする。** node の位置は realtime graph の master output chain の後、
device sink の前の 1 箇所だけであり、offline export graph には追加しない。

policy、replacement、notification capacity は engine 構築時に検証し、
RT callback 開始前に固定する。RT callback 内では policy を変更せず、
allocation/deallocation、blocking、文字列整形を行わない。`Replace` では
non-finite sample だけを `+0.0` へ置き換え、finite な隣接 sample と
channel は変更しない。`Reject` は非既定の構成可能な検査用 policy であり、
block 内に 1 個以上の non-finite sample があれば、その block の全出力を
predetermined positive-zero silence で埋める。replacement は `Replace` の
sample substitution にだけ使う。`Propagate` も非既定の比較用
policy であり、製品既定として採用しない。

## Product meaning

- **transport / playback position**: non-finite の検出は transport を停止
  しない。seek、再試行、巻き戻しも行わない。terminal output seam が処理した
  frame 数だけ engine cursor と再生位置を進める。
- **frame count / stream timing**: `Replace` と `Reject` のどちらでも device
  へ渡す frame 数は入力 block の frame 数と同じである。frame を落とさない。
- **underrun / xrun**: substituted output は underrun でも xrun でもない。
  device timing に必要な frame は完全に供給されており、不足による
  silence/gap ではない。underrun/xrun の診断は既存の RT status と xrun
  計測に残す。
- **substituted output**: `Replace` で置き換えた sample は audible output を
  安全側へ寄せるための無音化であり、元の入力 signal の復元ではない。
  `affected_samples` と `substituted_samples` は隣接 finite sample を含まず、
  実際に non-finite だった sample 数を数える。`Reject` の whole-block
  silence では `rejected_blocks` を数え、substituted sample 数へは含めない。
- **DSP state update eligibility**: terminal seam は boundary の後段に DSP を
  持たないため、downstream DSP state を守る対象はない。upstream node は
  terminal seam の前に通常どおり process 済みであり、その state は巻き戻せない。
  したがって substitution は upstream DSP state を clean へ戻す操作ではなく、
  device boundary への non-finite 伝播だけを防ぐ。upstream state の修復や
  plugin 再初期化は本 policy の責務外である。
- **observability**: event record の `first_frame` は seek や generation
  swap で巻き戻らない continuous output-stream frame であり、musical/clip
  timeline の位置ではない。RT thread は fixed-size event ring へ
  allocation-free の record を書き、atomic counters を更新する。ring が満杯なら新しい event
  record を drop し、dropped notification counter を増やす。PCM 処理と
  frame advancement は notification loss によって変更しない。旧 routing
  generation の ring に取り残された event は generation retire 時に観測不能と
  なり、同じ dropped counter で表す。

## Consequences

- 製品既定では NaN、positive infinity、negative infinity が device output
  から取り除かれ、finite な隣接 sample は bit-exact に保たれる。
- terminal seam によって output node が 1 つ増えるため、graph shape や
  resource budget を直接数える検証は新しい terminal node を含む契約へ
  合わせる必要がある。
- policy engine は ruviform-audio-core の語彙と ruviform-dsp の scan/apply
  機構を使うが、transport/underrun/xrun/product diagnostics の意味は
  Synvelis 側の本 ADRが正本である。
- `RoutingEngine::new` は製品既定を採用し、検査や埋め込み用途だけが
  `new_with_non_finite_output` で callback 開始前に別 policy を選べる。
