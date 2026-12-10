# PC-C4 L1 transport binding consistency — verification record

- 実行日時: 2026-12-11 (Windows)
- base main: `d2ec45da`（worktree `G:\orca\workspaces\synvelis\sv101-pc-c4-audit`）
- ブランチ: `scarecrow173/sv101-pc-c4-audit`（PR #969 head branch、Issue #101 監査の実装 slice）
- 検証対象 commit: `f81bdeb299f1973aa4492a9f05f77529e1b14017`（code/test/docs を含む最終検証 head。全 lane はこの commit の clean tree で実行）
- 補助証拠の head SHA 解釈: 本ファイルと `.jsonl` は evidence 専用の後続 commit に入る。`.jsonl` 各行の `"head"` field が lane 実行時の `git rev-parse HEAD`（= `f81bdeb2…`）を記録し、evidence 追加 commit のみが PR head を進める。`git diff f81bdeb2..<PR head>` が evidence 2 ファイルのみであることで、lane 結果が PR head 内容へそのまま有効であることを確認できる。
- machine-readable evidence: `evidence/sv101/pc-c4-l1-transport-binding.jsonl`（canonical run から抽出）
- 正本ドキュメント: `docs/test-specs/pc-c4-l1-transport-binding.md`、`docs/impl/ir/pc-c4-l1-transport-binding.md`

## 必須検証コマンド結果（全て mise 経由・正規）

| コマンド | 結果 | exit |
| --- | --- | --- |
| `mise run fmt-check` | Pass | 0 |
| `mise run check synvelis-app` | Pass | 0 |
| `mise run lint synvelis-app` | Pass | 0 |
| `mise run test synvelis-app` | Pass | 0 |
| `mise run test-rt` | Pass | 0 |
| `mise run test-pc-c4-l1-transport` | Pass（2/2 tests） | 0 |

## スコープ

Issue #101（PC-C4 実 Plugin Parameter Binding）監査の実装 slice。既存 evidence で
PLUG-C4-01/02/03/05 は達成済みと判断し、残った PLUG-C4-04 のうち transport 変異
（Loop/Seek/Play/Stop/ClearLoop）を跨いだ verified `PluginParameterBinding`
record の generation-pin 一貫性を、production L1 route（real VST3/CLAP
`test_gain` fixture、out-of-process）で新規に検証する test を追加した。
production semantic の変更はない（test・mise task・docs/evidence のみ）。
Judge review 指摘を受け、PCM oracle を baseline `input*1.0` block の存在と
gain stage 順序（block index で `1.0 → 0.75 → 0.5` が単調）の assert へ強化し、
evidence JSON に lane HEAD commit（`"head"`）と baseline gain block 一覧を追加した。

## 実測 artifact と verdict

| format | fixture SHA-256 | runner SHA-256 | production activation | verdict |
| --- | --- | --- | --- | --- |
| CLAP | `b964127eb6371ebb1ebc42e9e5d4b5f09c3e0baff9edd5c838ae41e86609cbdb` | `2b45bc1ed9ef521c33ecb4c67cf0b349aec0439b34f1d86be7b396f5d58d4fad` | `Active` generation 1 | Pass |
| VST3 | `79b515765e883bf2218cd52511e01ff7a62731282a52585eb50bbe7ad1c70c5f` | `ba8a24f98d744cae2759611c1da25d9c2b01fed749d061e1a51bd1f2fe5a972f` | `Active` generation 1 | Pass |

runner は `mise run test-pc-c4-l1-transport` が build する Synvelis 所有
test-only artifact。fixture/runner 解決と sibling staging は既存 TIM-03 L1
contract（`tests/common/tim03_l1.rs`）を再利用した。ruviform resolved revision
`b252684211675b7bcc1f5cfd0a0611f7858d9165`（pin 更新なし）。fixture cdylib の
SHA-256 は build 生成物のため前回記録値から変わり得る（runner SHA-256 は不変）が、
run ごとに `staged == resolved` の sha256 照合を test が fail-closed で行う。

## binding record / generation oracle（両 format 同一結果）

publish 時 baseline: stable instance id 1 = persisted instance 1、
`plugin_param=0`、graph generation 1、capability generation は format 依存の
実値（CLAP `14474184318287447997`、VST3 `8348901896611839298`）、frame base
`48000/1`、node は generation-pin された source-map entry と一致。

5 phase の全てで `binding(target)` が baseline と `PartialEq` 全 field 一致
（`record_equal_after_all_transport_mutations: true`）、`control_generation`
は 1 で不変、observed `transport_generation` は `[0,3,4,5,7,7]` と単調非減少
（initial 0 からの前進を確認）、wrong-target observation は累計 0 件。

| phase | commands | observed span（status / position / loop / occurrence / transport gen / plan gen） |
| --- | --- | --- |
| loop_seek_play_automation | SetLoop[1/60,1/36) + Seek 1/45 + Play + automation 17/720 | Playing / 513 / [385,641] / 7 / tg 3 / plan 2 |
| manual_fast_write | fast write 0.25 @ folded position | Playing / 513 / [385,641] / 19 / tg 4 / plan 3 |
| stop | Stop | Stopped / 0 / [385,641] / 20 / tg 5 / plan 3 |
| seek_play_inside_loop | Seek 1/40 + Play | Playing / 577 / [385,641] / 23 / tg 7 / plan 3 |
| clear_loop | ClearLoop | Playing / 2369 / none / 24 / tg 7 / plan 3 |

