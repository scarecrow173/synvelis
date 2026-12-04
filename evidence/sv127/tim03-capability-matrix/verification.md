# TIM-03 capability matrix verification note

検証対象は origin/main `dc932999f0a6c55d7b5a60a92be02afd26bef188` を取り込んだ本 slice の working tree である。matrix row の生成に使った Rust コード SHA は `dc932999f0a6c55d7b5a60a92be02afd26bef188`（未コミット差分を含む作業ツリー）であり、この記録と `matrix.jsonl` をコミットする evidence/docs コミットは測定対象の Rust コードを変更しない。以下は Windows x86_64 のローカル検証であり、Issue 全体や製品受入の判定ではない。統合検証は merge 後の対象 SHA に対する必須 CI 証拠で行う。

## 結果

`mise run test-tim03-capability-matrix` は exit 0、2 passed で完了し、`extract-matrix.mjs` も exit 0 で 24 row を `matrix.jsonl` へ抽出した。各 ABI は Pass 5 / Unsupported 5 / Unknown 1 / NotRun 1 である。前回 matrix からの主な差分は次の通りである。

- `full-fault-matrix`: Unsupported → Pass。pinned ruviform `29ee79587b4c80327e7a6532722a7a519a976c52` の rf#1129/#1133 process outcome provenance を production control drain で消費し、両 ABI の `error` は `Observed` provenance の `ProcessStatus::Error`、VST3 `bad_time` は `Observed` provenance の `ProcessResult::TAIL_INFINITE` を dedicated fault-isolation lane で実測した。fallback `Continue` を成功に丸めていない。
- `object-detach-receipt`: Unsupported → Pass。stateful boundary lane が rf#1131/#1138 の token/receipt/finalize/foreign/reattach identity を区別した。現行 production lifecycle では retire 後 status は `Failure(DestroyedBeforeReturn)` であり、成功へ丸めず typed evidence として記録した。
- `note_off/release`: rf#1127 は pin 済みである。ただし現行 fixture は note-off が 24,000 frames 後、onset 測定窓は 1,280 frames のため release PCM evidence は主張しない。理由は『rf#1127 未 pin』ではなく consumer/test oracle の測定窓境界である。

RF#628 統合後の measured cell は従来通りである。

- `gain-single-offset-100`: 両 ABI で Pass / `FrameAccurateEvents`。
- `instrument-timing`: 両 ABI で Pass / `FrameAccurateEvents`。onset output frame 612、first sample ちょうど -1.0、`caller_supplied_transport_info == false`、`direct_endpoint_injection == false`。
- `fault-timing`: automation ledger の media frame 640、transport anchor 512、`call_start=1024`、`frame_offset=128`、expected physical frame 1152 に基づく Pass。

production scan/registry、same-window multi-event、same-instant duplicate、same-plugin simultaneous ordering、arbitrary interior command、stateful timing、GUI/EXT-L3/3OS/AudioLens cross-consumer は Pass と主張していない。

## canonical verification（matrix lane）

| コマンド | exit | 結果 |
| --- | ---: | --- |
| `mise run test-tim03-capability-matrix` | 0 | 2 passed / 0 failed。24 row 出力。 |
| `mise exec -- node evidence/sv127/tim03-capability-matrix/extract-matrix.mjs <transcript> 0 dc932999f0a6c55d7b5a60a92be02afd26bef188 evidence/sv127/tim03-capability-matrix/matrix.jsonl` | 0 | 行数、verdict 分布、RF#628 provenance、onset、non-injection、detach/full-fault row を照合。 |

slice 全体の 17 件 canonical verification は `evidence/sv127/tim03-observability-adoption/verification.md` を正本とする。workspace `mise run fmt-check` は Windows path length OS error 206 で起動失敗する既知の環境制約があり、製品 Fail とは分けて InfrastructureFailure として記録する。補助証拠として scoped `cargo fmt -p synvelis-player -p synvelis-app` は exit 0。
