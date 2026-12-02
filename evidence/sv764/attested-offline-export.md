# TIM-04 offline export: AC3/AC4 attested full export の実測

Windows x86_64 で、AC3 は headless plugin bridge の scoped attestation を使い、runtime transport program digest の照合と fail-closed 停止を public export API 経由で確認した。AC4 は dedicated lane で real VST3/CLAP `test_stateful` L1 fixture を production scan/load/instantiate/activate/start/attach 経路に載せ、full export API から publish された PCM を独立 oracle と照合した。

## AC3: render 前 digest・scope・provenance gate

| ケース | 観測 | 判定 |
| --- | --- | --- |
| attestation digest が runtime input から再計算した digest と一致 | export 完了。schema は `synvelis-offline-transport-program/1`。 | Pass |
| attestation digest が range start 0 の program を示し、runtime は range start 64 | `PreflightError::OfflineTransportDigestMismatch`。最初の render callback 前に停止し destination 非作成。 | Pass |
| plugin control/state を持つ connection が attestation を返さない | `PreflightError::OfflineAttestationMissing`。render せず destination なし。 | Pass |
| attestation plugin version が semantic binding と異なる | `PreflightError::OfflineAttestationScope`。render せず destination なし。 | Pass |

digest は export geometry、runtime seek/play、node scope/frame base、event position/source sequence/param id/value bits、verified source の content digest/window/decode range から再計算する。attestation に保存された digest を正解として再利用しない。headless double の Pass は gate contract の証拠であり、real ABI の証拠ではない。

## AC4: real ABI full export PCM oracle

fixture scope は 48 kHz stereo、8192-frame block、lookahead 64、latency 524288、live input なし、range `0..4096`、tail `Known(4096)`、frames 137/2048/5000 の gain program である。VST3/CLAP 両 ABIで `test_stateful` instance を attach し、attestation issuance、runtime digest gate、full export、WAV reopen、publish まで実行した。

| ABI | runtime digest | output SHA-256 | PCM oracle | 判定 |
| --- | --- | --- | --- | --- |
| CLAP | `f46e763c5ba82ddb68071d5d167089006906b99d77e1a3600241529a9f674137` | `6a5449057cea450ed79f7f4c4658d525dfd1b7eb7c42fb9d9a09cefdd7963eed` | independent fixture PCM × gain law、全 8192 frames / stereo bit-exact | Pass |
| VST3 | `f46e763c5ba82ddb68071d5d167089006906b99d77e1a3600241529a9f674137` | `6a5449057cea450ed79f7f4c4658d525dfd1b7eb7c42fb9d9a09cefdd7963eed` | independent fixture PCM × gain law、全 8192 frames / stereo bit-exact | Pass |

両 ABIとも attestation は `VerifiedAgreement` provenance、`ExactEchoConsumed`、instance binding 付きで発行された。fixture artifact hash、runner hash、descriptor、host provenance、initial state hash、L1 isolation は [測定行](tim04_offline_export_l1.jsonl) に記録する。

## Non-claims / NotRun / Unsupported

- fixture scope 外の sample rate、channel layout、block size、lookahead、live input、latency、event schedule への generalization: Unsupported。
- commercial plugin、ABI 一般、3OS 製品受入、GUI、AudioLens: Unsupported。
- project automation compiler、app/UI wiring: NotRun（この slice の非対象）。
- direct `PreparedRender` evidence は参照証拠であり、ここの full export Pass とは混同しない。
- headless double の AC3 Pass は real ABI evidence ではない。real ABI evidence は AC4 の dedicated lane 行だけである。

[AC3/AC4 測定行](event-program.jsonl) · [AC4 full export 測定行](tim04_offline_export_l1.jsonl) · [検証コマンドと結果](verification.md)
