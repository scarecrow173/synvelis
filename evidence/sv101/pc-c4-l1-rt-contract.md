# PC-C4 L1 RT allocation-free/non-blocking contract — verification record

- 実行日時: 2026-11-30 (Windows)
- base main: `4d0ce65ecb9efef5ea58b7d73df207cacf598461`
- ブランチ: `fix/101-clip-input-rt-alloc`
- machine-readable evidence: `evidence/sv101/pc-c4-l1-rt-contract-vst3.json` / `evidence/sv101/pc-c4-l1-rt-contract-clap.json` (`schema=pc-c4-l1-rt-contract/v2`)
- canonical lane: `mise run test-pc-c4-l1`(runner build、real ABI binding、typed rejects、rt contract の順)
- clip-input diagnosis detail: `evidence/sv101/pc-c4-clip-input-rt-alloc.md` / `.json`

## 結果サマリ

VST3/CLAP 両 format で `rt_pc_c4_l1_*_allocation_free_nonblocking_contract` が Pass。production composition の out-of-process L1 経路で、constant stereo media clip を配置した warm steady-state measured window 24 blocks について、host process の allocations=0 / deallocations=0 / reallocations=0 を `stats_alloc` で計測した。measured 24 blocks は両 format とも 24/24 non-silent clip input/passthrough、silent=0。

この記録は以前の silence-input measurement boundary を拡張した v2 である。旧 boundary で除外されていた clip playback input feeding は、root cause だった synvelis `ClipPlayer` の per-fill `Vec<&mut [f32]>` allocation を修正したうえで測定対象へ追加した。media decode/prefetch producer pumping は upstream contract 上 non-RT であり、引き続き測定窓の外に明示する。

## 測定境界

- 含む: production `ClipPlayer` prefetched media input feeding、RoutingEngine RT process pump、plugin node の control 消費と due parameter event dispatch、host caller スレッドの L1 submit/result leg、routing activation observation。
- 含まない: artifact staging、child process spawn、project composition、control batch authoring、PCM capture、non-RT report draining、media decode/prefetch producer pumping。
- warm-up: activation 2 blocks + paced 16 blocks。`run_observed` 内で leading 40 blocks を測定外とし、PCM capture vector の growth が測定開始前に完了したうえで末尾 24 blocks を測定。
- clip fixture: constant stereo 32,768 frames、prefetch ring 80 blocks。ring geometry は unpaced 64-block run 全体を non-RT producer pump なしで clip-fed に保つ test fixture であり、production `ClipPlayer` RT path や RT 契約を変更しない。
- PCM gain oracle は unpaced L1 measurement の legitimate late-result passthrough により claim しない。PCM presence oracle(non-silent 24/24, silent=0)と、測定窓外の paced control ledger oracle を記録する。

## non-blocking evidence(wall-clock 不使用)

- bounded control queue: pre-activation inactive surface で 64 件 accepted queued、65 件目 write index 64 が `QueueFull` defined refusal。
- bounded submit queue: unpaced stress pump (96 blocks) で `dropped_submits`(slot_busy)が増加。upstream が busy-slot/full-channel try_push refusal と定義する観測。
- late/missing child result: 同 pump で `passthrough_submits` が増加。upstream が expected child result 不在時の substituted output と定義する観測。
- control liveness: backpressure 中 round 0/5/10 の control write がすべて `Delivered`。
- results_dropped / results_failed_observed は 0。

## control delivery oracle

allocation 測定窓の外で、paced production run + control ledger により write value 0.625 / position 1024 が `Dispatched` stage に到達(call_start 5632, frame_offset 0)。measured window と同一の production control/dispatch staging 経路を使用。

## artifact provenance

各 JSON の `artifacts` に fixture/staged fixture/runner の path・size・SHA-256 と ruviform resolved revision `36867defc8db395768ddf397bfe746466dcb8542` を記録。

## 転用していないもの

- ruviform upstream の RT test Pass は参照点に留め、consumer Pass に転用していない(`upstream_pass_transferred: false`)。
- wall-clock 閾値や timeout 内完了を Pass 根拠にしていない(`wall_clock_used_as_pass_evidence: false`)。

## pstack Verification 分類

- Runtime Verification: 実施。canonical lanes の最終結果は PR 本文の Verification 表に記録する。
- Formal Verification: NotApplicable。本 slice は形式検証対象の新規 production invariant/proof target を追加しない。
- pstack session subagent review: NotRun。Coordinator 指定により pstack session subagents / swarm / poteto-agent へ escalate せず親セッションで直接作業したため。
