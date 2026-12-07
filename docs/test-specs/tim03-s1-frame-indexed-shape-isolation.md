# TIM-03 S1 frame-indexed shape isolation probe test spec

## 目的

本レーンは、`l1.frame_indexed_pcm.v1` へ移行した production consumer shape に残る tiny-edge click mismatch の原因地点を切り分ける instrumented reproduction lane である。恒久 fix、click 位置の補正、split の再量子化、expectation の observed への追随は行わない。

対象経路は次の production path に限定する。

`SynvelisApp production composition -> semantic routing engine -> PluginHostProcessors -> real out-of-process L1 VST3/CLAP ABI -> ruviform#630 test_instrument`

direct endpoint-only、fake plugin-only、upstream-only oracle は consumer evidence に昇格しない。

## canonical lane

Windows 上で Synvelis ルートから実行する。

```sh
mise run test-tim03-frame-indexed-shape-probe-vst3
mise run test-tim03-frame-indexed-shape-probe-clap
```

各 lane は `synvelis-plugin-test-l1-runner` を build し、`crates/synvelis-app/tests/tim03_l1_frame_indexed_shape_probe.rs` の ABI selector を `--ignored --test-threads=1 --nocapture` で実行する。artifact absent、skip、ignored row を Pass にしない。

S1 product exactness oracle は別 lane である。

```sh
mise run test-tim03-s1-vst3
mise run test-tim03-s1-clap
```

shape probe lane の exit 0 は click exactness の product Pass ではない。最低行列が production real ABI で実走し、rows/schema/control comparison/hypothesis discriminator が完全に出力されたことだけを示す。click mismatch row は観測結果であり、その存在だけでは probe lane を非 zero にしない。逆に行列未実走、production path 未確認、artifact absent、rows 欠損、schema 不整合、control comparison 欠損では lane は非 zero とする。S1 lane は従来どおり product exactness oracle であり、click mismatch は Fail である。

## 行列

固定条件は project PPQN 480、adapter PPQN 960、48 kHz、3000.000 BPM、W=100、lookahead 2 blocks、ring depth 3W、20ms paced execution、activation/warmup、observed-window-derived next_head、production composition である。

ABI ごとに 18 rows を実行する。

- click timing: immediate / delayed
- location: interior B1 / interior B99 / head B0
- pre-roll extra full blocks: 0 / 1 / 2

delayed row の click は scheduled boundary から 576 frame 遅延する現行 consumer shape を再現する。immediate row は seek position を PPQN boundary に置き、post-apply segment head で click する upstream oracle に近い shape とする。head row は interior split を除いた alignment control とする。

pre-roll 1/2 は必ず実行し、ring modulo phase への依存を後付け判断で省略しない。

## evidence-first 契約

各 row は判定前に `evidence/sv127/tim03-s1-frame-indexed-shape-isolation/rows-<format>.jsonl` へ 1 行ずつ append する。row 内 product mismatch は panic させず、`pass` / `fail` / `inconclusive` として記録する。行列完了後に `summary-<format>.json` を書き、schema key と row 数だけを lane completeness として検査する。

主要 field は次を含む。

- identity: format、W、B、shape/location、pre-roll、artifact hash、runner hash、ruviform rev、Synvelis head
- scheduling/conversion: project/adapter PPQN、position ticks、delta ticks、boundary、project tempo map から独立に再計算した beat-to-media、next_head、apply frame、independent law
- receipts/control: Requested/Pending/Applied receipt、ApplyStatus、absolute frame exactness、group acceptance
- physical/process: per-process outcome start/frames/provenance、split exactness、fallback/loss、counters、paced run metadata
- frame-indexed/ring: contract、positive/fallback provenance、lookahead/depth、source/output modulo coordinate。ring tag や stream cursor が upstream private internals なら、未観測理由を明示する
- transport continuation: consumer-visible TransportInfo の有無、click-bearing physical call、project PPQN nearest-even rounding model
- result: expected/observed click、delta、direction、first false candidate、hypothesis discriminators

consumer-visible に取れない field は null と未観測理由で残す。欠損を Pass にしない。

## 判定規則

click expectation は independent law からだけ導出する。

```text
ceil(projected_delta_ticks * sample_rate * 60000 / (bpm_milli * adapter_ppqn))
  + lookahead_frames + schedule_offset_frames
```

observed に合わせて補正しない。direction は `exact` / `early` / `late` / `absent` / `multi` とする。

1 因子比較は次の意味を持つ。

1. immediate head と immediate interior: interior split / absolute apply alignment
2. immediate interior と delayed interior: 576 frame delayed click / multi-callback transport continuation
3. 同一 shape の pre-roll 0/1/2: ring modulo phase / source-output copy phase
4. conversion metadata exact と independent law mismatch: test expectation error の候補
5. upstream rf#1217 oracle exact shape と consumer production shape: PPQN 960 direct harness に無い consumer conversion / continuation shape

probe lane verdict と rootcause verdict を混同しない。probe lane Pass は観測完走であり、TIM-03 acceptance Pass ではない。
