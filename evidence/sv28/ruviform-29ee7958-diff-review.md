# ruviform pin update diff review — c6d87d19 → 29ee7958

## 基本情報

- 作業日: 2026-12-04（JST）
- 対象 Issue: `scarecrow173/synvelis#28`（常設 tracker。close しない）
- branch: `chore/28-ruviform-pin-current`
- synvelis base SHA: `bc61c936829b17678a24ac96cf26ae07f0c0001e`（dispatch 時点 `origin/main`）
- before ruviform rev: `c6d87d19167aa56f23d9eaa46f02e85f2faf1fa7`
- candidate ruviform rev: `29ee79587b4c80327e7a6532722a7a519a976c52`
- range: `c6d87d19..29ee7958`、34 commits
- OS: Windows x86_64（`x86_64-pc-windows-msvc`）

## dispatch 時再測定と candidate freeze

補助証拠（canonical = mise lane）として、dispatch 時に `git ls-remote`、lockfile、commit range を再測定した。生の測定値は `ruviform-29ee7958-measurements.txt` に記録した。

| 項目 | 結果 |
| --- | --- |
| ruviform `origin/main` at dispatch | `29ee79587b4c80327e7a6532722a7a519a976c52` |
| synvelis `origin/main` at dispatch | `bc61c936829b17678a24ac96cf26ae07f0c0001e` |
| before lockfile ruviform sources | 36 件すべて `c6d87d19167aa56f23d9eaa46f02e85f2faf1fa7` |
| merge-base | `c6d87d19167aa56f23d9eaa46f02e85f2faf1fa7`（fast-forward range） |
| commit count | 34 |
| upstream overall diff | 348 files, +3,185,942 / −976（大半は upstream vendored CPAL・driver/evidence artifact） |
| upstream `crates/` diff | 30 files, +10,478 / −477 |
| wire version | before/candidate とも `WIRE_VERSION = 13` |

検証中に ruviform `origin/main` は `9a96500573b49cb1e300b0be3cf71ccf3f505094` へ 1 commit 前進した。`gh api repos/scarecrow173/ruviform/compare/29ee7958...9a965005`（補助証拠）では、差分は upstream SysVAD comparison の PowerShell tool、docs、evidence の 11 files であり、Rust crate / Cargo dependency 入力を含まない。本 slice は dispatch 時 candidate `29ee7958` を freeze し、この 1 commit は次回 rev-watch の先頭差分として残す。検証中に moving target を追い続けると、検証済み SHA と lockfile SHA が分かれるためである。

## 34 commits の分類

