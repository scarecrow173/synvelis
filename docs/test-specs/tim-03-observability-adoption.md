# TIM-03 observability adoption テスト仕様

## fault isolation

`mise run test-tim03-fault-isolation` は production composition・project automation・real L1 fixture を使う。direct endpoint injection、runner bypass、caller-supplied transport info は使わない。

- `error`: production control drain の outcome 内に、fault processor・`Observed` provenance・`ProcessStatus::Error` を持つ outcome があること。
- VST3 `bad_time`: fault processor・`Observed` provenance・`Continue`・`ProcessResult::TAIL_INFINITE` を持つ outcome があること。
- CLAP `bad_time`: 既存の output event drain evidence を維持しつつ、process outcome と loss bracket を併記する。
- いずれも fallback `Continue` を plugin success にしない。loss bracket を evidence に残す。

## stateful boundary / detach receipt

`mise run test-tim03-stateful-boundary` の lifecycle row は次を確認する。

1. live endpoint token の receipt が `Unobserved(ReturnPending)`。
2. host_run を変えた token が `Unknown(ForeignToken)`。
3. generation retire 後の receipt が `Success` または `Failure(_)` に閉じる。現行観測では `Failure(DestroyedBeforeReturn)`。
4. finalize 後も同じ typed status が返る。
5. reattach token が slot を再利用しても instance generation/attach sequence で区別される。

query/finalize は非 RT control/lifecycle plane のみで行う。

## capability matrix

`mise run test-tim03-capability-matrix` は 2 ABI × 12 row を出力する。期待分布は各 ABI Pass 5 / Unsupported 5 / Unknown 1 / NotRun 1。`matrix.jsonl` は test transcript から `extract-matrix.mjs` で抽出し、手編集しない。zero test・全 ignored/skip・artifact hash mismatch は Pass にしない。

## canonical verification

canonical は dispatch spec の 17 件の mise task/prek lane とする。cargo 直接実行は補助証拠であり canonical Pass の代替にしない。実行結果は `evidence/sv127/tim03-observability-adoption/canonical-logs/results.json` に記録する。
