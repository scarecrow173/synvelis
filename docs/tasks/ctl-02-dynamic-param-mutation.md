# CTL-02 動的変更の作業記録

[実装手順](../plans/ctl-02-dynamic-param-mutation.md) の対象は Issue `#122` の部分対応である。

- pin: `Cargo.lock` の 36 source 行を同じ SHA に更新。manifest と mise タスクは変更しない。
- control: failed scan の後にも旧 authority を使えず、対象 processor の待機中の書き込みを破棄する。
- 実 ABI: production composition の同じ接続で A → B → C を実行し、拒否、現行 token、対象と sibling の PCM を確認する。
- 検証: `mise run test synvelis-player --test ctl_02`、`mise run test-pc-c4-l1`、`mise run test-tim03-l1`。対象 crate 全体の検査と exit code は [証跡](../../evidence/sv122/dynamic-param-mutation.md) を参照。

docs index と merge 後の対象 SHA の CI 判定は Coordinator が統合時に行う。
