# sv28 ruviform pin 543dced7 diff review

- 記録日: 2026-12-05
- before pin: `8ed7cd7dd8e5e42eb43fe9bc280ed77f1eabd677`
- after pin / fixed target: `543dced72218c93df510896a618024fe4eb80748`
- freeze 方法: Worker 開始時に `git ls-remote https://github.com/scarecrow173/ruviform.git refs/heads/main` を実行し、返り値が fixed target full SHA と一致することを確認した。drift はなかった。
- synvelis dispatch base: `3c41380399a3da45545922b1289a42bc4c9c6722`（Worker 開始時の `git ls-remote origin refs/heads/main`、ローカル HEAD、Coordinator 指定 base snapshot が一致）
- final integrated `origin/main`: `63f9cbaf078882c7d705339a3e479de6ddb96657`（canonical lane 再実行前に fast-forward 取込み）
- open PR: `gh pr list --repo scarecrow173/synvelis --state open --search '28 in:title,body'` は `[]`
- branch collision: remote `refs/heads/chore/28-ruviform-pin-543dced7` は `git ls-remote` で確認できなかった。
- 調査対象: sibling `G:/repositry/audio-products/ruviform` の read-only git object。ruviform 側 worktree には書き込まなかった。
- raw command evidence: `evidence/sv28/sv28-ruviform-pin-543dced7-freeze-range-raw.txt`

## range の再計算

`8ed7cd7dd8e5e42eb43fe9bc280ed77f1eabd677..543dced72218c93df510896a618024fe4eb80748` は線形 5 commits、merge commit 0 だった。全 tree で 82 files changed, 1,086 insertions, 7,841 deletions。`crates/` diff は 0 files、upstream root `Cargo.lock` diff は 0 files、Synvelis が vendor する `ui/core` / `ui/components` / `ui/binding` / `ui/viz` / `ui/guitest` の diff は各 0 files だった。

