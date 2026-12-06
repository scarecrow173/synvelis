# sv895 ubuntu test-app-gpui link budget の検証記録

対象 Issue: `scarecrow173/synvelis#895`  
対象ブランチ: `bugfix/895-ubuntu-gpui-link-budget`  
記録開始: 2026-12-06 UTC  
OS/Arch: Windows 11 x86_64（MINGW64_NT-10.0-26300）  
Base SHA: `f305ab2fe81a5268ed701e17ef2c9f31974a7bea`（branch 作成直前の `origin/main`）

ローカル検証は変更範囲の検証であり、統合検証は merge 後の対象 SHA に対する必須 CI 結果が証拠である。docs index（`docs/**/README.md`）は編集していない。Coordinator が統合時に整備する。

## 観測された失敗

最新の main 失敗 run は <https://github.com/scarecrow173/synvelis/actions/runs/47598438819>（run id 47598438819、SHA `64793031a1618494324113cff0cc26e203cdf94d`）である。`verify (ubuntu-latest)` job id 145920872828 の log では、`Test synvelis-app gpui-test feature (mise run test-app-gpui)` が `cargo test -p synvelis-app --features gpui-test` を dev/test profile で実行し、`target/debug/deps` への link で失敗した。`rustc-LLVM ERROR: IO failure on output stream: No space left on device` が 1 件、`collect2: fatal error: ld terminated with signal 7 [Bus error]` が 3 件、`error: linking with` が 3 件、`error: could not compile` が 4 件あった。`Free space left: 0 MB` は 0 件だった。compile error の対象は `vcs06_ui_matrix`、`theme_parity`、`recording_projection`、`tim02_midi_transport` だった。

branch run は <https://github.com/scarecrow173/synvelis/actions/runs/47594330363>（run id 47594330363、SHA `0b2289663036b44fa4568502c0a6b2667a02e22f`）である。attempt 3 の `verify (ubuntu-latest)` job id 145945620710 では、Bus error が 3 件、`error: linking with` が 3 件、`error: could not compile` が 3 件だった。`No space left on device` と `Free space left: 0 MB` は 0 件だった。compile error の対象は `sv274_script_editor_wiring`、`sf05_probe_share`、`recording_projection` だった。失敗対象は run 間で完全には一致しない。

成功した前日 run は <https://github.com/scarecrow173/synvelis/actions/runs/47486602813>（run id 47486602813、SHA `64116fc51fb1c9dd386b20c26db961ab2792b5ab`）である。`verify (ubuntu-latest)` job id 145569617917 では test-app-gpui が 5m28s の compile/link を通り、Bus error、`No space left on device`、`Free space left: 0 MB`、`error: could not compile` はいずれも 0 件だった。`recording_projection`、`sf05_probe_share`、`sv274_script_editor_wiring` の名前は実行済み test binary の出力に残っている。

失敗 run と成功 run はいずれも runner 2.338.2、Ubuntu 26.04.1、ubuntu-26.04 image `20261129.15.1`、rustc 1.99.0 (`b940084d7` 2026-09-28) だった。runner image または toolchain 単独の回帰では、前日成功と翌日失敗の差を説明できない。

失敗 log の link command には `<sysroot>/lib/rustlib/x86_64-unknown-linux-gnu/bin/gcc-ld` と `-fuse-ld=lld` が残る。collect2 の `ld` 表記だけから GNU ld と確定はできず、少なくとも第一 linker は rustc 同梱の rust-lld 経路と読める。crash backtrace、core、rust-lld exact version は既存 log にはない。

## root cause 仮説の評価

共通要因は、失敗した target がいずれも `cargo test -p synvelis-app --features gpui-test` が作る synvelis-app integration test executable であることである。native/gpui-test feature により、同じ libsynvelis_app、ruviform-ui-gpui、gpui、font/image/GPU/plugin host/test closure を最終 link する。成功 SHA `64116fc5` から失敗 SHA `64793031` までに `synvelis-automation` と `synvelis-script-luau` が direct dependency へ追加され、mlua/Luau を含む link closure と test binary 数が増えた。top-level test file は 82 から 85 へ増えた。

