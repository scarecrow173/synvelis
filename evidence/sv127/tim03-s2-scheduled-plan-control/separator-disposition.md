# lane 25/26 mise separator disposition

## 観測

round-2 の canonical ledger に記録した documented-shape は次である。

```text
mise run test synvelis-app --test tim03_l1_arbitrary_interior_scheduling -- --ignored --test-threads=1 --nocapture
mise run test synvelis-app --test tim03_l1_scheduled_plan_install -- --ignored --test-threads=1 --nocapture
```

この shape では、mise の task argument forwarding を通した後に cargo へ test binary 用の `--` separator が伝わらず、cargo が `--ignored` を cargo 自身の引数として解釈して `error: unexpected argument '--ignored' found` で終了する。これは製品コードの失敗ではなく、起動 shape と mise/cargo separator 契約の不一致による InfrastructureFailure と分類する。

## 採用した execution shape

同一の mise task entrypoint を使い、cargo 側 separator を残す corrected shape を実行した。

```text
mise run test synvelis-app --test tim03_l1_arbitrary_interior_scheduling -- -- --ignored --test-threads=1 --nocapture
mise run test synvelis-app --test tim03_l1_scheduled_plan_install -- -- --ignored --test-threads=1 --nocapture
```

この corrected shape は canonical な `mise run test` task の実行であり、direct cargo fallback とは区別する。documented-shape の失敗 raw log と corrected-shape の成功 raw log の両方を lane ledger に記録し、失敗を隠さない。

## verdict への影響

- lane 25/26 の product verdict は corrected mise separator invocation の exit code と artifact JSONL validation を根拠にする。
- documented-shape の失敗は product failure ではなく InfrastructureFailure として残す。
- direct cargo が実行された場合でも canonical verdict には用いず、補助証拠としてだけ扱う。

## 恒久対応

mise task 側に artifact lane 専用 task を追加するか、`mise run test` の separator forwarding 契約を明文化するのが望ましい。ただしこれは verification tooling/spec の改善であり、TIM-03 S2 の製品実装変更ではないため、この PR では設計実装ファイルを変更せず disposition の記録に留める。
