# VCS-W06 S1 player RT ownership split evidence ledger

Refs #760。tracking Issue は close しない。この ledger は `feature/760-player-rt-ownership-split` の S1 slice に対する Windows ローカル検証を記録する。merge 後の main SHA に対する必須 CI が統合検証の証拠であり、この ledger のローカル Pass を統合受入の Pass と混同しない。

## 対象

- base SHA: `a6a58521c31ca1a9c5bb607e63db533fd88a7d54`（最終検証前に取り込んだ最新 `origin/main`。検証はこの SHA にこの slice の worktree diff を載せた状態で実行）
- Ruviform 解決 SHA: `29ee79587b4c80327e7a6532722a7a519a976c52`
- OS/arch: Microsoft Windows NT 10.0.26300.0 / X64
- Rust: `rustc 1.99.1 (58cf8f9c3 2026-10-13)`、mise `2026.11.2`、Git `2.54.0.windows.1`
- 検証レベル: OS-L1 headless。GUI-L2 と EXT-L3 は対象外
- evidence runner: `pwsh -NoProfile -File evidence/vcs-write/player-rt-ownership-split/run.ps1`
- command/exit code/timestamp/log: `checks.json`

## 型と所有権境界

公開 seam は `RoutingEngine::split_rt_ownership(self) -> (RoutingControl, RoutingRt)` である。`self` を consume するため、activation owner から callback owner への move は型上一度だけであり、同じ `RtRuntime` を二度 vend する API はない。

`RoutingControl` は非 RT owner であり、prepare/publish/reconcile、prefetch producer の pump、retired plan/processor の collect、activation receipt、processor control/plugin-state endpoint、probe control を所有する。`process` メソッドは持たない。Project、merge、journal、session は `RoutingControl` の内部状態にもならず、prepare/publish/reconcile の呼び出し時に non-RT caller が snapshot として渡す。

`RoutingRt` は callback owner であり、`RtRuntime` と `RtContext` を所有する。公開操作は `input_writer`・`process`・`output_reader` の三つだけである。Project、merge、journal、session、mutex、blocking I/O を受け取らない。`process` が行う制御面への報告は、transport clock と成功処理 frame count の atomic 更新だけである。RT thread から write/merge しない契約は変更していない。

activation receipt は、publish 時の shared processed-frame counter を baseline に記録し、control half の `poll_activation` が counter 差分と `SharedStatusSnapshot::active_generation` を観測して `Active` へ進める。これにより split 後も activation は「publish 後に実 frame が RT 処理された」ことを意味し、control が callback runtime を所有する必要はない。既存の headless `RoutingEngine::run` / `run_observed` / `seek` 契約は残し、`vcs_w06_rt` の観測を弱めていない。

## independent oracle と観測値

`crates/synvelis-player/tests/vcs_w06_rt_split.rs` は engine 内部値を oracle にしない。2 channel / 48 kHz / 18432 frame の deterministic PCM16 fixture を import し、期待 PCM を `fixture_sample_f32(channel, frame)` から独立に計算する。

| 観測 | 結果 |
| --- | --- |
| control half の責務 | prepare → publish → prefetch pump → collect/poll を `RoutingControl` 上で実行。初期 prefetch push は 73 item（72 data block + end marker）。 |
| callback half の独立進行 | `RoutingRt` を別 scoped thread へ move し、72 block / 18432 frame を処理。worker は join で完了。 |
| activation | warm-up 8 block 後、control half の `poll_activation` が publish と同じ generation の `Active` receipt を観測。 |
| allocator oracle | 残り 64 block を callback thread-local の `assert_no_alloc` 測定窓で実行。窓の完了自体が allocation/deallocation 0 の fail-closed 証拠であり、違反時は test process が abort する。warm-up と oracle prime は測定窓外。 |
| PCM oracle | 全 channel / 全 sample が fixture sample law と bit exact に一致。 |
| playback stats | `written=18432`、`underrun=0`、`faulted=0`。 |
| output drain | callback 側が publish 済み device output tap を `output_reader` で drain し、PCM capture を作成。 |
| input boundary | `RoutingRt::input_writer` は公開 seam に存在するが、この semantic playback fixture は外部 graph input を持たないため、本 test では input 供給の挙動 oracle は NotRun。RT half の許可操作が input/process/output に限定されていることは型で確認できる。 |