### H1-resource-input-threshold — high

仮説は、dev profile + full debuginfo のまま gpui-test feature closure を多数の integration test executable へ重複 link する総量が、Ubuntu runner の disk/memory/linker mmap threshold を超えたというものである。lld は output を mmap 経由で書くため、filesystem 容量側の問題が通常の ENOSPC ではなく SIGBUS として現れ得る。

支持証拠は次のとおりである。sv#733 では同じ signature と `Free space left: 0 MB` が同時観測され、cleanup で一度改善した（`evidence/sv733/verification.md`）。sv#706 でも target/debug と target/ci の二重 build が resource pressure を増やし、profile 統一後に Bus error/No space が 0 になった前例がある（`evidence/sv706/verification.md`）。今回の main 失敗では `No space left on device` が test-app-gpui 内で直接観測された。Ubuntu ELF では debug 情報が各 executable に入りやすく、Windows/macOS と artifact 形態が異なるため Ubuntu 固有症状と矛盾しない。成功 SHA から失敗 SHA までに Luau/mlua を含む dependency closure が拡大した。

反証または欠損は、branch 失敗 run では `No space left on device` が出ていないこと、失敗瞬間の df/du/free がないことである。SIGBUS を disk full だけに結び付ける直接測定はまだない。現時点の評価は「最有力、CI telemetry で確定へ近づける」である。

検証方法は、test-app-gpui 前後（失敗時も）に df/du/free/nproc/executable size totals を採取し、CI profile 化後の artifact size 削減と step success を比較することである。

### H2-rust-lld-input-dependent-defect — medium

仮説は、rustc 1.99.0 同梱 rust-lld が、新しく入った Luau/mlua static native archive や拡大した GPUI/plugin dependency closure を含む特定入力で deterministic に crash するというものである。

支持証拠は、compile は通り final link だけが落ち、LLVM issue への bug report 要求が出ること、`synvelis-automation` / `synvelis-script-luau` が direct dependency へ入った直後の main で顕在化したこと、同じ runner image/toolchain で前日 success なので入力 composition が変わったことである。

反証または欠損は、複数 target の失敗集合が run/branch で完全には一致せず、cargo の並列 link 順に影響されること、crash backtrace/core/lld version がなく upstream defect を特定できていないことである。main run では link 前に `No space left on device` が出ているため、この run だけでは lld defect を根因に据えられない。

検証方法は、GNU ld opt-out（`-C linker-features=-lld`）を恒久 fix ではなく切り分け実験として評価することである。成功なら lld 関与を強め、失敗なら resource/input 総量仮説を強める。本 slice の第一修正では採用しない。

### H3-parallel-link-memory-pressure — medium-low

仮説は、cargo が複数の巨大 test binary link を並列実行し、memory/address-space pressure で rust-lld が落ちるというものである。

支持証拠は、fail する target 名が compile 順・並列 scheduling に依存して変わり得ること、gpui-guard が `scenario_gpui` 1 target の link/list には成功した後、全 target を対象にした test-app-gpui で失敗することである。

反証または欠損は、通常の Linux OOM なら SIGKILL になりやすく、SIGBUS 単独では memory pressure を示さないこと、free/meminfo/psi 証拠がないことである。

検証方法は、`CARGO_BUILD_JOBS=1` または test target batching を切り分け用 fallback として評価することである。恒久対応にする場合は CI 時間増と回避策であることを明記する。本 slice の第一修正では採用しない。

### H4-runner-image-or-system-toolchain-regression — low

仮説は、ubuntu-26.04 image または system binutils/lld の更新が crash を招いたというものである。

支持証拠は、症状が ubuntu-latest だけに出ることだけである。反証は、前日 success run 47486602813 と失敗 run が同じ ubuntu-26.04 image `20261129.15.1`、同じ runner 2.338.2、同じ rustc 1.99.0 だったこと、実際の linker は system ld ではなく rustc 同梱 rust-lld 経路と log 上読めることである。runner pin は根拠の薄い workaround であり、本 slice では採用しない。

