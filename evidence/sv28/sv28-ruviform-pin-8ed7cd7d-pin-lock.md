# sv28 ruviform pin 8ed7cd7d pin/lock evidence

- 記録日: 2026-12-05
- before pin: `29ee79587b4c80327e7a6532722a7a519a976c52`
- after pin: `8ed7cd7dd8e5e42eb43fe9bc280ed77f1eabd677`
- synvelis base: `031cbc46cecb26fe9927901fd656f7ddf4eccbcb`
- 実行コマンド: `mise exec -- cargo update -p ruviform-media-core --precise 8ed7cd7dd8e5e42eb43fe9bc280ed77f1eabd677`
- manifest 変更: なし。`Cargo.toml` / crate manifest は編集していない。
- unscoped update: 実行していない。

## lockfile 観測

| 項目 | before | after |
| --- | ---: | ---: |
| ruviform git source count | 36 | 36 |
| `29ee79587b4c80327e7a6532722a7a519a976c52` を含む source 行 | 36 | 0 |
| `8ed7cd7dd8e5e42eb43fe9bc280ed77f1eabd677` を含む source 行 | 0 | 36 |
| ruviform package count | 36 | 36 |

`git diff --stat -- Cargo.lock` は `36 insertions / 36 deletions`。`git diff --unified=3 -- Cargo.lock` の実差分は 36 package の `source = "git+https://github.com/scarecrow173/ruviform.git#<sha>"` 行の SHA 置換だけだった。package version、checksum、crates.io dependency、無関係な git dependency の追加・更新はなかった。ruviform upstream `Cargo.lock` で追加された `ruviform-io-wav` の dev-dependency 記録は、dependency の dev-dependency なので Synvelis lock の transitive dependency drift には現れなかった。

## scoped update の出力

cargo は 36 件の ruviform package を `#29ee7958` から `#8ed7cd7d` へ更新し、`note: pass --verbose to see 88 unchanged dependencies behind latest` を報告した。`Updating crates.io index` と `Updating git repository https://github.com/scarecrow173/gpui` の出力は index/repository cache の更新であり、`Cargo.lock` には gpui や crates.io の差分が残らなかった。

## generated artifact 整合

`mise run sync-ui-deps` は `ui/vendor/ruviform` を `8ed7cd7dd8` で再生成し exit 0。`mise run build-ui` は frontend dist と manifest を再生成し exit 0。`mise run check-ruviform-rev` は `resolved 8ed7cd7dd8e5e42eb43fe9bc280ed77f1eabd677 (36 lockfile sources, lockfile-primary, REV match)` で exit 0。詳細な lane 実行環境と再実行記録は `sv28-ruviform-pin-8ed7cd7d-validation-summary.md` と `sv28-ruviform-pin-8ed7cd7d-canonical-validation.tsv` に記録する。

これら generated artifact は gitignore 済みであり、commit 対象にしない。

## post-target drift

最終確認時点で ruviform upstream main は `46d2d1a646c73548bc8d131032f49d00cabd91b7` へ進んでいた。`8ed7cd7d..46d2d1a6` は `46d2d1a6 ci(consumer-verify): Synvelis OBS非干渉oracleをcanonical wiringへ接続 (#1195)` 1 commit で、`crates/` 配下の source 差分は 0 だった。変更は `.github/workflows/consumer-verify.yml`、workflow contract test、rf#281 docs/evidence に限られる。Coordinator 確認により、pin 対象は crate source であり consumer への意味的影響がないため、命名を変えず fixed target `8ed7cd7dd8e5e42eb43fe9bc280ed77f1eabd677` のまま PR を作成する。次回 pin bump で `46d2d1a6` 以降を target にする。

Synvelis `origin/main` は最終確認でも `031cbc46cecb26fe9927901fd656f7ddf4eccbcb` であり、base drift はなかった。
