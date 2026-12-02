# TIM-04 offline export 検証記録

- OS-L1: Windows x86_64 (`x86_64-pc-windows-msvc`)、Rust `1.99.1`、mise `2026.11.2`。
- 検証 base: `74a835823db8f8eb88d69252609124474dd0b5f6`（作業時点の `origin/main` と同一。最終検証前に新たな main 取り込み差分はなかった）。
- Ruviform resolved rev: `c6d87d19167aa56f23d9eaa46f02e85f2faf1fa7`。
- 検証対象はこの PR の working tree。最終 commit SHA は PR 本文を参照。

| コマンド | OS | Exit | 結果 |
| --- | --- | ---: | --- |
| `mise run fmt-check` | Windows x86_64 | 1 | InfrastructureFailure: workspace `cargo fmt --all` が `os error 206`（コマンドライン長上限）で rustfmt 実行前に失敗。変更ファイルの format を判定する前の既存 infrastructure 制約 |
| `mise exec -- cargo fmt -p synvelis-player -p synvelis-render -- --check` | Windows x86_64 | 0 | Pass（補助証拠。canonical = mise。workspace canonical fmt の Pass ではない） |
| `mise run check synvelis-player` | Windows x86_64 | 0 | Pass |
| `mise run lint synvelis-player` | Windows x86_64 | 0 | Pass: warnings denied |
| `mise run test synvelis-player` | Windows x86_64 | 0 | Pass。artifact-dependent L1/real ABI tests は通常 lane では ignored |
| `mise run check synvelis-render` | Windows x86_64 | 0 | Pass |
| `mise run lint synvelis-render` | Windows x86_64 | 0 | Pass: warnings denied |
| `mise run test synvelis-render` | Windows x86_64 | 0 | Pass。`tim04_offline_export_l1` の 2 件は dedicated lane 以外では ignored |
| `mise run test synvelis-render --test tim04_offline_export` | Windows x86_64 | 0 | Pass: 11/11。AC1/AC2 regression と AC3 digest一致・mismatch・attestation欠落・scope不整合を含む |
| `mise run test-tim04-l1` | Windows x86_64 | 0 | Pass: 5/5。既存 L1 lane の意味を弱めていない |
| `mise run test-tim04-offline-export-l1` | Windows x86_64 | 0 | Pass: 2/2。VST3/CLAP `test_stateful` full export PCM が独立 oracle と bit-exact |

## Runtime Verification

- AC1/AC2: public headless export で decode budget regression、frame 137/2048/5000 event delivery、空 program の従来挙動、invalid/install/seek-play failure が Pass。
- AC3: schema `synvelis-offline-transport-program/1` の digest を runtime input から再計算し、positive で digest一致、mismatch で `OfflineTransportDigestMismatch`、attestation欠落で `OfflineAttestationMissing`、plugin version scope 不整合で `OfflineAttestationScope` を render 前・destination 作成前に確認。
- AC4: production scan/load/instantiate/activate/start/attach 経路と full export API を使い、VST3/CLAP 両 ABIで 8192 frames/stereo PCM を independent fixture PCM × gain law oracle と bit-exact に照合。runtime digest は両 ABIで `f46e763c5ba82ddb68071d5d167089006906b99d77e1a3600241529a9f674137`、output SHA-256 は `6a5449057cea450ed79f7f4c4658d525dfd1b7eb7c42fb9d9a09cefdd7963eed`。
- 既存非回帰は full package test に含まれる `l2_e2e`（no-plugin export、`OnePole` PDC、`Delay` tail）と `sf03_render`（no-host / non-`Verified` typed refusal）が Pass。

Formal Verification は別の証明を追加しておらず `NotRun`。ローカル OS-L1 は変更範囲の検証であり、統合検証は merge 後の対象 SHA の CI 証拠で判定する。

## Evidence

- [AC1 decode budget](decode-budget.md)
- [AC2 event program](event-program.md)
- [AC3/AC4 attested offline export](attested-offline-export.md)
- [AC4 machine-readable rows](tim04_offline_export_l1.jsonl)

headless double、direct `PreparedRender`、full export の証拠は混同しない。AC4 の Pass は fixture scope（48 kHz stereo、8192-frame block、lookahead 64、latency 524288、live input なし、`test_stateful` L1）に限定し、commercial plugin、ABI 一般、GUI、AudioLens、3OS 製品受入、project automation compiler、app/UI wiring は `Unsupported` または `NotRun` とする。
