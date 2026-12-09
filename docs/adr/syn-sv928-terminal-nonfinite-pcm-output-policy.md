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
    - "crates/synvelis-player/src/routing_engine.rs"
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

ruviform#1171 は non-finite PCM の語彙を定め、ruviform main
`be430ba25bd3bc7a8b53eef5387b07c1f5084286` は reusable な
`TerminalNonFiniteBoundary` / `TerminalNonFiniteProcessor` を提供する。
upstream は scan/apply、prepare-time scratch、bounded notification ring、
cumulative counter、continuous output-frame cursor を所有する mechanism であり、
transport、xrun、device recovery、製品 diagnostics の意味づけは consumer の
責務である。

Synvelis の realtime playback graph は、NaN または正負の無限大を含む PCM を
そのまま device output へ流すと、出力ドライバや後段機器の挙動を製品仕様と
して定義できない。一方、frame を欠損させると transport、playback position、
hardware timing の意味が別の故障と混線する。

## Decision

**Realtime terminal output boundary には upstream の terminal non-finite
processor を常設し、Synvelis の製品既定 policy は `Replace`、replacement は
positive zero (`+0.0`) とする。** node の位置は realtime graph の master output
chain の後、device sink の前の 1 箇所だけであり、offline export graph には追加
しない。

Synvelis は upstream mechanism を再実装しない。Synvelis が所有するのは、製品
既定 config、device boundary への挿入、generation 再構築時の upstream branch
生成、diagnostics API、offline exclusion、および本 ADR の製品意味だけである。
scan/apply、scratch、ring、atomic counter、output-frame cursor は upstream の
`TerminalNonFiniteBoundary` / `TerminalNonFiniteProcessor` に委譲する。

policy、replacement、notification capacity は engine 構築時に検証し、RT
callback 開始前に固定する。RT callback 内では policy を変更せず、
allocation/deallocation、blocking、文字列整形を行わない。`Replace` では
non-finite sample だけを `+0.0` へ置き換え、finite な隣接 sample と channel
は変更しない。`Reject` は非既定の構成可能な検査用 policy であり、block 内に
1 個以上の non-finite sample があれば、その block の全出力を predetermined
positive-zero silence で埋める。replacement は `Replace` の sample substitution
にだけ使う。`Propagate` も非既定の比較用 policy であり、製品既定として採用
しない。

## Product meaning

- **transport / playback position**: non-finite の検出は transport を停止
  しない。seek、再試行、巻き戻しも行わない。terminal output seam が処理した
  frame 数だけ engine cursor と再生位置を進める。
- **frame count / stream timing**: `Replace` と `Reject` のどちらでも device
  へ渡す frame 数は入力 block の frame 数と同じである。frame を落とさない。
- **underrun / xrun**: substituted output は underrun でも xrun でもない。
  device timing に必要な frame は完全に供給されており、不足による silence/gap
  ではない。underrun/xrun の診断は既存の RT status と xrun 計測に残す。
- **substituted output**: `Replace` で置き換えた sample は audible output を
  安全側へ寄せるための無音化であり、元の入力 signal の復元ではない。
  upstream counter の `affected_samples` は policy 適用前に観測した
  non-finite sample 数である。`Replace` ではそれが実際に置き換えられた
  sample 数に対応し、finite な隣接 sample を含まない。`Reject` の
  whole-block silence は event outcome で区別し、成功した観測音声としては
  扱わない。
- **DSP state update eligibility**: terminal seam は boundary の後段に DSP を
  持たないため、downstream DSP state を守る対象はない。upstream node は
  terminal seam の前に通常どおり process 済みであり、その state は巻き戻せ
  ない。したがって substitution は upstream DSP state を clean へ戻す操作
  ではなく、device boundary への non-finite 伝播だけを防ぐ。upstream state
  の修復や plugin 再初期化は本 policy の責務外である。
- **observability**: event record の `first_frame` は seek や generation swap
  で巻き戻らない continuous output-stream frame であり、musical/clip timeline
  の位置ではない。初回 generation は root boundary の ring を使い、non-RT
  republish で作る後続 generation は upstream branch boundary の
  generation-local ring を使う。counter と output-frame cursor は branch 間で
  共有され、連続性を保つ。consumer は複数 generation の event を
  `first_frame` で merge する。ring が満杯なら upstream RT half は新しい
  event record を drop し、`dropped_notifications` を増やす。PCM 処理と
  frame advancement は notification loss によって変更しない。retired branch
  generation の boundary handle は、もはや event が増えない final ring を
  consumer が drain するまで保持し、drain 後に破棄する。これにより routing
  generation の retire は完了済み diagnostic record を暗黙に失わない。

## Consequences

- 製品既定では NaN、positive infinity、negative infinity が device output
  から取り除かれ、finite な隣接 sample は bit-exact に保たれる。
- terminal seam によって output node が 1 つ増えるため、graph shape や
  resource budget を直接数える検証は新しい terminal node を含む契約へ合わせる
  必要がある。
- upstream counter は affected block/sample と dropped notification を返す。
  Replace/Reject/Propagate の内訳は bounded event の `outcome` から非 RT 側で
  解釈する。event loss がある間は内訳を完全な観測音声とみなさない。
- `RoutingEngine::new` は製品既定を採用し、検査や埋め込み用途だけが
  `new_with_non_finite_output` で callback 開始前に別 policy を選べる。