実測 observation line:

```text
VCSW-FAULT-06-S1-SPLIT control=prepare/publish/prefetch/collect callback_blocks=72 frames=18432 pcm=fixture-sample-oracle alloc=thread-local-zero activation=Active worker=joined prefetch_pushed=73 collect=5 pump_during_callback=0
```

既存補助回帰 `vcs_w06_rt` も Pass し、従来どおり次を観測した。

```text
VCSW-FAULT-06-process held=true blocks=64 frames=8192 pcm=direct-input-oracle alloc=0 realloc=0 dealloc=0 apply=Applied undo=1
```

## 実行結果

`checks.json` の正規コマンド結果は次のとおり。`mise run fmt-check` は Windows の command-length 制限 `os error 206` で起動できず exit 1。これはこの slice の format 失敗ではなく環境制限なので、package-scoped `mise exec -- cargo fmt -p synvelis-player -- --check` を補足証拠として実行し exit 0 を確認した。

| command | exit | verdict |
| --- | ---: | --- |
| `mise run fmt-check` | 1 | environment limitation (`os error 206`) |
| `mise exec -- cargo fmt -p synvelis-player -- --check` | 0 | Pass（package-scoped supplementary。canonical = mise） |
| `mise run check synvelis-player` | 0 | Pass |
| `mise run lint synvelis-player` | 0 | Pass |
| `mise run test synvelis-player` | 0 | Pass（400 passed / 0 failed / 13 ignored。ignored は合格数に含めない） |
| `mise run test synvelis-player --test vcs_w06_rt_split -- -- --nocapture` | 0 | Pass（1 passed） |
| `mise run test synvelis-player --test vcs_w06_rt -- -- --nocapture` | 0 | Pass（1 passed） |
| `mise run test-rt` | 0 | Pass（191 passed / 0 failed / 14 ignored。ignored は合格数に含めない） |
| `mise exec -- prek run --all-files` | 0 | Pass |

Runtime Verification は split test、既存 RT 補助 test、workspace `rt_` filter の実走である。Formal Verification は NotRun。ローカル検証は変更範囲の検証であり、統合検証は merge 後の対象 SHA の CI 証拠で確認する。evidence 追加後の `mise exec -- prek run --all-files` も exit 0 で、結果は `prek-final.log` に残す。

## Required / NotRun / Unsupported

| Case/gate | 状態 | 理由・後続 |
| --- | --- | --- |
| `VCSW-S1-PLAYER-RT-SPLIT` | Pass（Windows OS-L1 local） | 上記 independent oracle を満たした。統合判定は merge 後 CI。 |
| `VCSW-FAULT-06-PROD-HEADLESS` | Required / NotRun | S3 app adapter 分割と S4 production headless integration が未実装。同一 `ProjectSession` の write/merge と production wiring を結ぶ証拠ではない。 |
| `VCSW-FAULT-06-OS-AUDIO` | Required / NotRun | B3/S5 の OS audio owner と Windows 仮想 Endpoint/実 device を使う EXT-L3 が未実装。headless Pass を転用しない。 |
| `RoutingRt::input_writer` の挙動 oracle | NotRun | 今回の semantic playback fixture は外部 graph input を持たない。入力境界を持つ production adapter は S3/S4 で観測する。 |
| GUI-L2 | NotRun | GUI implementation/verification はこの slice の範囲外。 |
| macOS/Linux OS-L1 | NotRun | ローカル実行は Windows のみ。CI または対応 OS runner で確認する。 |
| EXT-L3 | Unsupported / NotRun | OS audio endpoint と外部オーケストレーションが必要。S5 で実施。 |
| read-only evidence の転用 | なし | 既存 evidence は書き換えず、この player split evidence を production Case へ転用しない。 |

残る分解は S3 app adapter 分割、S4 production headless integration、S5 OS audio/EXT-L3、および GUI/3OS gate である。docs index は Coordinator が統合時に整備する。Issue #760 は close しない。
