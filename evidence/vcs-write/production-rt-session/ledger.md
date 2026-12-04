# VCS-W06 production RT/session 接続境界の台帳

Refs #760。この台帳は 2026-12-04 の調査 slice を記録する。既存 evidence は書き換えず、この slice の結論を既存 Case の Passへ昇格させない。

対象リポジトリは `scarecrow173/synvelis`。調査基準は main `ec4cb76c0ef1232fe307c7e46d4db82e45c27964` にこの PR の文書差分を重ねた作業ツリーである。Ruviform 解決 SHA は `29ee79587b4c80327e7a6532722a7a519a976c52`。Windows `10.0.26300.0` / x64、Rust `1.99.1`、Git `2.54.0.windows.1`、mise `2026.11.2`、既定 Feature。保証種別はコード調査と固定 test target の Example Tested であり、製品 callback の統合証明ではない。

## 現行 evidence が別所有者に留まる理由

`crates/synvelis-player/tests/vcs_w06_rt.rs` は、`MonitorRtNode` を手動で graph compile した `RtRuntime::process` を駆動しながら、別途 `writer(&ours)` が作る `ProjectController` で `apply_resolution` を実行する。RT graph を所有する test fixture と merge の controller は同じ `ProjectSession` を共有しない。PCM・frame・allocator・worker 完了の観測は有効だが、製品 session wiring の証拠ではない。

`crates/synvelis-workspace/tests/vcs_w06_composition.rs` の RT 補助 Caseは、record ingress を持つ `ProjectSession` と、別 controller の merge apply、別 provider の Git write を並行させる。ここでも RT ingress の session は audio engine を持たず、merge controller は別所有者である。したがって両者とも `VCSW-FAULT-06` の製品接続判定へ転用できない。

製品側は `SynvelisApp` が単一の `WorkspaceManager → ProjectSession → ProjectController` を所有し、`compose_routing_engine` が `SessionRoutingEngine` を session の `EnginePort` へ接続する。ただし `AudioRuntimeSlot` は常に `attached() == false` で、OS audio output callback は接続されていない。既存の `SessionRoutingEngine::run` はテストや UI 側から明示的に呼ぶ headless pump であり、OS callback ではない。

## 型・crate・所有権ごとの blocker

| blocker | 所有 crate / 型 | 責務と現行境界 | 次の実装 slice |
| --- | --- | --- | --- |
| B1: RT owner の分裂が公開境界になっていない | `synvelis-player::RoutingEngine`（`crates/synvelis-player/src/routing_engine.rs`） | `RoutingEngine` が非 RT owner の `GraphRuntime` と単一 RT owner の `RtRuntime` を同じ struct に保持し、`run` が prefetch pump、PCM capture、activation observation、`rt.process` を一つの `&mut self` loop で行う。upstream の `RtRuntime` は callback thread へ一度だけ move できる設計だが、Synvelis の activation owner から callback owner へ分離する公開 API がない。 | player に非 RT control half（prepare/publish/prefetch/collect）と callback へ move する RT half の所有分割を導入する。RT half は `input_writer`・`process`・`output_reader` だけを行い、Project/merge/journal を受け取らない。既存 `run` の headless 契約を弱めない。 |
| B2: session adapter が単一スレッド headless pump である | `synvelis-app::SessionRoutingEngine`（`crates/synvelis-app/src/engine.rs`） | cloneable handle の内部は `Rc<RefCell<Inner>>` で、`run` が PCM capture のための `Vec` 伸長と制御観測を含む caller-driven pump である。UI thread の session と OS callback thread の両方から安全に使う境界ではない。 | app の adapter を B1 の分割に合わせ、session/UI 側の compile/publish notification と callback 側 process owner を分ける。`Rc` pump を callback 境界へ持ち込まない。 |
| B3: audio runtime の製品 owner が空である | `synvelis-app::AudioRuntimeSlot`（`crates/synvelis-app/src/app.rs`） | slot は composition shape を固定する宣言で、`attached()` は常に false、`app_info` は `unavailable` を返す。OS output stream、callback の開始/停止、device clock epoch の製品 owner がない。 | app に output stream owner を実装し、B1/B2 の RT half を callback thread へ一度だけ移す。Windows 仮想 Endpoint での EXT-L3 観測はこの後に実行する。 |
| B4: write/merge の session 操作が製品呼び出し面にない | `synvelis-project::merge::apply_resolution` / `synvelis-workspace::ProjectSession` | `apply_resolution` は `&mut ProjectController` を受け取り、engine/control 通知を行わない。session には composed mutation 後の `notify_committed_change` があるが、merge apply をこの順序で呼ぶ製品側の操作はまだない。test は controller を直接呼んでいる。 | workspace または app の VCS 操作に、session の単一 writer 上で `apply_resolution` を実行し、revision advance 時だけ `notify_committed_change` する seam を実装する。RT thread から write/merge しない契約は変えない。 |
| B5: `ProjectSession` の commit notification は同期 non-RT 契約である | `synvelis-workspace::EnginePort` / `ProjectSession` | mutation thread が `EnginePort::on_project_revision` を同期呼び出しする。これは非 RT で last-good を更新する設計としては正しいが、将来の callback owner とは共有 mutable state を持たない必要がある。 | B1/B2 の分割後も、RT thread へ project snapshot や mutable borrow を渡さない。必要なら engine control worker への bounded notification に限定し、RT callback は publish 済み plan の lock-free snapshot だけを読む。 |

