# Evidence — synvelis#127 TIM-03 rf#1220 dynamic musical transport revalidation

slice `sv127-rf1220-revalidation`（Refs #127。継続 tracker であり Issue close ではない）。ruviform#1220 で修正された PPQN480 project source → CLAP/VST3 adapter PPQN960 の musical transport continuation regression を、Synvelis production composition path で再検証した。

machine-readable 実測値: `evidence/sv127/dynamic-musical-transport.jsonl`
raw logs / command summary: `evidence/sv127/dynamic-musical-transport/`
補強 evidence: `evidence/sv127/tim03-s1-arbitrary-interior-scheduling/{clap,vst3}.jsonl`

## Anchor — 対象 SHA・baseline・環境

- branch: `scarecrow173/sv127-rf1220-revalidation`
- implementation/runtime target SHA: `47aa651e287e12e8aac83ba479c5a626f03f125b`（implementation + test + arbitrary-interior evidence。evidence-only commit はこの検証後に追加した）
- fmt revalidation target SHA: `2b186e924481415d27fc585f821177db2afff13e`（origin/main `1ace6465` merge後。merge差分は sv929 fmt batching fixとその evidence）
- dependency commit: `fc29b2a7`（ruviform lockfile更新）
- original branch merge-base: `fca1d60c2793c99255b8db7966029e840461d8e8`
- OS/Arch: Windows x86_64（Orca worktree `G:\orca\workspaces\synvelis\sv127-rf1220-revalidation`）
- ruviform pin before: `511e1a7944c35797942ba065c092b9263067c48a`（既存 dynamic evidence）/ merge-base lockfile `437aaa8ab81a23c92915573dcd56c50fbb817899`
- ruviform pin after: `4370bd7cebfb53b21e2e196a2e53580b5c3f9524`
- ruviform lock source count: 36（`check-ruviform-rev` は 36 sources / lockfile-primary / REV match）
- `mise run sync-ui-deps`: `ruviform ui/* already synced @ 4370bd7ceb`

## Consumer implementation

production composition 経路の out-of-process L1 route は `l1.frame_indexed_pcm.v1` を explicit opt-in する。manual registration や in-process routeへ暗黙適用しない。これは rf#1206 の frame-indexed PCM contract を consumer 側で有効化するものであり、transport scheduler の責務を PCM copy layerへ移す workaround ではない。

unit evidence は `synvelis-player` の host testsで、production constructor routeだけが opt-in集合に入り、manual registrationが暗黙upgradeされないことを確認する。real ABI evidence は production composition → semantic routing engine → `PluginHostProcessors` → real out-of-process VST3/CLAP runner を通る。direct endpoint process APIや caller-supplied `TransportInfo` は使用していない。

## rf#1220 rows — frame-exact verdict

3000 BPM・48 kHz では adapter PPQN960 tick が 1 frame に一致する。host PPQN480 delta 288 ticks は PPQN960 projectionで 576 framesであり、独立計算 `ceil(delta * sample_rate * 60000 / (bpm_milli * adapter_ppqn)) + lookahead_frames + boundary_frames` を使う。W100/B1 と W100/B99 では最初の continuation lengthが project tickの整数倍にならず、旧 nearest-even projection の位相量子化が出る rows である。W128/B100 は整数倍になる positive controlである。

| row | positive control | expected | CLAP observed | VST3 observed | ±1 sensitivity | verdict |
| --- | --- | ---: | --- | --- | --- | --- |
| W128/B100 | yes | `[932]` | `[932]` | `[932]` | exact frame present / adjacent frames absent | pass |
| W100/B1 | no | `[777]` | `[777]` | `[777]` | exact frame present / adjacent frames absent | pass |
| W100/B99 | no | `[875]` | `[875]` | `[875]` | exact frame present / adjacent frames absent | pass |

`minus_one_frame_matched=false` と `plus_one_frame_matched=false` が両 format・全 rowで記録されている。したがって ±1 frame probeは意図どおり Failであり、sensitivity verdictは Passである。scheduled Stop/Seek/Play receiptは3件とも correlation tokenに対応する `Applied` で、`reason` は空だった。

## 従来 rows との比較

`evidence/sv127/dynamic-musical-transport.jsonl` の `verification_context.comparison_to_previous_rows` に machine-readable comparisonを記録した。従来 rowsは退化していない。

| conventional rows | previous | current | comparison |
| --- | --- | --- | --- |
| positive seek clicks | expected/observed 704, 640, 576 | expected/observed 704, 640, 576 | unchanged pass |
| dynamic before-measured | expected/observed 672 | expected/observed 672 | unchanged pass |
| dynamic while-playing | expected/observed 632 | expected/observed 632 | unchanged pass |
| loop clicks | `[1024,1792]` | `[1024,1792]` | unchanged pass |

