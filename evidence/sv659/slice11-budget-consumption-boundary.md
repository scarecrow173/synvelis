# slice 11 GrantPolicy budget consumption boundary

Issue #659 の設計 §7.3 単位 (3) に対応し、budget 消費要求と store 内 counter 遷移の局所境界を定義する。

## 対象 seam

1. `stage_gate_action(stage, approval, preflight_budget_exhausted, grant)`
   - `DelegatedApply` の `Commit` だけが `ConsumeApplyUnit { grant }` を返す。
   - `RequestApply` は preflight の枯渇 snapshot で Deny/Permit を決めるが、消費要求は返さない。
   - 非 commit stage、`ApproveToApply`、`Suggest`、Deny 経路は消費要求を返さない。
2. `apply_consumption_transition(validity, epoch_ceiling, apply_budget, consumed, now, current_epoch)`
   - revoked、dead validity、epoch ceiling 超過、budget 枯渇では `None` を返す。
   - 成功時だけ `consumed + 1` を返す。実 store は同じ write lock 内でこの次値だけを commit する。

## 有限入力

- 消費要求: 8 stage × 3 approval × preflight 枯渇 bool の全 48 入力。
- store 遷移: revoked × 期限 `None/0/1/2` × epoch ceiling `None/0/1/2` × budget `None/0..=6` × consumed `0..=7` の有限射影。判定時刻と現在 epoch は 1 に固定し、inclusive 境界と dead/stale/exhausted の双方を含む。
- state machine: budget `None/0..=2` について 4 回の試行。finite budget は exact に飽和し、`None` は bounded 末尾まで進む。

## 独立 oracle

消費要求 harness は、48 入力の期待 action を test 側の真理値表として持ち、production helper の action と完全一致させる。store harness は、成功条件を validity・epoch・budget の関係から独立に再計算し、成功時の `next = consumed + 1`、拒否時の遷移なし、逐次実行の exact 飽和を検査する。production helper が返す結論 boolean を oracle へ渡さない。

## 公開 API 接続

`GrantPolicy::stage_gate` は `ConsumeApplyUnit` の場合だけ `try_consume_apply` を呼び、false を Permit に変換しない。公開接続 PT は spy/interfering store で消費呼出し回数と `consumed_applies` 差分を分けて観測する。失敗時は fresh read の record から revoked → expired → superseded → budget-exhausted fallback の順で理由を選ぶことを、spend 直前に状態を変える clock/store 注入で確認する。

## 明示的な対象外

`None` budget の全 `u64` にわたる飽和加算、durable journal との順序、project commit/revoke fence、crash・並行 commit、Recovery model、bind/serde/外部依存 conformance は対象外である。`Option<u64>` の `None` は無制限ではなく飽和上限の absence を意味するが、本 slice は bounded 到達のみを確認し、全責務を単一 pure proof の Pass で代替しない。
