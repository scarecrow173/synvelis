# synvelis#97 closeout evaluation — VCS-06 evidence 照合

Date: 2026-12-04。対象は Issue #97 の closeout 判定材料の作成であり、実装・検証 fixture・Issue close ではない。評価対象 SHA は現行 `origin/main` = `bc61c936829b17678a24ac96cf26ae07f0c0001e`、Cargo.lock の Ruviform resolved SHA は `c6d87d19167aa56f23d9eaa46f02e85f2faf1fa7` である。

本書は既存 evidence を上書きしない。正本入力は Issue #97 本文、`evidence/reports/vcs-06-fixture-matrix-ledger.md`、`evidence/reports/vcs-06-compat-evidence.md`、`evidence/sv7/vcs-integration-case-ledger.md`、現行 test fixture、PR #805/#811 の記録、GitHub Actions run である。ここに書く `Pass` は明示した lane のみの実測であり、実 GUI・実 OS durability・実 provider remote・plugin host・RT・consumer・performance baseline の合格へ換算しない。

## 判定語彙

- `Pass`: 記載した lane で Expected/Observed が実測済み。
- `Pass*`: headless/persisted/fixture 層では実測済みだが、製品受入に必要な外部 lane を含意しない。
- `Fail`: 実測失敗。今回の base case 照合では新たな Fail は確認しなかった。
- `NotRun`: 必要な lane・証拠・baseline が未実測。
- `Unsupported`: 能力または環境が非対応であることが実測または設計上明示されている。
- `Deferred`: POLICIES.md 上の利用条件成立まで保留できる lane。Required lane の未実施を Deferred と呼ばない。

## 結論

**Issue #97 は現時点で close できない。** headless/read-only implementation surface は、render_policy compare coverage（PR #805）と render_policy Safe Apply（PR #811）を含めて大きく揃った。一方で、実 GUI/IME/a11y、大履歴・性能 baseline、RT 非干渉、OS crash/durability、実 plugin host、実 Git provider remote、製品 Gate A、現行 candidate tuple の consumer precision/performance、対象 SHA の統合 CI 証拠が未完了である。

特に重要な点は、ledger の `VCS-COMPAT-01..04` が Issue #97 固定 matrix の意味と一致していないことである。ledger は COMPAT-01 を schema compat、COMPAT-03 を CI evidence、COMPAT-04 を other OS としているが、Issue 本文の固定 matrix は「VCS なし Gate A」「nonRT/OOM budget と RT nonblock/no allocation」「ALIB-02 SHA256/migration interop」「Ruviform/Synvelis/AudioLens の独立 precision/performance」を要求する。したがって ledger 上の COMPAT Pass/NotRun をそのまま close 判定に使えない。

## render_policy compare/apply 統合後の implementation gap 判定

| 項目 | 判定 | 根拠 |
| --- | --- | --- |
| render_policy compare coverage | implementation gap なし（headless compare lane） | PR #805 / merge `834285d5`。`DIFF_POLICY_VERSION = 5`、`ProjectMetaAdapter` が presence-aware opaque exact leaf を比較。`vcs02_render_policy_diff.rs` 6 tests と `vcs06_render_policy_matrix.rs` の typed-change pin が ledger `VCS-DIFF-12 = Pass` に反映済み |
| render_policy Safe Apply | implementation gap なし（headless read-only apply surface） | PR #811 / merge `9a09f4ee`。`render_policy_real_emitted_change_applies_representative_presence_branches` 等 6 tests で absent→present、present→absent、present→different present、atomic mixed apply、journal replay、undo/redo、fail-closed rejection を固定。現行 ledger `VCS-APPLY-11 = Pass` であり、旧 evidence の `Unsupported` verdict は #811 以前の履歴である |
| `Some(Value::Null)` collapse | implementation gap ではなく storage representation boundary | serde round-trip で `Some(Value::Null)` が `None` に collapse する現行 storage contract を両 PR が正直に記録。real snapshot pipeline 経由の null-present presence round-trip は compare/apply capability の保証外 |
| merge engine guard・3-way merge | #97 read-only gate の implementation gap ではない | VCS Writer/3-way Merge は #755〜#760 に分解済みで、#97 の read-only gate 実装ではない。`render-policy-not-in-vcs02-projection` guard の整理も merge engine 側の残件であり、本評価では close blocker に数えない |

