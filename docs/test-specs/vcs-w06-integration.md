---
id: "TEST-VCSW06Integration760"
type: "test-spec"
status: "active"
title: "VCS-W06 統合・故障マトリクス"
created: "2026-12-02"
updated: "2026-12-12"
owners: ["scarecrow173"]
relations:
  verifies: ["docs/specs/vcs-w06-integration.md"]
  related: ["docs/designs/vcs-w06-integration.md"]
---

# VCS-W06 統合・故障マトリクス

OS-L1 の対象は以下のとおり。個別再現には `mise run test <package> --test <target> -- -- --nocapture` を使う。最初の `--` は mise、二つ目は Cargo の引数区切り。Case の接尾辞は必須 Case の観測範囲を示し、部分試験の Pass で親 Case の未実施部分を充足しない。

| Case | Target | 独立 Oracle と合格条件 |
| --- | --- | --- |
| `VCSW-E2E-01` | L | 提供 API で Stage → Commit。CLI の staged blob、選択外の status、branch/parent/tree/object、新しい History reader の OID と本文が一致する。 |
| `VCSW-E2E-02` | L | Stage → Commit → file Push。remote ref と object inventory が承認対象に一致し、ローカル tracking ref と index は Push 前のまま。 |
| `VCSW-E2E-03` | L | SHA-1/SHA-256 と primary/linked の組で、共有 store と別 index を実測。片側の Stage/Commit で反対側の HEAD・index・status・ファイルは変わらない。 |
| `VCSW-E2E-04` | W | headless の二つの window/view が同じ Git commit OID と Live/Committed のトラック名をそれぞれ観測する。実 UI は別判定。 |
| `VCSW-E2E-05` | L | fetch/preview 後に別 writer が進めた ref を古い承認で上書きしない。再 preview は non-fast-forward 承認を拒否し、receiver hook は走らない。 |
| `VCSW-E2E-06` | W | CLI で分岐と共通祖先を確認。競合解決は一度の Undo で戻り、保存・再読込後の snapshot bytes が製品 Commit の Git blob と一致する。 |
| `VCSW-FAULT-01` | L | 非零 pre-commit を実行した痕跡と型付き拒否があり、HEAD・index・object inventory は不変、lock/scratch は残らない。 |
| `VCSW-FAULT-02` | L | file remote の post-receive で ACK を停止し、キャンセルする。`UnknownOutcome`、読み取り再照合、再試行 `UpToDate` を区別し、受信回数が 1 のまま。 |
| `VCSW-FAULT-03` | L・P | A: Git 三操作の事前キャンセルで ref・index・object は不変。B: Apply の journal が `Pending` を記録した後のキャンセルで Live・revision・Undo は不変、journal は `failed/cancelled` に終わる。 |
| `VCSW-FAULT-04` | L・P | A: 実 process kill 後に ref・index・object、lock/scratch、再試行を検査。B: terminal publish 障害後に bundle/journal を開き直し、確定できなければ `JournalIndeterminate` で二重適用しない。 |
| `VCSW-FAULT-05` | P | missing asset、opaque state、schema mismatch と、別の適用可能な編集を用意。競合を保持して拒否し、Live・revision・Undo・journal は不変。 |
| `VCSW-FAULT-06` | W | headless 補助試験は、両非 RT 操作のゲートを開ける前に RT ingress が進み、allocator 増分が 0、投入イベントが全件 drain されることを要求する。製品の audio callback と write/merge 操作の接続は別判定。 |
| `VCSW-FAULT-07` | L | synthetic canary を remote URL、ticket、hook stderr に注入。子プロセスの stdout/stderr（Debug と receipt を含む）と配布証拠に canary がない。 |
| `VCSW-RCP-01`（Issue 表記 `VCS-W-RCP-01`） | W | attach registry に fixed locator の artifact が追加され、CLI の Git SHA/commit bytes は不変。OnCommit Unsupported、実 Push 拒否の外部 receipt、Render の job receipt を区別。 |

| Target | Package | Test target |
| --- | --- | --- |
| L | `synvelis-library` | `vcs_w06_git` |
| P | `synvelis-project` | `vcs_w06_merge_faults` |
| W | `synvelis-workspace` | `vcs_w06_composition` |

