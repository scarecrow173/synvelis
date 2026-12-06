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
