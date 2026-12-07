# TIM-03 S3 RT allocation guard 証拠

## 測定境界

- 測定窓: warm 後の `RtRuntime::process` 64 callback。窓内で control queue drain、plan vault commit、scheduler apply、event dispatch、receipt projection が実行される。
- 測定外: control thread での plan build・`install_plan` enqueue(staging)、test bookkeeping、libtest controller thread。`ProcessCapability::evaluate` は non-RT oracle であり窓に入れない。
- oracle: thread-local `assert_no_alloc::AllocDisabler`。allocation/deallocation/reallocation が RT caller thread の窓内で発生すると test binary が abort する。

## 実行結果(lane 8 `mise run test-rt`、exit 0)

| test | 結果 | 意味 |
| --- | --- | --- |
| `rt_scheduled_install_drain_apply_alloc_free` | pass | 8 件の scheduled plan install を窓前に enqueue し、drain/vault commit/scheduler apply を測定窓内で実行。loop [0,128) により position 32 の param event が wrap ごとに配信され、測定窓が実際に scheduled-install 経路を含むことを behavioural evidence で確認。allocation/deallocation/reallocation 0 |
| `rt_process_boundary_hot_path_alloc_free` | pass | 既存 hot-path guard の非回帰 |
| `rt_alloc_oracle_detects_caller_thread_allocation` | pass | negative control: 意図的 allocation を child process で実行し、oracle が実際に abort/fail することを確認。検出できない oracle を Pass にしていない |

raw log: `lane-logs/lane08-test-rt.log`

## control thread staging との区別

plan build・correlation minting・queue enqueue は control thread 上の staging であり allocation が許容される。guard が禁止するのは RT callback 内の allocation のみであり、両者を混同していない。upstream の `PlanVault` は bounded であり capacity 内の RT push は realloc しない(pinned rev `437aaa8a` の契約)。
