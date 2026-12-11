# sv128 TIM-04 residual audit — Issue #128 実装・検証・統合の残件確定

- 対象 Issue: `scarecrow173/synvelis#128`（TIM-04 Plugin State Snapshot一貫性・保存品質ReceiptとReload/Offline対応）
- 対象ブランチ: `scarecrow173/sv128-residual-audit`（`origin/main` `9d467a27` 起点）
- 監査日: 2026-12-11
- OS/Arch: Windows x86_64
- 指示正本: `G:/repositry/audio-products/.devin/directives/residual-closure-2026-12-11.md` §4
- 統合済み関連 PR: #227（headless/mock slice）、#656/#669（real ABI consumer-run）、#692（render reload/exact）、#699/#701（quality fail-closed/ABI expectation）、#711（restore admission fail-closed）、#716/#850（copy/VCS restore correlation）、#750（coordinated capture）、#761（L1 offline attestation）、#855（RCP-01 eligibility seam）、#883（production save wiring）、#891（undo/history design）、#899（project-switch re-attach）、#900（external dep evidence）、#907（ordering migration）、#912（undo/history provenance）、#915（restore-at-attach）、#918/#922（restore receipt/fault oracle）、#926（undo/redo re-apply）、#961（offline recipe evidence + Strict per-processor gate、companion-input API）

本記録は監査であり、Issue #128 全体の受入・Close を主張しない。実装変更は §4.4 で確認した Evidence Admission Boundary の不足に対する最小限の契約追加（`PluginStateEvidenceRecipe::from_verified_manifest_bytes`）のみであり、PR #961 の companion-input API 設計・既存公開型・Legacy 契約は変更していない。

## 1. §4.3 保証連鎖の境界分析

連鎖: `Project State Store → Manifest/Blob Validation → Verified Manifest → Structured Evidence Projection → Evidence-aware Strict Preflight → State Restoration/Offline Execution → Render Result/Receipt`

### Boundary 1 — Project State Store → Manifest/Blob Validation

- 保証: plugin-state manifest と opaque blob は content-addressed な immutable object として publish され、indeterminate publish は HEAD/blob readback で reconcile される。blob-less outcome（`Unsupported`/`Failed`）は digest を型として持たず、空 blob を state と誤認しない。
- 時点: `PluginStateSession::save` の publish 完了時（`reconciled` receipt で readback 証明）。
- 型/契約: `synvelis_project::plugin_state` の `PluginStateStore`（`DirectoryPluginStateStore`/`InMemoryPluginStateStore`）、`PluginStateSession`、`PluginStateReceipt`、`PluginStateManifest`（schema v1）。
- Owner: `synvelis-project`。
- 事前条件: `PluginStatePort`（player host adapter）による非 RT capture、`StateQualityPolicy`。
- 失敗 Outcome: typed `PluginStateFailureKind`、`QualityRejected`（Strict で非 exact を publish しない）、`Indeterminate`→reconcile。
- 失効条件: store object は immutable のため失効しない。HEAD の進行は `select_correlated_plugin_state_manifest` が revision 相関で解決する。
- 検証: `crates/synvelis-project/tests/plugin_state.rs`（48 tests）、`evidence/sv128/tim04-save-path-wiring.md`（production `syn.project.save` wiring）。

### Boundary 2 — Manifest/Blob Validation → Verified Manifest

