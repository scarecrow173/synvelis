# TIM-04 offline export: AC2 event-install contract の実測

Windows x86_64 で in-process headless plugin endpoint を ruviform plugin bridge へ接続し、Synvelis の public export API から event program の install/seek/play staging と WAV publish までを実行した。test node は transport-deterministic な fixture に対する test-scoped `OfflineRenderSupport::Verified` wrapper であり、実 plugin ABI や upstream bridge 全般の offline equivalence を主張しない。

| ケース | 入力 | 観測 |
| --- | --- | --- |
| positive | range start 64、frame base 48 kHz、gain events `(137, 0.375)`, `(2048, 0.875)`, `(5000, 0.5)` | export 完了、8128 frames publish。最初の plugin transport は frame 64・`Playing`。delivery は独立 oracleどおり 137/2048/5000、param id 7、normalized value 0.375/0.875/0.5。 |
| empty input | program slice なし | export 完了、event delivery 0 件。従来挙動を維持。 |
| invalid program | plan frame base 96 kHz、control frame base 48 kHz | `PreflightError::InvalidTransportProgram`。render せず destination なし。 |
| install failure | control seam を返さない host | `PreflightError::TransportProgramInstall`。render せず destination なし。 |
| seek/play 不整合 | range start 1、bounded control queue に install と Seek だけ入る状態 | `PreflightError::TransportProgramSeekPlay`。render せず destination なし。 |

positive の oracle は test を組み立てた schedule 定数を再利用せず、assertion 側に frame、param id、value を独立した literal として書いた。event delivery は install が最初の callback 前に適用され、Seek/Play が node scheduler に効いた場合にだけ成立する behavioral oracle である。literal な control-message payload を外部ファイルへ採取したわけではない。

AC3 gate contract は headless fixtureで、AC4 real VST3/CLAP full export は dedicated laneで実施済み（[attested-offline-export](attested-offline-export.md)）。ただしこの fixture の Pass を fixture scope を超えた real ABI、scoped offline equivalence、project automation compiler、app/UI wiring の証拠に読み替えない。

[測定行](event-program.jsonl) · [AC3/AC4](attested-offline-export.md) · [検証コマンドと結果](verification.md)
