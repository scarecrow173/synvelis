# TIM-03 capability matrix verification note

対象は origin/main `8f0d71db7e0ebded0196fd54f043670f4be1b055` を base とする測定コード head `4c6b58e63e7f0cf44d46f2335e04a93937da6623` の working tree である。この記録と matrix evidence をコミットする evidence/docs コミットは測定対象の Rust コードを変更しない。実行環境は Windows x86_64、Rust `rustc 1.99.1 (58cf8f9c3 2026-10-13)`、ruviform resolved revision は `29ee79587b4c80327e7a6532722a7a519a976c52`。以下はローカル検証であり、Issue #127 全体や製品受入の判定ではない。統合検証は merge 後の対象 SHA に対する必須 CI 証拠で行う。

## 初動ゲートと before/after

最新 `origin/main` で matrix row、`note_off_release` derivation、oracle law、`scope_note`、生成済み `matrix.jsonl` を read-only で再確認した。before の `instrument-timing` row は Pass / `FrameAccurateEvents` だったが、その根拠は onset-only law `synvelis.tim03.note-on-onset/v1` であり、note-off/release は「960 tick note-off が 1,280 frame の測定窓外」という consumer/test oracle 境界で Unsupported と明示されていた。rf#1127 は pinned revision に収録済みで、upstream 待ちではなかった。したがって narrow/early-close ではなく note-off/release cell を閉じる slice と判定した。

after では両 ABI の `instrument-timing` row が release law `synvelis.tim03.note-off-release/v1` を primary oracle、onset law `synvelis.tim03.note-on-onset/v1` を peer law とする Pass / `FrameAccurateEvents` である。fixture の 960 tick(24,000 frame)note は変更していない。測定窓は 106 blocks × 256 frames = 27,136 output frames、L1 lookahead は 2 blocks(512 frames)、入力空間 26,624 frames である。output frame は onset 612、note-off 24,612、release complete 27,012、release 完了後 exact silence 124 frames である。

## 観測結果

`mise run test-tim03-capability-matrix` は exit 0、2 passed / 0 failed / 0 ignored で完了した。`extract-matrix.mjs` も exit 0 で 24 rows を `matrix.jsonl` に抽出し、両 ABIとも Pass 5 / Unsupported 5 / Unknown 1 / NotRun 1 を照合した。VST3/CLAP いずれも expected PCM SHA-256 と observed PCM SHA-256 は `ffd35dedfe4d9663488577381d259da75e3776d75a4330aeb892040c3994bf17` で一致し、max abs diff は 0、stereo channel は bit 一致だった。fixture/staged hash、runner hash、input/observation digest、run block geometry の machine-readable 要約は `noteoff-release-measurement.tsv` と `matrix.jsonl` を正本とする。

expected PCM は RF#628 fixed `MidiScenario`/`MidiCue`、120 BPM・48 kHz・PPQN 960 の tick/frame derivation、deterministic triangle voice、`(2400 - k) / 2400` release envelope、release 完了後 inactive silence、および production project-owned musical transport に従う fixture click law から独立に生成した。production compile は note-on media frame 9,700・note-off media frame 33,700 の cross-check に留め、production output を expected へ複写していない。transport click は input frame 14,411 / output frame 14,923 の 1 回だけで release tail に入らない。note-off resend と note-on retrigger は使っていない。

output-loss boundary は限定的に記録する。production test は direct attach lane の L1 loss counter を参照できないため、release 完了後の exact silence を fresh block delivery の証拠にしない。一方、release 完了前は非ゼロまたは減衰波形を全測定窓で bit 比較するため、dropped/substituted block は不一致として fail になる。

残る non-claims は production arbitrary interior scheduling、same-window multi-event automation、same-instant duplicate、same-plugin simultaneous ordering、production scan/registry、stateful timing、offline export、GUI-L2/EXT-L3、macOS/Linux runtime、3OS acceptance、AudioLens cross-consumer、rf#1040 production musical transport handoff 全体である。direct endpoint oracle は production evidence と混同しない。