### H5-test-target-specific-defect — very-low

仮説は、`sv274_script_editor_wiring` / `sf05_probe_share` / `recording_projection` の test source 固有問題である。

支持証拠はない。反証は、これら exact target が前日 success run で実行済みであること、main では `recording_projection` / `tim02_midi_transport` / `theme_parity` / `vcs06_ui_matrix`、branch では `sv274` / `sf05` / `recording_projection` が error 表示で、cargo abort 前の並列 link 対象として選ばれただけに見えることである。test semantics の共通点は見えず、いずれも synvelis-app integration test として同じ巨大 dependency closure を link する点だけが共通である。test 内容は変更しない。

## 実装した修正

第一候補として、CI profile alignment と telemetry を実装した。GNU ld 切替、`CARGO_BUILD_JOBS=1`、link 直列化、test target batching、runner pin、larger runner は入れていない。

`mise.toml` では、`check-app-native`、`lint-app-native`、`build-app-native`、`check-app-gpui`、`lint-app-gpui`、`test-app-gpui` を `check-full` / `lint-full` / `test-full` / `build-full` と同じ条件式へ揃えた。`MISE_ENV=ci` のときだけ cargo command へ `--profile ci` を付け、task env の `CARGO_INCREMENTAL` を `0` にする。local non-CI では `--profile ci` を付けず、外部で設定された `CARGO_INCREMENTAL` を保持し、未設定時だけ `1` を使う。`Cargo.toml`、`Cargo.lock`、`[profile.ci]` 自体は変更していない。

`.github/workflows/ci.yml` では、Ubuntu `verify` lane に test-app-gpui 直前・直後の resource snapshot を追加した。post snapshot は `if: always() && matrix.os == 'ubuntu-latest'` であり、test-app-gpui が失敗しても実行される。両 snapshot とも `set +e` と `exit 0` で telemetry 自体を non-fatal にし、cargo test の outcome を上書きしない。記録項目は rustc verbose version、sysroot、sysroot 内 gcc-ld/rust-lld resolution、`cc -fuse-ld=lld -Wl,--version`、system linker version、`df`/`du`、`free`/meminfo、`nproc`、`target/ci/deps` と `target/debug/deps` の executable count/total bytes/上位 size である。

gpui-guard は direct cargo のまま test selection を変えず、`MISE_ENV=ci` のときだけ `--profile ci` を渡す形へ揃えた。これは rt guard と同じ expansion である。guard を dev profile のまま残すと、guard が `target/debug` へ dependency closure を作り、本 test が `target/ci` を作る二重 build になる。profile alignment の root-cause candidate を弱めるため、guard も profile だけ揃えた。`--list`、`--test scenario_gpui`、test filter は変更していない。

sv#733 で入った `target/ci` cleanup は削除した。導入時の contract では、full lane が使う `target/ci` は feature lane と無関係な捨てられる cache で、feature lane は dev profile の `target/debug` を使っていた。今回の alignment 後は feature lane 自体が `target/ci` を使うため、cleanup は reusable cache を捨てて compile をやり直させる。cache reuse を壊さないことを優先し、削除対象を広げる selective cleanup や job 分割へ進まず、cleanup step 自体を外す最小契約にした。disk telemetry は残るため、再発時は artifact size と空き容量の実測で次の fallback を判断できる。

`tools/ci-summary.test.mjs` では、Ubuntu 限定 telemetry が test-app-gpui の直前・直後にあること、post snapshot が `if: always()` であること、real-device headless lane が残ること、旧 `target/ci` cleanup が残らないこと、gpui guard の test selection が変わらないことを pin した。既存の fail-closed 契約 test は弱めていない。

## 採用しなかった fallback

