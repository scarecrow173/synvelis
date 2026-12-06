# sv895 ubuntu test-app-gpui link budget の検証記録

- 対象 Issue: `scarecrow173/synvelis#895`
- 対象ブランチ: `bugfix/895-ubuntu-gpui-link-budget`
- 記録開始: 2026-12-06 UTC
- OS/Arch: Windows 11 x86_64（MINGW64_NT-10.0-26300）
- 初期 Base SHA: `f305ab2fe81a5268ed701e17ef2c9f31974a7bea`（branch 作成直前の `origin/main`）
- 最終取込 Base SHA: `8e3479e8f19470af16c658b0b739d9678ca9ac28`（final CI 前に merge した `origin/main`）
- 最終取込 merge SHA: `f52489bff3850dee9c9c6a562a2471e99660593b`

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

反証または欠損は、branch 失敗 run では `No space left on device` が出ていないこと、失敗瞬間の df/du/free がないことである。SIGBUS を disk full だけに結び付ける直接測定はない。ただし、初回 branch CI では profile alignment 後に `target/debug` が test-app-gpui 前後で不在のまま step success になり、post snapshot でも 45 GiB の空きが残った。dev profile artifact tree を作らないことが link boundary を通過可能な範囲へ戻したことを示す。現時点の評価は「採用。少なくとも実装上の主因は total artifact/input size の resource threshold」である。

検証方法は、test-app-gpui 前後（失敗時も）に df/du/free/nproc/executable size totals を採取し、CI profile 化後の artifact size 削減と step success を比較することである。

### H2-rust-lld-input-dependent-defect — medium

仮説は、rustc 1.99.0 同梱 rust-lld が、新しく入った Luau/mlua static native archive や拡大した GPUI/plugin dependency closure を含む特定入力で deterministic に crash するというものである。

支持証拠は、compile は通り final link だけが落ち、LLVM issue への bug report 要求が出ること、`synvelis-automation` / `synvelis-script-luau` が direct dependency へ入った直後の main で顕在化したこと、同じ runner image/toolchain で前日 success なので入力 composition が変わったことである。

反証または欠損は、複数 target の失敗集合が run/branch で完全には一致せず、cargo の並列 link 順に影響されること、crash backtrace/core/lld version がなく upstream defect を特定できていないことである。main run では link 前に `No space left on device` が出ているため、この run だけでは lld defect を根因に据えられない。

検証方法は、GNU ld opt-out（`-C linker-features=-lld`）を恒久 fix ではなく切り分け実験として評価することである。成功なら lld 関与を強め、失敗なら resource/input 総量仮説を強める。本 slice では profile alignment 後の初回 branch CI で同じ rustc 1.99.0 同梱 rust-lld/LLD 23.1.1 経路による link が成功したため、controlled experiment としての GNU ld 切替は実行しなかった。input composition は ci profile で変わるため deterministic defect の完全な否定にはならないが、現 evidence で upstream lld defect を根因として採用する必要はない。評価は「不採用。残課題として upstream 特定は未解決」である。

### H3-parallel-link-memory-pressure — medium-low

仮説は、cargo が複数の巨大 test binary link を並列実行し、memory/address-space pressure で rust-lld が落ちるというものである。

支持証拠は、fail する target 名が compile 順・並列 scheduling に依存して変わり得ること、gpui-guard が `scenario_gpui` 1 target の link/list には成功した後、全 target を対象にした test-app-gpui で失敗することである。

反証または欠損は、通常の Linux OOM なら SIGKILL になりやすく、SIGBUS 単独では memory pressure を示さないこと、free/meminfo/psi 証拠がないことである。

検証方法は、`CARGO_BUILD_JOBS=1` または test target batching を切り分け用 fallback として評価することである。恒久対応にする場合は CI 時間増と回避策であることを明記する。初回 branch CI の post snapshot では 4 vCPU、MemAvailable 約 14.6 GiB、SwapFree 約 2.8 GiB であり、直列化なしで link/test が成功した。link 中の瞬間値ではないため完全な否定ではないが、現 evidence では H1 より弱い。評価は「不採用。fallback としてだけ残す」である。

### H4-runner-image-or-system-toolchain-regression — low

仮説は、ubuntu-26.04 image または system binutils/lld の更新が crash を招いたというものである。

支持証拠は、症状が ubuntu-latest だけに出ることだけである。反証は、前日 success run 47486602813 と失敗 run が同じ ubuntu-26.04 image `20261129.15.1`、同じ runner 2.338.2、同じ rustc 1.99.0 だったこと、実際の linker は system ld ではなく rustc 同梱 rust-lld 経路と log 上読めることである。runner pin は根拠の薄い workaround であり、本 slice では採用しない。初回 branch CI も同じ runner 2.338.2、Ubuntu 26.04.1、ubuntu-26.04 image `20261129.15.1`、rustc 1.99.0 で `verify (ubuntu-latest)` が success だった。評価は「不採用」である。

### H5-test-target-specific-defect — very-low

