# sv28 ruviform pin f4d1334e pin/lock evidence

- 記録日: 2026-11-30
- before pin: `36867defc8db395768ddf397bfe746466dcb8542`
- after pin: `f4d1334ef22af7b9781b27166c763512e8b1f44c`
- synvelis base: `ba8d0984ff0d36d75fc289816c8944ae6d05a7e2`
- 実行コマンド: `mise exec -- cargo update -p ruviform-media-core --precise f4d1334ef22af7b9781b27166c763512e8b1f44c`
- manifest 変更: なし。`Cargo.toml` / crate manifest は編集していない。

## lockfile 観測

| 項目 | before | after |
| --- | ---: | ---: |
| ruviform git source count | 36 | 36 |
| `36867defc8db395768ddf397bfe746466dcb8542` を含む source 行 | 36 | 0 |
| `f4d1334ef22af7b9781b27166c763512e8b1f44c` を含む source 行 | 0 | 36 |

`git diff --stat -- Cargo.lock` は `36 insertions / 36 deletions`。`git diff --unified=0` の実差分は 36 package の `source = "git+https://github.com/scarecrow173/ruviform.git#<sha>"` 行の SHA 置換だけだった。package version、checksum、crates.io dependency、無関係な git dependency の追加・更新はなかった。

## scoped update の出力

cargo は 36 件の ruviform package を `#36867def` から `#f4d1334e` へ更新し、`78 unchanged dependencies` を報告した。unscoped `cargo update` は実行していない。

## generated artifact 整合

`mise run sync-ui-deps` は `ui/vendor/ruviform` を `f4d1334ef2` で再生成し exit 0。`mise run build-ui` は frontend dist と manifest を再生成し exit 0。`mise run check-ruviform-rev` と `mise exec -- node tools/check-ruviform-rev.mjs --require-vendor` はいずれも `resolved f4d1334ef22af7b9781b27166c763512e8b1f44c (36 lockfile sources, lockfile-primary, REV match)` で exit 0。frontend manifest host も同じ SHA だった。

これら generated artifact は gitignore 済みであり、commit 対象にしない。
