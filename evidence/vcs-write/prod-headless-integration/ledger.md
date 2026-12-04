# VCSW-FAULT-06-PROD-HEADLESS — production headless RT integration

## 対象と範囲

- Synvelis SHA: `8d42239f1e36061d7b7e9d85db6dd2468553fd8e`（`origin/main` `e0436c6d802496f2081dbc65246cc04069627670` 上の S4 commit）
- Ruviform SHA (`Cargo.lock`): `29ee79587b4c80327e7a6532722a7a519a976c52`
- OS: Microsoft Windows NT 10.0.26300.0, arch X64
- slice: synvelis#760 S4。S2 session merge seam と S3 app adapter split を同一 production `ProjectSession` に接続し、headless の write/merge × RT callback 統合を判定する。
- `VCSW-FAULT-06-OS-AUDIO`、GUI、3OS、EXT-L3 はこの ledger で Pass にしない。

## 型・所有権境界

この slice は製品コードを変更しない。S1/S2/S3 が確立した公開 seamだけを使う。

- `compose_split_routing_engine` は production composition と同じ session→engine 接続を作り、`SessionRoutingControl` を現在の `ProjectSession` の `EnginePort` として attach する。
- `SessionRoutingControl = SessionRoutingEngine<ProbeTraceControlBridge>` は `Rc<RefCell<_>>` を内部に持つ非 RT / 非 Send control ownerである。session revision notification、prepare/publish、prefetch、activation polling、Undo 後の再 notification を write/control thread 側だけで実行する。
- `SessionRoutingCallback` の所有状態は S1 `RoutingRt` だけである。Project、ProjectSession、merge、journal、mutex、blocking I/O、processor host、control planeを型上持たない。callback halfを `std::thread::spawn` へ move でき、join まで成功したことが unsafe を使わない Send 境界の実行証拠である。新しい `unsafe impl Send` は追加していない。
- write/merge は `ProjectSession::apply_merge_resolution` を通る。test の `PendingGate` は writer thread 内の `ApplyJournal` oracle であり、journal `Pending` の inner store 後に terminal write へ進まず、callback 測定窓の完了だけを待つ。production code や session/merge semantic は変更していない。
- RT thread と writer threadの間にある atomic flag は test orchestration の観測同期だけであり、Project/session/merge/journal state ではない。RT thread はそれらの domain object を受け取らない。
- input boundary / `input_writer` oracle は、external input feed を持つ production graph をこの composition で構成できないため NotRun のままである。ここで使う published `device_input` は device 出力方向の master boundary metadata であり、外部入力 feed evidence ではない。

## allocator 測定窓の境界

`vcs_w06_prod_headless_rt` は test binary の global allocator を `stats_alloc::INSTRUMENTED_SYSTEM` にする。PCM capture bufferと callback thread の起動は測定前、warm-up 8 block も測定前である。測定窓は journal `Pending` 観測後の 64 block だけであり、window 中の writer thread は heap を触らない `yield_now` gate、main thread は write worker join で待機する。したがって差分は process-global counter だが、test orchestration による既知の非 RT allocation を窓の外に置いた callback 測定 evidence である。teardown / join / assertion は窓に含めない。

## 観測 evidence

canonical command: `mise run test synvelis-app --test vcs_w06_prod_headless_rt -- -- --nocapture`（exit 0）

```text
VCSW-FAULT-06-PROD-HEADLESS composition=compose_split_routing_engine session=same-project-session rt_owner=SessionRoutingCallback write_worker=joined callback_worker=joined journal_pending=1 journal=Applied callback_blocks=72 measured_pending_blocks=64 frames=18432 alloc_delta={allocations:0,reallocations:0,deallocations:0,bytes_allocated:0,bytes_deallocated:0,bytes_reallocated:0} pcm=fixture-sample-oracle activation=Active revision=5->6 undo_revision=7 live=theirs undo=ours prefetch_pushed=73
```

| oracle | 結果 | evidence |
| --- | --- | --- |
| production-faithful composition | Pass | `compose_split_routing_engine` が同一 `ProjectSession` に split control を attach。session setup revision 1〜5 が control graph build に反映され、`last_prepare_error=None` |
| write/merge worker | Pass | `ProjectSession::apply_merge_resolution` を実行した worker が join で完了。outcome=`Applied` |
| journal Pending/in-progress overlap | Pass | `PendingGate` が journal `Pending` を 1 回記録し、callback の 64 measured block 完了まで terminal write を保留 |
| callback progress | Pass | warm-up 8 block + measured 64 block = 72 block / 18432 frame を連続処理し、callback worker join |
| independent PCM oracle | Pass | 2 channel × 18432 frame すべてを `fixture_sample_f32(channel, frame)` と exact equality で照合。engine 内部成功表示は使わない |
| callback allocator delta | Pass | measured 64 block で allocations/reallocations/deallocations/bytes_allocated/bytes_deallocated/bytes_reallocated がすべて 0 |
| activation | Pass | publish generation と同じ generation の `Active` receipt |
| merge Live/revision/Undo | Pass | merge 後 Live=`theirs`、revision 5→6、journal terminal `Applied`、effects `live_applied=true` / `single_undo_step=true`、一度の Undo で Live=`ours` / revision 7 |
| control notification after merge/Undo | Pass | `graph_builds >= 6`、Undo notification 後の `last_built_revision=7` |
| input boundary / `input_writer` | NotRun | external input feed production graph を構成できない |
| OS audio / EXT-L3 | NotRun | headless `RtRuntime::process`。OS device callback ではない |
| GUI | NotRun | headless composition |
| 3OS | NotRun locally | Windows OS-L1 のみ。macOS/Linux は merge 後対象 SHA の CI evidence |

