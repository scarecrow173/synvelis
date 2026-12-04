# VCSW-FAULT-06-S3-APP-SPLIT — app adapter RT ownership split

## 対象と範囲

- Synvelis SHA: `e903f879bb0a9d3b24925ccd50dd490cf968223a`（作業 HEAD + merge commit; 起点 `6951328406f6a3f5a34714447292effa5669dd2a`, merge 済み `origin/main` `25ed9adc67bb67065de40d6aef3d249c13896d2a`）
- Ruviform SHA (`Cargo.lock`): `29ee79587b4c80327e7a6532722a7a519a976c52`
- OS: Microsoft Windows NT 10.0.26300.0, arch X64
- slice: synvelis#760 S3。app-level `SessionRoutingEngine` を non-RT control half と callback-owned RT half へ分離する。
- production write/merge integration (S4) と OS audio/EXT-L3 (S5) はこの ledger では Pass にしない。

## 型・所有権境界

### player 側 additive seam（S1 contract 維持）

- `RoutingControlPlane` は non-RT control half の狭い surface である。published generation / source map / device input metadata / activation receipt / RT status / plugin-state endpoint / generation-scoped processor control / prefetch / activation polling / retirement collection / prepare / publish / reconcile / processor host replacementだけを公開し、RT `process`・PCM buffer・Project/session/merge/journal は公開しない。
- `RoutingControlDispatch::attach` / `sync` は具象 `RoutingEngine` ではなく `RoutingControlPlane` を受ける。unified `RoutingEngine` と split 後の `RoutingControl` が同じ control-dispatch 実装を使う。
- `ProbeTraceBridge::split_rt_ownership(self)` は S1 `RoutingEngine::split_rt_ownership` へ一度だけ委譲し、`ProbeTraceControlBridge`（probe lifecycle・probe index・routes・coverage・trace adapter ownership + `RoutingControl`）と `RoutingRt` を返す。
- `RoutingEngine::split_rt_ownership`・`RoutingControl`・`RoutingRt` の S1 public contract、`RoutingRt` の `input_writer` / `process` / `output_reader` surface、RT oracle は変更していない。`unsafe impl Send` は追加していない。

### app 側 split seam

- `SessionRoutingEngine<B = ProbeTraceBridge>` は backend generic になった。default type parameter、legacy constructor、`run`、`with_probe_bridge` により既存 caller-driven headless contract は維持する。
- `SessionRoutingControl = SessionRoutingEngine<ProbeTraceControlBridge>` は non-RT control half である。session revision notification、compile/publish/prefetch/collect、activation receipt、reconcile、probe lifecycle、control surface dispatch を担当し、caller-driven `run` と RT runtime を持たない。
- `SessionRoutingCallback` の唯一の所有状態は `RoutingRt` である。Project、ProjectSession、merge/journal state、mutex、blocking I/O、control plane、processor host は型上存在しない。callback half は `process` と S1 `RoutingRt` の狭い accessor のみ公開する。
- `SessionRoutingSplit { control, callback }` は one-way split であり、callback half は clone/share できない single-owner value である。独立 thread への move がコンパイルし、実際に scoped thread で join まで成功したことが Send 境界の実行証拠である。
- `compose_split_routing_engine` は新しい split seam であり、legacy `compose_routing_engine` / `compose_routing_engine_with_live_inputs` / out-of-process composition の caller-driven `run` contract とは分離した。callback half の OS/audio driver への配線は caller/S4 以降の責務である。

## 観測 evidence

canonical command: `mise run test synvelis-app --test vcs_w06_app_rt_split -- -- --nocapture`（exit 0）

```text
VCSW-FAULT-06-S3-APP-SPLIT revision=session-notification control=prepare/publish/prefetch/collect callback_blocks=6 frames=1536 pcm=fixture-sample-oracle activation=Active worker=joined prefetch_pushed=7 pump_during_callback=0 collect=3
```

| oracle | 結果 | evidence |
| --- | --- | --- |
| non-RT session setup / revision notification | Pass | `ProjectSession::set_engine` 後の `replace` / commit revision が `graph_builds=1` と `last_built_revision` に反映 |
| non-RT compile/publish/prefetch/collect | Pass | publish receipt、activation `Active`、`prefetch_pushed=7`、callback 生存中の control `pump_prefetch`・`collect=3` |
| independent callback thread | Pass | callback half を scoped thread へ move し、6 block / 1536 frame を処理して join 成功 |
| master output PCM | Pass | 独立 output buffer の先頭 256 frame を fixture sample oracle と bit equality で照合 |
| RT allocation oracle | NotRun | app split test は allocator counting harness を持たない。S1 player split oracle（alloc=thread-local-zero）を弱めていないが、S3 app testとしては未観測 |
| input boundary / `input_writer` | NotRun | この composition は入力 Source lowering と外部入力 feed を持たず、S1 と同じく input-writing node の failure/congestion を製品経路で構成できない |
| production write/merge integration | NotRun | 同一 `ProjectSession` revision notification は観測したが、S4 の production write/read-write merge/journal integration ではない |
| OS audio / EXT-L3 | NotRun | 独立 OS thread evidence はあるが、OS audio callback / device / EXT-L3 ではない |
| GUI | NotRun | headless app adapter test。GUI driver / windowing evidence ではない |
| 3OS | NotRun | Windows 1OS のみ |

