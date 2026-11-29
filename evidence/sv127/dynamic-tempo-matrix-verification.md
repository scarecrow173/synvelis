# TIM-03 dynamic tempo edit matrix 検証記録

対象は Issue #127 の partial slice `tim03-dynamic-tempo-edit-matrix-headless-s1`。headless fake plugin endpoint まで届く dynamic tempo edit matrix を finite に列挙し、tempo/PPQN edit 後も parameter/MIDI plan event が payload・順序・source sequence・transport-generation binding・staged MIDI を保ち、stale delivery が 0 であることを検証した。production code は変更していない。

## 対象 SHA・環境・依存

| 項目 | 値 |
| --- | --- |
| matrix rows の `tested_sha` | `af39fc76f3ed7362baf68cc3392dc046c84d00c0` |
| base `origin/main` | `66dfcca20a24c30ca325232846b4b785f6fb32a3`（merge commit `af39fc76f3ed7362baf68cc3392dc046c84d00c0` で取り込み済み） |
| OS | Microsoft Windows Version 10.0.26300.9974、x86_64 |
| ruviform resolved revision | `511e1a7944c35797942ba065c092b9263067c48a`（変更なし） |
| `Cargo.toml` / `Cargo.lock` / `mise.toml` | 変更なし |
| production code | 変更なし。欠陥は再現せず、`musical_transport.rs` / `dispatch.rs` / `routing_control.rs` の修正は不要だった |

`tested_sha` は最新 `origin/main` 取り込み後の merge commit で targeted matrix を再実行した SHA を示す。その後の evidence/docs update は test・production code を変更しない。

## 証拠レベルと昇格禁止

本 evidence は `OS-L1-headless-fake-plugin` であり、real CLAP/VST3/AU ABI、app L1 artifact lane、GUI-L2、EXT-L3、merged-main CI、Issue #127 全体の acceptance evidence ではない。JSONL の全 46 行で `real_abi=NotRun`、`gui_l2=NotRun`、`ext_l3=NotRun` を明示し、fake/headless Pass を上位レイヤー Pass に昇格していない。

## 有限行列と結果

machine-readable rows は [dynamic-tempo-matrix.jsonl](dynamic-tempo-matrix.jsonl)。46 行すべてに `input`、`expected`、`observed`、`verdict`、`tested_sha` があり、`tested_sha` の null は 0 件。結果は **44 Pass / 2 Unsupported / 0 Fail**。

| row family | 件数 | verdict | 代表 oracle |
| --- | ---: | --- | --- |
| `boundary_refresh` | 12 | 12 Pass | W=100/128/256 × offset 0/1/100/last。refresh 後の parameter 3 件と MIDI 1 件が exact frame offset・source-sequence 順で 1 回だけ届く。post-refresh physical process lengths は `[window, window]`。 |
| `transport_state_edit_position` | 24 | 24 Pass | stopped/paused/playing × linear edit 前・一致・後、seek target 前後、loop region 前・内・後。far-future event の wrong delivery は 0、再開後 BPM/PPQN は新しい map の exact projection。 |
| `generation_stale` | 1 | 1 Pass | generation 1 に bind した parameter は seek 後 0 配信。unbound parameter 2 件と MIDI 1 件は保持。 |
| `edit_sequence` | 5 | 5 Pass | 連続 edit、undo、redo、undo 後分岐。revision 番号ではなく persisted snapshot identity で current を判定する。 |
| `ppqn_change` | 1 | 1 Pass | nonzero tempo tick 480 を含む PPQN 480→960 exact change で tick 960、plan/endpoint PPQN 960。固定 960 fallback ではない。 |
| `ppqn_mismatch` | 1 | 1 Pass | boundary fault injection による project PPQN 960 / tempo-map PPQN 480 は typed `PpqnMismatch`。musical source は unavailable/fail-closed。 |
| `unsupported_operations` | 2 | 2 Unsupported | tempo remove/update は production `ProjectOp` で表現不能。test-only mutation や捏造 op で positive にしない。 |

### 境界と代表点

window=100/offset=100 は範囲内へ clamp せず、次 block head の意味論として frame offset 0 で判定した。offset=last はそれぞれ 99/127/255。playing position は連続値なので、120 BPM・48 kHz・project PPQN 480（1 tick=50 frames）の代表格子に離散化した。loop wrap そのものの physical-call geometry は既存 frame/boundary matrix の責務であり、本 slice では loop region に対する edit position の関係だけを扱う。

### stale negative の読み方

stale suppression の authoritative negative は `generation-bound-seek-stale-suppression` 行である。boundary rows には valid generation-bound event の保存と exactly-once/frame offset の判定があり、全 boundary row 自体が stale negative scenario であるとは主張しない。

### unsupported の理由

`unsupported-tempo-remove` と `unsupported-tempo-update` は、tempo に作用する production `ProjectOp` として `AddTempoEvent` / `AddSignatureEvent` / `SetProjectPpqn` はある一方、committed tempo event を remove/update する op がないため Unsupported とした。行列から silent skip せず、JSONL に `unsupported_reason` を残した。

## canonical verification commands

canonical lane の raw output は `evidence/sv127/dynamic-tempo-matrix/` 配下。final status は次表のとおり。targeted test invocation は JSONL 抽出の補助証拠であり、canonical package lane の代替ではない。