補足: 現行 main には `vcs_w01_*` 等の writer 系 fixture が存在するため、ledger の「VCS Writer / 3-way semantic merge — unimplemented, Blocked」という記述は時点依存の古い記録として読む必要がある。ただし writer/merge は #97 の read-only closeout 対象外なので、この齟齬は close 判定を変えない。

## Issue #97 case 別 evidence 照合表

「fixture verdict」は現行 ledger・fixture・PR 記録が示す実測、「closeout verdict」は Issue #97 の受入に必要な lane まで含めた本評価である。fixture verdict が Pass/Pass* でも、closeout verdict は外部 lane が欠ければ NotRun にする。

### VCS-SNAP-01〜06

Lane は headless capture/resolve と real local Git read fixture。実 RT thread、live GUI session、real provider E2E はここでは Pass に含めない。

| Case | Issue 上の観点 | fixture evidence / verdict | closeout verdict |
| --- | --- | --- | --- |
| VCS-SNAP-01 | Live capture 後の編集 race・immutability | `live_capture_is_immutable_across_edits_undo_and_save`、read-only oracle。Pass* | **Pass**（fixture lane）。RT 非干渉は COMPAT-02 で別判定 |
| VCS-SNAP-02 | Saved HEAD fixed after read | `saved_head_movement_inside_window_is_head_conflict`、`saved_head_ref_pin_*`。Pass* | **Pass**（fixture lane） |
| VCS-SNAP-03 | Recovery distinct | `recovery_checkpoint_is_isolated_from_saved_head`。Pass* | **Pass**（fixture lane） |
| VCS-SNAP-04 | VCS Index 途中更新・partial file stage | staged index generation drift、`vcs_staged_partial_stage_is_explicit_failure` 等。real local git lane Pass | **Pass**（local read-only provider lane）。認証 remote/provider E2E は別 external gate |
| VCS-SNAP-05 | schema v5 + newer/unknown/malformed | `v5_snapshot_projects_read_only_into_current_schema`、unknown/too-old/corrupt rejection。Pass*。実 v5 wire bytes は `alib02_v5_real.rs` に別 evidence あり | **Pass**（schema projection lane）。ALIB byte/schema interop は COMPAT-03 で別判定 |
| VCS-SNAP-06 | plugin/media absent read-only projection | missing/unknown/unresolved assets、opaque state、absent probe。Pass* | **Pass**（degraded read-only projection lane）。実 plugin host ではない |

### VCS-DIFF-01〜08

Lane は headless compare。Issue 本文の語と ledger row の分け方は完全には一致しないが、track rename、clip move/trim/source replacement、note、lane/FX ordering、routing、automation、determinism、Unknown/Ambiguous/unsupported projection の union は fixture で被覆されている。

| Case | Issue 上の観点 | fixture evidence / verdict | closeout verdict |
| --- | --- | --- | --- |
| VCS-DIFF-01 | track rename、clip move vs trim vs source replacement | `track_name_change_is_modified`、`clip_move_is_moved_and_trim_is_modified`、`asset_content_swap_is_replaced` 等。Pass | **Pass**（semantic diff lane） |
| VCS-DIFF-02 | note propagation | `clip_note_edit_and_addition_are_typed_changes`、clip move で子 Note を delete/add しない。Pass | **Pass** |
| VCS-DIFF-03 | lane ordering | `lane_order_change_is_reordered_not_modified`。Pass | **Pass** |
| VCS-DIFF-04 | FX meaningful order | `processor_reorder_is_reordered`、chain 間移動。Pass | **Pass** |
| VCS-DIFF-05 | routing rewire | `existing_connection_rewire_is_reconnected`、edge add/remove。Pass | **Pass** |
| VCS-DIFF-06 | automation points/curve | `automation_region_edit_is_modified`、`automation_interpolation_change_is_modified`。Pass | **Pass** |
| VCS-DIFF-07 | deterministic AA/AB/BA | `aa_is_equal_and_comparison_is_deterministic`、`ab_ba_reverses_directional_kinds`、cache identity。Pass | **Pass**（headless determinism。性能 baseline は COMPAT-02） |
| VCS-DIFF-08 | Unknown/Ambiguous/fork/collision/unsupported domain を Equal にしない | missing asset、opaque state、cross-kind/owner/cross-project ambiguity、pre-v6 routing partial projection。Pass | **Pass**（tri-state lane）。real plugin/consumer diff view は外部 gate |