## S1 regression evidence

canonical command: `mise run test synvelis-player --test vcs_w06_rt_split -- -- --nocapture`（exit 0）

```text
VCSW-FAULT-06-S1-SPLIT control=prepare/publish/prefetch/collect callback_blocks=72 frames=18432 pcm=fixture-sample-oracle alloc=thread-local-zero activation=Active worker=joined prefetch_pushed=73 collect=5 pump_during_callback=0
```

## 残る制限（Pass とみなさない）

- split callback path は legacy `SessionRoutingEngine::run` の per-block `ObservedBlock` observation、loop discontinuity declaration、transport window derivation を再現しない。`RoutingRt` は S1 public contractどおり block observation API を公開しないため、`control_apply_transport` は split control では `NoObservedWindow` で fail-closed のままである。
- `attach_split_routing_control` は legacy caller-driven engine handle を clear する。app convenience / UI-side pumping の完全な production wiring、OS callback owner integration、write/merge integration は S4/S5 の未対応 scope である。
- probe lifecycle/drain は control half に残るが、RT loop discontinuity からの自動 declaration は split path 未配線である。

## Required / NotRun / Unsupported matrix

| case / lane | 状態 | 理由 / 後続 |
| --- | --- | --- |
| VCSW-FAULT-06-S3-APP-SPLIT | Pass (OS-L1 headless) | 上記 independent-thread oracle。production integration ではない |
| VCSW-FAULT-06-S1-SPLIT regression | Pass | player split oracle維持 |
| VCSW-FAULT-06-PROD-HEADLESS | Required / NotRun | S4。同一 production write/merge journal integration が未実装 |
| VCSW-FAULT-06-OS-AUDIO | Required / NotRun | S5。OS audio callback/device/EXT-L3 が未実装 |
| GUI-L2 | NotRun | この slice は headless seam。GUI evidenceではない |
| EXT-L3 | NotRun | OS audio/external manual evidence 未実施 |
| 3OS | Unsupported locally | Windows 1OS evidenceのみ。3OSは CI/integrator evidence |
| `mise run fmt-check` | Unsupported locally | Windows command length `os error 206`。package-scoped rustfmt checkは Pass |

## 実行コマンド（post-merge local evidence）

| command | log | exit | status |
| --- | --- | ---: | --- |
| `mise run fmt-check` | `fmt.log` | 1 | Unsupported locally (`os error 206`) |
| `mise exec -- cargo fmt -p synvelis-app -p synvelis-player -- --check` | `fmt-package.log` | 0 | Pass（補助証拠: canonical = mise） |
| `mise run check synvelis-app` | `check-app.log` | 0 | Pass |
| `mise run lint synvelis-app` | `lint-app.log` | 0 | Pass |
| `mise run test synvelis-app` | `test-app.log` | 0 | Pass（81 targets, 553 passed / 0 failed） |
| `mise run test synvelis-app --test vcs_w06_app_rt_split -- -- --nocapture` | `app-rt-split.log` | 0 | Pass（1 passed） |
| `mise run test synvelis-app --test sf03_session_engine -- -- --nocapture` | `sf03-session-engine.log` | 0 | Pass（5 passed） |
| `mise run test synvelis-player --test vcs_w06_rt_split -- -- --nocapture` | `player-rt-split.log` | 0 | Pass（1 passed） |
| `mise run test synvelis-player` | `test-player.log` | 0 | Pass（63 targets, 400 passed / 0 failed） |
| `mise run test-rt` | `test-rt.log` | 0 | Pass（384 targets, 191 passed / 0 failed） |
| `mise exec -- prek run --all-files` | `prek.log` | 0 | Pass |
| `mise exec -- prek run --all-files`（ledger 追加後） | `prek-final.log` | 0 | Pass |

## 判断した代替案

- `Rc<RefCell<_>>` control facade や `RoutingControl` 全体を callback thread へ移す案は、non-RT ownership と `!Send` 境界を壊すため採用しない。
- test-only recursive pump を production evidence として使う案は採用しない。独立 scoped thread で pump した。
- unified engine と split control bridgeで probe/trace logic を複製する案は drift risk があるため、player側に narrow control-plane seamを additive に追加し、app adapterを backend generic 化した。
- callback halfへ control-plane accessor を追加する案は所有権分離を弱めるため採用しない。`SessionRoutingCallback` は `RoutingRt` のみを所有する。

evidence ledger 追加後の最終 prek は `prek-final.log` に記録し、exit 0 / all configured hooks Passed を確認した。
