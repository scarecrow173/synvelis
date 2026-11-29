# CTL-02 delivery status surface verification

- Base SHA: `20088f32c0e319776e4b3ccb98ec2b6b3be9394c`
- OS/Arch: Windows x86_64 (MSVC), headless OS-L1 evidence only
- Branch: `feat/122-delivery-status-surface`

## Fixture verdicts

| Fixture | Verdict | Evidence |
|---|---|---|
| pre-activation plugin target | Pass | `pending`, generation `1`, active generation `null`; queued write preserves `pending` + queue depth |
| RT-active delivered plugin target | Pass | `observed`, generation/active generation `1` |
| unsupported means | Pass | typed `blocked`, `block_kind=lowering` |
| persisted internal strip target unbound | Pass | canonical `unbound`; fast write typed `blocked`, `block_kind=unbound_target` |
| Inspector separation | Pass | `delivery` row is distinct from `observation`; generation/block detail rows appear only when evidenced |
| Mixer separation | Pass | non-color `mixer.delivery.{gain,mute,solo}` text labels; unknown without engine evidence |
| stale/foreign generation product-surface fixture | Pass | direct controller mutation without engine notification makes the next write typed `blocked`, `block_kind=stale_surface`; upstream player `ctl_02` remains Pass 3/3 |

## Commands

| Command | Exit | Verdict |
|---|---:|---|
| `mise run check synvelis-workspace` | 0 | Pass |
| `mise run check synvelis-app` | 0 | Pass |
| `mise run test synvelis-app --test pc_c4_06_control_op_surface --test view_mount` | 0 | Pass: `pc_c4_06` 7/7, `view_mount` 27/27 |
| `mise run test synvelis-app --test view_mount` | 0 | Pass 27/27 |
| `mise run fmt-check` | failure | `cargo fmt` cannot spawn on this Windows worktree: `os error 206`; auxiliary `rustfmt --edition 2024` on every edited Rust file plus `git diff --check` exited 0 |
| `mise run test synvelis-workspace` | 0 | Pass |
| `mise run lint synvelis-workspace` | 0 | Pass |
| `mise run lint synvelis-app` | 0 | Pass |
| `mise run check synvelis-player` | 0 | Pass |
| `mise run test synvelis-player --test ctl_02` | 0 | Pass 3/3 |
| `mise run test-rt` | 0 | Pass (workspace `rt_` filter; at least one RT test executed, no failures) |
| `mise run check-app-native` | 0 | Pass |
| `mise run lint-app-native` | 0 | Pass |

## Deferred / NotRun

Real GUI-L2, real plugin ABI EXT-L3, real Plugin/OS, AudioLens, 2Window, Realtime/Offline final acceptance: NotRun/Deferred. SourceMap/ControlTrace integration, graph-generation misdelivery proof expansion, AC1 matrix expansion, and external gates remain later slices. Local headless Pass is not merge-after CI acceptance.
