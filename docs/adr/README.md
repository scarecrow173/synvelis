# Architecture Decision Records

<!-- doc-suite:generated-index -->

Directory: `docs/adr`

| ID | Title | Status | File |
| --- | --- | --- | --- |
| ADR-qjrwwGin4E0PE4ksCSLysY | ALIB-01 — synvelis-library crate 配置と Provider 契約境界 | accepted | [alib-01-synvelis-library-crate-boundary.md](./alib-01-synvelis-library-crate-boundary.md) |
| ADR-034AUT02Xy4mKp8wQe2sVn7j | AUT-02 境界 Sentinel/Anchor 配置 — merged series 単位の境界復元・host region 選択 | accepted | [aut-02-boundary-sentinel-anchor-placement.md](./aut-02-boundary-sentinel-anchor-placement.md) |
| ADR-034AUT0312NAA2Mk53Gle5 | AUT-03 Write Range 半開区間の表現 — 境界 flush・coverage_end・Pass fixation | accepted | [aut-03-write-range-boundary-flush-pass-fixation.md](./aut-03-write-range-boundary-flush-pass-fixation.md) |
| ADR-034AUT04yQRFZlLO2ytJpt | AUT-04 Viewport LOD・有界記録キューの表現 — model 層 LOD 投影・RT SPSC・型付き喪失 provenance | accepted | [aut-04-viewport-lod-bounded-record-queue.md](./aut-04-viewport-lod-bounded-record-queue.md) |
| ADR-034Xe4SL0Sj3r7V85VOaFO | CB-00 Creative Branch — VariantSet/Scope/Lineage canonical model・単一 Controller CAS Adopt・Compare 3 層・Owner/DAG の決定 (synvelis#277) | proposed | [cb-00-creative-branch.md](./cb-00-creative-branch.md) |
| ADR-034CTL01Px0vYs6zB2cD3eFg | CTL-01 ControlOwner/AutomationTimeScope 責務分離・Schema v7・Versioned Migration 境界 | accepted | [ctl-01-control-owner-time-scope-schema-v7.md](./ctl-01-control-owner-time-scope-schema-v7.md) |
| ADR-WLmD48s7O730hUCAvB65qT | CTL-02 adoption 経路 — 非 canonical SendLevel は reject で抑止 | accepted | [ctl-02-adopt-sendlevel.md](./ctl-02-adopt-sendlevel.md) |
| ADR-034QAmdUp9fg7PPVCOQtcx | ED-A editing-model placement: synvelis-workspace gesture/tool/snap state machines + synvelis-project batch ops | accepted | [ed-a-editing-model-placement-synvelis-workspace-gesture-tool-snap-state-machines.md](./ed-a-editing-model-placement-synvelis-workspace-gesture-tool-snap-state-machines.md) |
| ADR-034QN06oqUD5VvvsC9aedM | ED-B media-domain gesture positions + slip/trim/marquee commit semantics | accepted | [ed-b-media-domain-gesture-positions-slip-trim-marquee-commit-semantics.md](./ed-b-media-domain-gesture-positions-slip-trim-marquee-commit-semantics.md) |
| ADR-Gw01GateWayCrateBoundary | GW-01 — synvelis-gateway crate 配置と契約境界 | accepted | [gw-01-gateway-contract-crate-boundary.md](./gw-01-gateway-contract-crate-boundary.md) |
| ADR-qs0t3aMSfTG19Vm5F4r2fp | Issue #145 ci.yml manual-only 化 — pull_request/push trigger を撤去し workflow_dispatch 専用にする | accepted | [issue-145-ci-manual-only.md](./issue-145-ci-manual-only.md) |
| ADR-034RUwki0c6svA0PlhUBB8 | Issue #157 rev.3 skip placeholder 受理方式 — gate 名照合拡張 vs workflow 構造変更 | accepted | [issue-157-rev-3-skip-placeholder-gate-vs-workflow.md](./issue-157-rev-3-skip-placeholder-gate-vs-workflow.md) |
| ADR-XTlIzRk1SB1nTV82KYSW6m | Issue #167 Tracker reconcile 入口 — 共有 pin eed590e で RF 別 workflow reconcile 契約を Consumer 採用(trigger 禁止の補足契約の転用) | accepted | [issue-167-tracker-reconcile-entry.md](./issue-167-tracker-reconcile-entry.md) |
| ADR-034YXYg4hYn98CrAyagGqa | SV177 design tokens — product-document alias layer + ResolvedTheme-level parity | accepted | [issue-177-design-tokens.md](./issue-177-design-tokens.md) |
| ADR-286DiffExplorerAppWiring05 | Issue #286 — Difference Explorer dispatch を synvelis-workspace の VariantDiffEngine facade に集約する | accepted | [issue-286-diff-explorer-app-wiring.md](./issue-286-diff-explorer-app-wiring.md) |
| ADR-sv511gH8iJ0kL1mN3oP5qR7s | Issue #511 ADR — Removed materialization・PPQN typed 拒否・AbsoluteAnchor 継続の方式決定 | accepted | [issue-511-cb07-materialization.md](./issue-511-cb07-materialization.md) |
| ADR-513a1b2c3d4e5f6g7h8i9j0k2 | issue-513-variant-apply-ops — apply op surface 拡張の採否決定 | accepted | [issue-513-variant-apply-ops.md](./issue-513-variant-apply-ops.md) |
| ADR-0e3CjgAC6VMxn4HycdTGhk | Issue #514 — SessionRoutingEngine は RCP selection を消費しない（責務は RoutingEngine レベルで閉じる） | accepted | [issue-514-session-engine-selection.md](./issue-514-session-engine-selection.md) |
| ADR-JlTrO2yuccd5FZv5Nn49fc | Issue #516 — interim synvelis-script-luau(mlua) を ruviform-script/-luau 製品 port への薄い binding 交換で置換 | accepted | [issue-516-mlua-adapter.md](./issue-516-mlua-adapter.md) |
| ADR-sv517jK2lM3nO4pQ5rS6tU7 | Issue #517 — render/branch pipeline 本番配線の方式決定 | accepted | [issue-517-render-branch-wiring.md](./issue-517-render-branch-wiring.md) |
| ADR-sv518gH8iJ0kL6nO8pQ | Issue #518 — job system 配線の方式決定 | accepted | [issue-518-job-system.md](./issue-518-job-system.md) |
| ADR-TPzhu7QHmjQxoSv91BBZ | Issue #530 — stateless は PluginStateDecl::stateless() profile + StateRestoreSupport::Unsupported dual-use で表現する | accepted | [issue-530-plugin-state-decl.md](./issue-530-plugin-state-decl.md) |
| ADR-539aArrngmntAdptr04 | Issue #539 — ArrangementAdapter を VariantPorts::standard の adapters map に登録し fail-closed 機構は維持する | accepted | [issue-539-arrangement-adapter.md](./issue-539-arrangement-adapter.md) |
| ADR-Ym8S8syVSNCeQiMNBHHfHt | L1 — Import・Blob・Lowering・Driver の配置と境界 | accepted | [l1-player-slice-boundaries.md](./l1-player-slice-boundaries.md) |
| ADR-034QmbgsQDkLDllHgAxa1f | L2 — Render slice boundaries・Ruviform sequential offline driver adoption・Staged publish | accepted | [l2-render-slice-boundaries.md](./l2-render-slice-boundaries.md) |
| ADR-cyMsJVD4HiJceSTYXBJCJD | MD-A — Clip 正規化 Placement/Playback スキーマ・Comp 採用モデル・Effective Comp 投影の境界 | accepted | [mda-normalized-placement-comp-schema.md](./mda-normalized-placement-comp-schema.md) |
| ADR-034PCA02Mh7wQr3xZaNbCd | PC-A parameter-control placement: synvelis-project persisted model + evaluation, synvelis-workspace session state machines | accepted | [pc-a-parameter-control-placement-project-model-workspace-session.md](./pc-a-parameter-control-placement-project-model-workspace-session.md) |
| ADR-034PCB02Lm9wQr3tYuVbCd | PC-B: dispatch 境界・note entity・prepared eval の配置決定 | accepted | [pc-b-dispatch-boundary-note-entity-prepared-eval.md](./pc-b-dispatch-boundary-note-entity-prepared-eval.md) |
| ADR-034RoTL4YIadCWevIM5Mfg | PC-C1: commit 境界を session CAS orchestration + 非破壊 prepared commit に置く決定 | accepted | [pc-c1-commit-session-cas-orchestration-prepared-commit.md](./pc-c1-commit-session-cas-orchestration-prepared-commit.md) |
| ADR-034Up0Uogue2QzCYAOA09T | PC-C2 Control Relation Index — revision-tagged 派生双方向 projection と enabled-only cycle 意味論 | accepted | [pc-c2-control-relation-index-revision-tagged-projection-enabled-only-cycle.md](./pc-c2-control-relation-index-revision-tagged-projection-enabled-only-cycle.md) |
| ADR-NrfmeZXs11hrWcr5rWe6PC | PC-C3-05 trace adapter — drain 単一所有・bounded history・generation 相対 window | accepted | [pc-c3-05-trace-adapter-drain-history.md](./pc-c3-05-trace-adapter-drain-history.md) |
| ADR-034Uqu6fjJkQjiqAsPYYA1 | PC-C3 ControlTrace — stage slot evidence model・freshness 評価境界・probe 状態語彙 | accepted | [pc-c3-control-trace-stage-evidence-freshness.md](./pc-c3-control-trace-stage-evidence-freshness.md) |
| ADR-OrWdkH3ASYviV5ufFtl0tD | PC-C5 slice1: Relation 投影は workspace read model + verbatim coverage、index は query 毎 rebuild、探索は depth-1 hop + anchor nav-stack | accepted | [pc-c5-01-relation-readmodel-coverage.md](./pc-c5-01-relation-readmodel-coverage.md) |
| ADR-YRDVKLkFDWrK8LUdnvCroE | PC-C6 oracle — test 内独立参照実装による REL/TR fixture 判定 | accepted | [pc-c6-oracle-rel-tr-headless-fixture.md](./pc-c6-oracle-rel-tr-headless-fixture.md) |
| ADR-034W1VSWLIzXp3JJ3fPHSJ | PC-C6 TR ledger oracle — 実経路 rig と test 内独立 oracle の併用 | accepted | [pc-c6-tr-ledger-oracle.md](./pc-c6-tr-ledger-oracle.md) |
| ADR-034WxlsHU6WOjsdvvOogdb | PC-C6 TR02/TR06 realpath oracle — 既存 dispatch oracle file への test 追加 | accepted | [pc-c6-tr02-tr06-realpath-oracle.md](./pc-c6-tr02-tr06-realpath-oracle.md) |
| ADR-034XJBlePY8LREvuEvfvkR | RCD-F02 Advanced Monitoring / Overdub / Pre-Punch Handles — UX Matrix・Feedback Risk・Capture Handle Retention・Undo/Recovery・Privacy | accepted | [rcd-f02-monitoring-overdub.md](./rcd-f02-monitoring-overdub.md) |
| ADR-NUgXoDaahX19PI6VorpZTM | RCP-00 — Render Recipe・依存閉包・有効性・Branch/Execution/Policy 統合契約の採用 (synvelis#289) | accepted | [rcp-00-render-recipe.md](./rcp-00-render-recipe.md) |
| ADR-034SF01Ln8qRs3tU0vWxYzBcD | SF-01 Routing Model 配置・Schema v6 Migration・Reserved Well-Known ID | approved | [sf-01-routing-model-schema-v6-migration.md](./sf-01-routing-model-schema-v6-migration.md) |
| ADR-034SF02Ux8pMn5oR8tY3zAbDe | SF-02 RoutingTransaction 配置・TempRef Staging・channels 永続化・Mute/Solo 権威・汎用検証の再利用 | accepted | [sf-02-routing-transaction-port-channels-mute-solo-authority.md](./sf-02-routing-transaction-port-channels-mute-solo-authority.md) |
| ADR-034Ux91pIhFgxbsb0xs3y9 | SF-03 世代スコープ証拠の authoritative owner — RoutingEngine receipt + SourceMap に一元化 | accepted | [sf-03-authoritative-owner-routingengine-receipt-sourcemap.md](./sf-03-authoritative-owner-routingengine-receipt-sourcemap.md) |
| ADR-106SF03Cd2eFg3hIj4kLm5nOp | SF-03 slice1 — Runtime ID は SourceMap 経由のみ・Activation は RT 観測証拠で分離 | approved | [sf-03-semantic-lowering-source-map-activation-boundary.md](./sf-03-semantic-lowering-source-map-activation-boundary.md) |
| ADR-034UudJ57tbwiodGimQ1ab | SF-05 slice1: Signal Flow 投影は workspace read model + engine evidence 合成、visual state は app 層 in-memory | accepted | [sf-05-slice1-signal-flow-workspace-read-model-engine-evidence-visual-state-app-i.md](./sf-05-slice1-signal-flow-workspace-read-model-engine-evidence-visual-state-app-i.md) |
| ADR-guOCD1TmkDjNjrG0pOh2c8 | SF-05 slice2: routing gesture は workspace ViewState の session-only state、inspection focus は link 変換経由、visual state は schema v3 で ViewInstanceId 永続化 | accepted | [sf-05-slice2-routing-gesture-inspection-persist-boundary.md](./sf-05-slice2-routing-gesture-inspection-persist-boundary.md) |
| ADR-034V2wtOG15uuPCjruYt6i | SF-06 cross-gate 受入 — 独立 Domain Oracle + Case ID + evidence ledger（headless 昇格禁止） | accepted | [sf-06-cross-gate-domain-oracle-case-id-evidence-ledger-headless.md](./sf-06-cross-gate-domain-oracle-case-id-evidence-ledger-headless.md) |
| ADR-sBklxwfqib4N0abc6I92n9 | SF-XR-01 — CTL-01/CTL-02 cross-gate oracle は既存契約の test fixture のみで構成する | accepted | [sfxr01-ctl-crossgate-oracle-fixture.md](./sfxr01-ctl-crossgate-oracle-fixture.md) |
| ADR-034RAA8oZVNDaL6mMAMJ55 | SV-GUI-02 syn.* binding IPC surface・notify outbox・bounded wire DTO | accepted | [sv-gui-02-syn-binding-ipc-surface-notify-outbox-bounded-wire-dto.md](./sv-gui-02-syn-binding-ipc-surface-notify-outbox-bounded-wire-dto.md) |
| ADR-034Ul4shgS8qAsLvnSHlkQ | SV-GUI-03 slice1: Transport/Inspector の表示値は app 層 MainScreenState push で供給し domain/ops を変更しない | accepted | [sv-gui-03-01-transport-inspector-app-state-push.md](./sv-gui-03-01-transport-inspector-app-state-push.md) |
| ADR-WWJ1nzLLj2Q6WEjt7ZQg3t | SV-GUI-03 slice2: Arrangement rows は workspace read model + MainScreenState push、Undo/Redo は syn.project.* op 露出 | accepted | [sv-gui-03-02-arrangement-readmodel-undo-ops.md](./sv-gui-03-02-arrangement-readmodel-undo-ops.md) |
| ADR-8q5UeMmw8CNH1gg0aPvZlr | SV-GUI-03 slice3: strip toggle target は role+owner 走査で発見し subscription は pump で reconcile | accepted | [sv-gui-03-03-mixer-strip-target-discovery-subscription.md](./sv-gui-03-03-mixer-strip-target-discovery-subscription.md) |
| ADR-Vc4bNm8qWe1rTy6uIo0pAs | SV-GUI-03 slice5: GPUI-simulated scenario lane は driver-neutral helper + opt-in feature で構成する | accepted | [sv-gui-03-05-gpui-scenario.md](./sv-gui-03-05-gpui-scenario.md) |
| ADR-G3aQRfIh47FQ5jU2AaDhjd | SV-GUI-04 slice1: 2nd window は shell.attach_view + create_view_window 経路、view-2 は transport deck spec | accepted | [sv-gui-04-01-two-window-second-view.md](./sv-gui-04-01-two-window-second-view.md) |
| ADR-034UqvaPZtUL9Khx2bhVH3 | SV-GUI-04 slice2: close veto は末尾 live window のみ・guard query は app-global reasons を返す | accepted | [sv-gui-04-slice2-close-veto-live-window-guard-query-app-global-reasons.md](./sv-gui-04-slice2-close-veto-live-window-guard-query-app-global-reasons.md) |
| ADR-034UqJ2qZNzuxcpsia82P3 | SV-GUI-04 slice2 dock transfer: workspace adoption seam と dock/UI 権威分界、Destroyed policy | accepted | [sv-gui-04-slice2-dock-transfer-workspace-adoption.md](./sv-gui-04-slice2-dock-transfer-workspace-adoption.md) |
| ADR-vXwuA1OrALJD99tNRgZ8gQ | ADR: Native App Shell は Driver-neutral shell + GPUI 標準 Driver。SV-GUI-01 の WebView/SolidJS 決定を supersede | accepted | [sv175-native-shell-driver-neutral-gpui.md](./sv175-native-shell-driver-neutral-gpui.md) |
| ADR-034T6XUbzRkbVBGiEFXH4Q | SV177 product theme crate boundary, DTCG document envelope and slot-based workspace preset schema | accepted | [sv177-product-theme-crate-boundary-dtcg-document-envelope-and-slot-based-workspa.md](./sv177-product-theme-crate-boundary-dtcg-document-envelope-and-slot-based-workspa.md) |
| ADR-034UvyaJXF0PgtKqoqygMm | SYN-IO-01 Backup/Import Archive 初期採用範囲 — ZIP コンテナと Limits/Path/Link 方針 | accepted | [syn-io-01-backup-import-archive-zip-limits-path-link.md](./syn-io-01-backup-import-archive-zip-limits-path-link.md) |
| ADR-034RBxHj0wzQculGmgXguq | SYN-OBS-01 単一crate ruviform-observability logging feature 採用と Host 所有 Global Subscriber | accepted | [syn-obs-01-crate-ruviform-observability-logging-feature-host-global-subscriber.md](./syn-obs-01-crate-ruviform-observability-logging-feature-host-global-subscriber.md) |
| ADR-034T2RF305WAVSTAGED01C | SYN-RF305 — WAV Export Consumer-first StagedFile cutover と publish durability 写像 | accepted | [syn-rf305-consumer-first-staged-file-cutover.md](./syn-rf305-consumer-first-staged-file-cutover.md) |
| ADR-034QdxBCx9w88ptCJEEz7D | VS-A Workspace構成・Ruviform git依存・永続化PoC・Stable ID生成 | accepted | [vs-a-workspace-ruviform-git-poc-stable-id.md](./vs-a-workspace-ruviform-git-poc-stable-id.md) |
| ADR-ODnVCNLDT5mtpswKxVDw9R | VS-B SPSCプリミティブ・Gate Schedule表現・Fault通知・Chunk所有権 | accepted | [vs-b-ruviform-rt-spsc-gate-schedule-fault-ownership.md](./vs-b-ruviform-rt-spsc-gate-schedule-fault-ownership.md) |
| ADR-034QfJdymYmhzfa9PFs8fD | VS-C Journal形式・Checkpoint Sync方針・Fault隔離・Finalized出力 | accepted | [vs-c-journal-checkpoint-sync-fault-finalized.md](./vs-c-journal-checkpoint-sync-fault-finalized.md) |
| ADR-MSyE0rkQSGNdJNwNrTVoCy | VS-D CommitIdentity・Manifest・Single Mutation・Undo 単位 | accepted | [vs-d-commit-identity-manifest-single-mutation.md](./vs-d-commit-identity-manifest-single-mutation.md) |
| ADR-034QwWcA5mHzwXYyFiDTTi | WS-A workspace crate boundary and Ruviform dock/host contract adoption | accepted | [ws-a-workspace-crate-boundary-and-ruviform-dock-host-contract-adoption.md](./ws-a-workspace-crate-boundary-and-ruviform-dock-host-contract-adoption.md) |
| ADR-yEJFG31sy193FI2AeehiqF | X — Finalized raw media の canonical publication 境界・commit digest 接続・playback 無変更 | accepted | [x-recorded-media-canonicalization-boundary.md](./x-recorded-media-canonicalization-boundary.md) |

## Settled <!-- doc-suite:settled-index -->

| ID | Title | Status | File |
| --- | --- | --- | --- |
| ADR-2kAD08Yeuxmx8U4t2mD2wr | SV-GUI-01 app crate boundary・webview feature gate・vendored ui/* TS pipeline | superseded | [sv-gui-01-app-crate-webview-feature-vendored-ui-pipeline.md](./sv-gui-01-app-crate-webview-feature-vendored-ui-pipeline.md) |
| ADR-7nQ03cwrW5TiwGczRwWyQx | CTL-02 canonical persistence — legacy は一度だけ正規化し current は reject | accepted | [ctl-02-canonical-persistence.md](./ctl-02-canonical-persistence.md) |
| ADR-sv115VirtualEndpointProvisioningOwnership | Issue #115 virtual endpoint provisioning ownership — Ruviform step-level primitive と Synvelis consumer orchestration | accepted | [issue-115-virtual-endpoint-provisioning-ownership.md](./issue-115-virtual-endpoint-provisioning-ownership.md) |