## pstack Verification

- Runtime Verification: Pass(required runtime scope)。実 VST3/CLAP fixture binary、実 runner child process、production composition/MIDI clip pipeline/control surface を使う canonical lanes が exit 0 で、matrix lane は 2 件の artifact-dependent test を実走した。GUI runtime drive は NotApplicable(本 slice は GUI/Native Dock ではない)。
- Formal Verification: NotRun。formal proof target、wire codec、authorization boundary、concurrency model を変更していない。`check`/`lint`/`test` は canonical verification であり formal proof とは主張しない。
- pstack session subagent review: NotRun。sub-dispatch/session subagent を使わず、親セッションで直接調査・実装・検証した。

## canonical verification

| # | command | exit | verdict |
| ---: | --- | ---: | --- |
| 1 | `mise run fmt-check` | 1 | InfrastructureFailure |
| 2 | `mise run check synvelis-player` | 0 | Pass |
| 3 | `mise run lint synvelis-player` | 0 | Pass |
| 4 | `mise run test synvelis-player` | 0 | Pass |
| 5 | `mise run check synvelis-app` | 0 | Pass |
| 6 | `mise run lint synvelis-app` | 0 | Pass |
| 7 | `mise run test synvelis-app` | 0 | Pass |
| 8 | `mise run test-tim03-capability-matrix` | 0 | Pass(2 passed; extractor exit 0) |
| 9 | `mise run test-tim03-instrument-transport` | 0 | Pass(2 passed) |
| 10 | `mise run test-tim03-l1` | 0 | Pass(2 passed) |
| 11 | `mise run test-tim03-transport` | 0 | Pass(4 passed) |
| 12 | `mise run test-tim03-stateful-boundary` | 0 | Pass(2 passed) |
| 13 | `mise run test-tim03-fault-isolation` | 101 → 0 | Pass on retry(18 passed)。初回は InfrastructureFailure |
| 14 | `mise run test-tim03-frame-boundary-matrix` | 0 | Pass(player matrix 46 passed + real-ABI 2 passed) |
| 15 | `mise run test-rt` | 0 | Pass(filtered workspace run で 191 passed / 0 failed) |
| 16 | `mise run check-headless-deps` | 0 | Pass |
| 17 | `mise run check-ruviform-rev` | 1 | InfrastructureFailure |
| 18 | `mise exec -- prek run --all-files` | 0 | Pass |

補助証拠(canonical = mise): `mise exec -- cargo fmt -p synvelis-player -p synvelis-app -- --check` は exit 0。

分類と理由は次の通りである。

- `fmt-check`: `cargo fmt --all -- --check` が Windows path length `os error 206` で rustfmt 実行前に失敗する既知の環境制約。製品 Fail ではなく InfrastructureFailure とした。scoped package rustfmt は補助証拠として exit 0。
- `check-ruviform-rev`: ignored な generated vendor `ui/vendor/ruviform` の REV が `20a24a66ee90f4d462224391e78c10c93f4f31ba` で、lock resolved `29ee79587b4c80327e7a6532722a7a519a976c52` と不一致。`ui/vendor/**` は lease 外なので再同期せず、worktree artifact 同期の InfrastructureFailure として記録した。
- `test-tim03-fault-isolation`: 初回 exit 101 は `vst3_abort_dedicated_isolation` で independent gain branch の L1 submit が 1 件 `dropped_submits_slot_busy` となったもの。fault lane の production source/test は本 slice で変更しておらず、再実行では 18/18 Pass・gain drop 0 だった。初回は out-of-process child scheduling に依存する transient InfrastructureFailure として残し、retry の exit 0 と両方の log を保持する。失敗を Pass に読み替えない。

raw log と machine-readable lane summary は `canonical-logs/` に保存した。`matrix.jsonl` は test transcript から extractor で再生成し、手編集で verdict を貼り替えていない。