conversion evidence: LoopStart `1/60`→385、LoopEnd `1/36`→641、Seek `1/45`→513、
Seek2 `1/40`→577、Automation `17/720`→545（全て project beat → media frame、
verified frame base `48000/1`）。automation tick evidence は `evaluated=1,
events=1, dispatch_errors=0`。fast write は folded loop domain に stamp した
position で `Dispatched` を観測（position frame は両 format で phase ごとに
jsonl 記録）。`plan_generation` が 2→3 へ進んでも binding record は不変であり、
node plan 再構築が binding を再発行しないことを確認した。

## PCM oracle

両 format で block classification が一致: silence blocks 0..1、
`input*1.0` block 2（baseline default gain）、transition `other` block 3、
`input*0.75` blocks 4..10（automation plain gain）、`other` block 11、
`input*0.5` blocks 12..30（fast write plain gain）。

強化後の assert 範囲（sample 値を `INPUT * gain` 比で照合する独立 oracle
`pcm_gain_blocks`）: baseline gain=1.0 の block が少なくとも 1 件存在し、
`input*0.75`・`input*0.5` の block がそれぞれ存在し、かつ block index 順で
全ての gain=1.0 block が全ての gain=0.75 block に、全ての gain=0.75 block が
全ての gain=0.5 block に先行する（初期 gain 誤りや 0.5→0.75 の逆順適用を
検出する）。normalized 値を plain gain と誤認した `input*0.25` /
`input*0.375` block は 0 件。`test_gain` は plugin 側 transport
を消費しないため、PCM は host-side application と value law の oracle であり、
plugin-side transport consumption oracle ではない。

## evidence matrix

| lane / scope | verdict | evidence |
| --- | --- | --- |
| binding record equality across SetLoop/Seek/Play/Stop/ClearLoop | Pass | 5 phase 全て `binding_record_equal: true`、最終 sweep でも `PartialEq` 一致 |
| control surface generation stability | Pass | 全 phase `control_generation=1` |
| transport generation monotonicity | Pass | `[0,3,4,5,7,7]`、initial から前進 |
| observed span honesty（status/loop/folded position/occurrence） | Pass | phase 表のとおり両 format 一致 |
| wrong-target observation | Pass | 累計 0 件 |
| automation + fast write dispatch on bound target | Pass | 全 observation `Dispatched`、bound target のみ |
| PCM gain progression oracle | Pass | baseline `input*1.0` block 存在 + `0.75`→`0.5` stage 順序 assert、normalized-as-plain 0 件 |
| lane HEAD binding | Pass | `.jsonl` 各行 `"head"` = `f81bdeb2…`、検証対象 commit と一致 |
| plugin-side transport consumption | NotRun | `test_gain` は `TransportInfo` を消費しない。TIM-03 instrument lane が所有 |
| plugin restart/re-attach binding re-mint | NotRun | upstream detach/reattach 契約がこの seam に不在 |
| GraphPlan swap generation replacement | NotRun（既存 evidence あり） | `pc_c4_l1_real_abi_binding` の generation evidence が所有 |
| sample-exact PCM frame offset | NotRun | frame precision は control ledger/observed span が証拠。PCM は value/law oracle |
| offline export parity on real ABI | NotRun | TIM-04 lane |
| plugin GUI value change | NotRun | 外部 gate（Issue 記載の #114 系） |
| GUI/Native Dock/EXT-L3、provisioned endpoint、macOS/Linux | NotRun | 本 slice 範囲外。merge 後 CI で追跡 |

## Known limitations

- `ClearLoop` phase の observed `transport_generation` は前 phase と同じ 7
  （loop 解除は transport state 遷移を伴わない観測。単調非減少の assert 範囲内で
  あり、逆行なしを確認）。
- PCM は lookahead block を含む value/law evidence であり、sample-exact frame
  offset は主張しない。
- ローカル検証は変更範囲の検証であり、統合検証は merge 後の対象 SHA の CI 証拠。
- docs index（`docs/**/README.md`）は未同期のまま。Coordinator が統合時に整備する。

## post-merge 再検証（freshness rebase、2026-12-11 Windows）

- merge: `origin/main` `f3bb83d5`（#963 input boundary、#967/#968 evidence 等を含む）を
  `scarecrow173/sv101-pc-c4-audit` へ merge。ort strategy でコンフリクトなし。
- post-merge head: `df9765859cc23acd9f58679f85a9a40d43fbaa5b`（merge commit、
  working tree clean で全 lane を実行）。
- merge による build 設定差分なし（`Cargo.toml`/`Cargo.lock`/`mise.toml` 不変、
  ruviform resolved revision `b2526842…` 維持）。

| コマンド | 結果 | exit |
| --- | --- | --- |
| `mise run fmt-check` | Pass | 0 |
| `mise run check synvelis-app` | Pass | 0 |
| `mise run lint synvelis-app` | Pass | 0 |
| `mise run test synvelis-app` | Pass | 0 |
| `mise run test-rt` | Pass | 0 |
| `mise run test-pc-c4-l1-transport` | Pass（2/2 tests） | 0 |

- `pc-c4-l1-transport-binding.jsonl` 末尾 2 行が本 run の canonical 出力
  （clap / vst3、`"head"` = `df976585…`）。既存 2 行（`f81bdeb2…`）との差分は
  `head` field のみで、binding record・PCM oracle・phase 観測値は全て一致した。
  既存証跡は削除せず追記のみ。
