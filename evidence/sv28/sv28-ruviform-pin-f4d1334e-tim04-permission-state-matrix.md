# TIM-04 permission/state matrix — ruviform `f4d1334e`

- OS/Arch: Windows x86_64 (`x86_64-pc-windows-msvc`)
- target ruviform SHA: `f4d1334ef22af7b9781b27166c763512e8b1f44c`
- validation root: `G:\sv28pinf4d`（Windows 長パス回避の short-path detached worktree）
- real ABI lane: `mise run test-tim04-real-abi`、8 passed / 0 failed / 0 ignored（dedicated task が fixture cdylib を build）
- L1 lane: `mise run test-tim04-l1`、4 passed / 0 failed / 0 ignored（dedicated task が runner/fixture を build）
- mock/in-process regression: `mise run verify-full` 内 `tim04_plugin_state`、12 passed / 0 failed。`plugin_originated_permission_denial_maps_typed_for_save_and_restore` と `ordinary_plugin_failure_does_not_become_permission_denied` を含む
- verdict 集計: real ABI evidence 51 Pass / 2 Unsupported（typed runtime endpoint は本 slice の受入対象外）、L1 evidence 52 Pass
- wire v12: runner/fixture/host は同一 Cargo.lock revision から build され、protocol mismatch は観測されなかった。`QueryProvenance` の consumer 採用証拠ではない

- CLAP fixture artifact sha256: `b02903ba1ed339157e765a563981a657949b31f47f4e0db9239e1aee0b32b8b4`
- VST3 fixture artifact sha256: `842fd20db7b8800f787a809b62a5aff4a7978878693692c21da04c4266decc41`
- TIM-04 L1 runner sha256: `5493c2f58a8c6a1ab18aa217e63810d108bc482633c27baa90d453aedd02e608`

## real ABI（in-process production host）

| format | case | verdict | 観測 |
| --- | --- | --- | --- |
| CLAP | `clap-fault-state-disarm-recovery` | Pass | lifecycle=Some(Processing)、recovered sha256 は initial sha256 と一致 |
| CLAP | `clap-fault-state-malformed-not-permission` | Pass | restore_error=Failed(CaptureFailed) |
| CLAP | `clap-fault-state-permission-trigger` | Pass | trigger_plain=8.5; capture_error=Failed(PermissionDenied); restore_error=Failed(PermissionDenied); lifecycle=Some(Processing) |
| CLAP | `clap-fault-state-roundtrip-without-permission-trigger` | Pass | uses_permission_trigger=False |
| CLAP | `clap-fault-state-unarmed-capability` | Pass | achieved_quality=BestEffort、blob_len=20 |
| VST3 | `vst3-fault-state-disarm-recovery` | Pass | lifecycle=Some(Processing)、recovered sha256 は initial sha256 と一致 |
| VST3 | `vst3-fault-state-malformed-not-permission` | Pass | restore_error=Failed(CaptureFailed) |
| VST3 | `vst3-fault-state-permission-trigger` | Pass | trigger_plain=8.5; capture_error=Failed(PermissionDenied); restore_error=Failed(PermissionDenied); lifecycle=Some(Processing) |
| VST3 | `vst3-fault-state-roundtrip-without-permission-trigger` | Pass | uses_permission_trigger=False |
| VST3 | `vst3-fault-state-unarmed-capability` | Pass | achieved_quality=BestEffort、blob_len=48 |

## L1（out-of-process wire）

| format | case | verdict | 観測 |
| --- | --- | --- | --- |
| CLAP | `clap_fault_malformed_not_permission` | Pass | restore_error=Failed(CaptureFailed) |
| CLAP | `clap_fault_roundtrip_without_permission_trigger` | Pass | uses_permission_trigger=False |
| CLAP | `clap_plugin_originated_permission_denial` | Pass | trigger_plain=8.5; restore_error=Failed(PermissionDenied); lifecycle=Some(Processing) |
| CLAP | `clap_plugin_originated_permission_disarm_recovery` | Pass | lifecycle=Some(Processing) |
| CLAP | `clap_plugin_originated_unarmed_state_capability` | Pass | blob_len=20、PermissionDenied variant/permission fault mode present |
| VST3 | `vst3_fault_malformed_not_permission` | Pass | restore_error=Failed(CaptureFailed) |
| VST3 | `vst3_fault_roundtrip_without_permission_trigger` | Pass | uses_permission_trigger=False |
| VST3 | `vst3_plugin_originated_permission_denial` | Pass | trigger_plain=8.5; restore_error=Failed(PermissionDenied); lifecycle=Some(Processing) |
| VST3 | `vst3_plugin_originated_permission_disarm_recovery` | Pass | lifecycle=Some(Processing) |
| VST3 | `vst3_plugin_originated_unarmed_state_capability` | Pass | blob_len=48、PermissionDenied variant/permission fault mode present |

## 非採用 seam の分類

- rf#1071 provenance/offline attestation: Synvelis は `QueryProvenance` や `attach_with_offline_attestation` を呼ばず、通常 attach の `OfflineRenderSupport::Unknown` 維持。real ABI `Verified` harness は NotRun/後続。
- rf#1072 coordinated capture agreement: Synvelis は `BeginStateCapture`/`CaptureState` token/capability を接続しない。`CaptureMode::Coordinated` は request vocabulary であり、observed quality `Coordinated` の実測主張ではない。Created boundary contract docs も consumer positive evidence の scope を Initialized/Activated へ広げない。
- rf#1089 read-only fixture: TIM-04 state/permission matrix への failure は観測されなかった。`test_gain` の parameter surface/PC-C4 catalog 影響は `sv28-ruviform-pin-f4d1334e-fixture-impact.md` に分離記録する。
- rf#1009 xrun diagnostics: provisioned endpoint、xrun regression acceptance、regression count zero の証拠へ転用しない。
- rf#1090 ParameterSnapshot: additive vocabulary であり、dynamic post-attach re-enumeration の consumer implementation ではない。
- malformed state は両 lane で `PermissionDenied` ではなく `CaptureFailed`。permission trigger 後も instance は terminal `Failed` へ落ちず、disarm 後に同じ state surface へ回復した。