- 保証: 読み出した manifest bytes は content-derived name・parse・schema version・duplicate processor・各 `Captured` record の blob digest+長を construction 時に再検証される。検証は「その時点の store bytes」に対して成立し、次回構築で再検証される。
- 時点: `PersistedPluginStateProjection` 構築時（`from_store_head`/`from_store_manifest`/`from_manifest_bytes`）、および copy/VCS restore の `select_plugin_state_manifest`→`materialize_plugin_state`→`validate_staged_plugin_state`、runtime restore の `strict_restore_admission`+`strict_blob_integrity_preflight`。
- 型/契約: `synvelis_render::plugin_state::PersistedPluginStateProjection`（private fields、verified constructors のみ）、`PluginStateProjectionError`（typed fail-closed）、`synvelis_project::plugin_state::select_correlated_plugin_state_manifest`、`PluginStateSession` restore admission。
- Owner: 検証規則の正本は `synvelis-project`（manifest selection/restore admission）、projection 実装は `synvelis-render`。
- 事前条件: `&dyn PluginStateStore`（または `RestorePluginStateSource`）による read port。
- 失敗 Outcome: `PluginStateProjectionError::{ManifestDigestMismatch, MalformedManifest, UnsupportedSchema, DuplicateProcessor, MissingBlob, CorruptBlob, ...}`、`RestoreError::{PluginStateSelection, PluginStateRequired}` — いずれも exact evidence を生成しない。
- 失効条件: 検証は construction 時点の snapshot。store が後で変異しても既存 projection は保持されるが、新規構築は再検証する（stale blob は restore 時に再度 `strict_blob_integrity_preflight` で検出）。
- 検証: `crates/synvelis-render/tests/tim04_rcp01_state_projection.rs`（12 tests、integrity failure 全件 fail-closed）、`evidence/sv128/tim04-rcp01-projection.md`、`evidence/sv128/tim04-restore-admission.md`、`tim04-restore-at-attach.md`（missing/corrupt blob fault oracle）。

### Boundary 3 — Verified Manifest → Structured Evidence Projection

- 保証: manifest/receipt の全 record が `PluginStateEvidence::of_record` の単一規則で recipe-facing evidence へ投影される（diagnostic を落とし、capture identity/binding/quality/blob digest/external dep を保持）。`Unsupported`/`Failed` は blob digest を型として持たない。
- 時点: `PluginStateManifest::evidences()`/`PluginStateReceipt::evidences()` 呼出時、または本監査で追加した `PluginStateEvidenceRecipe::from_verified_manifest_bytes` の admit 時。
- 型/契約: `synvelis_project::PluginStateEvidence`（`exact_eligible()`）、`synvelis_render::spec::PluginStateEvidenceRecipe`。
- Owner: `synvelis-project`（evidence 型）が投影規則を所有、`synvelis-render`（recipe）が消費形を所有。
- 事前条件: 検証済み manifest bytes（新 constructor）または session 産 receipt（`from_save_receipt`）。
- 失敗 Outcome: admission は `PluginStateProjectionError` で fail-closed（name mismatch/malformed/schema/duplicate）。
- 失効条件: evidence は capture 時点の事実を写す。project 変異後は Strict preflight の revision/binding 照合が失効を検出する。
- 検証: `recipe_from_save_receipt_carries_structured_evidence`、本監査追加の `admission_*` 5 tests。

### Boundary 4 — Structured Evidence Projection → Evidence-aware Strict Preflight

- 保証: Strict policy は evidence records と rendered project snapshot の**一貫性**を fail-closed で検査する — manifest digest 存在、processor 重複なし、project_revision==live_revision、project 全 processor の exactly-one coverage、absent processor record 拒否、`exact_eligible()`、capture binding 存在、project binding Resolved + descriptor/version/capability_revision 一致。Standard は gate せず receipt に verbatim 記録。evidence recipe と legacy `plugin_state` の同時指定は ambiguity として拒否。
- 時点: `export_with_plugin_state_evidence`/`export_with_host_and_plugin_state_evidence` の preflight 段階 — destination 生成・staging・publish の前。
- 型/契約: `synvelis_render::preflight::preflight_static_with_plugin_state_evidence`→`preflight_plugin_state_evidence`、`PreflightError::PluginStateQuality`。
- Owner: `synvelis-render`。
- 事前条件: caller が evidence recipe を供給すること。**真正性（provenance）の保証はこの境界の責務ではない** — admission（Boundary 3）と blob integrity（Boundary 2/5）の責務。
- 失敗 Outcome: `PreflightError::PluginStateQuality`、export `Failed`（destination を残さない）。
- 失効条件: export 呼出時点の snapshot に対する一貫性のみ。export 後の project/store 変異は receipt が記録した時点の事実を変えない。
- 検証: `tim04_plugin_state_evidence.rs` 17 tests（非 exact class 行列・digest 必須・coverage・revision・binding・external dep・ambiguity・e2e preflight 前拒否・receipt verbatim）+ 追加 `admitted_evidence_passes_strict_preflight`。

### Boundary 5 — Evidence-aware Strict Preflight → State Restoration/Offline Execution

ここで連鎖は**二経路に分岐**する。これが §4.3 で最も重要な監査結果である。