B1〜B4 が残る間は、同じ `ProjectSession` に対する write/merge と製品 RT callbackの並行実行を安全な Rust ownership で構成できない。unsafe な Send 偽装や test-only の再帰 pump を製品 evidence にしない。

## 目標境界

次の境界を次の実装 slice の設計基準とする。

1. UI/control thread が `WorkspaceManager` と `ProjectSession` を所有し、write/merge をそこで実行する。journal I/O、merge plan、apply、Undo はすべて非 RTである。
2. session の revision notification は非 RT engine control halfへ届く。control halfは compile/publish/prefetch/collect を行い、last-good plan を `GraphRuntime` 経由で公開する。
3. RT callback thread は move された `RtRuntime` だけを所有し、入力供給、`process`、出力 drain を行う。Project、ProjectSession、merge、journal、mutex、blocking I/O に触れない。
4. write/merge が journal `Pending` で保持されている間は、まだ新しい revision が publish されていないため、RT は last-good plan を継続する。release 後の Applied と revision advance、engine publish、Undo を別々に観測する。
5. headless production callback の Pass と OS audio callback の Passを分ける。後者は Windows 仮想 Endpoint または実 device を使う EXT-L3 で、現時点では Required / NotRun である。

## 次の実装 slice の分解

| slice | 編集の中心 | 完了条件 |
| --- | --- | --- |
| S1: player の RT ownership split | `crates/synvelis-player/src/routing_engine.rs` とその test。必要なら `driver` / `routing_control` | activation owner から callback 用 `RtRuntime` を一度だけ move できる公開 seam があり、RT half が `input_writer`・`process`・`output_reader` だけを実行する。既存 `vcs_w06_rt` と RT 回帰を弱めない。PCM oracle を持つ headless split test が通る。 |
| S2: session merge seam | `crates/synvelis-workspace/src/session.rs` または VCS composition、必要なら `synvelis-project` の merge API | 単一 writer の session 上で `apply_resolution` を実行し、revision advance 時だけ `notify_committed_change` を呼ぶ製品操作がある。失敗・取消・`JournalIndeterminate` で通知しない。既存 W01〜W05 と merge fault 契約を変えない。 |
| S3: app adapter の分割接続 | `crates/synvelis-app/src/engine.rs`、`composition.rs` | `SessionRoutingEngine` の compile/publish/prefetch control が UI/non-RT 側に残り、callback owner は S1 の RT halfだけを受け取る。`Rc<RefCell<_>>` pump を callback threadへ移さない。同一 `ProjectSession` の setup mutation と headless callback pump を別 threadで観測できる。 |
| S4: production headless integration evidence | 上記に対応する app/player test と evidence | S2 の write/merge を journal `Pending` で保持し、S3 の callback threadが独立に 64 block 以上進むことを PCM sample、frame/block count、allocator 差分、worker completion、journal outcome、revision/Undoで確認する。`VCSW-FAULT-06-PROD-HEADLESS` を初めて Pass判定できる。 |
| S5: OS audio / EXT-L3 | `AudioRuntimeSlot` と native output owner、仮想 Endpoint harness | Windows 仮想 Endpoint または実 device callbackで S4 と同じ oracle を再実行し、`VCSW-FAULT-06-OS-AUDIO` を判定する。device 不在や harness 不在は Unsupported/NotRun として分ける。 |

