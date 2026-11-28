# Evidence — synvelis#127 TIM-03 routing-path clock restart propagation

slice `feat/127-tim03-routing-clock-restart`。Issue close ではなく `Refs #127` の前進 slice。対象は `synvelis-player` の fake/headless routing surface、production `RoutingEngine::run_observed` window feed、および app composition の薄い observe/transport-window pass-throughである。real plugin ABI、artifact-dependent synvelis-app L1 runner、GUI-L2、EXT-L3、3OS/MSRV 最終受入、Issue-close evidence ではない。

machine-readable matrix: `evidence/sv127/routing-clock-restart.jsonl`

## Anchor

- branch: `feat/127-tim03-routing-clock-restart`
- base SHA during final local verification: `c5215eda7686a78ac5cc879c83497852d51c9b13`（final verification 前に fetch した `origin/main` を fast-forward merge 済み）
- OS/Arch: Windows / x86_64
- worktree: `G:\orca\workspaces\synvelis\sv127-tim03-routing-clock-restart`
- ruviform resolved revision: `511e1a7944c35797942ba065c092b9263067c48a`（pin/lockfile 変更なし）
- verification identity: ローカル検証は変更範囲の検証。統合受入は merge 後の対象 SHA に対する CI 証拠であり、本書の local headless Pass を integration acceptance とみなさない。

## 選択した epoch ownership boundary

`RoutingEngine::ObservedBlock` は `(generation, call_start_frame, call_frames)` の物理 node-cursor frame series だけを供給する。engine は graph/process 境界と generation-wide cursor 進行しか知らず、plugin node ごとの `DeviceRestart` application を所有しないため、`ClockEpochId` を mint しない。

plugin scheduler epoch は `RoutingControlDispatch` が所有する。surface は node ごとの control handle、`TransportMirror`、`WrapSim`、scheduler receipt drain を既に持つため、`restart_clock(base_frame, active_generation)` で全 control node へ `DeviceRestart` を fan-out し、successful push を optimistic mirror prediction、後続 receipt を confirmation truth として扱う。`RuntimeClockEpochRef` は routing-build identity のままで、plugin scheduler `ClockEpochId` として再解釈していない。

pre-restart の staged/scheduled transport は upstream `device_restart` が stale reject する pending apply を表すため、restart 成功 node では破棄する。restart は seek、transport-generation bump、plan install、frame-base validation ではない。post-restart transport は explicit staging、post-restart event delivery は explicit replan を必要とする。

## mixed-epoch fail-closed

bounded control queue への partial application が起きた場合、single generation-wide epoch を装わない。`ClockRestartError::QueueFull { diverged: true }` を返し、surface を `clock_epoch_diverged` にする。この間、`observe_block_frames`、transport staging、loop-wrap derivation、MIDI staging、fast-control/tick delivery は fail-closedである。recovery は現在の shared cursor head を `base_frame` に指定し、lagging node だけを restart して mirror epoch を揃える。cursor を過去へ巻き戻さない。

restart 前に production され bounded report channel に残った old-epoch receipt は returned `DispatchCycle` の evidence として残すが、monotonic epoch invariant に反して mirror を regress させないよう、same-or-newer epoch receipt だけを mirror correction に使う。

## 受入 slice と観測結果

