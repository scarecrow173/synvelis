# TIM-03 Capability Matrix — 実測

Windows x86_64 の production L1 経路で、CLAP/VST3 の `test_gain` を各形式 1 セル認証した。対象は 48 kHz、256-frame window、offset 100 における単一の gain automation event である。各形式で `Unknown` 宣言の新規構成を実測し、合格したセルから宣言を導出した後、別の新規構成で `FrameAccurateEvents` が attach されたことを観測した。従来の plan が返す配送形態の分類は、attach の精度とは別に記録した。

| ABI | Attach 精度（baseline → 再構成） | Dispatch（call start + offset） | 全比較区間の最大絶対誤差 |
| --- | --- | --- | --- |
| CLAP | `Unknown` → `FrameAccurateEvents` | `256 + 100` | `0` |
| VST3 | `Unknown` → `FrameAccurateEvents` | `256 + 100` | `0` |

独立 PCM oracle は L1 の 2 ブロック分の遅延後に、両チャンネル各 256 サンプルを照合した。入力は `(+0.25, -0.25)`、イベント位置からの期待出力は `(+0.125, -0.125)`。境界直前・直後とも期待値に一致した。parameter plan は 1 件、観測した dispatch の target、位置、値は一致し、異なる dispatch は 0 件だった。同じ ledger revision の再掲は別イベントに数えていない。このケースでは stale-generation や cross-target の負例を実行していない。

[matrix.jsonl](matrix.jsonl) は各 ABI について `Pass` 3 件、`Unsupported` 7 件、`Unknown` 1 件、`NotRun` 1 件を収録する(ABI あたり 12 行、合計 24 行)。`Pass` は RF `#630` gain step、declared re-observation、そして新規実測の instrument-timing note-on onset である。`Unsupported` は任意の窓内 transport command、同一窓の複数 automation、同一時刻の重複、同一プラグイン内の同時順序、object detach receipt、production scan/registry 等。`Unknown` はこの lane で未測定の Stateful/Fault 精度。`NotRun` は全 fault mode の集約と外部ゲートである。既存の state/fault lifecycle 合格は精度に算入しない。

RF `#628` 固定 oracle 統合は完了した。gain セルは `PcmFixture` 入力 provenance、fixture 由来 PCM16 WAV 入力、`pcm_reference_block` 独立参照、`pcm_assert_eq` 比較、Case Schema v1 `RunMetadata` を行に記録し、gain step 則自体は Synvelis 所有 oracle `synvelis.rf630.gain-step/v1` として区別する。instrument-timing セルは `MidiScenario`/`MidiCue` の固定 note-on を production MIDI clip pipeline と実 L1 `test_instrument` で測定し、両 ABI で onset output frame 612(cue frame 100 + L1 lookahead 512)、first sample ちょうど -1.0、`caller_supplied_transport_info`/`direct_endpoint_injection` ともに false を確認した。期待配送 frame は `midi_expected_playthrough` に由来し、実測 onset は最初の非ゼロ出力 frame から求め、production compile は cross-check に留まる。`RunMetadata` の level は headless lane の `os-l1` であり、expected/observed は両セルで比較可能な digest が一致する。note-off/release は rf `#1127` が pin に無いため対象外である。Ruviform pin は `c6d87d1` のまま変更していない。Windows GUI-L2/EXT-L3、macOS/Linux OS-L1、AudioLens との比較は未受入のままである。

## JSONL の再生成

以下は Git Bash からの例。`extract-matrix.mjs` は正規 lane の成功、両 ABI の完走、テスト対象 SHA、行数と verdict を照合する。

```sh
mise run test-tim03-capability-matrix > "$TEMP/capability-matrix.log" 2>&1
result=$?
mise exec -- node evidence/sv127/tim03-capability-matrix/extract-matrix.mjs \
  "$(cygpath -w "$TEMP/capability-matrix.log")" "$result" "$(git rev-parse HEAD)"
```