**5a. Runtime Restore（実装・統合済み）**
- 保証: `PluginStateSession::prepare_restore_with_policy`/`execute_restore_plan` が Standard/Strict admission・stable identity・coverage・blob digest+長を検証してから `PluginStatePort` 経由で state を適用する。restore-at-attach・undo/redo re-apply が production 配線済み。
- Owner: `synvelis-project`（admission/plan）+ `synvelis-app`（composition wiring）+ `synvelis-player`（host port）。
- 検証: `tim04-restore-at-attach.md`（15 tests、host lifecycle order・partial・degraded oracle）、`tim04-undo-runtime-reapply.md`（D01-D08 matrix）、`tim04-restore-fault-oracles.md`。

**5b. Offline Execution（export render — 部分実装・state 未適用）**
- 保証: evidence-aware export は Strict gate を通過した evidence を receipt に記録するが、**render は plugin state を復元・適用しない**。`ProcessorHost::connect_with_offline_attestation` は Initialize→Activate→attestation→StartProcessing→attach のみで、`state_handle` は生存維持のため保持されるだけで state bytes は読まれない（`crates/synvelis-render/src/export.rs`、`crates/synvelis-player/src/host.rs::connect_attached`）。offline render は plugin を post-connect の初期状態で鳴らす。
- つまり「Offline Execution で使用する State」と evidence の対応は**現状 vacuous** — state を使わない実行に対し、capture 済み state の品質を gate している。design/spec の non-goal（R10: state の実際の適用は対象外）どおりの実装だが、§4.3 Property 8 の「実際に Offline Execution で使用する State との対応」は**未成立**である。
- Owner: state 適用を行う slice は未割当 — 候補は RCP-04 #293（Missing Plugin Subgraph Resolver）または新規 TIM 後続 slice。#128 の evidence/gate 責務としては「captured state の exact-restorable 性を offline recipe の品質条件として gate する」までが実装済み範囲。
- 検証: `tim04_offline_export.rs`（attestation/latency/digest oracle）、`tim04_offline_export_l1.rs`（artifact-dependent L1 lane, ignored by default）。

### Boundary 6 — State Restoration/Offline Execution → Render Result/Receipt

- 保証: `EvidenceExportReceipt { export: ExportReceipt, plugin_state }` が legacy `ExportReceipt` を内包し、evidence recipe を verbatim に記録する。`ExportReceipt.verified` が reopen 検証済み出力を表す。Standard でも degraded evidence は正確に記録され、exact claim に昇格しない。
- Owner: `synvelis-render`（`job.rs`）。
- 検証: `standard_export_completes_and_records_evidence_verbatim`、`strict_export_with_exact_evidence_completes`、`evidence_entry_point_without_recipe_matches_legacy_behavior`。

## 2. §4.3 確認 Property 10 項目の判定

