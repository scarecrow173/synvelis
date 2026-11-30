# pin/lock evidence — ruviform `36867def`

## freeze / base 再測定

| item | value |
| --- | --- |
| freeze checked at | 2026-11-30T04:00Z前後（Worker 開始時） |
| ruviform main | `36867defc8db395768ddf397bfe746466dcb8542` |
| freeze method | `git ls-remote https://github.com/scarecrow173/ruviform.git refs/heads/main` |
| synvelis `origin/main` | `3cf745e0605e8cd25826f28a04dad51f75cf37b0` |
| Spec記載 base snapshot | `5f8e6a271870344f186e9b0de958c035f6a8b3eb`（dispatch時点で進行済み） |
| open PR | なし（freeze時 `gh pr list --state open` が `[]`） |
| remote branch collision | `chore/28-ruviform-pin-36867def-new` なし |

## Cargo.lock scoped update

| item | before | after |
| --- | --- | --- |
| ruviform resolved SHA | `ef848f5c12a7b31a86c4c8a7196c22a1517a1f11` | `36867defc8db395768ddf397bfe746466dcb8542` |
| ruviform lock sources | 36 | 36 |
| unique ruviform SHA count | 1 | 1 |
| ruviform packages | 36 | 36 |

実行コマンド（補助証拠。canonical = mise）:

```sh
mise exec -- cargo update -p ruviform-media-core --precise 36867defc8db395768ddf397bfe746466dcb8542
```

`Cargo.lock` diff は 36 insertion / 36 deletion で、ruviform git source の SHA 置換だけだった。package name/version の追加削除、crates.io dependency drift、無関係 git dependency drift はない。`Cargo.toml` は変更していない。

## vendor / frontend generated sync

`mise run sync-ui-deps` により `ui/vendor/ruviform/REV` は `36867defc8db395768ddf397bfe746466dcb8542` へ同期された。`ui/vendor/ruviform/` と `crates/synvelis-app/frontend/dist/` は gitignore 済み生成物で commit しない。最終的な build/manifest 結果は canonical lane の記録を参照する。

## frontend dist manifest

`mise run build-ui` 後の `crates/synvelis-app/frontend/dist/synvelis-assets.json` は `host = 36867defc8db395768ddf397bfe746466dcb8542` で、`check-ruviform-rev` / `--require-vendor` が manifest を含めて exit 0 だった。dist は ignored generated artifact であり commit しない。