### VCS-GIT-01〜06

Lane は real local temp git repository、read-only oracle、file:// transport を含む。認証付き http/ssh remote と実サービス provider は含まない。

| Case | Issue 上の観点 | fixture evidence / verdict | closeout verdict |
| --- | --- | --- | --- |
| VCS-GIT-01 | linear/branch/merge parents | `linear_history_and_fixed_revision_survive_branch_move`、`merge_commit_preserves_all_parents`。Pass | **Pass**（local real git lane） |
| VCS-GIT-02 | fixed commit vs moving branch / WorkTree/Index/Commit separation | branch/tag move不変、index generation drift、working status separation。Pass | **Pass**（local real git lane） |
| VCS-GIT-03 | staged incomplete/missing LFS/untracked media | untracked asset Missing、missing LFS degraded、partial stage explicit。Pass | **Pass**（local real git lane） |
| VCS-GIT-04 | source secret / symlink / submodule のうち該当項目 | symlink target bytes非追従、gitlink report-only、credential non-disclosure。Pass | **Pass**（local fixture lane）。実 credential/provider remote は NotRun の external gate |
| VCS-GIT-05 | checkout/index/worktree を無断変更しない | repo oracle/session oracle、linked worktree index scope。Pass | **Pass**（local real git lane） |
| VCS-GIT-06 | cancellation / large history / bounded resources | cancellation と page clamp/zero rejectionは Pass。ただし large history に対する計測・性能 baseline・resource envelope は未実測 | **NotRun**。headless で閉じられる残検証 slice。blocking row B-02 |

### VCS-UI-01〜05

Lane は headless `syn.vcs.*` ops、screen-spec projection、gpui-test scenario。実 GPUI/OS window、physical input、IME、accessibility、pixel ではない。

| Case | Issue 上の観点 | fixture evidence / verdict | closeout verdict |
| --- | --- | --- | --- |
| VCS-UI-01 | fixed A/B + parent selection | app/workspace の shared ChangeSet、chosen parent。Pass* | **Pass**（headless UI contract lane） |
| VCS-UI-02 | SideBySide/Focus coherent ChangeSet | `view_mode_and_clear_selection_are_display_only`。Pass* | **Pass**（headless UI contract lane） |
| VCS-UI-03 | two-window/dock history が Project/Transport/Engine を変えない | dock move/detach state preservation、ops never touch project/engine/transport。Pass* | **Pass**（headless state/authority lane）。実 OS 2Window は UI-05/#114 |
| VCS-UI-04 | Unknown vs zero changes | cross-project unknown、degraded partial issue rows、freshness unknown/stale。Pass* | **Pass**（headless honesty lane） |
| VCS-UI-05 | keyboard/a11y/real GUI evidence | headless lane なし。#114 も physical input/pixel/IME/a11y は未受入 | **NotRun**。external GUI gate、blocking row B-01 |

### VCS-APPLY-01〜06

Lane は headless `apply_selected` と real temp FS `DirectoryApplyJournal`。real engine hot-swap・GUI approval UX は base case の Pass に含めない。ledger row と Issue 本文の番号対応は完全一致しないが、approval/expected revision、stale target、missing dependency/media/plugin、atomic composite+single undo、replay/ACK、independence の union は被覆されている。

