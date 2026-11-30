# TIM-04 permission/state matrix — ruviform `36867def`

- OS/Arch: Windows x86_64 (`x86_64-pc-windows-msvc`)
- target ruviform SHA: `36867defc8db395768ddf397bfe746466dcb8542`
- real ABI lane: `mise run test-tim04-real-abi`、8 passed / 0 failed / 0 ignored（dedicated taskがfixture cdylibをbuild）
- L1 lane: `mise run test-tim04-l1`、4 passed / 0 failed / 0 ignored（dedicated taskがrunner/fixtureをbuild）
- mock/in-process regression: `mise run verify-full` 内 `tim04_plugin_state`、12 passed / 0 failed。`plugin_originated_permission_denial_maps_typed_for_save_and_restore` と `ordinary_plugin_failure_does_not_become_permission_denied` を含む
- verdict集計: real ABI evidence 51 Pass / 2 Unsupported（typed runtime endpoint は本sliceの受入対象外）、L1 evidence 52 Pass

- CLAP: fixture artifact sha256 `b62a8e10ea040f247e6fcf40c44f7c4d537cf375e8b9aeb2646c14f9d1dc8141`
- VST3: fixture artifact sha256 `942163b697cd6f047c77f61f17904558540bcb440f0d8e227c91b811bebb51b1`

## real ABI（in-process production host）

| format | case | verdict | 観測 |
| --- | --- | --- | --- |
| CLAP | `clap-fault-state-disarm-recovery` | Pass | lifecycle=Some(Processing) |
| CLAP | `clap-fault-state-malformed-not-permission` | Pass | restore_error=Failed(CaptureFailed) |
| CLAP | `clap-fault-state-permission-trigger` | Pass | trigger_plain=8.5; capture_error=Failed(PermissionDenied); restore_error=Failed(PermissionDenied); lifecycle=Some(Processing) |
| CLAP | `clap-fault-state-roundtrip-without-permission-trigger` | Pass | uses_permission_trigger=False |
| CLAP | `clap-fault-state-unarmed-capability` | Pass | blob_len=20 |
| VST3 | `vst3-fault-state-disarm-recovery` | Pass | lifecycle=Some(Processing) |
| VST3 | `vst3-fault-state-malformed-not-permission` | Pass | restore_error=Failed(CaptureFailed) |
| VST3 | `vst3-fault-state-permission-trigger` | Pass | trigger_plain=8.5; capture_error=Failed(PermissionDenied); restore_error=Failed(PermissionDenied); lifecycle=Some(Processing) |
| VST3 | `vst3-fault-state-roundtrip-without-permission-trigger` | Pass | uses_permission_trigger=False |
| VST3 | `vst3-fault-state-unarmed-capability` | Pass | blob_len=48 |

## L1（out-of-process wire）

| format | case | verdict | 観測 |
| --- | --- | --- | --- |
| CLAP | `clap_fault_malformed_not_permission` | Pass | restore_error=Failed(CaptureFailed) |
| CLAP | `clap_fault_roundtrip_without_permission_trigger` | Pass | uses_permission_trigger=False |
| CLAP | `clap_plugin_originated_permission_denial` | Pass | trigger_plain=8.5; restore_error=Failed(PermissionDenied); lifecycle=Some(Processing) |
| CLAP | `clap_plugin_originated_permission_disarm_recovery` | Pass | lifecycle=Some(Processing) |
| CLAP | `clap_plugin_originated_unarmed_state_capability` | Pass | blob_len=20 |
| VST3 | `vst3_fault_malformed_not_permission` | Pass | restore_error=Failed(CaptureFailed) |
| VST3 | `vst3_fault_roundtrip_without_permission_trigger` | Pass | uses_permission_trigger=False |
| VST3 | `vst3_plugin_originated_permission_denial` | Pass | trigger_plain=8.5; restore_error=Failed(PermissionDenied); lifecycle=Some(Processing) |
| VST3 | `vst3_plugin_originated_permission_disarm_recovery` | Pass | lifecycle=Some(Processing) |
| VST3 | `vst3_plugin_originated_unarmed_state_capability` | Pass | blob_len=48 |

## 非採用 seam の分類

- rf#1071 offline attestation: Synvelis は `attach_with_offline_attestation` を呼ばず、通常 attach の `OfflineRenderSupport::Unknown` 維持。real ABI `Verified` harness は NotRun/後続。
- rf#1072 coordinated capture agreement: Synvelis は `BeginStateCapture`/`CaptureState` token/capability を接続しない。`CaptureMode::Coordinated` は request vocabulary であり、observed quality `Coordinated` の実測主張ではない。
- malformed state は両 lane で `PermissionDenied` ではなく `CaptureFailed`。permission trigger 後も instance は terminal `Failed` へ落ちず、disarm 後に同じ state surface へ回復した。
