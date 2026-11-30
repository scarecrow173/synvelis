# sv733 Ubuntu lane disk budget cleanup の検証記録

対象 Issue: `scarecrow173/synvelis#733`  
対象ブランチ: `bugfix/733-ci-ubuntu-disk-budget`  
記録日: 2026-11-30 UTC  
OS/Arch: Windows 11 x86_64（MINGW64_NT-10.0-26300）  
Base SHA: `a62ec9258e0389050f46dfd33d50c0f1c2b52188`（branch 作成直前の `origin/main`）  
検証対象 SHA: 初回 branch CI は `27cb4c40cc5119b3db1cd36c5be19d4e75903a0c`。final exact-head CI は evidence 更新後の branch head で実行する

ローカル検証は変更範囲の検証であり、統合検証は merge 後の対象 SHA に対する必須 CI 結果が証拠である。docs index（`docs/**/README.md`）は編集していない。Coordinator が統合時に整備する。

## 観測された失敗と原因分類

Issue #733 の latest failing run は <https://github.com/scarecrow173/synvelis/actions/runs/46343011542>（run id 46343011542、SHA `3cf745e0605e8cd25826f28a04dad51f75cf37b0`）である。この SHA は branch 作成時点の `origin/main` `a62ec9258e0389050f46dfd33d50c0f1c2b52188` の ancestor であることを `git merge-base --is-ancestor` exit 0 で確認した。

失敗 job は `verify (ubuntu-latest)`（job id 141598803840）だった。ログでは `Test synvelis-app gpui-test feature (mise run test-app-gpui)` の link 中に、複数の test binary で `collect2: fatal error: ld terminated with signal 7 [Bus error]` が出た。同じ時系列で GitHub Actions から `Free space left: 0 MB` の警告が出ている。production code の panic や test assertion failure は観測されていない。このため分類は environment / resource-limit とする。抜粋は `ci-46343011542-verify-ubuntu-excerpt.txt` に記録した。

linker Bus error と disk exhaustion の因果は強く示唆されるが、lld / rust-lld 自体の defect はログだけでは完全には排除できない。本 slice では cleanup 後の branch CI 実測で再発するかを確認し、再発時は fallback を別途検討する。

## 変更境界

現行 workflow と mise task を確認した。CI 実行時の `check-full` / `lint-full` / `test-full` は `--profile ci` を付けるため Cargo の named profile 出力先 `target/ci` を使う。一方、`check-app-native` / `lint-app-native` / `build-app-native` / `check-app-gpui` / `lint-app-gpui` / `test-app-gpui` は profile 指定を持たず、dev profile 出力先 `target/debug` を使う。`target/ci` を直接参照する後続 step も現行 `.github/workflows/ci.yml` にはない。

この確認に基づき、`verify` job の Ubuntu lane 限定で `Test workspace (mise run test-full)` の後、`Check synvelis-app native feature (mise run check-app-native)` の前に cleanup step を挿入した。step は `df -h .` と `du -sh` を削除前後の Job Log に残し、`target/ci` だけを削除する。`target/debug`、cargo registry / git cache、sccache cache、checkout 済み source は削除しない。既存 step の意味論、test selection、job universe、required / observed 境界は変更していない。

`tools/ci-summary.test.mjs` には、cleanup step の存在、Ubuntu 限定条件、`test-full` → cleanup → `check-app-native` の順序を pin する静的 regression を追加した。既存の workflow 契約 test は変更していない。

## 採用しなかった fallback

feature lane の CI-profile 統一は、native / gpui lane も `target/ci` を使わせて重複 compile を減らす方向である。しかし active sv#127 lease が `mise.toml` を占有しており、この slice の変更境界外なので採用しなかった。

verify job の分割、runner disk 増強、macOS / Windows lane への cleanup 拡大も採用しなかった。今回の失敗は Ubuntu lane のみで観測されており、workflow-only の最小変更で disk budget を回復できるかを先に実測する方が切り分けに適する。cargo registry / git cache、sccache cache、checkout source の削除は、依存取得や compile cache の再利用を壊して副作用が大きいため対象外とした。

## evidence 記録の circularity

Coordinator との確認により、branch CI は二段で記録する。初回 branch head の CI 結果はこのファイルへ記録し、その evidence 更新を含む final branch head で Full CI を再実行する。final exact-head run の結果は PR 本文の Verification に記録する。final exact-head run の結果をこのファイルへ追記すると commit SHA が変わり、exact-head 条件との循環に入るため、このファイルでは final run を `NotRun` / `Pending` のまま残す。

## ローカル検証

| command | OS | exit code | result | evidence |
| --- | --- | ---: | --- | --- |
| `mise run lint-actions` | Windows 11 x86_64（MINGW64） | 0 | Pass | actionlint pass |
| `mise run test-ci-summary` | Windows 11 x86_64（MINGW64） | 0 | Pass | 39 tests pass / 0 fail。新規 regression を含む |
| `mise exec -- prek run --all-files` | Windows 11 x86_64（MINGW64） | 0 | Pass | trim/end-of-file/YAML/TOML/private key/actionlint pass |

## branch CI

| run | SHA | result | classification |
| --- | --- | --- | --- |
| <https://github.com/scarecrow173/synvelis/actions/runs/46397067067> | `27cb4c40cc5119b3db1cd36c5be19d4e75903a0c` | Pass | 初回 branch CI。foreground `gh run watch 46397067067 --exit-status` は exit 0。全 14 job success |
| final exact-head branch CI | evidence 更新後の final head で確定 | NotRun | final run 結果は PR 本文に記録する。このファイルへは circularity のため追記しない |

### 初回 branch CI で観測した cleanup 効果

run 46397067067 の `verify (ubuntu-latest)`（job id 141773681024）は success だった。cleanup step は `target/ci` 21G を削除し、`df -h .` の avail は 65G から 85G へ増えた。削除後の `target` は 88K で、`target/ci usage after cleanup: target/ci absent` が Job Log に残っている。抜粋は `ci-46397067067-cleanup-excerpt.txt` に記録した。

同じ job で `Test synvelis-app gpui-test feature (mise run test-app-gpui)` は success だった。job log 内の `Bus error`、`Free space left: 0 MB`、`No space left` の count はいずれも 0 だった。step conclusion と count の抜粋は `ci-46397067067-test-app-gpui-excerpt.txt` に記録した。この結果は初回 branch head の実測であり、final exact-head run の結果としては転用しない。

## main CI と tracker

main exact SHA の post-merge Full CI は merge 前には存在しないため `NotRun` である。merge、main exact `expected_sha` の dispatch / foreground watch、Issue #733 の auto-close 確認は Coordinator が行う。この slice では Pass と記録しない。

## 残件

- final exact-head branch CI の結果を PR 本文へ記録する。
- main exact SHA の post-merge Full CI と Issue #733 auto-close 確認は Coordinator が行う。
- cleanup 後も Ubuntu lane で disk exhaustion が再発した場合は、feature lane の CI-profile 統一、verify job 分割、runner disk 増強を別 slice で検討する。`mise.toml` は active sv#127 lease と重なるため、この slice では変更しない。
- docs index は Coordinator が統合時に整備する。