| slice | case/test | 入力 generation/epoch | 期待 | 実測 | verdict |
| --- | --- | --- | --- | --- | --- |
| (a) | `tim03_rcr_01_pending_restart_rejects_stale_without_misdelivery` | generation 1、epoch 0→1、2 nodes、restart@256、pending param/MIDI plan/control | stale-generation typed evidence、param/MIDI 誤配送 0、wrong `Dispatched` 0 | 複数の `ApplyStatus::Rejected` + `RejectReason::StaleGeneration`。endpoint param/MIDI とも空。`Dispatched` projection なし | Pass |
| (b) | `tim03_rcr_02_explicit_replan_resume_exactly_once` | generation 1、epoch 0→1、restart@512、旧 live event@600 | implicit resume しない restart では frame 条件を満たす旧 live event も抑制 | post-restart block は Stopped/position 0/epoch 1。event@600 delivery なし | Pass |
| (c) | 同上 | explicit re-anchor/resume@768、post-restart event@800 | explicit replan/resume 後だけ intended post-restart event が exactly once | param event frame 800/value 0.9 が 1 回だけ。MIDI 0。span は epoch 1/Playing/post-restart live plan generation | Pass |
| (d) | `tim03_rcr_01` / `tim03_rcr_02` | post-restart observed windows | `last_observed_span`/receipt evidence が post-restart epoch を報告し、reject staged plan を live と報告しない | `span.start`/`span.ctx.clock_epoch` が epoch 1。rejected staged plan generation は live にならず plan generation 0 または post-restart live generation | Pass |
| (e) | `tim03_rcr_01` | surface generation 1、foreign generation 0/2 | generation mismatch は fail-closed | 両方の `observe_block_frames` が `None` | Pass |
| (f) | `tim03_rcr_03_restart_wrapsim_preserves_loop_without_stale_anchor` | loop 300..400、restart@512、window 512..768 | pre-restart anchor を再利用せず upstream loop-region semantics を保つ | post-restart bare Play は position 0 anchor。512..768 の wrap derivation は空、loop region は保持、loop discontinuity なし | Pass |
| mixed epoch | `tim03_rcr_04_partial_restart_fail_closed_until_uniform_recovery` | 2 nodes、片方の bounded queue 饱和、partial epoch [1,0]、recovery@768 | partial application typed/fail-closed、uniform recovery まで mixed-epoch observation/delivery を継続しない | `QueueFull(diverged=true)`、observe/staging/MIDI/fast-control closed。lagging node のみ recovery。old epoch-0 receipt で epoch 1 mirror が regress しない | Pass |

## Canonical / auxiliary verification（local）

| command | OS | exit | classification | note |
| --- | --- | ---: | --- | --- |
| `mise run fmt-check` | Windows x86_64 | 1 | InfrastructureFailure | rustfmt 起動前に path-length `os error 206`。Pass にしない |
| `mise exec -- cargo fmt -p synvelis-player -p synvelis-app -- --check` | Windows x86_64 | 0 | AuxiliaryPass | package-scoped 補助証拠。canonical failure の代替ではない |
| `mise run check synvelis-player` | Windows x86_64 | 0 | Pass | final merged worktree |
| `mise run lint synvelis-player` | Windows x86_64 | 0 | Pass | final merged worktree |
| `mise run test synvelis-player` | Windows x86_64 | 0 | Pass | `tim03_routing_clock_restart` 4/4、既存 `pc_c4_07`/`tim03_session_wiring`/driver/session tests green、artifact-dependent tests は既存どおり ignored |
| `mise run check synvelis-app` | Windows x86_64 | 0 | Pass | app seam を変更したため実行 |
| `mise run lint synvelis-app` | Windows x86_64 | 0 | Pass | app seam を変更したため実行 |
| `mise run test synvelis-app` | Windows x86_64 | 0 | Pass | `pc_c4_observe_engine_wiring` 4/4 を含む |
| `mise run test-rt` | Windows x86_64 | 0 | Pass | workspace locked `rt_` lane exit 0 |
| `mise run check-headless-deps` | Windows x86_64 | 0 | Pass | 12 headless crates に GUI framework deps なし |
| `mise exec -- prek run --all-files` | Windows x86_64 | 0 | Pass | trailing whitespace/end-of-file/YAML/TOML/line-ending/BOM/private-key/actionlint hooks pass |

targeted diagnostic command: `cargo test -p synvelis-player --test tim03_routing_clock_restart` exit 0（4/4）。これは補助証拠であり、canonical package lane の代替ではない。

## NotRun / Unsupported / 範囲外

- real ABI process matrix、test_instrument/test_fault/test_stateful、state/unload、crash/hang isolation: NotRun。本 slice の evidence ではない。
- artifact-dependent synvelis-app L1 runner lanes: NotRun。canonical verification に含めない。
- GUI-L2、EXT-L3、Native Dock: NotRun。fake/headless Pass を昇格しない。
- 3OS/MSRV/AudioLens cross-consumer final acceptance: NotRun。merge 後 CI evidence に委譲。
- production OS/device restart detection/recovery policy: 本 slice では実装しない。explicit plugin-node clock restart propagation のみ。
- TIM-04 Plugin State Snapshot/Recipe/state restore: 対象外。
- docs index: 編集・再生成していない。Coordinator が統合時に整備する。