## 残る制限（Pass とみなさない）

- この slice は desktop bin / GUI runtime を split callback owner へ切り替えない。`attach_split_routing_control` により legacy caller-driven `routing_engine` handle は clear され、その handle を要求する app convenience は split composition では利用できないままである。S4 で必要な session notification、write/merge、publish/prefetch/activation、plugin report drain、editor host は split control へ接続済みである。
- per-block control observation / transport window / loop discontinuity declaration は split callback path に未配線である。S3 ledger が記録した制限を Pass に転用しない。
- external input feed、live MIDI input pumping、OS audio device endpoint、GUI、3OS、EXT-L3 は未実施である。

## Required / NotRun / Unsupported matrix

| case / lane | 状態 | 理由 / 後続 |
| --- | --- | --- |
| VCSW-FAULT-06-PROD-HEADLESS | Pass (Windows OS-L1 headless) | 上記 independent oracle。OS audio evidence ではない |
| VCSW-FAULT-06-OS-AUDIO | Required / NotRun | S5。本番 OS audio device または仮想 Endpoint 駆動が必要 |
| input boundary / `input_writer` | NotRun | external input feed production graph を構成できない |
| GUI-L2 | NotRun | この slice は headless test composition |
| EXT-L3 | NotRun | OS audio/external manual evidence 未実施 |
| macOS/Linux OS-L1 | NotRun locally | Windows 1OS のみ。merge 後対象 SHA の CI evidence で確認 |
| `mise run fmt-check` | Unsupported locally | Windows command length `os error 206`。package-scoped rustfmt checkは Pass |

## 実行コマンド（post-main local evidence）

| command | log | exit | status |
| --- | --- | ---: | --- |
| `mise run fmt-check` | `fmt.log` | 1 | Unsupported locally (`os error 206`) |
| `mise exec -- cargo fmt -p synvelis-app -- --check` | `fmt-package.log` | 0 | Pass（補助証拠: canonical = `mise run fmt-check`） |
| `mise run check synvelis-app` | `check-app.log` | 0 | Pass |
| `mise run lint synvelis-app` | `lint-app.log` | 0 | Pass |
| `mise run test synvelis-app` | `test-app.log` | 0 | Pass（82 targets, 554 passed / 0 failed / 47 ignored） |
| `mise run test synvelis-app --test vcs_w06_prod_headless_rt -- -- --nocapture` | `prod-headless.log` | 0 | Pass（1 passed） |
| `mise run test synvelis-app --test vcs_w06_app_rt_split -- -- --nocapture` | `app-rt-split.log` | 0 | Pass（1 passed） |
| `mise run test synvelis-app --test sf03_session_engine -- -- --nocapture` | `sf03-session-engine.log` | 0 | Pass（5 passed） |
| `mise run test synvelis-player --test vcs_w06_rt_split -- -- --nocapture` | `player-rt-split.log` | 0 | Pass（1 passed） |
| `mise run test synvelis-player --test vcs_w06_rt -- -- --nocapture` | `player-rt.log` | 0 | Pass（1 passed） |
| `mise run test synvelis-workspace --test vcs_w06_session_merge -- -- --nocapture` | `workspace-session-merge.log` | 0 | Pass（7 passed） |
| `mise run test synvelis-workspace --test vcs_w06_composition -- -- --nocapture` | `workspace-composition.log` | 0 | Pass（3 passed） |
| `mise run test-rt` | `test-rt.log` | 0 | Pass（385 targets, 191 passed / 0 failed / 14 ignored / 3805 filtered） |
| `mise exec -- prek run --all-files` | `prek.log` | 0 | Pass |
| `mise exec -- prek run --all-files`（ledger 追加後） | `prek-final.log` | 0 | Pass |

`checks.json` に各 command の対象 SHA・OS・arch・開始/終了時刻・exit code・log を記録する。`run.ps1` が同じ手順を再実行する。

## 判断した代替案

- `unsafe impl Send` や control half の共有で callback thread を作る案は、非 RT ownership と Send 境界を壊すため採用しない。
- write/merge を test-only controller 直通で行う案は S2 session seam の production integration にならないため採用しない。`ProjectSession::apply_merge_resolution` を使った。
- journal Pending の代わりに単なる sleep で overlap を期待する案は timing evidence にならないため採用しない。`ApplyJournal` gate が Pending inner store 後に terminal write を確実に保留した。
- callback 内部の成功表示だけを PCM evidence にする案は独立 oracle にならないため採用しない。fixture sample law と全 sample を照合した。
- OS audio device をこの slice の evidence に見せかける案は EXT-L3 契約に反するため採用しない。`VCSW-FAULT-06-OS-AUDIO` は Required / NotRun のままである。
