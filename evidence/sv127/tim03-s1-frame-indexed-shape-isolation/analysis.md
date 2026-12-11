# TIM-03 S1 frame-indexed shape isolation analysis

## 結論

最初に期待と異なる layer は、frame-indexed PCM ring でも absolute window scheduling でも bridge split でも atomic receipt でもなく、production musical transport continuation の musical/media conversion である。

具体的には、ruviform `TempoMap::time_info`（pin `0558d99eb596adfb554f585c0250af0dcf81820b` の `crates/ruviform-media-core/src/music.rs:1098`）が exact beat position を project PPQN grid へ `Rounding::NearestEven` で投影し、`crates/ruviform-plugin-core/src/transport_bridge.rs:74` の per-call `TransportInfo` がその quantized musical position を adapter へ渡す。3000.000 BPM/48 kHz/project PPQN480 では 1 project tick = 2 media frame なので、tiny interior split が作る 1 frame 単位 continuation の半数は half project tick に乗り、integer tick へ±1 frame 相当で丸められる。

この ±1 は probe の `nearest_even_rounding_model` に記録した。consumer が per-call `TransportInfo` を直接観測できる公開 seam はないため、直接値は未観測だが、模型の符号と click direction が両 ABI・全 pre-roll で一致した。

## 実測 matrix 要約

VST3/CLAP とも 18/18 rows が production composition → semantic routing engine → `PluginHostProcessors` → real out-of-process L1 ABI で実走した。skip/ignored/artifact absent は 0 である。

共通して次を観測した。

- conversion evidence exact
- Requested/Pending/Applied receipt と same-frame application exact
- physical split exact、provenance `Observed`
- pass-through submit/drop/result failure/result loss/outcome loss 0
- pre-roll 0/1/2 で direction/delta 不変

| shape | observed |
| --- | --- |
| delayed interior B1 | expected 777 / observed 776、1 frame early |
| delayed interior B99 | expected 875 / observed 876、1 frame late |
| delayed head B0 | expected 776 / observed 776、exact |
| immediate interior B1 | expected 201 / observed 201、exact |
| immediate interior B99 | expected 299 に加え `[299,300]` の duplicate click |
| immediate head B0 | expected 200 / observed 200、exact |

## discriminator

- H1 absolute scheduling/window alignment: 否定。staged call start、absolute apply、physical start、Applied frame が一致する。
- H2 musical/media conversion / continuation: 採用。B1=early/B99=late の逆方向が nearest-even half-frame quantization の符号と一致し、head/control との差も説明する。
- H3 ring modulo phase / fallback: 否定。pre-roll 0/1/2 で不変、positive `Observed` provenance、fallback/loss counter 0。immediate B99 duplicate も ring copy ではなく boundary+1 frame が nearest-even で boundary へ戻る continuation quantization で説明できる。
- H4 test independent-law error: 否定。conversion exact、receipt exact、split exact、rounding model が direction を説明する。independent law 自体を最初の false layer とする根拠は残らない。

## 解釈

これは consumer composition wiring の単純な利用ミスではない。upstream contract 上 documented な integer tick nearest-even projection が、PPQN480 project と frame-scale continuation の組合せで frame exactness を失う upstream/contract precision gap である。upstream rf#1217 oracle は adapter PPQN960 direct shape のため 1 frame = 1 tick であり、この half-tick phase を踏まない。両者の差は矛盾ではない。

fix は実装していない。後続 slice は frame-exact rational/continuous musical position transport、または ABI projection が media frame phaseを失わない upstream capability design を検討すべきである。Synvelis 側へ upstream invariant の重複実装は置かない。