| # | Property | 判定 | 根拠 |
|---|---|---|---|
| 1 | Manifest digest と実 Manifest bytes の一致 | **Verified（経路別）** | projection/restore: name↔digest・digest↔bytes を construction/read 時に検証。本監査で `from_verified_manifest_bytes` を追加し export recipe にも digest↔bytes↔records の verified admission を提供。`from_manifest`・pub fields は caller-asserted のまま（凍結契約、§4.4 参照）。 |
| 2 | Manifest と State Blob digest の対応 | **Verified（restore/projection 境界）** | `PersistedPluginStateProjection::validate_blob`（digest+長）、`strict_blob_integrity_preflight`（restore 前 SHA-256）。export preflight は blob を読まない — design の責務分担どおり projection/restore 側の保証。 |
| 3 | Evidence Records と Manifest の対応 | **Verified（admission 経路）** | `PluginStateManifest::evidences()`/`PluginStateReceipt::evidences()` が単一投影規則。`from_verified_manifest_bytes` は records を検証済み bytes からのみ生成。`from_manifest`/fields は caller-asserted。 |
| 4 | Evidence Records と対象 Project Snapshot の対応 | **Verified** | Strict preflight: project_revision==live_revision、routing.processors を独立正本とする coverage、absent processor 拒否（17 tests + admission e2e）。 |
| 5 | Processor identity および Binding の整合性 | **Verified** | duplicate processor 拒否、identity coverage、binding descriptor/version/capability_revision vs `PluginRef`、project `Unresolved` 拒否。admission でも duplicate を fail-closed。 |
| 6 | External dependency evidence の成立 | **Verified** | `exact_eligible()` が exact-restorable dependency evidence を要求、Strict が non-exact を拒否。`assess_recipe_eligibility` が asset pin の exact/unknown/unsupported を分類。 |
| 7 | Capture quality と Restore eligibility の整合性 | **Verified（capture 側）/ 注意点あり** | `exact_eligible()` = Captured+Quiescent/Coordinated+exact deps は restore admission と同一規則。**ただし export Strict は capture quality のみを見て reload 成功を要求しない** — `assess_recipe_eligibility`（save+reload receipt 対）は `Restored` を要求するより強い契約。export recipe は save 側 evidence のみを運ぶ設計。 |
| 8 | 実際に Offline Execution で使用する State との対応 | **NotVerified / NotImplemented** | offline export は plugin state を復元・適用しない（§1 Boundary 5b）。evidence は captured state の品質 gate であり、render が使う state ではない。state 適用は未実装の後続責務。 |
| 9 | 検証後の変更によって保証が失効しないこと | **Partial** | revision/binding は export preflight で現 snapshot と再照合（stale evidence 拒否）。blob は restore/projection construction で再検証。**ただし export 経路は manifest bytes を export 時に再読しない** — admission 後に store が変異しても recipe は検出しない（restore 実行時に blob preflight が捕捉）。export の保証範囲では revision+binding の失効検出で十分と設計されている。 |
| 10 | 未検証 Evidence から Verified Exactness を生成できないこと | **Was gap → Addressed（本監査）** | 追加前: `from_manifest`+pub fields で任意 records+偽 digest が Strict を通過可能（test helper 自体が `sha256(b"manifest")` を使用）。追加後: `from_verified_manifest_bytes` が digest↔bytes↔records を cryptographic に束縛する verified admission を提供し、`from_save_receipt` は session 産 receipt 前提。**残存**: pub fields による bypass は凍結公開契約上残る — 型では強制できず、admission 契約の文書化と verified constructor の提供が境界。 |

## 3. §4.4 Evidence Admission Boundary — 判定と追加契約

### 判定

監査の結果、**不足が確認されたため最小限の Admission 契約を追加した**。

追加前の状態:
- `PluginStateEvidenceRecipe` は pub fields + `from_save_receipt`（session 産前提）+ `from_manifest`（caller-asserted pairing）のみ。
- `from_manifest` は parse 済み manifest と digest を別引数で受け、digest↔bytes↔records の束縛を検証しない — 「任意の Records を検証済み Manifest の Projection として扱う」余地があった。
- **致命的な使用例の欠落**: offline export の主要 scenario は「保存済み project を開き store 内 manifest から evidence を構築する」ことだが、store 由来 manifest を verified に recipe 化する公開経路が存在しなかった。`from_save_receipt` は save した同一 process でしか使えない。
- Strict preflight は `manifest_digest.is_some()` のみを要求し、provenance を区別しない（設計どおり — consistency gate であり authenticity gate ではない）。

### 追加した契約

`PluginStateEvidenceRecipe::from_verified_manifest_bytes(bytes, name, policy) -> Result<Self, PluginStateProjectionError>`（`crates/synvelis-render/src/spec.rs`）:

- `ContentDigest::sha256(bytes)` を計算し `manifest_digest` に設定 — digest は供給ではなく計算される。
- `name: Option<&str>` が `Some` の場合、`is_manifest_name` + `plugin_state_manifest_name(bytes)` との一致を要求 — store の content-addressed 命名への束縛（`PersistedPluginStateProjection::read_named`/`parse` と同一規則）。
- `parse_plugin_state_manifest` + `PLUGIN_STATE_SCHEMA_VERSION` + duplicate processor を fail-closed で検査。
- `records` は `manifest.evidences()` のみから生成 — records が verified manifest の projection であることが構築時に保証される。
- **blob bytes は読まない** — blob integrity は restore/projection 境界の責務（directive 禁止事項「RCP-01のBlob検証をsynvelis-renderに重複実装する」に合致。recipe は blob digest を locator として運ぶのみ）。
- 既存 `PluginStateProjectionError` を再利用（新規 error 型を増やさない）。`from_manifest` の doc に caller-asserted pairing であることと verified constructor への誘導を明記。既存公開型・Legacy API・PR #961 設計は不変更。

