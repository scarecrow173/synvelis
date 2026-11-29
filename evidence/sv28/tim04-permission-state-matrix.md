# sv28 TIM-04 permission/state matrix

実測日: 2026-11-29、OS: windows、ruviform resolved rev: `ef848f5c12a7b31a86c4c8a7196c22a1517a1f11`。

| lane | 実行 | 結果 |
| --- | --- | --- |
| mock/in-process `cargo test --locked -p synvelis-player --test tim04_plugin_state -- --test-threads=1`（補助） | 12 passed / 0 failed | Pass。save/restore の `HostError::PermissionDenied` typed mapping、通常 `PluginFailed` 非昇格を確認 |
| `mise run test-tim04-real-abi` | 8 passed / 0 failed / 0 ignored（fixture build 済み） | Pass。VST3/CLAP fault permission state contract を実走 |
| `mise run test-tim04-l1` | 4 passed / 0 failed / 0 ignored（runner+fixture build 済み） | Pass。VST3/CLAP wire propagation を実走 |

## evidence files

- real ABI: `evidence/sv28/tim04-real-abi/`、53 case files、全 row Pass/Unsupported 期待内、Fail なし
- L1: `evidence/sv28/tim04-l1/tim04_l1_abi_state.jsonl`、52 rows、全 row Pass

## fault state oracle 判定

VST3/CLAP 両形式で次を個別 case として記録した。

- unarmed `test_fault` RFFD v1 state capability
- normalized `4.0 / 9.0`（plain 4.0）による permission trigger を使わない mutation → restore → save roundtrip
- malformed `[0xAA, 0xBB]` が `CaptureFailed` であり `PermissionDenied` ではないこと
- normalized `8.5 / 9.0`（plain 8.5、trigger `(8.0, 9.0]`）で save/restore が typed `PermissionDenied`
- permission denial 後も instance が terminal `Failed` へ落ちないこと
- normalized `0.0` への disarm 後、同一 instance の unarmed state surface が回復すること

RFFD v1 は RFST v2 と混同せず、20-byte magic/version/payload/checksum を独立に検査した。VST3 distributed state では component/controller framing、CLAP では direct state を観測した。upstream fixture implementation は oracle へコピーしていない。

## rf#1071 / rf#1072

- rf#1071 offline render attestation seam: NotApplicable/NotRun。通常 attach `OfflineRenderSupport::Unknown` 維持、real ABI `Verified` harness は後続。
- rf#1072 state capture agreement seam: NotRun/後続。token/capability/agreement verbs は採用せず、byte-only `SaveState`/`RestoreState` adapter を維持。`CaptureMode::Coordinated` request を observed quality `Coordinated` の実測とは書かない。
- consumer-verify/OBS tuple: partial progress。exact candidate evidence は本 lane に限定され、cross-consumer tuple 提出は後続。
