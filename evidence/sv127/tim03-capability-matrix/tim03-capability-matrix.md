# TIM-03 Capability Matrix — 実測

Windows x86_64 の production L1 経路で、CLAP/VST3 の実 ABI fixture を対象に capability matrix を測定した。本 slice の主な更新は instrument-timing セルで、production MIDI clip pipeline 経由の note-on/note-off lifecycle を release 完了後まで測定したことである。960 tick(24,000 frame)の note 長は変更していない。測定窓は 106 blocks × 256 frames = 27,136 output frames、L1 lookahead は 512 frames で、入力空間 26,624 frames を観測する。

| ABI | instrument lifecycle | onset output frame | note-off output frame | release complete | release 完了後の exact silence |
| --- | --- | ---: | ---: | ---: | ---: |
| CLAP | Pass / `FrameAccurateEvents` | 612 | 24,612 | 27,012 | 124 frames |
| VST3 | Pass / `FrameAccurateEvents` | 612 | 24,612 | 27,012 | 124 frames |

note-on cue frame 100 と note-off cue frame 24,100 は RF#628 `MidiScenario`/`MidiCue` の固定入力であり、期待配送 frame は `midi_expected_playthrough` から独立に導く。production compile は note-on media frame 9,700、note-off media frame 33,700 への cross-check に留める。期待 PCM は deterministic triangle voice、`(2400 - k) / 2400` の release envelope、release 完了後の inactive silence、および production project-owned musical transport による fixture click law から独立生成し、production output から複写しない。transport click は output frame 14,923 の 1 回だけで release tail に入らない。observed stereo PCM は expected stereo PCM と全測定窓で bit 一致し、`RunMetadata` の expected/observed digest も一致した。

[matrix.jsonl](matrix.jsonl) は各 ABI について `Pass` 5 件、`Unsupported` 5 件、`Unknown` 1 件、`NotRun` 1 件を収録する(ABI あたり 12 行、合計 24 行)。`Pass` は RF `#630` gain step、object detach receipt、instrument-timing note lifecycle、fault timing、full fault matrix である。declared re-observation は gain row 内の再構成証拠であり、独立 row ではない。`Unsupported` は任意の窓内 transport command、同一窓の複数 automation、同一時刻の重複、同一プラグイン内の同時順序、production scan/registry 等である。`Unknown` はこの lane で未測定の Stateful 精度、`NotRun` は外部ゲートである。

RF `#628` 固定 oracle 統合では、gain セルが `PcmFixture` provenance・`pcm_reference_block`・`pcm_assert_eq`・Case Schema v1 `RunMetadata` を保持し、gain step 則は Synvelis 所有 oracle `synvelis.rf630.gain-step/v1` である。instrument-timing セルは onset law `synvelis.tim03.note-on-onset/v1` と同格の release law `synvelis.tim03.note-off-release/v1` を使う。`caller_supplied_transport_info` と `direct_endpoint_injection` は両 ABI で false、staged note event count は 2 である。

output-loss boundaryは明示する。production test は direct attach lane の L1 loss counter を参照できないため、release 完了後の無音 block を fresh delivery と主張しない。ただし release 完了前は非ゼロまたは減衰波形を全域 bit 比較するため、dropped/substituted block は不一致として失敗する。note-off resend と note-on retrigger は使っていない。rf#1127 は pinned ruviform `29ee79587b4c80327e7a6532722a7a519a976c52` に収録済みであり、本証拠は upstream test の写経ではなく production pipeline の independent measurement である。

Windows GUI-L2/EXT-L3、macOS/Linux OS-L1、AudioLens との比較、offline export、rf#1040 production musical transport handoff 全体は未受入/NotRun のままである。

## JSONL の再生成

以下は Git Bash からの例。`extract-matrix.mjs` は正規 lane の成功、両 ABI の完走、テスト対象 SHA、行数と verdict、note lifecycle の onset/note-off/release/digest/non-injection を照合する。

```sh
mise run test-tim03-capability-matrix > "$TEMP/capability-matrix.log" 2>&1
result=$?
mise exec -- node evidence/sv127/tim03-capability-matrix/extract-matrix.mjs \
  "$(cygpath -w "$TEMP/capability-matrix.log")" "$result" "$(git rev-parse HEAD)" \
  evidence/sv127/tim03-capability-matrix/matrix.jsonl
```
