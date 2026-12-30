# Synvelis で作業するとき

[開発・検証と完了条件](POLICIES.md) が正本。[製品の判断基準](README.md#design-principles) に沿って、壊れた境界から直す。他者の変更を残し、依頼外の履歴書き換えや他リポジトリの変更はしない。

- DAW 固有の判断は Synvelis、再利用可能な基盤は [Ruviform](https://github.com/scarecrow173/ruviform)。基盤の不具合を恒久的な二重実装で隠さない。
- 仕様を決めるときは、Synvelis 独自の部分を除き、[複数の既存 DAW を比較する](docs/product-decisions.md#既存-daw-の比較)。
- [音楽時間の型と単位](crates/synvelis-project/src/time.rs) を確認する。Tick の演算子はオーバーフローを検出しないため、境界では checked 演算を使う。
- PR 作成前・push 前に `mise run preflight`。未インストールなら CI プロファイルで固定の Rust・Node・Nextest を導入し、staged と worktree で同じファイルの内容が異なるときは揃えて再実行し、OS 固有の実測要件は従来どおり分ける。
- [mise タスク](mise.toml) から変更対象に絞って `mise run check <package>`、`mise run lint <package>`、`mise run test <package>`。GUI・実機・形式検証は [検証手順](.agents/skills/verify-synvelis/SKILL.md)。
- 未完の作業は [Issue](https://github.com/scarecrow173/synvelis/issues) へ。追跡対象は [入力検査](tools/document-locations.test.mjs) を参照。