| command | exit | verdict / classification |
| --- | ---: | --- |
| `mise run fmt-check` | 1 | InfrastructureFailure。Windows path length 依存で rustfmt 起動前に `os error 206` (`ファイル名または拡張子が長すぎます。`)。成功条件は弱めていない。 |
| `mise exec -- cargo fmt -p synvelis-player -- --check` | 0 | 補助証拠（canonical = mise）。canonical `fmt-check` の失敗を代替しない。 |
| `mise run check synvelis-player` | 0 | Pass |
| `mise run lint synvelis-player` | 0 | Pass |
| `mise run test synvelis-player` | 0 | Pass。package lane 内に本 matrix の 3 tests を含む。 |
| `TIM03_VERIFIED_SHA=af39fc76f3ed7362baf68cc3392dc046c84d00c0 mise exec -- cargo test --locked -p synvelis-player --test tim03_dynamic_tempo_matrix -- --nocapture --test-threads=1` | 0 | 補助証拠。3 tests passed。stdout から 46 JSONL rows を抽出。 |
| `mise run test-rt` | 0 | Pass。workspace の RT no-alloc/no-block contract tests。 |
| `mise run check-headless-deps` | 0 | Pass。12 headless crates に GUI framework dependency なし。 |
| `mise exec -- prek run --all-files` | 0 | Pass。canonical batch。最終 staged tree へも supplement rerun を記録する。 |
| `mise run check synvelis-app` / `lint synvelis-app` / `test synvelis-app` | NotRun | `synvelis-player` の public API/behavior を変更していないため本 slice の必須追加 lane ではない。 |

`canonical-results.tsv` は script が記録した exit code の正本。`fmt-check` は InfrastructureFailure であり Pass に転記しない。

## 受入 slice ごとの判定

| 受入 slice | verdict | evidence |
| --- | --- | --- |
| exact source identity、event payload/order/source sequence/transport-generation binding/staged MIDI 保存 | Pass（headless OS-L1） | `transport_state_edit_position`、`boundary_refresh`、structural assertions。production `refresh_musical_plan` が `Play` を発行しないことも matrix で保持。 |
| stale plan suppression と wrong delivery 0 | Pass（headless OS-L1） | generation-bound row で bound event 0 / wrong delivery 0。state rows で far-future event 0。 |
| stopped / paused / playing | Pass（headless OS-L1） | 3 状態 × 8 geometry の 24 rows。stopped/paused は再開後 endpoint で musical transport を判定し、停止中の musical info を捏造しない。 |
| seek/loop 前後の位置関係 | Pass（headless OS-L1） | seek target 前後 6 rows、loop region 前・内・後 9 rows。loop wrap geometry 自体は既存 frame/boundary evidence に留める。 |
| edit position が current position の前・一致・後 | Pass（headless OS-L1） | linear 前・一致・後 9 rows。 |
| block boundary 0/1/100/last | Pass（headless OS-L1） | 12 rows。W100/B100 は clamp ではなく next-block-boundary。 |
| 連続 edit / undo / redo / divergent edit | Pass（headless OS-L1） | `edit_sequence` 5 rows。同一 revision へ再利用された divergent B は古い snapshot と混同しない。 |
| PPQN 変更 / PPQN mismatch | Pass（headless OS-L1） | exact reprojection positive 1 row、typed fail-closed negative 1 row。固定 960 fallback なし。 |
| tempo remove/update | Unsupported | production `ProjectOp` で表現不能。捏造しない。 |
| real ABI/app L1/GUI-L2/EXT-L3/3OS CI | NotRun | 本 slice の対象外。local headless Pass を integration acceptance にしない。 |
| RT NoAlloc/NoBlock | Pass | `mise run test-rt` exit 0。matrix 自体は RT allocation scan を追加しない。 |

## Runtime Verification / Formal Verification

| verification class | verdict | basis |
| --- | --- | --- |
| Runtime Verification | Pass for the executable scope actually run | player check/lint/test、targeted matrix、test-rt、check-headless-deps、prek は exit 0。`fmt-check` は InfrastructureFailure であり Pass に転記しない。 |
| Formal Verification | NotApplicable / NotRun | Kani・Lean・model checking・proof artifact は追加していない。headless executable matrix の証拠に限定する。 |

## Pass/Fail/NotRun/Unsupported/InfrastructureFailure の分離

- Pass: headless matrix 44 rows、canonical player check/lint/test、targeted matrix lane、test-rt、check-headless-deps、prek。
- Fail: 現時点で未解決の product/test failure はない。
- NotRun: real ABI、app L1 artifact lane、GUI-L2、EXT-L3、macOS/Linux runtime、3OS/MSRV/merged-main CI、AudioLens cross-consumer、full dynamic tempo matrix の artifact-dependent 部分。
- Unsupported: tempo remove/update。
- InfrastructureFailure: canonical `fmt-check` の Windows path-length `os error 206`。

## Raw evidence inventory

- `dynamic-tempo-matrix.jsonl` — 46 machine-readable rows
- `dynamic-tempo-matrix/run-canonical.sh` — canonical lane 実行 script
- `dynamic-tempo-matrix/canonical-results.tsv` — canonical lane exit code
- `dynamic-tempo-matrix/matrix-targeted.log` / `matrix-targeted.exit` — JSONL 抽出に使った targeted test raw output
- `dynamic-tempo-matrix/fmt-check.log` — canonical fmt infrastructure failure
- `dynamic-tempo-matrix/check-player.log` / `lint-player.log` / `test-player.log` — player canonical lanes
- `dynamic-tempo-matrix/test-rt.log` / `check-headless-deps.log` / `prek.log` — 残りの canonical lanes
- `dynamic-tempo-matrix/prek-final.log` / `prek-final.exit` — 最終 staged tree に対する supplement rerun
- `dynamic-tempo-matrix/review.md` — self-review / validation の役割分離記録
- `dynamic-tempo-matrix/rustfmt-package-check.log` / `.exit` — package-scoped rustfmt の補助証拠
