# sv28 ruviform pin 29ee7958 pin/lock evidence

- 記録日: 2026-12-04
- before pin: `c6d87d19167aa56f23d9eaa46f02e85f2faf1fa7`
- after pin: `29ee79587b4c80327e7a6532722a7a519a976c52`
- synvelis base: `bc61c936829b17678a24ac96cf26ae07f0c0001e`
- 実行コマンド: `mise exec -- cargo update -p ruviform-media-core --precise 29ee79587b4c80327e7a6532722a7a519a976c52`
- manifest 変更: なし。`Cargo.toml` / crate manifest は編集していない。

## lockfile 観測

| 項目 | before | after |
| --- | ---: | ---: |
| ruviform git source count | 36 | 36 |
| `c6d87d19167aa56f23d9eaa46f02e85f2faf1fa7` を含む source 行 | 36 | 0 |
| `29ee79587b4c80327e7a6532722a7a519a976c52` を含む source 行 | 0 | 36 |

`git diff --stat -- Cargo.lock` は `36 insertions / 36 deletions`。`git diff --unified=0` の実差分は 36 package の `source = "git+https://github.com/scarecrow173/ruviform.git#<sha>"` 行の SHA 置換だけだった。package added/removed/version changed は 0 件で、crates.io dependency drift はなかった。

## scoped update の出力

cargo は 36 件の ruviform package を `#c6d87d19` から `#29ee7958` へ更新し、`84 unchanged dependencies` を報告した。unscoped `cargo update` は実行していない。

## generated artifact 整合

`mise run sync-ui-deps` は `ui/vendor/ruviform` を `29ee79587b` で再生成し exit 0。`mise run check-ruviform-rev` は `resolved 29ee79587b4c80327e7a6532722a7a519a976c52 (36 lockfile sources, lockfile-primary, REV match)` で exit 0。`mise run build-ui` も exit 0 で frontend dist/manifest を再生成した。

これら generated artifact は gitignore 済みであり、commit 対象にしない。