現行 Windows lane の実走と非対象の区別は [final matrix 台帳](../../evidence/vcs-write/final-matrix/ledger.md) に記録する。旧 [W06 台帳](../../evidence/sv760/ledger.md) は初期 slice の記録であり、既存 read-only gate はこの表の結果に含めない。以下の日付付き slice 節は Case ID と oracle の履歴である。「残る」「NotRun のまま」等の状態は各 slice 時点の記録であり、現行 verdict は final matrix 台帳だけで判定する。

## 製品 RT/session 接続の補助 Case（2026-12-04 調査）

`VCSW-FAULT-06` の親 Case は、製品の audio callback が処理を続ける間に、同じ `ProjectSession` が所有するプロジェクトへ write/merge を適用しても RT 処理が止まらないことを要求する。2026-12-04 の S4 で、production composition が作る session→engine 接続と同じ非 RT/RT 分割による headless 実走が追加された。OS audio device 由来の実 callback は別 Case のまま、次の二つを分けて判定する。

| Case | 要求状態 | 独立 Oracle と合格条件 |
| --- | --- | --- |
| `VCSW-FAULT-06-PROD-HEADLESS` | Required | 製品 composition が作る session→engine 接続と同じ非 RT/RT 分割を使い、write/merge が journal `Pending` または in-progress の間に callback 側 `RtRuntime::process` が 64 block 以上連続することを確認する。PCM は入力 fixture または独立再生 oracle と sample 単位で照合し、処理 block/frame 数、callback 測定窓の allocator 差分、write worker の完了と journal outcome、merge 後の Live/revision/Undo を独立に記録する。RT thread は write/merge・journal・ProjectSession に触れない。 |
| `VCSW-FAULT-06-OS-AUDIO` | Required | Windows の本番 OS audio device または仮想 Endpoint から実 callback を駆動し、上記と同じ write/merge・PCM/frame/allocator/worker 観測を EXT-L3 で行う。headless の `RtRuntime::process` 成功をこの Case の Pass に転用しない。 |

S4 以前の実装上の blocker は [production RT/session 台帳](../../evidence/vcs-write/production-rt-session/ledger.md) に crate・型・所有権の単位で記録されている。S4 の実走記録は [production headless integration 台帳](../../evidence/vcs-write/prod-headless-integration/ledger.md) に残す。`VCSW-FAULT-06-PROD-HEADLESS` の Pass は Windows OS-L1 headless に限定し、OS audio device / EXT-L3 の `VCSW-FAULT-06-OS-AUDIO` へ転用しない。

## session merge seam の補助 Case（2026-12-04 S2）

S2 は B4 の session merge seam を実装する slice である。`ProjectSession::apply_merge_resolution` は session の単一 writer 上で `synvelis-project::merge::apply_resolution` を呼び、project apply が commit されて live revision が実際に進んだ場合だけ `notify_committed_change` する。replayed receipt、`NoChange`、事前 cancellation、Pending 後 cancellation、rollback、`JournalIndeterminate` では通知しない。`CommittedPending` は project apply 自体が commit 済みで terminal journal write だけが失敗した状態なので、進んだ revision を session の truth として一度だけ通知し、後続の journal recovery replay では通知しない。

| Case | Target | 独立 Oracle と合格条件 |
| --- | --- | --- |
| `VCSW-S2-SESSION-MERGE-SEAM` | W | `synvelis-workspace` の `vcs_w06_session_merge` が success、pre-cancel、post-pending cancel、rollback、`JournalIndeterminate`、`NoChange`/replay、`CommittedPending`/recovery を独立に観測する。Live project、revision、Undo 可否、journal state/effects、`EnginePort::graph_builds` / `last_built_revision` が期待と一致し、成功 replay で二重通知しない。`vcs_w06_composition` の diverged merge 適用が test-only controller 直通ではなく session seam を通る。RT/PCM 証拠ではない。 |

この Case は OS-L1 headless の session contract を検証する。`VCSW-FAULT-06-PROD-HEADLESS` と `VCSW-FAULT-06-OS-AUDIO` は Required / NotRun のままであり、この seam の Pass をそれらの Pass に転用しない。S1 player RT ownership split、S3 app adapter 分割、S4 production headless integration、S5 OS audio/EXT-L3 は残る。

## player RT ownership split の補助 Case（2026-12-04 S1）

