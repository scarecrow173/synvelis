# TIM-04 permission/state matrix — ruviform `437aaa8a`

- OS/Arch: Windows x86_64 (`x86_64-pc-windows-msvc`)
- target ruviform SHA: `437aaa8ab81a23c92915573dcd56c50fbb817899`
- validation root: Dispatch worktree `G:\orca\workspaces\synvelis\sv28-pin-437aaa8a`（TIM-04 lane。`verify-full` だけは `G:\sv28v437` short-path mirror）
- real ABI lane: `mise run test-tim04-real-abi`、8 passed / 0 failed / 0 ignored（dedicated task が fixture cdylib を build）
- L1 lane: `mise run test-tim04-l1`、5 passed / 0 failed / 0 ignored（dedicated task が runner/fixture を build）
- verdict 集計: real ABI evidence 54 Pass / 14 Unsupported、L1 evidence 80 Pass / 12 Unsupported
- Unsupported の内訳: real ABI 12件と L1 12件は state capture quality / blob oracle matrix、real ABI 2件は typed runtime endpoint capability。本 slice は capture quality や endpoint capability を製品 acceptance へ接続しないため、これらを Pass に読み替えない。
- wire protocol/fixture contract: range 内 diff は確認されなかった。runner/fixture/host は同一 Cargo.lock revision から build され、protocol mismatch や fixture build failure は観測されなかった。

- CLAP fixture artifact sha256: `3c692d2161a226ed602757fcacc414826e7a19d5cbfbd9611028d89c3191cef8`
- VST3 fixture artifact sha256: `362d5f99f5020743319b0699377479797c243cec24b019d7c9a856ccd1949c46`
- TIM-04 L1 runner sha256: `a2749f7ea77d30a70b54575ed8d024da2d630f1daa2a65e2cb97f2b201c8fbbc`

## real ABI（in-process production host）

| format | case | verdict | 観測 |
| --- | --- | --- | --- |
| CLAP | `clap-fault-state-disarm-recovery` | Pass | disarming the permission trigger restores the unarmed state surface on the same instance |
| CLAP | `clap-fault-state-malformed-not-permission` | Pass | malformed RFFD input remains ordinary CaptureFailed rather than PermissionDenied |
| CLAP | `clap-fault-state-permission-trigger` | Pass | normalized 8.5/9.0 arms typed PermissionDenied without terminal instance failure |
| CLAP | `clap-fault-state-roundtrip-without-permission-trigger` | Pass | test_fault non-permission mutation then restore then save remains byte-exact |
| CLAP | `clap-fault-state-unarmed-capability` | Pass | unarmed test_fault exposes an independent RFFD v1 state surface |
| VST3 | `vst3-fault-state-disarm-recovery` | Pass | disarming the permission trigger restores the unarmed state surface on the same instance |
| VST3 | `vst3-fault-state-malformed-not-permission` | Pass | malformed RFFD input remains ordinary CaptureFailed rather than PermissionDenied |
| VST3 | `vst3-fault-state-permission-trigger` | Pass | normalized 8.5/9.0 arms typed PermissionDenied without terminal instance failure |
| VST3 | `vst3-fault-state-roundtrip-without-permission-trigger` | Pass | test_fault non-permission mutation then restore then save remains byte-exact |
| VST3 | `vst3-fault-state-unarmed-capability` | Pass | unarmed test_fault exposes an independent RFFD v1 state surface |

## L1（out-of-process wire）

| format | case | verdict | 観測 |
| --- | --- | --- | --- |
| CLAP | `clap_fault_malformed_not_permission` | Pass | malformed RFFD input remains ordinary CaptureFailed |
| CLAP | `clap_fault_roundtrip_without_permission_trigger` | Pass | non-permission mutation then restore then save remains byte-exact through L1 |
| CLAP | `clap_plugin_originated_permission_denial` | Pass | normalized 8.5/9.0 produces typed plugin-originated PermissionDenied without terminal failure |
| CLAP | `clap_plugin_originated_permission_disarm_recovery` | Pass | disarming restores the unarmed state surface on the same instance |
| CLAP | `clap_plugin_originated_unarmed_state_capability` | Pass | unarmed test_fault exposes RFFD v1 through the L1 wire |
| VST3 | `vst3_fault_malformed_not_permission` | Pass | malformed RFFD input remains ordinary CaptureFailed |
| VST3 | `vst3_fault_roundtrip_without_permission_trigger` | Pass | non-permission mutation then restore then save remains byte-exact through L1 |
| VST3 | `vst3_plugin_originated_permission_denial` | Pass | normalized 8.5/9.0 produces typed plugin-originated PermissionDenied without terminal failure |
| VST3 | `vst3_plugin_originated_permission_disarm_recovery` | Pass | disarming restores the unarmed state surface on the same instance |
| VST3 | `vst3_plugin_originated_unarmed_state_capability` | Pass | unarmed test_fault exposes RFFD v1 through the L1 wire |

## 非採用 seam の分類

- state capture quality / blob oracle matrix の Unsupported は、upstream test harness の capability 分類として記録する。Synvelis の capture quality 採用、regression count zero、endpoint acceptance、device-loss recovery の証拠には転用しない。
- typed runtime endpoint capability の Unsupported は、real ABI in-process instance から typed-graph PCM attachment capability を直接証明するものではない。本 slice の受入対象外として残す。
- malformed state は両 lane で `PermissionDenied` ではなく `CaptureFailed`。permission trigger 後も instance は terminal `Failed` へ落ちず、disarm 後に同じ state surface へ回復した。
- rf#1200 scheduled-control contract は本 slice で consumer adoption していない。upstream covering evidence や scheduled-control API の利用可能性をこの matrix の Pass/Unsupported 判定へ接続しない。