| commit | 分類 |
| --- | --- |
| `46d2d1a6` ci(consumer-verify): Synvelis OBS非干渉oracleをcanonical wiringへ接続 (#1195) | upstream consumer-verify workflow、contract test、docs/evidence |
| `4ae20a36` docs(rf1171): 非有限PCM policy seamの配置ADRを追加 (#1198) | upstream docs/ADR |
| `ba59dbee` docs(rf1171): ADR index に非有限PCM policy seamを追加 (#1199) | upstream docs index |
| `16844674` chore(ui): legacy browser/showcase 基盤の原子的物理撤去と CI/mise 契約更新 (#1197) | upstream legacy `ui/browser-test` / `ui/showcase` removal、CI/mise/docs 更新 |
| `543dced7` test(driver): evaluate device-loss eject invalidation path (rf#1191) (#1196) | virtual audio driver/harness measurement surface |

## Rust crate diff と公開 API

`crates/` diff は 0 files だった。したがって public API、behavior、feature、dependency の Rust crate source diff は存在しない。upstream `Cargo.lock` diff も 0 files なので、upstream 側で transitive dependency drift は発生していない。Synvelis 側 consumer lock diff は後述の pin-lock evidence のとおり、36 package の source SHA 置換だけだった。

## 項目別の影響分類

| 項目 | upstream 内容 | 本 slice の採否 | consumer 影響と証拠転用可否 |
| --- | --- | --- | --- |
| rf#1191 `drivers/rvf-virtual-audio/common.cpp` | test-signed virtual driver の `QueryDeviceCapabilities` が `Removable=TRUE` と `SurpriseRemovalOK=TRUE` を返すようになった | 製品 semantic として採用しない | Rust production semantic ではないが、OS に見える kernel driver capability の変更である。pinned ruviform checkout から provision される EXT-L3 measurement surface に乗るため、harness log の軽微な差分として扱わない。Synvelis endpoint acceptance や device-loss recovery 完了の証拠には転用しない。 |
| rf#1191 `tools/testsigned-driver/TestDevice.ps1` | `eject` action を追加し、`CM_Locate_DevNode` / `CM_Request_Device_Eject` を実行する。`device_capabilities`、`cap_removable`、`cap_surprise_removal_ok`、`method=CM_Request_Device_Eject`、`eject_invocation`、`configret`、`veto_type`、`veto_name` を artifact へ出す | harness 改善として分類するのみ | capability bitmask と CONFIGRET/veto detail を監査可能にする。authoritative cleanup は従来どおり `remove` であり、eject API invocation success は devnode absence を意味しない。consumer acceptance へ転用しない。 |
| rf#1191 `tools/virtual-audio-driver/Invoke-FaultCases.ps1` | open stream で disable が拒否された場合に documented eject path を non-destructive precheck として評価する。PnP が veto しても remove/recreate fallback へ進み、capability/veto 行を失わない。結果 detail に `stimulus=<actual>` と `eject_precheck=<state>` を分離して残す | provisioned rerun は実行しない | actual stimulus と eject precheck を分離する measurement improvement である。後続 sv#115 post-rf1191 provisioned rerun を可能にするが、本 slice のローカル headless lane の証拠とは別系統である。 |
| rf#1191 workflow/README | `virtual-audio-driver-probe.yml` の fault-cases 説明が `disable/enable/eject precheck/remove/recreate` を明示する。README も同じ制御経路を説明する | consumer workflow は pinned checkout から provision されることを記録 | crate diff 0 でも pin bump が no-op でない理由の一部である。workflow の upstream fresh run 結果を Synvelis Pass/Fail へ転用しない。 |
| rf#1195 consumer-verify wiring | Synvelis OBS 非干渉 oracle を canonical wiring へ接続する upstream workflow/contract test/docs/evidence | upstream evidence として記録 | Synvelis 側 Pass、cross-consumer exact tuple、consumer-verify exact run の証拠へ転用しない。Coordinator 側 gate に残す。 |
| rf#1171 ADR/index | 非有限 PCM policy seam の配置 ADR と index 更新 | upstream docs として記録 | crate source ではない。consumer 採用や製品解釈変更をしない。 |
| rf#1197 legacy UI removal | `ui/browser-test` / `ui/showcase` 55 files、7,386 deletions。upstream mise から関連 install/check/test/build/browser lane を削除し、CI/mise/docs を更新 | Synvelis 機能退行とはみなさない | Synvelis vendor 対象は `ui/core`、`ui/components`、`ui/binding`、`ui/viz`、`ui/guitest` であり、いずれも diff 0。legacy removal は vendor 対象外。vendor sync、UI lane、pin guard で非回帰を確認する。 |

## Synvelis dependency tree との交差

- 36 個の ruviform package が Synvelis lockfile に入る。range 内 crate diff は 0 だが、全 package の resolved rev が変わるため、runner、fixture、host、headless test graph は同一 locked graph から再 build される。
- wire protocol、TIM-03/TIM-04/PC-C4 fixture contract、`crates/ruviform-plugin-*` source diff は range 内にない。それでも artifact-dependent lane の skip を Pass にせず、dedicated lane で build と実走を確認する。
- upstream legacy browser/showcase removal は Synvelis vendor package外である。`ui/vendor/ruviform` には `ui/core`、`ui/components`、`ui/binding`、`ui/viz`、`ui/guitest` だけが入る。
- rf#1191 driver/harness は Rust crate source ではないが、consumer virtual endpoint workflow が pinned ruviform checkout から driver/harness を provision する経路に入る。本 slice はその provisioning input を更新するだけで、provisioned EXT-L3 rerun を行わない。

## 判断

target range は Rust crate source non-change である。pin bump の意味は、rf#1191 が変更した test-signed driver capability、eject precheck、remove/recreate fallback、capability/veto artifact capture、actual stimulus detail separation を pinned checkout 経由の consumer EXT-L3 evidence に載せることにある。consumer 側の新機能採用、rf#1191 harness の製品解釈への反映、virtual endpoint acceptance の完了扱いは行わない。adapter fix 不要かどうかは upstream diff の外形だけで判断せず、canonical lane の compile/lint/test 実測で確認する。最終採否と lane 結果は `sv28-ruviform-pin-543dced7-validation-summary.md` を正とする。

## post-target drift

freeze 時点で upstream main は fixed target `543dced72218c93df510896a618024fe4eb80748` と一致した。2026-12-05T16:17Z の再測定では upstream main が `3fcdc3ed2f6cc7a88cb4614ac769dac3044d4c3d` へ進んでいた。`543dced7..3fcdc3ed` は 3 commits、12 files / +2,892 / -151 で、rf#251 closeout evidence 更新、rf#1118 closeout reassessment 3 の最終監査証跡と docs index 更新のみ。`crates/` diff 0 files、upstream `Cargo.lock` diff 0 files。fixed target `543dced7` は変更せず、この drift は次回 pin bump の入力として記録する。raw evidence は `sv28-ruviform-pin-543dced7-freeze-range-raw.txt`。