S1 は B1 の player RT ownership split を実装する slice である。公開 seam は `RoutingEngine::split_rt_ownership` が headless engine を consume し、非 RT の `RoutingControl` と callback 用の `RoutingRt` を一度だけ返す。`RoutingControl` は prepare/publish/reconcile/prefetch/collect/probe/processor-control を担い、`process` を持たない。`RoutingRt` の公開操作は `input_writer`・`process`・`output_reader` に限定され、Project、merge、journal、session、mutex、blocking I/O を受け取らない。activation receipt の frame 観測だけが atomic counter を介して control halfへ戻る。

| Case | Package / test target | 独立 Oracle と合格条件 |
| --- | --- | --- |
| `VCSW-S1-PLAYER-RT-SPLIT` | `synvelis-player` / `vcs_w06_rt_split` | control half が prepare/publish/prefetch/collect/poll を行い、callback half が独立 thread で 72 block / 18432 frame を進める。8 block の warm-up 後に activation receipt が同じ generation の `Active` となり、残り 64 block は callback thread-local の `assert_no_alloc` 窓で allocation/deallocation 0 を強制する。PCM は engine 内部値ではなく fixture sample law と全 channel/sample で bit exact に一致し、playback stats は written=18432 / underrun=0 / faulted=0、callback worker は join で完了する。 |

この Case は player の ownership seam と headless callback 進行を検証する。production の同一 `ProjectSession` write/merge 接続ではない。`VCSW-FAULT-06-PROD-HEADLESS` と `VCSW-FAULT-06-OS-AUDIO` は Required / NotRun のままであり、この Pass をそれらへ転用しない。S3 app adapter 分割、S4 production headless integration、S5 OS audio/EXT-L3 は残る。実行記録は [player RT ownership split 台帳](../../evidence/vcs-write/player-rt-ownership-split/ledger.md) に残す。

## app adapter RT split の補助 Case（2026-12-04 S3）

S3 は `synvelis-app::SessionRoutingEngine` の責務を非 RT control half と callback owner half へ分解する slice である。`compose_split_routing_engine` は `SessionRoutingSplit { control, callback }` を返し、control half を現在の `ProjectSession` の `EnginePort` として attach する。control halfは session revision notification、compile/publish/prefetch/collect、activation receipt、probe/control surface を担当し、caller-driven `run` を持たない。callback half `SessionRoutingCallback` は S1 `RoutingRt` だけを所有し、Project、session、merge、journal、mutex、blocking I/O を受け取らない。既存の `compose_routing_engine` と caller-driven `run` は既存 headless oracle の互換経路として残す。

| Case | Package / test target | 独立 Oracle と合格条件 |
| --- | --- | --- |
| `VCSW-S3-APP-ADAPTER-RT-SPLIT` | `synvelis-app` / `vcs_w06_app_rt_split` | 同一 `ProjectSession` の setup mutation と revision notification が非 RT control halfで prepare/publish され、callback half が独立 scoped thread で 6 block / 1536 frame を処理する。PCM は engine 内部値ではなく fixture sample law と全 channel/sample で一致し、activation receipt は publish generation の `Active`、worker は join で完了する。control halfの prefetch/collect が callback 進行中も非 RT 側で実行できることを観測する。 |

この Case は app adapter の ownership seam と headless callback 進行を検証する。production write/merge integration ではない。`VCSW-FAULT-06-PROD-HEADLESS` と `VCSW-FAULT-06-OS-AUDIO` は Required / NotRun のままであり、この Pass をそれらへ転用しない。input boundary を持つ production graph はまだ構成できないため `input_writer` の挙動 oracle は NotRun（不足 seam は #954 と [production seam 台帳](../../evidence/vcs-write/production-seams/ledger.md) を参照）。per-block control observation / transport window の production-faithful な再配線、S4 production headless integration、S5 OS audio/EXT-L3 は残る。実行記録は [app adapter RT split 台帳](../../evidence/vcs-write/app-adapter-rt-split/ledger.md) に残す。

## production headless integration Case（2026-12-04 S4）

