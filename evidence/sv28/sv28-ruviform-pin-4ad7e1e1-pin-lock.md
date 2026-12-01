# 候補固定と lockfile

| 項目 | 実測 |
| --- | --- |
| Ruviform before | `f4d1334ef22af7b9781b27166c763512e8b1f44c` |
| Ruviform target | `4ad7e1e1bbadbac4c018fdd01689bf765eb5b491` |
| Freeze | 2026-12-01 02:36:10 UTC。`git ls-remote https://github.com/scarecrow173/ruviform.git refs/heads/main` が target と一致 |
| Synvelis base / origin/main | 実作業前と 02:38:28 UTC、修正後の 02:40:59 UTC、全 lane 完了後の 03:18:32 UTC の再 fetch とも `6fe19b057cd3c45dfa1169a4a3b3d38ccb9f4e74`。`git merge --ff-only origin/main` は `Already up to date` |
| 検証対象のコード差分 | `8cbb3ed6fa0c21473944c054bb88479fed746b97`（lockfile と TIM-03 oracle）。短パス側は同一 base に同一差分を再現 |
| Open PR / branch collision | freeze 時 `gh pr list --state open` は `[]`。作業ブランチのローカル・リモート同名 ref なし |
| Scope | 36 source 行を同一 SHA へ置換。Git diff は 36 additions / 36 deletions、すべて Ruviform source 行 |

補助証拠（canonical = mise）：`mise exec -- cargo update -p ruviform-media-core --precise 4ad7e1e1bbadbac4c018fdd01689bf765eb5b491` は exit 0。索引と GPUI ref の確認ログは出たが、lockfile に crates.io・GPUI・package metadata の差分はない。manifest は未変更。