| Case | Issue 上の観点 | fixture evidence / verdict | closeout verdict |
| --- | --- | --- | --- |
| VCS-APPLY-01 | approval + expected revision | unapproved intent、stale revision、wrong source、unknown change id が fail-closed。Pass | **Pass**（headless CAS/approval lane） |
| VCS-APPLY-02 | stale target | fingerprint drift、target missing/conflict、stale revision。Pass | **Pass** |
| VCS-APPLY-03 | dependency/media/Plugin missing | missing/unknown asset、degraded endpoint、unavailable plugin、unsupported field/kind。Pass | **Pass**（fail-closed lane）。実 plugin availability/host は外部 gate |
| VCS-APPLY-04 | atomic composite + single Undo | multi-change selection が 1 undo step、render_policy+name mixed atomic apply。Pass | **Pass** |
| VCS-APPLY-05 | replay / ACK ambiguity / crash journal | Replayed、pending retry、ACK gap reconcile、on-disk journal restart replay。Pass | **Pass**（headless journal lane） |
| VCS-APPLY-06 | independent Saved/ActivePlan・no write before explicit apply | receipt `effects.untouched.*`、Saved HEAD/VCS index/git worktree untouched。Pass* | **Pass**（headless independence lane）。real engine hot-swap/GUI approval UX は REAL lane で NotRun |

### VCS-RESTORE-01〜06

Lane は real temp FS staging/manifest/readback/atomic rename。Windows の share-lock/read-only fault は measured。OS crash/power-loss durability、POSIX lane、real plugin host、consumer open は未実測。

| Case | Issue 上の観点 | fixture evidence / verdict | closeout verdict |
| --- | --- | --- | --- |
| VCS-RESTORE-01 | separate destination | existing destination/unsafe leaf/case conflict を write 前に拒否。Pass | **Pass**（destination safety lane） |
| VCS-RESTORE-02 | new ProjectId lineage | new ProjectId ≠ source、stable IDs preserved。Pass* | **Pass**（headless/persisted identity lane） |
| VCS-RESTORE-03 | no overwrite original | source project/Git/worktree/HEAD untouched、replay冪等。Pass | **Pass** |
| VCS-RESTORE-04 | full asset/plugin verification | asset missing/degraded policy、plugin-state manifest+blobs verbatim copy。Pass*。real plugin host restore/load は未実測 | **NotRun**。fixture 層は Pass* だが “full plugin verification” の製品受入は #176/実 plugin host lane 待ち。blocking row B-03 |
| VCS-RESTORE-05 | fail/degraded policy | MissingAsset fail-closed、AllowDegraded marked copy、low disk/cancel。Pass | **Pass**（headless fault policy lane） |
| VCS-RESTORE-06 | staging/cancel/crash/dirsync indeterminate/low disk/traversal/readback OS別 | staging resume/tamper/foreign/orphan、low disk/cancel、Windows file lock/read-only faultは Pass。`directory_sync` は Windows で Unsupported、POSIX readback/OS crash/power-loss durabilityは未実測 | **NotRun**（dirsync は **Unsupported** を含む）。blocking row B-04 |

### VCS-COMPAT-01〜04

ここでは ledger の operational label ではなく、Issue #97 固定 matrix の意味を正本にする。

