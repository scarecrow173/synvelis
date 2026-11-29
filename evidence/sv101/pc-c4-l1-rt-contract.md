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

## canonical fmt-check 証拠(short-path detached worktree)

- 実施日時: 2026-11-30 (Windows)
- 対象 HEAD: `3d958a33bda01ed0b886233e58adb8112b219252`(PR #729 head)
- worktree: `G:/sv101f` — clean な detached same-HEAD short-path worktree(`git worktree add --detach`)。元 worktree `G:\orca\workspaces\synvelis\sv101-l1-rt-contract` の長いパスに依存しない。
- コマンド: `mise run fmt-check`(内部で `cargo fmt --all -- --check`)
- 結果: **exit 0 / Pass**。`cargo fmt --all -- --check` は開始・完了し diff 出力なし。
- 切り分けの補助事実: 元の Orca worktree(パス長 +12 文字程度)では同一コマンドが `os error 206`(ファイル名または拡張子が長すぎます)で失敗し、無関係な sv122 worktree でも同様に失敗する。親 checkout `G:/repositry/audio-products/synvelis` では Pass。すなわち 206 は本 PR の差分ではなく Orca worktree のパス長に起因する環境問題であり、short-path worktree で canonical Pass を確認した。

## pstack Verification 分類

- Runtime Verification: 実施。`mise run check synvelis-app` / `lint synvelis-app` / `test synvelis-app` / `test-pc-c4-l1` / `test-rt` / `check-headless-deps` / `check-ruviform-rev` / `fmt-check`(short-path detached worktree)すべて exit 0。`test-pc-c4-l1` 内で本 slice の rt contract test が VST3/CLAP 両 format Pass。
- Formal Verification: NotApplicable。本 slice は production invariant/proof target を変更しない test-only の evidence 追加であり、形式検証の対象となる production 仕様変更を含まない。
- pstack session subagent review: NotRun。Coordinator 指定により pstack session subagents / swarm / poteto-agent へ escalate せず親セッションで直接作業したため。
