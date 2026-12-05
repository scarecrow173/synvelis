# sv28 ruviform pin 437aaa8a pin/lock evidence

- 記録日: 2026-12-06
- synvelis dispatch base: `76656f134f83e358da5c645fb9c4bac856392c62`
- final integrated HEAD: `6dd97f39bf36e8229d048383cd259389568aa763`（`76656f13..6dd97f39` は TIM-04 save-path wiring / docs index / evidence で、Cargo.lock diff 0）
- before pin: `543dced72218c93df510896a618024fe4eb80748`
- after pin / fixed target: `437aaa8ab81a23c92915573dcd56c50fbb817899`
- 実行コマンド: `mise exec -- cargo update -p ruviform-media-core --precise 437aaa8ab81a23c92915573dcd56c50fbb817899`
- 実行結果: exit 0。36 個の `ruviform-*` package が同一 target SHA `#437aaa8a` へ更新された。cargo は 91 unchanged dependencies behind latest を報告したが、unscoped update は実行していない。

## lockfile 実測

| 項目 | before | after |
| --- | --- | --- |
| Cargo.lock git object hash | `fec584b005377e499806aee363a77ff3e73214cb` | `ae6585a3350d71195717c0ceb30460128bde551d` |
| ruviform source count | 36 | 36 |
| resolved ruviform SHA | `543dced72218c93df510896a618024fe4eb80748` | `437aaa8ab81a23c92915573dcd56c50fbb817899` |
| tracked diff | なし（baseline） | `36 36 Cargo.lock` |

`git diff --numstat -- Cargo.lock` は `36 36 Cargo.lock`。diff 内の追加/削除行は 36 個の ruviform git source における SHA 置換だけであり、name/version/dependency edge の追加削除や無関係 crates.io drift はなかった。`Cargo.toml`、workspace manifest、feature 定義、mise 設定は変更していない。

## pin guard

- `mise run sync-ui-deps`: exit 0。`ui/vendor/ruviform` は target lock rev `437aaa8ab8` で再同期された。log: `sv28-ruviform-pin-437aaa8a-lane-01-sync-ui-deps.txt`
- `mise run build-ui`: exit 0。frontend dist manifest `synvelis-assets.json` は 3 files。log: `sv28-ruviform-pin-437aaa8a-lane-12-build-ui.txt`
- `mise run check-ruviform-rev`: exit 0。resolved `437aaa8ab81a23c92915573dcd56c50fbb817899`、lockfile sources 36、REV match。log: `sv28-ruviform-pin-437aaa8a-lane-02-check-ruviform-rev.txt`
- `mise exec -- node tools/check-ruviform-rev.mjs --require-vendor`: exit 0。vendor REV 必須の補助証拠。log: `sv28-ruviform-pin-437aaa8a-lane-20-supplemental-require-vendor.txt`

generated artifact `ui/vendor/ruviform` と `crates/synvelis-app/frontend/dist` は gitignore 済みであり commit しない。
