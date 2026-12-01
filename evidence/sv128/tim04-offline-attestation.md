# TIM-04 L1 offline attestation

Windows x86_64 で VST3/CLAP `test_stateful` を個別の L1 子プロセスで実行した。どちらも production `PluginHostProcessors` から `attach_with_offline_attestation` に到達し、Ruviform `PreparedRender` の出力が独立 PCM oracle と bit-exact に一致した。詳細は [測定行](tim04-offline-attestation.jsonl) と [RCP-01/RCP-02 測定行](tim04_rcp01_state_projection.jsonl) を参照。

| 測定 | VST3 | CLAP |
| --- | --- | --- |
| Activated agreed capture、SaveState byte 比較、起動後 state 確認 | Pass | Pass |
| host provenance、instance binding、runtime program digest | Pass | Pass |
| 8192 frames、独立 PCM oracle、L1 counters | Pass | Pass |
| attestation 不在・別 instance 流用を routing gate で拒否 | Pass（negative oracle） | Pass（negative oracle） |
| 実測 artifact の Exact lookup／同じ blob の BestEffort lookup | `EligibleExact`／`Unknown` | `EligibleExact`／`Unknown` |

## 検証範囲

- 48 kHz、stereo F32、activation 1–8192 frames、callback 8192、lookahead 64、latency 524288 frames、range `0..4096`、tail `Known(4096)`、live input なし。
- oracle `sv128-stateful-gain-pcm-v1` は入力波形と `out = in * gain` から raw F32 を計算する。frame 137、2048、5000 で gain は 1.0 → 0.75 → 1.75 → 1.0 に切り替わる。子プロセス側の実装を呼ばず、全サンプルの bit 列を比較した。warmup pass-through は 64、drop と result failure は 0。
- `ExactEchoConsumed` と同一 state の `SaveState` byte 一致を記録し、token 自体は保存しない。bridge が descriptor、artifact SHA-256、ABI、host mode、adapter revision、instance binding、attach geometry を照合する。
- upstream の instance token は測定対象の host/instance に限定される。既存の upstream outcome は別インスタンスに使えず、transport digest harness は上流 fixture test 内部にある。Synvelis は公開 API と独自 canonical digest で同じ baseline 条件を実測した。実測前の attestation は測定入力に限り、oracle、capture、provenance、digest、counters がそろうまで `verified_issued=false` とする。
- WAV の path は測定環境の一時ファイルを指す。測定行の WAV SHA-256 と、RCP-02 の再 decode で照合した interleaved PCM SHA-256 を区別する。再実行時は両ランを同一環境・証跡ディレクトリで続けて実行する。

## 再実行

```powershell
$env:SYNVELIS_TIM04_L1_EVIDENCE_DIR = 'evidence/sv128'
mise run test-tim04-l1
$env:SYNVELIS_TIM04_RCP01_EVIDENCE_DIR = 'evidence/sv128'
mise run test synvelis-render
```

base は `afe8388dcc11d6b41068f7dbff7313780c5415ac`、Ruviform resolved rev は `4ad7e1e1bbadbac4c018fdd01689bf765eb5b491`。検証対象の commit と全 lane の exit code は [verification.md](verification.md) を参照。

## 対象外

full Synvelis export、L0、callback 128 の sub-max split、ABI 全体、市販 plugin、外部 asset determinism、製品 registry/discovery、GUI、AudioLens、3OS 最終受入は対象外である。L0 の endpoint gap は既存 real ABI state lane の証跡を参照。full export の設計上の制約は [設計](../../docs/designs/tim-04-rcp01-state-projection.md#deferred-concerns) に記録した。
