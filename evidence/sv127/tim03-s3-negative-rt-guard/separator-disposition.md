# mise test separator disposition (TIM-03 S3)

## canonical shape の結果

canonical command `mise run test synvelis-app --test tim03_l1_scheduled_negative -- --ignored --test-threads=1 --nocapture` は、S2 と同じく mise が `--` separator を剥がし、cargo が `--ignored` を unexpected argument として拒否した。test binary は起動していない。

- raw log: `lane-logs/lane27-negative-matrix-canonical.log`
- exit code: 1 (`lane-logs/lane27-negative-matrix-canonical.exit`)
- 実行された実コマンド: `cargo test --locked -p synvelis-app --test tim03_l1_scheduled_negative --ignored --test-threads=1 --nocapture`
- verdict: **InfrastructureFailure**(product Fail ではない。mise task 定義の separator 伝播問題)

## artifact semantic evidence の実行 shape

doubled-separator shape `mise run test synvelis-app --test tim03_l1_scheduled_negative -- -- --ignored --test-threads=1 --nocapture` を使い、mise が 1 つの `--` を剥がしても cargo へ separator が残ることを期待する。この shape で artifact matrix の semantic evidence を取得した場合、それは canonical lane verdict ではなく artifact semantic verdict にだけ使い、「補助証拠(canonical = mise)」と明記する。doubled-separator も失敗した場合は direct cargo fallback を同じ区別で記録する。

## mise.toml 非変更の理由

`mise.toml` は lease 内だが、新規 lane task 追加は generic lane 25〜27 の記録義務を消さない。S2 と同じ separator 問題の恒久修正は task 定義の意味変更を伴い、並行 Worker と共有する `mise.toml` への影響が大きいため、本 slice では追加・変更しない判断を design に記録した。
