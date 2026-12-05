# sv28 ruviform pin 437aaa8a diff review

- 記録日: 2026-12-06
- before pin: `543dced72218c93df510896a618024fe4eb80748`
- after pin / fixed target: `437aaa8ab81a23c92915573dcd56c50fbb817899`
- freeze 方法: 2026-12-05T20:07Z に `git ls-remote https://github.com/scarecrow173/ruviform.git refs/heads/main` を実行し、返り値が fixed target full SHA と一致することを確認した。freeze 時点の post-target drift はない。
- synvelis dispatch base: `76656f134f83e358da5c645fb9c4bac856392c62`
- final integrated `origin/main`: `6dd97f39bf36e8229d048383cd259389568aa763`（canonical lane 実施前に fast-forward 取込み。`76656f13..6dd97f39` は TIM-04 save-path wiring / docs index / evidence で、Cargo.lock diff 0）
- open PR: `gh pr list --repo scarecrow173/synvelis --state open` では既存 PR #883 `feat/128-tim04-save-path-wiring` のみ。本 branch と同名の open PR はない。
- branch collision: remote `refs/heads/chore/28-ruviform-pin-437aaa8a` は存在しなかった。local branch/worktree は Coordinator が本 dispatch 用に作成したもの。
- 同名 dispatch: Orca worker-list で本 worker `ctx_c2e6f9081030` だけが live。他に same-workspace worker はなかった。
- 調査対象: sibling `G:/repositry/audio-products/ruviform` の read-only git object。ruviform 側 worktree には書き込まなかった。
- raw command evidence: `evidence/sv28/sv28-ruviform-pin-437aaa8a-freeze-range-raw.txt`、`evidence/sv28/sv28-ruviform-pin-437aaa8a-range-raw.txt`

## range の再計算

`543dced72218c93df510896a618024fe4eb80748..437aaa8ab81a23c92915573dcd56c50fbb817899` は線形 5 commits、merge commit 0。全 tree で 27 files changed、6,226 insertions、190 deletions。`crates/` diff は 7 files、2,670 insertions、39 deletionsで non-zero。upstream root `Cargo.lock` diff は 0 files、Cargo.toml/feature diff は 0 files、Synvelis が vendor する `ui/core` / `ui/components` / `ui/binding` / `ui/viz` / `ui/guitest` の diff は各 0 files だった。

