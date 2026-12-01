---
id: "TSPEC-4MrSfYq3cd2QwDpTxW76tH"
type: "test-spec"
status: "proposed"
title: "CTL-02 snapshot consumer の検証仕様"
created: "2026-12-01"
updated: "2026-12-01"
owners: ["scarecrow173"]
relations:
  verifies:
    - "docs/specs/ctl-02-param-snapshot-consumer.md"
    - "docs/designs/ctl-02-param-snapshot-consumer.md"
---

# CTL-02 snapshot consumer の検証仕様

| ケース | 判定条件 |
|---|---|
| 両 ABI の `test_gain` | `Gain` の ID 0、`AUTOMATABLE`、0–2、既定値 1。`ReadOnlyMeter` の ID 1、`READONLY`、0–1、既定値 1。初回／query は世代・revision `1/1`。 |
| 同一レイアウトの再走査 | 成功時は世代 1 のまま revision 2。active CLAP が拒否したときは `PluginFailed` と維持された publication を確認し Blocked とする。 |
| 拒否と正例 | readonly は `param_readonly`、未列挙 ID は `param_unknown`。拒否時 plan と binding を作らない。有効な A/B の `Gain` はそれぞれの target で観測し、誤配送を 0 とする。 |
| 消費側の lineage | 注入した publication で同名・別 ID に変化すると `param_removed`、元の ID が新世代に戻ると `param_capability_generation_mismatch`。旧 token で plan を更新しない。 |
| `test_dynamic_params` | 両 ABI の初期 ID 0/1 と `1/1` を production surface で照合。mutation や再 activation を代用しない。 |

負例の publication 注入は consumer の検証で、production lifecycle の動的変更や PCM negative matrix の代替ではない。