S1〜S3 は依存関係を持つが、S1 と S2 は独立に実装できる。S4 は両方の統合で、S5 は S3 の callback owner を実 device driverへ接続した後に限る。

## 今回の Case 判定

| Case / 要求 | verdict | 理由 |
| --- | --- | --- |
| `VCSW-FAULT-06-PROD-HEADLESS` / Required | NotRun | B1〜B4 により、production-faithful な同一 `ProjectSession` 接続を安全に構成できない。 |
| `VCSW-FAULT-06-OS-AUDIO` / Required | NotRun | B3 の OS audio owner がない。headless の結果を代替にしない。 |
| 既存 `vcs_w06_rt` の補助 Case | Pass（別所有者の OS-L1） | PCM/frame/allocator/worker の観測は有効だが、製品 session wiring の証拠ではない。 |
| 三 OS OS-L1 統合 | Required / NotRun | この Windows 環境では macOS/Linux を実行できない。merge 後の対象 SHA の CI 証拠が必要。 |
| Windows 実 2Window/conflict UI | Required / NotRun | この slice の対象外。既存 gate を変更しない。 |
| HTTP/SSH credential 経路 EXT-L3 | Deferred / NotRun | この slice の対象外。外部経路を実行しない。 |

## 検証記録

コマンドの開始・終了時刻、exit code、ログ名は [checks.json](checks.json) に記録する。文書と証拠だけを変更したため、Cargo package の `check`/`lint`/`test` は変更範囲比例の観点では NotApplicable とし、task spec で指定された VCS/RT target を実行する。

| コマンド | 結果 |
| --- | --- |
| `mise run fmt-check` | exit 1 / environment limitation。`cargo fmt --all -- --check` が Windows の `os error 206` で起動できず、コード差分の format 失敗を意味しない。 |
| `mise exec -- cargo fmt -p synvelis-library -p synvelis-project -p synvelis-player -p synvelis-workspace -- --check` | exit 0。補助証拠、canonical は mise task。 |
| `mise run test-vcs-write` | exit 0。13 passed、0 failed、1 ignored。ignored の deadline Case は次行で実走。 |
| `mise run test-vcs-write-timeout` | exit 0。1 passed、0 failed、66.28 秒。 |
| `mise run test synvelis-project --test vcs_w06_process_recovery -- -- --nocapture` | exit 0。1 passed。保存済み pre/postimage の両経路で実 child kill、terminal journal、revision、replay、Undo を観測。 |
| `mise run test synvelis-player --test vcs_w06_rt -- -- --nocapture` | exit 0。1 passed。64 blocks / 8192 frames、direct-input PCM oracle、alloc/realloc/dealloc 0、Apply は `Applied`、Undo 1。別所有者の補助 evidence としてのみ扱う。 |
| `mise run test-rt` | exit 0。workspace の `rt_` filter で 189 passed、0 failed、14 ignored。ignored は合格数に含めない。 |
| `mise exec -- prek run --all-files` | 初回 exit 1。`end-of-file-fixer` が編集した 2 文書の EOF を正規化。再実行は exit 0。最終記録は [prek-final.json](prek-final.json)。 |

Runtime Verification は既存の実 Git・journal・PCM/no-alloc 回帰の再実行である。新しい production callback 統合は未実行なので Pass にしない。Formal Verification は NotRun。ローカル検証は変更範囲の検証であり、統合検証は merge 後の対象 SHA の CI 証拠で確認する。docs index は Coordinator が統合時に整備する。