GNU ld opt-out（`-C linker-features=-lld`）は lld 関与の切り分けには有効だが、total artifact/input size の根因を残す。profile alignment の結果が出る前には採用しない。

`CARGO_BUILD_JOBS=1`、link 直列化、test target batching は parallel memory pressure の切り分けには使えるが、総 disk 使用量は減らず CI 時間が伸びる。profile alignment の結果が出る前には採用しない。

runner image pin（ubuntu-24.04 等）は不採用である。同じ ubuntu-26.04 image `20261129.15.1` と rustc 1.99.0 で前日 success しており、runner image 単独説は弱い。larger runner と disk 増強もこの slice では採用しない。

test target の feature/class 分割は構造的な削減方向になり得るが、crate/test boundary と feature 設計を跨ぐ大きな変更なのでこの slice では行わない。profile alignment と telemetry でも再発する場合の residual design として残す。

## ローカル検証 ledger

| command | OS/Arch | branch SHA | exit code | result | evidence |
| --- | --- | --- | ---: | --- | --- |
| `mise run lint-actions` | Windows 11 x86_64（MINGW64） | worktree diff on `f305ab2f` | 0 | Pass | actionlint pass |
| `mise run test-ci-summary` | Windows 11 x86_64（MINGW64） | worktree diff on `f305ab2f` | 0 | Pass | 41 tests pass / 0 fail。telemetry、cleanup、guard regression を含む |
| `MISE_ENV=ci mise run --dry-run check-app-native` | Windows 11 x86_64（MINGW64） | worktree diff on `f305ab2f` | 0 | Pass | 展開 command は `cargo check -p synvelis-app --features native --all-targets --profile ci` |
| `MISE_ENV=ci mise run --dry-run test-app-gpui` | Windows 11 x86_64（MINGW64） | worktree diff on `f305ab2f` | 0 | Pass | 展開 command は `cargo test -p synvelis-app --features gpui-test --profile ci` |
| `mise run --dry-run check-app-native` | Windows 11 x86_64（MINGW64） | worktree diff on `f305ab2f` | 0 | Pass | local non-CI では `--profile ci` が出ない |
| `mise run --dry-run test-app-gpui` | Windows 11 x86_64（MINGW64） | worktree diff on `f305ab2f` | 0 | Pass | local non-CI では `--profile ci` が出ない |
| `mise exec -- prek run --all-files` | Windows 11 x86_64（MINGW64） | worktree diff on `f305ab2f` | 0 | Pass | trim/end-of-file/YAML/TOML/private key/actionlint pass。Windows `os error 206` は出なかった |

補助証拠として、`lint-app-native`、`build-app-native`、`check-app-gpui`、`lint-app-gpui` でも同じ dry-run 差分を確認した。`MISE_ENV=ci` では `--profile ci` が挿入され、local non-CI では挿入されない。cargo 単独実行は canonical verification に数えていない。

## branch CI

| run | SHA | result | classification |
| --- | --- | --- | --- |
| 初回 branch CI | push 後に確定 | NotRun | evidence 初回 commit 後に dispatch する |
| final exact-head branch CI | evidence 更新後の final head で確定 | NotRun | final run 結果は PR 本文に記録する。このファイルへは circularity のため追記しない |

evidence へ branch CI 結果を追記すると commit SHA が変わり、exact-head 条件との循環に入る。初回 run の結果はこのファイルへ記録し、evidence 更新を含む final branch head で Full CI を再実行する。final exact-head run の結果は PR 本文に記録する。

## main CI と残件

main exact SHA の post-merge Full CI は merge 前には存在しないため `NotRun` である。merge、main exact `expected_sha` の dispatch / foreground watch、Issue #895 の close 判断、sv#115 evidence の実測更新は Coordinator または別 worker が行う。この slice では Pass と記録しない。

残件は次のとおりである。初回 branch CI で pre/post telemetry の数値を取得し、H1/H2/H3 の評価を更新する。final exact-head branch CI の結果を PR 本文へ記録する。docs index は Coordinator が統合時に整備する。
