# VCS-W06 session merge seam evidence ledger

Refs #760。tracking Issue は close しない。この ledger は `feature/760-vcs-session-merge-seam` の S2 slice に対する Windows ローカル検証を記録する。merge 後の main SHA に対する必須 CI が統合検証の証拠であり、この ledger のローカル Pass を統合受入の Pass と混同しない。

## 対象

- base SHA: `b30cdaaff068f69ab890ae3c609935f8cc9c1aab`（fetch 時点の最新 `origin/main`。検証はこの SHA にこの slice の worktree diff を載せた状態で実行）
- OS/arch: Microsoft Windows NT 10.0.26300.0 / X64
- 検証レベル: OS-L1 headless。GUI-L2 と EXT-L3 は対象外
- evidence runner: `pwsh -NoProfile -File evidence/vcs-write/session-merge-seam/run.ps1`
- command/exit code/timestamp/log: `checks.json`

## 実装の境界

`ProjectSession::apply_merge_resolution` は session が所有する単一 `ProjectController` 上で `synvelis-project::merge::apply_resolution` を呼ぶ。digest/plan 検証、target fingerprint、revision CAS、rollback、durable journal、idempotent replay、singleUndo の意味論は `synvelis-project` 側に残し、ここでは複製も弱化もしない。

session seam が追加するのは notification 境界だけである。呼び出し前後の live revision を比較し、この呼び出しで revision が進み、outcome が `Applied` または `CommittedPending` の場合だけ `notify_committed_change` を呼ぶ。`CommittedPending` は terminal journal write だけが失敗し、project apply は commit 済みなので、session/engine/control は進んだ project truth を一度だけ観測する必要がある。後続の journal recovery は revision を動かさず、再通知しない。receipt 内の before/after は replay 時に元操作の revision を示すため、notification 判定には receipt delta ではなく session-local transition を使う。

この seam は非 RT 操作である。RT thread へ Project/session/journal/merge state を渡す実装は追加していない。production RT ownership split、app adapter 分割、GUI、OS audio も実装していない。

## independent oracle と観測値

テストは outcome 表示だけでなく、Live project、revision、Undo、journal state/effects、`EnginePort::graph_builds` / `last_built_revision` を独立に観測する。

| Case | 観測値 | verdict |
| --- | --- | --- |
| 成功 | `Applied`、revision `0 -> 1`、Live は theirs、journal は terminal `Applied` で `live_applied=true` / `single_undo_step=true`、engine `graph_builds=1` / `last_built_revision=1`。同 intent replay は同一 receipt を返し、revision/builds は進まない。session undo は一度だけ成功し revision `2`、二度目は false。 | Pass |
| 事前 cancellation | `Cancelled`、journal id なし、revision `0`、Live は ours、engine builds `0`、undo なし。 | Pass |
| Pending 後 cancellation | `Cancelled`、revision `0`、Live は ours、engine builds `0`、undo なし、journal は terminal `Failed(cancelled)`。 | Pass |
| apply failure/rollback | `Failed { rolled_back: true }`、revision `0`、Live は ours、engine builds `0`、undo なし、journal は terminal `Failed(rolled-back)`。 | Pass |
| `NoChange` | revision `0 -> 0`、Live は ours、engine builds `0`、undo なし。journal は terminal `Applied` だが effects は `live_applied=false` / `single_undo_step=false`。replay でも builds `0`。 | Pass |
| `CommittedPending` と recovery | 初回は `CommittedPending`、revision `1`、Live は theirs、journal は `Pending`、engine builds `1` / last revision `1`。同じ session で recovery すると `Applied` と元 receipt revision `0 -> 1` を返すが、現在の revision/builds は動かず journal が terminal `Applied` になる。undo は一度だけ成功する。 | Pass |
| `JournalIndeterminate` | pending journal と照合できない live state を使い、recovery は `JournalIndeterminate` / `effects=None` を返す。revision `1` の mismatched Live は不変、engine builds `0`、undo なし、pending journal record は byte-equivalent に不変。 | Pass |
| composition | `vcs_w06_composition` の diverged merge apply は controller 直通ではなく session seam を通り、revision `1`、Live theirs、engine builds `1` / last revision `1` を観測する。save/commit/query と session undo の composition は既存どおり Pass。 | Pass |

## 実行結果

`checks.json` の正規コマンド結果は次のとおり。`mise run fmt-check` は Windows の command-length 制限 `os error 206` で起動できず exit 1。これはこの slice の fmt 失敗ではなく環境制限なので、package-scoped `mise exec -- cargo fmt -p synvelis-workspace -p synvelis-project -- --check` を補足証拠として実行し exit 0 を確認した。

| command | exit | verdict |
| --- | ---: | --- |
| `mise run fmt-check` | 1 | environment limitation (`os error 206`) |
| `mise exec -- cargo fmt -p synvelis-workspace -p synvelis-project -- --check` | 0 | Pass（package-scoped supplementary） |
| `mise run check synvelis-workspace` | 0 | Pass |
| `mise run lint synvelis-workspace` | 0 | Pass |
| `mise run test synvelis-workspace` | 0 | Pass |
| `mise run test-vcs-write` | 0 | Pass |
| `mise run test-vcs-write-timeout` | 0 | Pass |
| `mise run test synvelis-project --test vcs_w06_merge_faults -- -- --nocapture` | 0 | Pass |
| `mise run test synvelis-project --test vcs_w06_process_recovery -- -- --nocapture` | 0 | Pass |
| `mise run test synvelis-workspace --test vcs_w06_session_merge -- -- --nocapture` | 0 | Pass |
| `mise run test synvelis-workspace --test vcs_w06_composition -- -- --nocapture` | 0 | Pass |
| `mise exec -- prek run --all-files` | 0 | Pass |

composition 内の既存 `rt_case::rt_vcsw_fault_06_active_record_ingress` も Pass したが、これは別所有者の headless 補助証拠である。production の audio callback と同じ session write/merge を接続した証拠ではない。

## Required / NotRun / Unsupported

| Case/gate | 状態 | 理由・後続 |
| --- | --- | --- |
| `VCSW-S2-SESSION-MERGE-SEAM` | Pass（Windows OS-L1 local） | 上記 independent oracle を満たした。統合判定は merge 後 CI。 |
| `VCSW-FAULT-06-PROD-HEADLESS` | Required / NotRun | S1 player RT ownership split、S3 app adapter 分割、S4 production headless integration が未実装。この slice の seam Pass を転用しない。 |
| `VCSW-FAULT-06-OS-AUDIO` | Required / NotRun | 本番 OS audio device/仮想 Endpoint を使う EXT-L3 は未実行。headless Pass を転用しない。 |
| GUI-L2 | NotRun | GUI implementation/verification はこの slice の範囲外。 |
| macOS/Linux OS-L1 | NotRun | ローカル実行は Windows のみ。CI または対応 OS runner で確認する。 |
| EXT-L3 | Unsupported / NotRun | OS audio endpoint と外部オーケストレーションが必要。S5 で実施。 |
| read-only evidence の転用 | なし | 既存 read-only/write evidence は書き換えず、この write/merge seam evidence へ転用も逆転用もしない。 |

残る分解は S1 player RT ownership split、S3 app adapter 分割、S4 production headless integration、S5 OS audio/EXT-L3、および GUI/3OS gate である。Issue #760 は close しない。
