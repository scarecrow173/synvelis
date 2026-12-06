# evidence SHA chain

## measurement SHA の遷移

| SHA | 役割 | disposition |
| --- | --- | --- |
| `44fcd7c9f6b2925bedfba0f775066254b321d089` | 初期に commit されていた S1/S2 JSONL の `synvelis_sha` | stale。round-2 の current-head evidence としては採用しない。 |
| `c2e04a6f5010f83f918e087e9de5ee5d5334093e` | round-2 初回 HEAD / main merge 前の再測定 SHA | `origin/main` 取り込みにより superseded。raw log は `lane-logs/superseded-c2e04a6/` に保全するが、current verdict には使わない。 |
| `df38545fbd1755dbb6cc64810aa492a338d78a7f` | `origin/main` `a83479559b05b3596395ddcbbee404799eee709a` 取り込み後の measurement HEAD | round-2 の current measurement HEAD。post-merge lane raw log と再生成 JSONL の基準。 |

## 最終 HEAD との関係

artifact JSONL は test 実行時点の working tree HEAD を `synvelis_sha` として記録する。evidence/docs commit によって最終 branch HEAD が measurement HEAD より進む場合、その差分が measurement surface（`crates/`、`Cargo.toml`、`Cargo.lock`、`mise.toml`、`mise.ci.toml`、`.github/workflows/`、`ui/vendor/ruviform`）を変更しないことを git diff で確認し、このファイルへ記録する。evidence 自身や verification tooling のみの差分で製品測定面が変わらない限り、全 lane を evidence-only commit のためだけに再実行しない。

最終確認コマンドと結果:

```text
git diff --name-only df38545fbd1755dbb6cc64810aa492a338d78a7f -- crates Cargo.toml Cargo.lock mise.toml mise.ci.toml .github/workflows ui/vendor/ruviform
```

結果: `empty`。evidence/docs/verification tooling の追加によって最終 HEAD は進むが、measurement surface は `df38545fbd1755dbb6cc64810aa492a338d78a7f` から変更されていない。
