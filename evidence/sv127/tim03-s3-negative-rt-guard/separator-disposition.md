# mise test separator disposition (TIM-03 S3)

## canonical shape の結果

canonical command `mise run test synvelis-app --test tim03_l1_scheduled_negative -- --ignored --test-threads=1 --nocapture` は、S2 と同じく mise が `--` separator を剥がし、cargo が `--ignored` を unexpected argument として拒否した。test binary は起動していない。

- raw log: `lane-logs/lane27-negative-matrix-canonical.log`
- exit code: 1 (`lane-logs/lane27-negative-matrix-canonical.exit`)
- 実行された実コマンド: `cargo test --locked -p synvelis-app --test tim03_l1_scheduled_negative --ignored --test-threads=1 --nocapture`
- verdict: **InfrastructureFailure**(product Fail ではない。mise task 定義の separator 伝播問題)

## artifact semantic evidence の実行 shape

lane27 negative matrix の現行 semantic evidence は **direct cargo shape** `cargo test --locked -p synvelis-app --test tim03_l1_scheduled_negative -- --ignored --test-threads=1 --nocapture` で取得した(round-6 measurement HEAD `443b10cd`、exit 0)。doubled-separator mise shape `mise run test synvelis-app --test tim03_l1_scheduled_negative -- -- --ignored ...` も round-5 で試行しており、当時の HEAD `e65c8193` で exit 0 を確認している — つまり両 shape とも補助証拠として機能するが、現行 rows を生成した実行 shape は direct cargo である。lane25/26(S1/S2 matrix)の aux は doubled-separator mise shape で実行しており、lane ごとに補助 shape が異なるため ledger の各行に実コマンドを記録する。いずれの shape も canonical lane verdict ではなく artifact semantic verdict にだけ使い、canonical は InfrastructureFailure のまま正直に記録する。

## mise.toml 非変更の理由

`mise.toml` は lease 内だが、新規 lane task 追加は generic lane 25〜27 の記録義務を消さない。S2 と同じ separator 問題の恒久修正は task 定義の意味変更を伴い、並行 Worker と共有する `mise.toml` への影響が大きいため、本 slice では追加・変更しない判断を design に記録した。
