# TIM-03 S1 frame-indexed shape isolation 解釈仕様

## 位置づけ

本書は shape isolation probe の観測を解釈するための仕様である。fix 方針の実装仕様ではない。本 slice では consumer production shape でどの layer が最初に期待と異なるかを evidence-first に固定する。

## upstream oracle と consumer shape の差

upstream `scarecrow173/ruviform#1217` dynamic oracle は production bridge/node、real ABI、l1-runner、frame-indexed endpoint を通る。ただし direct harness に近く、adapter PPQN 960、measurement callback index 2、apply frame `2W+B`、post-apply segment 上の click timing が固定される。この oracle の Passは consumer production composition の Passではない。

Synvelis consumer shape は次を常時 covariate として持つ。

- production composition と semantic routing engine
- project PPQN 480 から adapter PPQN 960 への reprojection
- observed-window-derived next_head
- activation/warmup/report drain
- 20ms paced outer block execution
- lookahead 2 blocks、ring depth 3W
- delayed row では scheduled boundary から 576 frame 遅延した click
- tiny interior split にまたがる multi-callback transport continuation

したがって upstream Pass と consumer mismatch は矛盾ではなく、consumer shape にだけ存在する conversion/continuation/ring phase の候補を示す。

## 原因モデル

3000.000 BPM、48 kHz、project PPQN 480 では、1 project tick は正確に 2 media frame である。tiny interior split は 1 frame または 99 frame の physical continuation を作るため、playing transport の media position は block start で half project tick に乗ることがある。

ruviform の `TempoMap::time_info` は exact beat position を project PPQN grid へ `Rounding::NearestEven` で投影する。half project tick は integer project tick として表現できないため、adapter PPQN 960 へ再投影された position tick は exact media frame position から ±1 frame ずれる。fixture の click law は block-start musical position から次の PPQN boundary までを整数で計算するため、この ±1 tick が click frame の early/late、または immediate boundary click の duplicate として現れる。

代表例は次のとおりである。

- delayed interior B1: click を含む continuation block start は apply 後 499 frame。half-tick parity は nearest-even で上へ丸められ、adapter position は exact より +1。boundary までの距離が 1 frame 短く見え、click は early になる。
- delayed interior B99: click を含む continuation block start は apply 後 501 frame。nearest-even で下へ丸められ、adapter position は exact より -1。boundary までの距離が 1 frame 長く見え、click は late になる。
- immediate interior B99: post-apply 1-frame block は boundary exact で click する。次 block の exact position は boundary+1 frame だが nearest-even で boundary へ戻るため、同じ click がもう一度 frame 0 に出て `multi` になる。
- head B0 または immediate B1 の click-bearing shape では、関係する block start が偶数 frame alignment に乗り、rounding error は click timingへ影響しない。

このモデルは upstream private TransportInfo を直接観測せず、project tempo map、物理分割、click direction から独立に計算する。consumer-visible の直接 TransportInfo がないことは evidence の制限として残す。

## hypothesis 判定

### H1 absolute scheduling/window alignment

staged call start、absolute apply frame、per-process physical rows、receipt exactness を同時記録する。physical split が exact で receipts が same absolute frame に Applied なら、最初の false layer ではない。

### H2 musical/media conversion / transport continuation

post-apply physical call の playing offset から nearest-even adapter tick error を計算する。B1/B99 の逆方向ずれ、pre-roll 非依存、head/immediate controlとの差が rounding error sign と一致すれば採用する。

### H3 frame-indexed ring modulo phase / fallback

ring depth 3W の modulo coordinateと pre-roll 0/1/2 を比較する。direction/delta が pre-roll で変化しない場合、ring phase 主因は否定する。pass-through fallback、result loss、non-observed provenance があれば click ずれより先に fallback/provenance layer を疑う。

### H4 test independent-law error

project tempo map から再計算した conversion metadata、receipt exactness、physical split exactnessがすべて exact で、rounding model も 0 なのに click だけずれる場合に検討する。rounding model が direction を説明する場合は independent law error を最初の原因にしない。

## 本 slice の判定

本 slice での実測では VST3/CLAP ともに次が一致した。

- conversion evidence exact、same-frame Applied receipts exact、physical split exact
- fallback/drop/result loss/observable outcome lossなし
- delayed interior B1 は pre-roll 0/1/2 すべて `expected 777 / observed 776`（early）
- delayed interior B99 は pre-roll 0/1/2 すべて `expected 875 / observed 876`（late）
- immediate interior B99 は `[299,300]` の duplicate click
- immediate/head control は B99 duplicate を除き exact
- pre-roll 0/1/2 で direction/delta は不変

したがって最初の false layer は H2、すなわち production musical transport continuation の project PPQN nearest-even quantization である。frame-indexed PCM ring/fallback、absolute window scheduling、bridge split、atomic receipt は最初の原因ではない。H3 は phase independence と positive provenance により否定、H1 は exact scheduling/receipt/physical evidenceにより否定、H4 は rounding model が方向を完全に説明するため現時点では否定する。

これは consumer composition の単純な wiringミスではない。upstream contract 上 documented な nearest-even integer tick projection が、PPQN480 project と frame-scale continuation の組合せで frame exactnessを失う upstream/contract precision gap である。fix は本 slice に含めない。後続では、frame-exact rational/continuous musical position の受け渡し、または ABI projection が media frame phaseを失わない upstream capability design を検討対象とする。consumer 側へ upstream invariant の重複実装を置かない。
