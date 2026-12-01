# RFDP fixture の列挙面

補助証拠（canonical = mise）：候補 pin の DLL を `mise exec -- cargo build --locked -p ruviform-plugin-test-vst3 -p ruviform-plugin-test-clap` でビルドした。修正前の `mise exec -- cargo test --locked -p synvelis-app --test tim03_real_abi_process_oracle -- --nocapture` は exit 101（0 passed、2 failed、0 ignored）。両形式とも `tim03_real_abi_process_oracle.rs` の件数の等値比較で停止した。

| ABI | 旧期待値 | 実測 | スキャンの descriptor 名 |
| --- | ---: | ---: | --- |
| VST3 | 7 | 8 | `test_gain`, `test_fault`, `test_editor`, `test_stateful`, `test_instrument`, `test_spawn_fail`, `test_stateful_single`, `test_dynamic_params` |
| CLAP | 6 | 7 | `test_gain`, `test_fault`, `test_stateful`, `test_instrument`, `test_editor`, `test_spawn_fail`, `test_dynamic_params` |

一覧は同じ target の canonical TIM-04 実 ABI で観測した。[VST3 スキャン](sv28-ruviform-pin-4ad7e1e1-tim04-real-abi/vst3-scan.jsonl) と [CLAP スキャン](sv28-ruviform-pin-4ad7e1e1-tim04-real-abi/clap-scan.jsonl) に ID、version、artifact SHA-256 を記録した。

L0 oracle の期待件数を 8/7 に更新した。gain ID、bus table、endpoint refusal、routing fault の判定は維持した。`common/tim03_l1.rs` では名前で fixture を選び件数を判定しないため、変更していない。

同じ補助コマンドで修正後を再実行し、exit 0（2 passed、0 failed、0 ignored）を確認した。VST3/CLAP とも同じ SHA-256 の DLL をロードし、scan、Processing までの lifecycle、`EndpointUnavailable`、`Unavailable`、`PluginUnavailable` を確認した。L0 での PCM processing は従来どおり `NotRun`。その判定は TIM-03 L1 の独立経路に委ねる。