| Case | Issue 上の観点 | 既存 evidence | closeout verdict |
| --- | --- | --- | --- |
| VCS-COMPAT-01 | VCS 無効でも通常 DAW Gate A（録音/再生/Save/Export）が成立 | `gw10_system.rs`、CB-11 VCS-off、SVT headless 等に部分証拠はあるが、製品 Gate A の実 GUI/実録音/実 Export/再読込は `evidence/sv1/acceptance-matrix.md` でも NotRun | **NotRun**。owner: synvelis#23、GUI-L2 は #114、録音 device は #115。blocking row B-05 |
| VCS-COMPAT-02 | nonRT/OOM budget、RT callback block/alloc 回避、performance baseline | diff budget/cancel は Pass。しかし VCS 操作と RT callback の非干渉・no allocation、絶対性能閾値/ baseline は未実測 | **NotRun**。owner: synvelis#23/#28。blocking row B-06 |
| VCS-COMPAT-03 | Asset Library ALIB-02 SHA256/migration interop | `alib02_v5_real.rs` 8 tests、SHA256 namespace/legacy CRC coexistence、VCS missing LFS degraded、v5 read-only projectionの強い証拠あり。#91 は open で real provider/OS/consumer matrix は未完 | **NotRun**（byte/schema interop headless lane は `Pass*`）。#91 の external matrix を #97 受入へ含める限り close blocker B-07 として残す |
| VCS-COMPAT-04 | Ruviform/Synvelis/AudioLens を独立に precision/performance 非回帰実測 | ruviform#294 は headless OS-L1 slice として close 済みだが、証拠 tuple は過去 SHA（例: RF `615cf159`・SV `5795b668`）で現行 `c6d87d`/`bc61c936` ではない。performance baseline も未合意 | **NotRun**。owner: synvelis#28、audio-lens#127。blocking row B-08 |

ledger 側の COMPAT-01（schema compat）は Pass*、COMPAT-03（CI evidence）は run 43428177865 で Pass、COMPAT-04（hosted macOS/Linux CI leg）は一部 success を観測している。しかしこれらは Issue 固定 matrix の COMPAT-01/03/04 の意味を直接には満たさない。CI evidence は統合検証の材料であり、製品 case の Pass ではない。

## headless で閉じられる残検証 slice と external gate の分離

### headless / local fixture で閉じられる可能性があるもの

1. **VCS-GIT-06 large-history bounded-resource fixture**: 実 local git で大きい history を生成し、page cap・memory/time envelope・cancel の Expected/Observedを取る。production implementation が不要なら test/evidence slice で閉じられる。
2. **COMPAT Case ID の正本再マッピング**: ledger の COMPAT label と Issue matrix の不一致を、case evidence ledger 上で修正する docs/evidence slice。受入条件の削除・緩和ではなく、マッピングの訂正である。
3. **ALIB-02 × VCS interop の明示 cross-link**: 実 v5 fixture・SHA256/legacy digest・fixed commit missing LFS・read-only projectionを同一 Case ID に束ねる evidence/test slice。多くの部品は既にあるが、COMPAT-03 としての一意な証拠行がない。
4. **RT 非干渉の headless contract fixture**: VCS opsがRT threadへ入らない構造証拠や no-allocation boundary を測れる範囲は headless で追加可能。ただし実 device/実 OS RT laneの代用にはならない。

### external gate

| Gate | 現状 | owner / 対応づけ |
| --- | --- | --- |
| real GUI keyboard/IME/a11y/pixel/two-window | NotRun | synvelis#114（#95実装の製品受入） |
| real plugin host/native dock restore verification | NotRun | synvelis#176。必要なら #114 と連携 |
| 製品 Gate A（録音/再生/Save/Export） | NotRun | synvelis#23。GUI-L2 は #114、実録音は #115 |
| RT callback nonblock/noalloc・performance baseline | NotRun | synvelis#23/#28。baseline未測定 |
| real Git authenticated remote/provider E2E・OS permission matrix | NotRun | 現行 owner issue は不明確。#757はWriter remote syncでありread-only provider gateではない。#97配下の新規 evidence sliceまたは別Issueが必要 |
| OS crash/power-loss durability・POSIX restore lane | NotRun/Unsupported | owner issue は不明確。#97配下の real FS evidence sliceが必要。Windows `directory_sync` Unsupportedは能力限界として記録 |
| ALIB real provider/OS/consumer matrix | NotRun | synvelis#91 |
| current candidate tuple consumer precision/performance | NotRun | synvelis#28・audio-lens#127。ruviform#294 closeは過去の headless OS-L1 sliceの完了であり現行 SHA tupleや performance baselineの証明ではない |
| merge後対象SHAの統合CI | Pending/NotRun | 現行 ci.yml run 47137830747（head `bc61c936`）は本評価時点で in_progress。evidence/ci-summary verdict未確定 |