arbitrary-interior S1 laneの tiny-edge comparisonでも、同じ理想 frameに対する旧PCM quantizationが解消した。

| row | expected | previous observed / verdict | current observed / verdict |
| --- | ---: | --- | --- |
| seek-single-W128-B100 | `[932]` | `[932]` / pass | `[932]` / pass |
| seek-single-W100-B1 | `[777]` | `[776]` / unsupported | `[777]` / pass |
| seek-single-W100-B99 | `[875]` | `[876]` / unsupported | `[875]` / pass |

両 formatとも arbitrary-interior 35 rows中35 rowsが Pass、Unsupported 0になった。以前は29 Pass・6 Unsupportedだった。

## Canonical verification（local）

| command | kind | OS | exit | result | raw log |
| --- | --- | --- | ---: | --- | --- |
| `mise run sync-ui-deps` | canonical | Windows x86_64 | 0 | Pass | `dynamic-musical-transport/sync-ui-deps.log` |
| `mise run check-ruviform-rev` | canonical | Windows x86_64 | 0 | Pass | `dynamic-musical-transport/check-ruviform-rev.log` |
| `mise run fmt-check` | canonical | Windows x86_64 | 0 | Pass | `dynamic-musical-transport/fmt-check.log` |
| `mise run test-fmt-batched` | canonical | Windows x86_64 | 0 | Pass | `dynamic-musical-transport/test-fmt-batched.log` |
| `mise exec -- cargo fmt --package synvelis-player --package synvelis-app -- --check` | auxiliary | Windows x86_64 | 0 | Pass | `dynamic-musical-transport/rustfmt-package-aux.log` |
| `mise run check synvelis-player` | canonical | Windows x86_64 | 0 | Pass | `dynamic-musical-transport/check-synvelis-player.log` |
| `mise run lint synvelis-player` | canonical | Windows x86_64 | 0 | Pass | `dynamic-musical-transport/lint-synvelis-player.log` |
| `mise run test synvelis-player` | canonical | Windows x86_64 | 0 | Pass | `dynamic-musical-transport/test-synvelis-player.log` |
| `mise run check synvelis-app` | canonical | Windows x86_64 | 0 | Pass | `dynamic-musical-transport/check-synvelis-app.log` |
| `mise run lint synvelis-app` | canonical | Windows x86_64 | 0 | Pass | `dynamic-musical-transport/lint-synvelis-app.log` |
| `mise run test synvelis-app` | canonical | Windows x86_64 | 0 | Pass | `dynamic-musical-transport/test-synvelis-app.log` |
| `mise run test-tim03-dynamic-musical-transport` | canonical | Windows x86_64 | 0 | Pass | `dynamic-musical-transport/test-tim03-dynamic-musical-transport.log` |
| `cargo test --locked -p synvelis-app --test tim03_l1_arbitrary_interior_scheduling -- --ignored --test-threads=1 --nocapture` | auxiliary | Windows x86_64 | 0 | Pass | `dynamic-musical-transport/test-tim03-arbitrary-interior-scheduling.log` |

machine-readable command summary: `dynamic-musical-transport/canonical-results.tsv`

origin/main の sv929 fmt batching fixを mergeした後、`mise run fmt-check` は exit 0で Passした（410 target roots / 1 edition / 2 rustfmt batches）。`mise run test-fmt-batched` も exit 0で pass 3 / fail 0だった。変更package scopedの rustfmt checkの補助証拠も残すが、workspace-wide canonical `fmt-check` の失敗を補うための代替ではない。runtime/check evidenceは merge前の implementation targetで取得し、merge差分が fmt/mise/toolsと sv929 evidenceだけであることを確認した。

## pstack Verification

- Runtime Verification: Pass（required runtime scope）。canonical runtime evidenceは `mise run test-tim03-dynamic-musical-transport` が実VST3/CLAP fixture binary・実runner child process・production composition・scheduled transport control・control receipts・independent PCM oracleを駆動して exit 0 だったことである。GUI runtime driveは NotApplicable（headless production control/plugin ABI境界）。
- Formal Verification: NotApplicable。formal verification対象の wire codec / authorization boundary / concurrency modelを変更していない。
- Review-protocol-equivalent: Pass、remaining P0/P1 blocker 0。変更は ruviform pin更新、production L1 routeの frame-indexed opt-in、rf#1220 production oracle、関連 evidenceに限定される。fmt/mise/tools領域には手を入れていない。

## Honest non-scope / remaining work

full dynamic tempo edit matrix、automation parameter matrix expansion、full frame/boundary matrix、fault/state/crash isolation、GUI/Native Dock/EXT-L3、macOS/Linux runtime、3OS CI、AudioLens cross-consumerは NotRun/follow-up。S2 scheduled plan install matrixの historical tiny-edge Unsupported分類はこの sliceの canonical対象外であり、ここでは dynamic musical transportと S1 arbitrary-interior rowsだけを再検証した。