S4 は S2 の session merge seam と S3 の split ownership seamを、同一の production `ProjectSession` へ接続する統合 slice である。製品コードの変更は不要であり、`compose_split_routing_engine` が返す `SessionRoutingControl` を session の `EnginePort` として使い、`SessionRoutingCallback` だけを独立 callback thread へ move する。write/merge は `ProjectSession::apply_merge_resolution` を通り、journal `Pending` を記録した write worker は callback 側の測定窓が終わるまで terminal journal write へ進まない。RT thread は `SessionRoutingCallback`、published boundary metadata、block/frame 同期用 atomic flag だけを受け取り、Project/session/merge/journal/mutex/blocking I/O を受け取らない。

| Case | Package / test target | 独立 Oracle と合格条件 |
| --- | --- | --- |
| `VCSW-FAULT-06-PROD-HEADLESS` | `synvelis-app` / `vcs_w06_prod_headless_rt` | write/merge worker が production-faithful な session seamで merge resolution を適用し、journal `Pending` 保持中に callback half が 64 block 連続で `RtRuntime::process` を進める。warm-up を含む 72 block / 18432 frame の PCM は fixture sample law と全 channel/sample で一致し、callback 測定窓の allocations/reallocations/deallocations と byte 差分は 0、write/callback worker は join で完了し、journal は `Applied`、merge 後 Live は `theirs`、revision は 5→6、一度の Undo は `ours` へ戻り revision 7 へ進む。 |

直接回帰は `mise run test synvelis-app --test vcs_w06_prod_headless_rt -- -- --nocapture` である。既存の弱めない回帰は `mise run test synvelis-app --test vcs_w06_app_rt_split -- -- --nocapture`、`mise run test synvelis-app --test sf03_session_engine -- -- --nocapture`、`mise run test synvelis-player --test vcs_w06_rt_split -- -- --nocapture`、`mise run test synvelis-player --test vcs_w06_rt -- -- --nocapture`、`mise run test synvelis-workspace --test vcs_w06_session_merge -- -- --nocapture`、`mise run test synvelis-workspace --test vcs_w06_composition -- -- --nocapture`、`mise run test-rt` である。

この Pass は Windows OS-L1 headless に限定する。外部入力 feed を持つ production graph はこの composition で構成できないため input boundary / `input_writer` oracle は NotRun のままである（不足 seam は #954 と [production seam 台帳](../../evidence/vcs-write/production-seams/ledger.md) を参照）。`VCSW-FAULT-06-OS-AUDIO`、GUI-L2、EXT-L3、macOS/Linux OS-L1 はこの slice で Pass にしない。実行記録は [production headless integration 台帳](../../evidence/vcs-write/prod-headless-integration/ledger.md) に残す。

## production commit surface / input boundary Case（2026-12-11 再検証）

2026-12-10 に #953（production automatic `OnCommit`→Render attach の seam）と #954（production routing graph の audio input boundary / `input_writer` feed 経路）が実装されて close した。final matrix の二つの残件 lane は production 経路で実行可能になったため、2026-12-11 に現行 HEAD で再実走した。過去の seam 不足の記録は [production seam 台帳](../../evidence/vcs-write/production-seams/ledger.md) に履歴として残る。

| Case | Package / test target | 独立 Oracle と合格条件 |
| --- | --- | --- |
| `VCSW-RCP-01-PROD-ONCOMMIT` | `synvelis-workspace` / `vcs_w06_commit_render`、`synvelis-cli` args | 実 Git worktree と durable bundle に対し production `run_commit_surface`（`synvelis-cli vcs commit` と同一路）で Stage→Commit する。`on-commit` 宣言済み project では `CommitEvent::Committed` が `OnCommit` trigger 経由で production `JobScheduler` の job になり、terminal state と両 receipt stream で観測できる。render backend 未配線のため job は `Failed`/`JobFailureReason::Unsupported` で終端するが、これは typed receipt による正直な報告であり成功偽装ではない。`on-commit` 未宣言では `Inert` で job を生成しない。非 repository bundle では型付き `Unsupported` で mutation も job もない。push 失敗は `CommitPushFailed` の別 external receipt に留まり commit と render attach を revoke しない。Git SHA と commit object bytes は render attach 試行で不変。 |
| `VCSW-FAULT-06-INPUT-BOUNDARY` | `synvelis-app` / `vcs_w06_input_prod_rt` | `SemanticInput` が lowering で processor-less `NodeKind::Source` となり `PreparedPlan::inputs` に現れ、`RoutingInputDriver` が callback thread で `input_writer` 経由の PCM を供給する production composition（`compose_split_routing_engine` + 同一 `ProjectSession`）を使う。write/merge が journal `Pending` 保持中に callback が 72 block / 18432 frame を進め、PCM は clip+input の和 oracle と全 channel/sample で一致、測定窓の allocator 差分は 0、journal は `Applied`、revision が進み Undo が `ours` へ戻る。fixture feed は deterministic であり、device-backed feed の実装は後続の別責務。 |