### 残存する正直な限界

- `PluginStateEvidenceRecipe` の pub fields は凍結契約（PR #961 additive API）のため private 化できず、構造体 literal による bypass は型上残る。Rust の pub field では provenance を強制できない。admission 契約は「verified constructor が存在し文書化されている」ことによる規約的境界であり、`PersistedPluginStateProjection`（private fields で verified constructors のみ）のような型レベル強制ではない。これは additive API 維持のトレードオフとして記録する。
- `from_save_receipt` の receipt も pub fields のため理論上は捏造可能だが、session 産 receipt が正本であり、より強い save+reload 対の exactness は `assess_recipe_eligibility`（RCP-01 seam）が担う。

## 4. §4.5 RCP 責務分担 — 判定

RCP-01 #290（Closed）の責務: Canonical Render Recipe・Typed Dependency Closure・Temporal Invalidation。plugin-state 面では `PluginStateProbe`/`PluginStateProbeOutcome` port、`PersistedPluginStateProjection`（verified projection）、`resolve_recipe`→`RecipeResolution` の per-processor evidence、`assess_recipe_eligibility`（project 側 save+reload seam → `RecipeExactEvidence`）。

確認結果:
- RCP-01 の契約は**正しく利用されている** — probe outcome は typed（`Captured`/`CapturedWithNonExactDependencies`/`Unsupported`/`Failed`）、non-exact は `Unknown`/`PluginStateDegraded` へ fail-closed、canonical recipe shape（`RECIPE_SCHEMA_VERSION=1`/`CANONICALIZATION_VERSION=1`）不変。
- **RCP-01 Closed ≠ 真正性保証成立**: projection/probe は「verified manifest → recipe evidence」の一経路を提供するが、(a) production `SchedulerPorts.plugin_states` に probe が配線されていない（`vcs_commit.rs` で `None` — fail-closed で全 plugin state Unknown）、(b) `assess_recipe_eligibility` の consumer が production にいない、(c) export evidence recipe への bridge がない — これらは RCP-01 の契約外の**統合残件**である。
- 引き渡し先: probe の scheduler 配線・recipe 生成経路への接続は **RCP-06 #295**（render availability/policy）または **RCP-07 #296**（cross-gate）の Open 責務。`assess_recipe_eligibility` の consumer 接続も同領域。offline export での state 適用は **RCP-04 #293** または新規 TIM 後続 slice。新規 Issue 起票は不要 — 既存 Open Issue が責務を保持する。

## 5. §4.6 製品経路統合状態

| 経路 | 状態 | 根拠 |
|---|---|---|
| Project Save | **Integrated** | PR #883 production `syn.project.save` wiring、`capture_plugin_state_for_save`、quality receipt、`tim04-save-path-wiring.md` |
| Project Reload | **Integrated** | restore-at-attach PR #915、`bind_for_restore`、coverage issues、`tim04-restore-at-attach.md` |
| Offline Export | **Partial** | evidence-aware API + Strict gate + receipt は実装済み（PR #961）だが **product 呼出経路なし**（`export_with_*` は tests のみが呼ぶ）。offline render は plugin state を適用しない（§1 Boundary 5b）。 |
| Render Recipe 生成 | **Partial** | `resolve_recipe`+`PersistedPluginStateProjection`+`PluginStateProbe` は synvelis-render 内で実装・検証済みだが、production `SchedulerPorts.plugin_states=None`（fail-closed Unknown）。recipe 生成の production 経路は RCP-06/07 領域。 |
| Render Checkpoint 生成 | **Partial** | RCP-02 #291 artifact manifest/verified publish は実装済み。plugin-state を含む checkpoint は RCP-04 #293 Open。 |
| Runtime Restore | **Integrated** | `prepare_restore_with_policy`/`execute_restore_plan` + strict admission + blob preflight、attach/undo 経路配線済み。 |
| Undo/Redo | **Integrated** | PR #926 runtime re-apply orchestration、D01-D08 oracle matrix（`tim04-undo-runtime-reapply.md`）。 |
| History Restore | **Partial** | undo/history provenance metadata foundation（PR #912）+ history↔manifest correlation 検証済み。history snapshot からの plugin-state 復元は undo 経路に集約。 |
| VCS Restore | **Integrated** | copy restore plugin-state correlation（PR #716, #850）、envelope revision 相関、`vcs06_restore_matrix`/`tim04_vcs_history_manifest_correlation`。 |
| Copy Restore | **Integrated** | `restore/mod.rs::materialize_plugin_state` + `select_plugin_state_manifest` + `validate_staged_plugin_state`。 |
| Branch/Adopt | **Partial** | variant adapters（instrument/strip/processing_range）が `PluginStatePort` で capture し comparison/adopt gate が eligibility を消費。adopt 後の runtime restore は attach 経路。branch 候補の plugin-state 完全 adopt は CB/RCP-04 領域。 |