| 分類 | 主な commit | consumer への意味 |
| --- | --- | --- |
| plugin process observability | `b9c55eb2` feat(plugin): process outcome observability (#1133) | `ProcessOutcomeReport`、provenance、overflow counter を additive に追加。synvelis 現行コードは利用しない |
| L1 endpoint detach receipt | `629e26a3` feat(plugin): L1 endpoint detach receipt (#1138) | opaque token と bounded receipt を additive に追加。synvelis 現行コードは利用しない |
| L1 oracle/test fixture | `cb7d2802` (#1127)、`bc31a492` (#1139) | upstream test plugin oracle と delivery budget 語彙を更新。wire version は変わらない |
| audio timestamp contract | `68d89b6a` (#1143)、`e207e245` (#1149) | output/input 分割 chunk の callback timestamp contract を修正。runtime behavior 差分として評価した |
| rf#1118 probes / SysVAD comparison | `b8d8b994` から `29ee7958` | upstream diagnostic probe、vendored CPAL、SysVAD comparison lane。consumer dependency tree への直接 API 影響はない |
| UI/GPUI real-window focus | `57b9f7ac` (#1126) | real Input GUI-L2 harness の初期 focus 観測を修正。synvelis 画面への Input widget 採用ではない |
| driver/MIDI/docs/evidence | `9e3bd27a` 他 | `rvf-virtual-audio` driver、upstream workflows、evidence が中心。Cargo compile 入力外 |

## crate 別依存木交差

| upstream crate | synvelis lockfile | 評価 |
| --- | --- | --- |
| `ruviform-audio-device` | 存在 | timestamp contract の runtime 差分あり。公開 signature の破壊は確認できなかった |
| `ruviform-audio-plugin-bridge` | 存在 | process outcome / detach token / overflow counter は additive。synvelis 側利用なし |
| `ruviform-plugin-host` | 存在 | endpoint detach receipt、process outcome provenance、delivery budget 内部を追加。`WIRE_VERSION` は 13 のまま |
| `ruviform-plugin-test-vst3` / `ruviform-plugin-test-clap` | 存在（test fixture） | upstream test expectation の更新。同一 locked graph から build する dedicated lane で非回帰を確認する |
| `ruviform-audio-test` | 存在 | upstream test file と dev-only probe が中心。library compile 面の API 差分は確認できなかった |
| `ruviform-ui-gpui` | 存在 | real-window focus seed の修正。headless/UI vendor compile 非回帰を canonical laneで確認する |
| `ruviform-midi-device` | 不存在 | 依存木外。loopback test 差分は consumer compile に入らない |
| `ruviform-io-archive` / `ruviform-io-structured` | 不存在 | 本 range の direct consumer impact なし |
| driver `rvf-virtual-audio` / tools / workflows | Cargo dependency ではない | upstream capability の差分として記録するが、consumer Pass には転用しない |

## public API と wire contract

`git diff` の pub-facing 変更を補助調査した。`pub use endpoint::{EndpointBounds, PluginEndpoint}` や bridge re-export の `-` 行は、追加 item を含む複数行 re-export への formatting 変更であり、実際の removal ではない。`crates/` の差分で確認できる主な公開面は次の additive 変更である。

- `ProcessOutcomeProvenance`、`ProcessOutcomeSubstitution`、`ProcessOutcomeUnobservability`、`EndpointProcessOutcome`
- `EndpointDetachToken`、`EndpointDetachStatus`、`EndpointDetachReceipt` と関連 re-export
- `PluginNodeControl::drain_process_outcomes*`、`NodeStatusSnapshot.outcome_overflows`

`synvelis` 側ではこれらの新規 API の利用は 0 件であり、本 slice でも採用しない。`WIRE_VERSION` は before/candidate とも 13 で、runner/test fixture/host は同一 lockfile から build される。wire downgrade や mix-and-match を製品経路へ導入しない。

## bus enumeration / 既存 fixture の状態

ruviform #1020 commit `5580032b9f59c159c2ad5f5fae316cfb280727bc`（`Plugin::buses` / `ErasedPlugin::buses` の `Option<&[BusDescriptor]>` 化）は、before rev `c6d87d19` の ancestor である。したがって本 range の新規破壊的変更ではない。

task spec に列挙された 36 件の test fixture を補助 script で確認した。結果は 36/36 が既に `fn buses(&self) -> Option<&[BusDescriptor]>` を持ち、旧シグネチャ `fn buses(&self) -> &[BusDescriptor]` は 0 件、missing file は 0 件だった。declared table の fixtureは `Some(&BUSES)` を維持し、default/unavailable を表す fixture の意味を変える必要はない。この slice で test fixture source の編集は発生しなかった。

## audio timestamp contract の consumer 影響

upstream #1143/#1149 は、backend packet が分割 chunk へ変換されるときの時刻の意味を修正する。callback は backend invocation instant として保持し、media/chunk position だけを chunk ごとに進める。input では `capture`/`frame_position` が chunk position に従って進む。

synvelis recording の input adapter は `InputCallbackInfo.frame_position` を優先し、無い場合だけ capture stamp 経路へ fail-closed で fallback する。`Xrun` と `ClockDiscontinuity` も別 fault bit へ写像済みである。したがって upstream contract 修正は consumer が既に前提とする「device frame position を優先する」方向へ整合し、source 適応は不要と判断した。実 device / provisioned endpoint の runtime Pass は本 slice では実行しない。

## vendored CPAL と dependency drift

upstream root `Cargo.toml` は `vendor/cpal-0.18.2` を workspace member ではなく `[patch.crates-io]` の path patch として追加した。この patch は upstream repository 内の rf#1118 diagnostic lane 用であり、dependency 側 workspace rootの `[patch]` は synvelis workspaceへ伝播しない。実際、更新後の synvelis `Cargo.lock` は `cpal 0.18.2` を引き続き crates.io registry から解決し、package added/removed/version changed はいずれも 0 件だった。`proptest` は upstream dev-dependency として追加されたが、dependency package の dev-dependencyは consumer lock graphへ新規流入しない。

## lockfile 差分

`mise exec -- cargo update -p ruviform-media-core --precise 29ee79587b4c80327e7a6532722a7a519a976c52`（補助証拠。canonical 検証は mise lane）で更新した結果、`Cargo.lock` diff は 36 source fragment の `-`/`+` 72 行だけだった。

- 36/36 source が `29ee79587b4c80327e7a6532722a7a519a976c52` の単一 SHA。
- package added/removed/version changed は 0 件。
- `Cargo.toml` 差分なし。恒久 `rev` は書いていない。
- `mise run sync-ui-deps` は `synced ruviform ui/* @ 29ee79587b` を報告。
- `mise run check-ruviform-rev` は `resolved 29ee79587b4c80327e7a6532722a7a519a976c52 (36 lockfile sources, lockfile-primary, REV match)` で exit 0。

## additive・未採用候補

| upstream 機能 | 本 slice の扱い |
| --- | --- |
| process outcome observability（#1133） | 未採用・候補。DAW plugin failure diagnostics への利用可否は後続で評価する |
| L1 endpoint detach receipt（#1138） | 未採用・候補。detach lifecycle evidence への利用可否は後続で評価する |
| rf#1118 diagnostic probes / vendored CPAL patch | 未採用。upstream diagnostic lane であり、synvelis dependency graph へは流入しない |
| SysVAD comparison / virtual endpoint tooling | 未採用・候補。synvelis#115 Slice B の consumer workflow とは分離する |
| Input widget（#999） | before rev に既存。本 slice の新規採用ではない |
| ParamNotice（#912） | before rev に既存。本 slice の新規採用ではない |
| provisioning primitive（#1022） | before rev に既存。pin 前進により保持されるが、consumer workflow/manual run は行わない |

## 採否判断

採用と判断した。lock diff は scoped で、必要な source 適応はなく、必須 canonical lane と prek hygiene は short-path validation root / repository hook で Pass した。詳細な lane 結果は `ruviform-29ee7958-validation-summary.md` に記録する。失敗・未実施を Pass と書かない。

## rollback 記録

- 更新前 rev: `c6d87d19167aa56f23d9eaa46f02e85f2faf1fa7`
- target rev: `29ee79587b4c80327e7a6532722a7a519a976c52`
- 手順（未コミット時）: `mise exec -- cargo update -p ruviform-media-core --precise c6d87d19167aa56f23d9eaa46f02e85f2faf1fa7` で lock を戻し、必要なら `git checkout -- Cargo.lock`。その後 `mise run sync-ui-deps` / `mise run check-ruviform-rev` で一致確認。
- 手順（push 後）: force push せず revert PR または新規 dependency rollback PR。
- 実行結果: NotRun（採用のため不要）。

## 実行しない gate（後続 slice）

- `mise run test-recording-real-input`、`mise run test-recording-virtual-endpoint`
- synvelis#115 Slice B の consumer workflow、manual provisioned run、EXT-L3 evidence
- 実 GUI、実 OS Window、実 Plugin Editor/Native Dock、物理 Audio/MIDI 機材、市販 plugin
- ruviform #219/#294・AudioLens #127 への cross-consumer tuple 提出
- merge 後 main SHA の 3OS CI / Daily Full CI（Coordinator が統合検証）

これらは `NotRun` / `Deferred` であり、本 slice のローカル Pass と混同しない。