この二 Case の Pass は Windows OS-L1 headless の production 経路に限定する。`RenderAction::Attach` の外部 manifest attach 実行と render backend 自体は未配線のままであり、job の `Failed`/`Unsupported` 終端を attach 成功とは扱わない。`VCSW-FAULT-06-OS-AUDIO`、実 2Window/conflict UI の GUI-L2、外部 transport/credential の EXT-L3、macOS/Linux OS-L1 は引き続き NotRun / Deferred である。実行記録は [final matrix 台帳](../../evidence/vcs-write/final-matrix/ledger.md) に残す。

## Apply journal / bundle torn write の補助 Case（2026-12-12）

`VCSW-FAULT-04` の torn write 補助 slice である。`ruviform-io-file` の staged publish（`<name>.rvf-tmp-<token>` sibling への書き込み後に atomic rename で公開）が中断されたときに残り得るディスク状態——temp leftover・torn final record・orphan snapshot——を `synvelis-project` の test target へ直接植え、journal record と bundle HEAD/snapshot の読み書き契約に対する fail-closed oracle を検査する。process kill 境界は `vcs_w06_process_recovery`（journal）と opt-in `test-project-real-fs`（bundle、SV84-REAL-01..03）が担当し、本 slice はそれらが非破壊的に作れない torn final state と staged temp leftover を対象とする。真の電源断（dirty page 喪失）は対象外であり、final matrix の `Apply の電源断・torn write` lane の Pass を主張しない。

| Case | Package / test target | 独立 Oracle と合格条件 |
| --- | --- | --- |
| `VCSW-FAULT-04-TORN-JOURNAL` | `synvelis-project` / `vcs_w06_torn_write` | `vcsw_fault_04_torn_journal_staged_temp_is_inert`: staged temp leftover があっても `load` は record なしを返し、Apply は `Applied`、replay は記録済み receipt を返して二重適用せず、一度の Undo で pre-apply へ戻る。`vcsw_fault_04_torn_journal_record_fails_closed`: parse 不能な torn record は `ApplyJournalError::Io` → `JournalUnavailable` で fail-closed し、record bytes・Live・revision・id・Undo は不変で、再試行も同じ拒否に収束する。`vcsw_fault_04_foreign_journal_record_is_indeterminate`: parse 可能だが intent digest の異なる record は `JournalIndeterminate`・effects なしで fail-closed し、同じく状態不変。 |
| `VCSW-FAULT-04-TORN-BUNDLE` | `synvelis-project` / `vcs_w06_torn_write` | `vcsw_fault_04_torn_bundle_leftovers_are_inert`: snapshot/HEAD の temp sibling と HEAD 非参照の orphan snapshot があっても、HEAD 指しの読み取りと前方 publish は影響されず、残滓は自動削除されない。`vcsw_fault_04_torn_bundle_head_fails_closed`: torn HEAD は `head()` が生 bytes を返す一方、`head_revision`/`load`/CAS `save` は fail-closed で拒否し HEAD を修復しない。`vcsw_fault_04_torn_bundle_snapshot_fails_closed`: HEAD が指す snapshot の torn bytes は `load` と同名 immutable snapshot への再 `save` を拒否し、前方 revision への publish は新名で回復して torn snapshot は参照されない orphan として残る。 |

この二 Case の Pass は Windows OS-L1 の disk-state 注入に限定する。真の電源断・OS レベルの publish 中断は `vcs_w06_process_recovery`（journal）と `test-project-real-fs`（bundle）の既存 lane が別途担当し、本 slice の Pass をそれらや親 `VCSW-FAULT-04` 全体の Pass に転用しない。macOS/Linux OS-L1、GUI-L2、EXT-L3 は対象外である。実行記録は [torn write 台帳](../../evidence/vcs-write/torn-write/ledger.md) に残す。