仮説は、`sv274_script_editor_wiring` / `sf05_probe_share` / `recording_projection` の test source 固有問題である。

支持証拠はない。反証は、これら exact target が前日 success run で実行済みであること、main では `recording_projection` / `tim02_midi_transport` / `theme_parity` / `vcs06_ui_matrix`、branch では `sv274` / `sf05` / `recording_projection` が error 表示で、cargo abort 前の並列 link 対象として選ばれただけに見えることである。test semantics の共通点は見えず、いずれも synvelis-app integration test として同じ巨大 dependency closure を link する点だけが共通である。初回 branch CI では test source を変えずに 86 本の test binary が実行され、590 passed / 0 failed / 48 ignored だった。評価は「不採用」である。test 内容は変更していない。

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
| `mise run lint-actions` | Windows 11 x86_64（MINGW64） | `f52489bff3850dee9c9c6a562a2471e99660593b` | 0 | Pass | actionlint pass |
| `mise run test-ci-summary` | Windows 11 x86_64（MINGW64） | `f52489bff3850dee9c9c6a562a2471e99660593b` | 0 | Pass | 41 tests pass / 0 fail。telemetry、cleanup、guard regression を含む |
| `MISE_ENV=ci mise run --dry-run check-app-native` | Windows 11 x86_64（MINGW64） | `f52489bff3850dee9c9c6a562a2471e99660593b` | 0 | Pass | 展開 command は `cargo check -p synvelis-app --features native --all-targets --profile ci` |
| `MISE_ENV=ci mise run --dry-run test-app-gpui` | Windows 11 x86_64（MINGW64） | `f52489bff3850dee9c9c6a562a2471e99660593b` | 0 | Pass | 展開 command は `cargo test -p synvelis-app --features gpui-test --profile ci` |
| `mise run --dry-run check-app-native` | Windows 11 x86_64（MINGW64） | `f52489bff3850dee9c9c6a562a2471e99660593b` | 0 | Pass | local non-CI では `--profile ci` が出ない |
| `mise run --dry-run test-app-gpui` | Windows 11 x86_64（MINGW64） | `f52489bff3850dee9c9c6a562a2471e99660593b` | 0 | Pass | local non-CI では `--profile ci` が出ない |
| `mise exec -- prek run --all-files` | Windows 11 x86_64（MINGW64） | `f52489bff3850dee9c9c6a562a2471e99660593b` | 0 | Pass | trim/end-of-file/YAML/TOML/private key/actionlint pass。Windows `os error 206` は出なかった |

最終検証前に `origin/main` が `f305ab2f` から `8e3479e8` へ進んだため、merge commit `f52489bff3850dee9c9c6a562a2471e99660593b` で canonical command を再実行した。`ci.yml`、`mise.toml`、`tools/ci-summary.test.mjs` には upstream 側の変更がなく、contract drift はなかった。表の exit code と evidence はこの再実行結果である。

補助証拠として、`lint-app-native`、`build-app-native`、`check-app-gpui`、`lint-app-gpui` でも同じ dry-run 差分を確認した。`MISE_ENV=ci` では `--profile ci` が挿入され、local non-CI では挿入されない。cargo 単独実行は canonical verification に数えていない。

## branch CI

| run | SHA | foreground watch | result | classification |
| --- | --- | --- | --- | --- |
| 初回 branch CI <https://github.com/scarecrow173/synvelis/actions/runs/47619824090> | `4086947db299cd7b3399c9fc7c69533b7027d3e0` | `gh run watch 47619824090 --exit-status`、exit code 1 | run conclusion failure | 対象の `verify (ubuntu-latest)` は success。run 全体は scope 外の `msrv-verify` disk exhaustion で failure |
| final exact-head branch CI | evidence 更新後の final head で確定 | NotRun | NotRun | final run 結果は PR 本文に記録する。このファイルへは circularity のため追記しない |

evidence へ branch CI 結果を追記すると commit SHA が変わり、exact-head 条件との循環に入る。初回 run の結果はこのファイルへ記録し、evidence 更新を含む final branch head で Full CI を再実行する。final exact-head run の結果は PR 本文に記録する。

### 初回 branch CI の Ubuntu 証拠

run 47619824090 の `verify (ubuntu-latest)` job id は 145988159166、URL は <https://github.com/scarecrow173/synvelis/actions/runs/47619824090/job/145988159166>、conclusion は success だった。環境は runner 2.338.2、Ubuntu 26.04.1 LTS、ubuntu-26.04 image `20261129.15.1`、rustc 1.99.0 (`b940084d7` 2026-09-28)、LLVM/lld 23.1.1、4 vCPU、MemTotal 16,366,632 KiB だった。job は 2026-12-06T06:49:29Z に開始し、07:06:25Z に完了した。

`Test synvelis-app gpui-test feature (mise run test-app-gpui)` は 2026-12-06T07:04:11Z から 07:05:25Z まで success だった。展開 command は `cargo test -p synvelis-app --features gpui-test --profile ci` で、log 内の `--profile ci` は full/feature/guard lane を含め 10 件あった。test 集計は 87 個の result line、86 本の unittest/integration test binary、590 passed / 0 failed / 48 ignored だった。`scenario_gpui` guard も success だった。