## 6. §4.7 異常 Case 表と既存テストの照合

| Case | 期待する保証 | 既存カバー | 判定 |
|---|---|---|---|
| Digestのみ存在する偽Manifest | 検証済みとして扱わない | export: `strict_requires_manifest_digest`（None 拒否）。**fake-Some-digest は gate を通過する** — admission gap は本監査の `from_verified_manifest_bytes` で verified 経路を提供（preflight が provenance を区別しないのは設計）。projection: `ManifestDigestMismatch`。restore: selection validation。 | Covered（admission で verified 経路確立、fake-digest bypass は caller-asserted 残件として記録） |
| Manifest bytes不一致 | 検出・Reject | projection `ManifestDigestMismatch`（`projection_manifest_integrity_failures_are_fail_closed`）、admission `admission_rejects_name_that_is_not_content_derived` | Covered |
| State Blob破損 | 検出・Reject | projection `CorruptBlob`/`MissingBlob`（`projection_blob_integrity_failures_are_fail_closed`）、restore `blob_corrupt`（tim04-restore-at-attach） | Covered |
| ManifestとRecordsの不一致 | 検出・Reject | admission が records↔bytes を束縛（新規）。projection/restore は records=manifest entries で構造上一致。 | Covered（admission で明示保証） |
| 別ProjectのEvidence | 不正な再利用を防止 | project_revision 照合（`strict_rejects_stale_project_revision`）、processor coverage、`select_correlated_plugin_state_manifest` の project_id+revision 相関 | Covered |
| Project Revision不一致 | Strict拒否 | `strict_rejects_stale_project_revision` | Covered |
| External dependency不明 | Exactnessを認めない | `strict_rejects_non_exact_external_dependencies`、`exact_eligible()`、eligibility seam の asset pin 分類 | Covered |
| Blob欠落 | 明示的なLoss / Unavailable | projection `MissingBlob`、restore `blob_missing`、eligibility `ReloadStoreFailed`/`CaptureFailed` | Covered |
| 正常な検証済みEvidence | Positive成立 | `strict_export_with_exact_evidence_completes`、`recipe_from_save_receipt_carries_structured_evidence`、追加 `admitted_evidence_passes_strict_preflight` | Covered |
| Plugin非使用Project | 不必要にRejectしない | `strict_rejects_records_for_absent_processors_on_empty_project`（records 有りは拒否）、`evidence_entry_point_without_recipe_matches_legacy_behavior`/`standard_passes_and_none_claims_nothing`（records 無しは通過） | Covered |
| Legacy API | 既存契約の維持 | `tim04_plugin_state.rs` 6 tests（main と byte 同一 file）、`evidence_and_legacy_recipe_are_mutually_exclusive` | Covered |

重複テスト追加なし — 追加した 5 tests は新 constructor の admission 契約のみを対象とし、既存 Strict gate Property の再検証ではない。

## 7. §4.8 領域別監査表