## close 判定材料

**close 不可。** blocking rows は最小単位で次のとおり。

| ID | blocking row | verdict | owner / 次の slice |
| --- | --- | --- | --- |
| B-01 | VCS-UI-05 real GUI keyboard/IME/a11y evidence | NotRun | #114。VCS History画面を対象にした実GPUI/OS evidence slice |
| B-02 | VCS-GIT-06 large history/resource/performance envelope | NotRun | #97配下の headless/real-local-git fixture sliceを dispatch可能 |
| B-03 | VCS-RESTORE-04 real plugin host verification | NotRun | #176。plugin-state copy Pass*をhost load成功へ昇格しない |
| B-04 | VCS-RESTORE-06 OS別 readback・dirsync indeterminate・crash durability | NotRun/Unsupported | #97配下 real FS/OS evidence slice。POSIX laneとWindows durability境界を分ける |
| B-05 | VCS-COMPAT-01 VCSなし製品 Gate A | NotRun | #23/#114/#115。headless VCS-offを製品Gate A Passへ換算しない |
| B-06 | VCS-COMPAT-02 RT nonblock/noalloc・performance baseline | NotRun | #23/#28。baseline測定と閾値合意が必要 |
| B-07 | VCS-COMPAT-03 と #91 external matrix の関係確定 | NotRun（external portion） | #91。狭義byte/schema interopはPass*だが、#97が#91 matrixを必要とする範囲を明示する必要がある |
| B-08 | VCS-COMPAT-04 現行 candidate tupleの両consumer precision/performance | NotRun | #28・audio-lens#127。過去tuple Passを転用しない |
| B-09 | authenticated real Git/provider remote E2E | NotRun | owner未定。#97配下の evidence sliceまたは新規Issueが必要 |
| B-10 | 現行 `bc61c936` の統合CI証拠 | Pending/NotRun | 既存 ci.yml run 47137830747の完了確認。docs-only変更のmerge後も統合検証は別証拠 |

## 次に dispatch すべき slice の提案

1. **v97-compat-remap evidence slice（docs/evidence-only寄り）**: COMPAT-01〜04の正本マッピングをIssue本文へ合わせ、ledgerの誤対応を訂正する。受入条件を緩めず、Pass*とNotRunを分ける。
2. **v97-git-large-history fixture slice**: real local gitの大履歴で paging/budget/cancel/time-memory envelopeを測る。B-02を閉じる候補。
3. **v97-restore-os-fault evidence slice**: POSIX/Windowsを分けたreadback、dirsync capability、crash-indeterminate復旧、permission matrixを扱う。B-04を閉じる候補。
4. **v97-vcs-real-provider evidence slice**: 認証付きまたは制御可能な実remote/provider protocolでread-only/no-checkout oracleを検証する。B-09を閉じる候補。Writer syncとは分離する。
5. 上記と並行して、外部 owner issue（#114/#176/#23/#28/#91/audio-lens#127）へVCS-06対応Caseを明示的にリンクする。Issue closeはこれらのRequired行がPass/Deferred/NotApplicableとして正当に処理されるまで行わない。

## 参照

- `evidence/reports/vcs-06-fixture-matrix-ledger.md`
- `evidence/reports/vcs-06-compat-evidence.md`
- `evidence/sv7/vcs-integration-case-ledger.md`
- `evidence/sv97/render-policy-vcs-diff-verification.md`
- `crates/synvelis-project/tests/vcs02_render_policy_diff.rs`
- `crates/synvelis-project/tests/vcs06_render_policy_matrix.rs`
- `evidence/issue-86-v5-migration/closeout-verification.md`
- `evidence/sv1/acceptance-matrix.md`
- PR #805/#811、GitHub Actions run 47137830747（2026-12-04評価時点では in_progress）