linker/resource failure の negative count は、job log 全体で `Bus error` 0、`No space left on device` 0、`Free space left: 0 MB` 0、`error: linking with` 0、`error: could not compile` 0 だった。

`test-recording-real-device-headless` step へ到達し、2026-12-06T07:05:26Z から 07:06:19Z まで success だった。headless 非依存 test は 5 passed / 0 failed / 10 ignored で、hardware 依存 test は従来どおり ignored だった。この step の pass/fail/skip の意味は sv#115 側の責務であり、ここでは到達と step success だけを記録する。

### telemetry 数値

| 項目 | pre-test-app-gpui | post-test-app-gpui |
| --- | ---: | ---: |
| UTC | 2026-12-06T07:04:10Z | 2026-12-06T07:05:25Z |
| `df -h .` used / avail | 91G used / 55G avail（63%） | 100G used / 45G avail（70%） |
| `du -sh target` | 31G | 40G |
| `du -sh target/ci` | 31G | 40G |
| `target/debug` | absent | absent |
| `target/ci/deps` executable count | 461 | 546 |
| `target/ci/deps` executable total bytes | 26,336,154,704（約 24.53 GiB） | 36,800,532,104（約 34.27 GiB） |
| `target/debug/deps` | absent | absent |
| MemAvailable | 14,492,056 kB | 15,272,376 kB |
| SwapFree | 2,967,940 kB | 2,963,188 kB |

test-app-gpui により executable total bytes は 10,464,377,400 bytes（約 9.75 GiB）増えたが、重複する `target/debug` tree は作られなかった。post 時点でも 45G の空きが残り、link failure signature は 0 件だった。旧 contract では full lane の `target/ci` に加えて feature lane が dev profile の `target/debug` を作り、guard も dev profile artifact を作った。今回の測定は、その二重 artifact tree の解消が resource threshold から距離を取ることを示す。

linker resolution では、rustc sysroot 内に `bin/rust-lld` と `bin/gcc-ld/ld.lld` が存在し、`gcc-ld/ld.lld --version` は `LLD 23.1.1` だった。system `ld.lld` は PATH になく、`cc -fuse-ld=lld -Wl,--version` は `collect2: fatal error: cannot find ‘ld’` になった。system GNU ld は 2.46 だった。したがって、Rust link が実際に使う第一 linker は system binutils ではなく rustc 1.99.0 同梱の rust-lld/LLD 23.1.1 経路である。

### scope 外の run failure

run 全体は failure だった。失敗したのは `msrv-verify` job id 145988159249 で、`test-msrv` が dev profile `target/debug` への `synvelis-project` integration test link 中に `/usr/bin/x86_64-linux-gnu-ld.bfd: final link failed: No space left on device` を 4 件出し、`alib02_v5_real`、`md_a`、`plugin_instance_persist`、`alib02_digest` が compile error になった。evidence/ci-summary はこの fail-closed 結果を正しく failure として集約した。

この msrv failure は本 branch 固有ではない。base main の run 47598438819 job id 145920872845 でも、同じく `ld.bfd: final link failed: No space left on device` が 4 件、`error: could not compile` が 4 件出ていた。対象は `cb03_midi_clip`、`pc_c2_relation`、`tempo`、`pc_b_rt` だった。msrv lane はこの slice で変更を許可された 6 個の feature lane task に含まれず、別 runner で dev profile を使う。したがって今回の regression ではなく、既存の MSRV disk budget 問題として分類する。修復はこの slice の scope 外である。

### 初回 branch CI の job 集約

success: `rt-verify`、`gw10-verify (windows-latest)`、`verify (ubuntu-latest)`、`verify-macos`、`ui-verify (windows-latest)`、`gw10-verify-macos`、`ui-verify-macos`、`gw10-verify (ubuntu-latest)`、`verify (windows-latest)`、`dep-guard`、`ui-verify (ubuntu-latest)`。failure: `msrv-verify`、`evidence`、`ci-summary`。`evidence` と `ci-summary` の failure は msrv の fail を集約した downstream gate failure であり、別個の product defect ではない。

## main CI と残件

main exact SHA の post-merge Full CI は merge 前には存在しないため `NotRun` である。merge、main exact `expected_sha` の dispatch / foreground watch、Issue #895 の close 判断、sv#115 evidence の実測更新は Coordinator または別 worker が行う。この slice では Pass と記録しない。

残件は次のとおりである。evidence 更新を含む final exact-head branch CI を foreground watch し、その結果を PR 本文へ記録する。main exact SHA の post-merge Full CI、Issue close、sv#115 evidence 更新は Coordinator gate である。MSRV lane の dev-profile disk exhaustion は scope 外の既存問題として残る。test target の feature/class 分割は、profile alignment 後も budget が残る場合の residual design である。docs index は Coordinator が統合時に整備する。
