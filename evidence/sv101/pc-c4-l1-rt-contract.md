# PC-C4 L1 RT allocation-free/non-blocking contract — verification record

- 実行日時: 2026-12-01 (Windows)
- base main: `20088f32` (`feat(app): same-instance editor host resolution (#727)`)
- ブランチ: `test/101-pc-c4-l1-rt-contract`
- machine-readable evidence: `evidence/sv101/pc-c4-l1-rt-contract-vst3.json` / `evidence/sv101/pc-c4-l1-rt-contract-clap.json`(test stdout にも同一 JSON を出力)
- canonical lane: `mise run test-pc-c4-l1`(runner build、real ABI binding、typed rejects、rt contract の順)

## 結果サマリ

VST3/CLAP 両 format で `rt_pc_c4_l1_*_allocation_free_nonblocking_contract` が Pass。production composition の out-of-process L1 経路で、warm steady-state の measured window 24 blocks について host process の allocations=0 / deallocations=0 / reallocations=0 を `stats_alloc` で計測した。

## 測定境界

- 含む: RoutingEngine RT process pump、plugin node の control 消費と due parameter event dispatch、host caller スレッドの L1 submit/result leg、routing activation observation。
- 含まない: artifact staging、child process spawn、project composition、control batch authoring、PCM capture、non-RT report draining、media decode/prefetch producer pump と clip 入力供給。
- warm-up: activation 2 blocks + paced 16 blocks。`run_observed` 内で leading 40 blocks を測定外とし、PCM capture vector の growth が測定開始前に完了することを確認したうえで 24 blocks を測定。
- media clip 入力供給経路は block ごとに host allocation を伴うことを実測で確認したため本 slice の測定対象外とし、silence 入力で L1 dispatch 経路を測定した。PCM gain oracle は claim せず、delivery は control ledger oracle で証明。

## non-blocking evidence(wall-clock 不使用)

- bounded control queue: pre-activation inactive surface で 64 件 accepted queued、65 件目 write index 64 が `QueueFull` defined refusal。
- bounded submit queue: unpaced stress pump (96 blocks) で `dropped_submits`(slot_busy)が増加。upstream が busy-slot/full-channel try_push refusal と定義する観測。
- late/missing child result: 同 pump で `passthrough_submits` が増加。upstream が expected child result 不在時の substituted output と定義する観測。
- control liveness: backpressure 中 round 0/5/10 の control write がすべて `Delivered`。
- results_dropped / results_failed_observed は 0。

## control delivery oracle

allocation 測定窓の外で、paced production run + control ledger により write value 0.625 / position 1024 が `Dispatched` stage に到達(call_start 5632, frame_offset 0)。measured window と同一の production control/dispatch staging 経路を使用。

## artifact provenance

各 JSON の `artifacts` に fixture/staged fixture/runner の path・size・SHA-256 と ruviform resolved revision `ef848f5c12a7b31a86c4c8a7196c22a1517a1f11` を記録。

## 転用していないもの

- ruviform upstream の `rt_l1_process_path_no_alloc` 等の Pass は参照点に留め、consumer Pass に転用していない(`upstream_pass_transferred: false`)。
- wall-clock 閾値や timeout 内完了を Pass 根拠にしていない(`wall_clock_used_as_pass_evidence: false`)。