| commit | 分類 | 本 slice での扱い |
| --- | --- | --- |
| `6b73dd3f` docs(rf251): closeout evidence を最新 classification へ更新する (Refs #251) (#1201) | upstream docs/evidence | crate source ではない。consumer 採用や製品解釈変更はしない。 |
| `b4086fa1` docs(rf1118): closeout再評価3の最終監査証跡を追加 (#1202) | upstream docs/evidence | crate source ではない。consumer 採用や製品解釈変更はしない。 |
| `3fcdc3ed` docs(rf1118): closeout再評価3のdocs indexを更新 (#1203) | upstream docs index | Synvelis docs index と無関係。Worker は upstream/Synvelis いずれの index も編集しない。 |
| `5d894eaf` feat: rf#1200 scheduled control contract implementation (#1204) | rf#1200 implementation | 本 bump の主要な意味付け。absolute-due scheduled-control API、atomic group、fail-closed late rejection、correlation echo を locked graph で利用可能にする。 |
| `437aaa8a` docs(rf1200): add scheduled control indexes (#1205) | upstream docs index | `5d894eaf..437aaa8a` は `docs/designs/README.md` / `docs/specs/README.md` / `docs/test-specs/README.md` の 3 files / +6 のみ。semantic diff はない。 |

## rf#1200 crate diff

対象は `crates/ruviform-media-core/src/transport_schedule.rs` (+788/-28相当を含む)、`crates/ruviform-audio-plugin-bridge/src/control.rs`、`node.rs`、`dispatch.rs`、`lib.rs`、および upstream test `tests/scheduled_control.rs` +1,209 である。crate diff non-zero を隠さない。この bump は cadence-keeping/no-op ではない。

### additive public API

少なくとも次が新規追加される。

- `ruviform-media-core`: `ScheduleCorrelationToken`、`ScheduledApply`、`ScheduledApplyRejection`、`TransportScheduler::request_scheduled`、`install_plan_scheduled`、`stage_scheduled_group`。
- `ruviform-audio-plugin-bridge`: `SCHEDULED_GROUP_MAX_ITEMS`、`SCHEDULED_PLAN_RETENTION_CAPACITY`、`ScheduledControlItem`、`ScheduledControlGroup`、`ScheduledControlError`、`ScheduledControlRejectionKind`、`PluginNodeControl::schedule_control_group`。
- `NodeReport::ScheduledControlAccepted` / `NodeReport::ScheduledControlRejected`。
- `AppliedReceipt::correlation` と `ScheduleFault::correlation`（いずれも `Option<ScheduleCorrelationToken>`）。

`RejectReason` に `InvalidEpoch` / `ApplyInPast` が追加された。公開 enum の削除や既存 public item の削除は diff review で確認されなかった。`pub(crate) const fn new` が non-const になった変更は crate 内部 constructor であり consumer public API ではない。

### struct field 追加と compile-neutral 根拠

`AppliedReceipt` と `ScheduleFault` への field 追加は、consumer が upstream struct literal で constructionしている場合に compile break になり得る。Synvelis 側 grep では `ruviform_media_core::AppliedReceipt {` と `ruviform_media_core::ScheduleFault {` の construction は 0 だった。`crates/synvelis-workspace/src/recording_status.rs` の `AppliedReceipt` は別 enum `RecordingProvenance` の variant であり upstream struct ではない。

target の `AppliedReceipt` は `#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]` を維持し、`correlation` field が `Option<ScheduleCorrelationToken>` である（upstream `transport_schedule.rs` 392-415 行付近）。Synvelis `crates/synvelis-player/src/dispatch.rs:991` の `*receipt` copy もこの点では壊れない見込み。

target の `NodeReport` は `#[non_exhaustive]`（upstream `control.rs` 430-432 行付近）。Synvelis `crates/synvelis-player/src/dispatch.rs:990-998` の match は `Receipt` と既存の特別扱い variant を明示し、残りを wildcard `_` で `ledger.apply_report(report)` へ渡す。upstream `ParamDispatchLedger` は `ScheduledControlAccepted/Rejected` を `Receipt` 同様 no-op（0）として分類する。新 API を呼ばない限りこれらの report は発生しない設計であり、仮に発生しても Synvelis の projection が成功 apply へ読み替える経路は見つからなかった。

これらは compile-neutral hypothesis であり、最終判定は `verify-full` / `lint-recording-real-input` / native/gpui/TIM lane の実測で確定する。

### behavior compatibility と residual risk

`TransportScheduler::request` / `install_plan` は内部 `stage(..., correlation=None, fail_closed_late=false)` を呼ぶ legacy path として残る。target `apply_due_through`（`transport_schedule.rs` 2119-2137 行付近）は `fail_closed_late=true` の scheduled item が strictly past の場合だけ `ApplyInPast` で reject し、legacy entry は従来どおり callback-head clamp/apply path を使う。device restart でも legacy pending は `StaleGeneration`、scheduled pending は `InvalidEpoch` に分かれる。既存 consumer の legacy control observable behavior を変えない設計である。

一方で次は residual risk として残す。

1. receipt production が `correlation` を通す内部経路へ refactor され、receipt ordering/内容に subtle な変化が入る可能性。既存 TIM-03/PC-C4 oracle で観測する。
2. node drain logic が scheduled group を callback head の control drain へ追加し、1 group を 1 control message として扱う。新 API 未使用時には `ScheduledGroup` message は存在しないが、control drain/report flush の順序変化が既存 message drain orderへ影響しないかは既存 laneで観測する。
3. `ScheduledControlAccepted/Rejected` は新 API 未使用時には発生しないはずだが、仮に発生した場合に Synvelis wildcard/ledger projection が意味を取り違えないか。upstream ledger の no-op 分類と Synvelis match を確認したが、consumer implementation での意味付けは後続 slice に残す。
4. `stage_scheduled_group` は scheduler pending budget 全体を atomic validation するが、bridge 側では vault/stamp/capability も事前 validation する。production adoption 時のエラー処理設計は本 slice では行わない。

upstream `tests/scheduled_control.rs` (+1,209) は upstream covering evidence として参照できるが、Synvelis consumer Pass の代用にしない。

## Synvelis dependency tree との交差

Synvelis lockfile には 36 個の ruviform package が入る。`ruviform-media-core` は workspace/project/player/render/recording 等へ直接依存し、`ruviform-audio-plugin-bridge` は player/render/app 等の plugin host/control graph に入る。TIM-03/TIM-04/PC-C4 の runner、fixture、host も同じ locked graph から build される。したがって package 限定の検証ではなく workspace-wide `verify-full`、RT、TIM、native/gpui lane を実行する。

wire protocol、TIM fixture contract、`crates/ruviform-plugin-*` source diff は range 内で確認されなかった。upstream `Cargo.lock` diff 0 と manifest diff 0 なので、transitive dependency drift も upstream 側では発生していない。Consumer lock diff は 36 source SHA 置換だけを期待し、実測は pin-lock evidence に記録する。

## 判断

この bump は rf#1200 scheduled-control contract API を Synvelis locked graph で利用可能にし、sv#127 TIM-03 consumer implementation S1 を unblock する feature-bearing bump である。本 slice は新 API の consumer adoption を行わない。採否は upstream 評価ではなく、scoped lock diff、pin guard、canonical lane、TIM-04/TIM-03/PC-C4 実走非回帰、adapter fix 要不要の実測で決める。最終採否と lane 結果は `sv28-ruviform-pin-437aaa8a-validation-summary.md` を正とする。

## post-target drift

freeze 時点で upstream main は fixed target `437aaa8ab81a23c92915573dcd56c50fbb817899` と一致した。最終確認で drift が発生した場合は target を変えず、validation summary と PR 本文へ post-target drift として記録する。
