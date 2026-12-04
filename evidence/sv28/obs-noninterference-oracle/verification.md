# SV28 OBS non-interference oracle verification

- Base at work start: `dc932999f0a6c55d7b5a60a92be02afd26bef188`
- Final base merged before verification: `b9ddba04b1a4d87b9d8f149e31d91559aedac625`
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
| `mise run test-rt` | 保留 | NotRun | 実行結果確定後に更新 |
| `mise exec -- prek run --all-files` | 0 | Pass | 全 hook pass |

`summary.jsonl` が machine-readable evidence。PCM media 40000 bytes、journal 1361 bytes、project snapshot 6075 bytes が 3 状態で一致。commit は source/take/clip 各 1、recoverable 0、`Applied { revision: 8 }`、reload project/revision 一致。RT allocation/deallocation は OFF/scoped/degraded いずれも 0。sentinel secret/path/PCM は stdout/stderr capture と scoped file sink に出なかった。

Non-claims: GUI-L2/EXT-L3、physical device、real plugin、macOS/Linux runtime、exact tuple、consumer-verify workflow 置換は NotRun/Deferred。Issue #28 は close しない。
