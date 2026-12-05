# sv28 ruviform pin 543dced7 pin/lock evidence

- 記録日: 2026-12-05
- before pin: `8ed7cd7dd8e5e42eb43fe9bc280ed77f1eabd677`
- after pin: `543dced72218c93df510896a618024fe4eb80748`
- synvelis base/HEAD at update: `3c41380399a3da45545922b1289a42bc4c9c6722`
- 実行コマンド: `mise exec -- cargo update -p ruviform-media-core --precise 543dced72218c93df510896a618024fe4eb80748`
- exit code: 0

## lockfile の実測

| 項目 | before | after |
| --- | --- | --- |
| `Cargo.lock` git hash-object | `1380b5cc698ba28bdd6390ff444c87a1b0e8de99` | `fec584b005377e499806aee363a77ff3e73214cb` |
| ruviform package count | 36 | 36 |
| ruviform distinct source | `git+https://github.com/scarecrow173/ruviform.git#8ed7cd7dd8e5e42eb43fe9bc280ed77f1eabd677` ×36 | `git+https://github.com/scarecrow173/ruviform.git#543dced72218c93df510896a618024fe4eb80748` ×36 |
| tracked diff | なし | `Cargo.lock` 36 insertions / 36 deletions |
| changed `name =` / `version =` / `checksum =` lines | 0 | 0 |
| changed non-ruviform `source =` lines | 0 | 0 |

`cargo update` の出力では 36 ruviform package が `#8ed7cd7d` から `#543dced7` へ更新され、`note: pass --verbose to see 88 unchanged dependencies behind latest` と記録された。crates.io index と gpui git repository の更新は cargo の解決過程で参照されたが、lockfile diff に gpui や crates.io dependency の変更は入らなかった。無関係な crates.io drift はない。

## scoped 性の確認

`git diff --numstat -- Cargo.lock` は `36 36 Cargo.lock` だけだった。`git diff --unified=0 -- Cargo.lock` の変更行は、36 箇所の ruviform `source = "git+https://github.com/scarecrow173/ruviform.git#<sha>"` 置換だけだった。manifest、`Cargo.toml`、mise 設定、crate source は編集していない。

## pin guard と generated artifact

- `mise run sync-ui-deps`: exit 0。`ui/vendor/ruviform` を `543dced722` へ再同期した（lane 01）。
- `mise run build-ui`: exit 0。`node tools/sync-ruviform-ui.mjs --check` を含み、Vite production build と `synvelis-assets.json` 生成に成功した（lane 12）。
- `mise run check-ruviform-rev`: exit 0。`resolved 543dced72218c93df510896a618024fe4eb80748 (36 lockfile sources, lockfile-primary, REV match)` と出力した（lane 02）。
- `ui/vendor/ruviform` と `crates/synvelis-app/frontend/dist` は gitignore された generated artifact であり、commit 対象にしない。

## 作業 tree 照合

Dispatch worktree の `git diff --binary HEAD -- Cargo.lock` hash は `cf291fc50b5e22695d86d0a9176eabad01775e20` だった。検証専用 mirror worktree `G:/sv28v543` は mirror 作成時の detached HEAD `3c41380399a3da45545922b1289a42bc4c9c6722` に同じ diff を `git apply` し、その後 Dispatch と同じ final integrated HEAD `63f9cbaf078882c7d705339a3e479de6ddb96657` へ fast-forward した。最終確認でも両 tree の `git hash-object Cargo.lock` は `fec584b005377e499806aee363a77ff3e73214cb` で一致した。照合の詳細は `sv28-ruviform-pin-543dced7-short-path.md` に記録した。
