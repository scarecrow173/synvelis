# SV28 OBS non-interference oracle verification

- Base at work start: `dc932999f0a6c55d7b5a60a92be02afd26bef188`
- Final base merged before verification: `b9ddba04b1a4d87b9d8f149e31d91559aedac625`
- Implementation head SHA at first push: `90fd37f2cfedd08c7ed099bfeb8217ce624da7ad`
- Documentation-sync note: commit SHA は内容に依存するため、evidence file 自身へ最終 documentation commit の SHA を自己参照として埋め込むことはできない。最終 branch head は PR 本文と worker_done 報告で特定する
- OS/Arch: Windows x86_64 / rustc 1.99.1
- ruviform resolved rev: `29ee79587b4c80327e7a6532722a7a519a976c52`（pin 変更なし）

| Command | Exit | Classification | Note |
| --- | ---: | --- | --- |
| `mise run fmt-check` | 1 | InfrastructureFailure | `cargo fmt --all` が workspace 全 file を 1 つの rustfmt コマンドへ連結し Windows command line 上限で `os error 206`。lease 外の `mise.toml` 修正はしない。補助証拠 `mise exec -- rustfmt --edition 2024 crates/synvelis-app/tests/obs_noninterference.rs` は exit 0 |
| `mise run check synvelis-app` | 0 | Pass | merge 後 |
| `mise run lint synvelis-app` | 0 | Pass | merge 後 |
| `mise run test synvelis-app --test obs_noninterference` | 0 | Pass | 1 passed |
| `mise run test synvelis-app --test obs_noninterference -- -- --nocapture` | 0 | Pass | mise raw_args forwarding のため repo 先例どおり separator 重複。single `--` では cargo へ `--` が届かない |
| `mise run test synvelis-app --test logging` | 0 | Pass | 非回帰 |
| `mise run test synvelis-recording --test rf628_oracle` | 0 | Pass | 11 passed |
| `mise run test synvelis-recording --test rf628_oracle_rt_alloc` | 0 | Pass | 1 passed |
| `mise run test-rt` | 0 | Pass | 前回報告時点では実行中だったが、同一 source contents で起動済みの process が後に完了。documentation-only 修正では再実行していない |
| `mise exec -- prek run --all-files` | 0 | Pass | 全 hook pass |

## pstack Verification

| 分類 | 結果 | 記録 |
| --- | --- | --- |
| Runtime Verification | Pass | 実行済み headless canonical lane は `check synvelis-app`、`lint synvelis-app`、`test synvelis-app --test obs_noninterference`、`logging`、rf628 oracle 2 件、`test-rt`、`prek` が exit 0。`fmt-check` は Pass/Fail ではなく Windows command line length による InfrastructureFailure として区別する |
| Formal Verification | NotRun | 本 slice は test oracle と documentation/evidence の追加で、formal proof target となる production model・state machine・証明済み contract を変更していない。slice 固有の formal proof lane も指定されていない |
| session subagent review | NotRun | Dispatch 条件が helper worker/sub-dispatch を認めず、本 slice は単一 worker で実施した。独立 session subagent review は実施していない |

`verification.jsonl` は上記分類の machine-readable 写しである。`summary.jsonl` は oracle case ごとの expected/observed を保持する。

`summary.jsonl` が oracle case の machine-readable evidence。PCM media 40000 bytes、journal 1361 bytes、project snapshot 6075 bytes が 3 状態で一致。commit は source/take/clip 各 1、recoverable 0、`Applied { revision: 8 }`、reload project/revision 一致。RT allocation/deallocation は OFF/scoped/degraded いずれも 0。sentinel secret/path/PCM は stdout/stderr capture と scoped file sink に出なかった。

Non-claims: GUI-L2/EXT-L3、physical device、real plugin、macOS/Linux runtime、exact tuple、consumer-verify workflow 置換は NotRun/Deferred。Issue #28 は close しない。