| 領域 | 実装済み範囲 | 検証済み Property | 実装残件 | 未実施検証 | Owner | 追跡 Issue | #128 残責務 | 引渡責務 |
|---|---|---|---|---|---|---|---|---|
| State Capture | `PluginStatePort`/`PluginStateSession` capture、Coordinated/Quiescent/BestEffort/Unsupported、coordinated capture agreement（PR #750） | quality class、typed failure、blob-less outcome 非捏造 | — | 実 ABI での全 quality class 網羅（L1 のみ実施済み） | synvelis-player/project | #128, RF #630 | quality Receipt 契約の維持 | 実 ABI capability 測定は #128 受入 / RF #630 |
| State Storage | content-addressed manifest+blob、`DirectoryPluginStateStore`、ordering key、indeterminate reconcile | immutability、digest↔bytes、publish readback | — | — | synvelis-project | #128, #92 | manifest/blob 契約の維持 | VCS snapshot reader 接続は #92 |
| Restoration Admission | `strict_restore_admission`+`strict_blob_integrity_preflight`、identity/coverage/quality/external dep | fail-closed admission、blob SHA-256 preflight | — | store_read_failure の実 fault behavioral（Unsupported 記録済み） | synvelis-project | #128 | admission 契約の維持 | — |
| Runtime Restore | restore-at-attach、undo/redo re-apply、lifecycle ordering、partial/degraded verdict | host lifecycle order、blob missing/corrupt、BestEffort 非昇格 | D03 production integration（Unsupported — live binding identity seam なし） | parameter_enumeration 個別 fault、coverage-gap-only fault | synvelis-app/project | #128, #926 | restore 経路の維持 | D03 seam は後続 slice |
| VCS/Copy/Branch | copy restore materialize、envelope revision 相関、VCS history manifest correlation、variant adapter capture | manifest↔snapshot 相関、ambiguous fail-closed、staged validation | branch 候補の plugin-state 完全 adopt | real Git E2E（#760 scope） | synvelis-project/variant | #716/#850 merged, #760, CB-* | correlation 契約の維持 | VCS write/merge は #760/#231、branch adopt は CB/RCP-04 |
| Offline Recipe | `PluginStateEvidence`/`PluginStateEvidenceRecipe`、Strict per-processor gate、`from_save_receipt`/`from_manifest`/**`from_verified_manifest_bytes`（本監査追加）**、`assess_recipe_eligibility` seam | coverage/identity/revision/binding/quality/external dep、admission digest↔bytes↔records | **offline render が plugin state を適用しない**、evidence export API の product wiring なし | state 適用後の PCM 再現性 | synvelis-render/project | #128, #290, #293, #296 | evidence+gate+admission 契約 | state 適用は RCP-04/後続、product wiring は RCP-06/07 |
| Render Execution | export render（plugin host+attestation）、render_job orchestrator の `PluginStateProbe` port | attestation scope、offline support Verified、recipe resolution fail-closed | `SchedulerPorts.plugin_states=None`（production 未配線）、state 未適用 | probe 配線後の exact recipe 到達 | synvelis-render/workspace | #290, #295, #296 | probe port 契約の維持 | scheduler 配線は RCP-06/07 |
| Public API / Wire / UX | companion-input API（`export_with_*`）、`EvidenceExportReceipt`、legacy 型凍結 | additive 互換、ambiguity fail-closed、receipt verbatim | product UI/CLI からの evidence export 呼出なし | GUI/UX での品質表示 | synvelis-render | #128, RCP-06 #295 | 公開 API 契約の維持 | UX 配線は RCP-06 |
| Real ABI | VST3/CLAP test plugin consumer-run（PR #656/#669）、L1 offline attestation（PR #761）、coordinated capture | roundtrip/strict-quality/matrix/fault、independent PCM oracle | EXT-L3 Windows virtual-first 製品受入、macOS/Linux L2/L3（Deferred） | 実 plugin での offline state 適用 PCM | synvelis-player | #128, RF #630, POLICIES | ABI 品質 Receipt 契約 | 製品受入は #128 acceptance / RF #630 |
| Product Acceptance | headless/mock + L1 real ABI lane | OS-L1/L1 証跡 | EXT-L3 virtual-first、GUI-L2、3OS | 実 window/実 ABI 製品経路 | 全層 | #128, POLICIES | 受入条件の正確な記述 | 最終受入は #128 or 専用 gate |

## 8. §4.9 有限 DoD 8 項目の評価

| # | DoD | 状態 | 根拠 |
|---|---|---|---|
| 1 | TIM-04固有の保存・復元・品質Receipt契約が成立 | **達成** | `PluginStateSession`/manifest/receipt/restore admission が実装・検証済み（48+ project tests、複数 evidence docs） |
| 2 | 承認済みOption Bの実装範囲が明確 | **達成** | design/spec docs（tim04-offline-recipe-evidence、undo/history、external dep）+ companion-input API が承認済み範囲を固定 |
| 3 | Evidence-aware APIの互換性が維持 | **達成** | legacy `PluginStateRecipe`/`ExportRequest`/`ExportReceipt` は main と同一、6 legacy tests byte-identical で pass、additive API のみ |
| 4 | Offline Recipeへの必要なEvidence接続が成立 | **部分達成** | evidence recipe→Strict gate→receipt は接続済み。**admission boundary を本監査で追加**。ただし offline execution が state を適用しない点と product wiring 不在は残件（§5/§7 Offline Recipe・Render Execution 行） |
| 5 | Evidence真正性の保証Ownerと境界が明確 | **達成（本監査で確立）** | Boundary 2/3/5 の owner を特定し、`from_verified_manifest_bytes` で verified admission を提供。consistency gate（preflight）と authenticity（admission/blob integrity）の責務分離を文書化 |
| 6 | 残存するRuntime/VCS/UX/実ABI等の責務が特定 | **達成** | §7 表で領域別に Owner・追跡 Issue・引渡責務を確定 |
| 7 | 後続作業が正式なOwnerへ引き渡され | **達成** | RCP-04 #293（state 適用/missing plugin）、RCP-06 #295（availability/UX）、RCP-07 #296（cross-gate）、#760/#231（VCS write/merge）、CB-*（branch adopt）、RF #630（real ABI）に対応付け。新規 Issue 不要 |
| 8 | Issue本文と受入条件が現行実装に同期 | **本 PR で同期** | 本文を現行実装・残件・引渡責務に同期（別途 `gh issue edit`） |

## 9. Close 可否判断

**#128 自身の責務（TIM-04 の保存・復元・品質 Receipt 契約 + evidence API + admission boundary）は完了したと判断できる。** DoD 8 項目中 7 項目が達成、#4 は evidence 接続自体は成立するが offline state 適用と product wiring が残件 — これらは別 Owner（RCP-04/06/07、CB、RF #630）の責務であり、directive §4.9 の「別 Owner が所有する追加拡張や将来の回帰検証を永久的な Close 条件にしない」に合致する。

ただし「未達の製品受入を隠して Close しない」ため、以下を Issue 本文に明記した上で Close 可否を Coordinator に委ねる:

- **未達・残件（正直な記録）**:
  - offline export render は plugin state を復元・適用しない（evidence は品質 gate であり state 適用ではない）。state 適用は RCP-04 #293 または後続 TIM slice。
  - evidence-aware export API（`export_with_*`）は product 呼出経路を持たない（tests のみ）。product wiring は RCP-06/07。
  - `PluginStateProbe`/`PersistedPluginStateProjection`/`assess_recipe_eligibility` は production `SchedulerPorts`/recipe 生成に未配線（fail-closed Unknown）。
  - `PluginStateEvidenceRecipe` pub fields による admission bypass は型上残る（凍結契約のトレードオフ、verified constructor で verified 経路を提供済み）。
  - 製品受入（EXT-L3 Windows virtual-first、GUI-L2、3OS、実 ABI での offline state 適用 PCM）は未実施 — headless/L1 証跡のみ。
- **Close の判断材料**: TIM-04 の契約責務は完了、残件は全て正式な Owner/Issue に引き渡し済み。Issue 本文を「契約完了 + 残件引渡し」の状態に同期すれば、#128 自身の有限 DoD は満たせる。実 Close は Coordinator 判断。

## 10. 本監査での変更

- `crates/synvelis-render/src/spec.rs`: `PluginStateEvidenceRecipe::from_verified_manifest_bytes` 追加、`from_manifest` doc に caller-asserted pairing を明記。
- `crates/synvelis-render/tests/tim04_plugin_state_evidence.rs`: admission 契約の focused tests 5 件追加（`admission_binds_records_digest_and_bytes`、`admission_rejects_name_that_is_not_content_derived`、`admission_rejects_malformed_and_unsupported_schema`、`admission_rejects_duplicate_processor_records`、`admitted_evidence_passes_strict_preflight`）。既存 17 tests + 6 legacy tests は不変更。
- 検証: `mise run check/lint/test synvelis-render`、`mise run fmt-check` — 全 Pass（本 evidence commit 時点）。
