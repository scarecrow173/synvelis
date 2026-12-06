# out-of-lease artifact disposition

## PC-C4 generated evidence

`mise run test-pc-c4-l1` は lane 24 の canonical command だが、テスト成功時に lease 外の次の tracked file を再生成する。

- `evidence/sv101/pc-c4-l1-rt-contract-clap.json`
- `evidence/sv101/pc-c4-l1-rt-contract-vst3.json`

Coordinator が明示した lease 拡張は次のみである。

- `evidence/sv127/tim03-s1-arbitrary-interior-scheduling/`
- `evidence/sv127/tim03-s2-scheduled-plan-install/`

したがって lane 24 の実行で PC-C4 JSON が更新されても、その tracked diff は TIM-03 S2 の evidence package に混入させず、`git restore` で元に戻す。lane 24 自体の verdict は raw log、exit code、開始/終了 HEAD に基づいて記録する。PC-C4 JSON の内容を current evidence として再利用も昇格もしない。

最終記録:

- restore 実施時刻(UTC): `2026-12-06T15:56:23.025536+00:00`
- restore 前 `git diff -- evidence/sv101/pc-c4-l1-rt-contract-clap.json evidence/sv101/pc-c4-l1-rt-contract-vst3.json` SHA-256: `c1b5b9997719f7911880d1e063c1ca1cc48870672446b9fac60fbc25d9693eb9`
- restore 後 tracked diff: なし（次項の最終 git status を参照）

lane 24 の raw log は evidence package に残るが、lease 外 JSON 自体は commit しない。

## round-3 restore

round-3 lane 24 (`r3lane24-test-pc-c4-l1`) も同じ lease 外 JSON を更新した。TIM-03 S2 evidence package には混入させず restore した。

- restore 実施時刻(UTC): `2026-12-06T17:22:04.859728+00:00`
- restore 前 status: ` M evidence/sv101/pc-c4-l1-rt-contract-clap.json;  M evidence/sv101/pc-c4-l1-rt-contract-vst3.json`
- restore 前 diff SHA-256: `3711d3b9cf9aa0036814474e196eb7e18ed4fb36c6087c95b5cdd400e935c48e`
- restore 後 status: `clean`
- 詳細記録: `round3-pc-c4-restore.json`
