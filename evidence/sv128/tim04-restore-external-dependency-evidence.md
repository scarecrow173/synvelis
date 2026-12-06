# TIM-04 restore external dependency evidence — evidence

## 対象と環境

- Issue: `scarecrow173/synvelis#128` の `tim04-restore-external-dependency-contract` slice（Issue 全体の close ではない）
- branch: `fix/128-tim04-restore-dep-evidence`
- original dispatch base: `b0fa4b461b5fd790bd3dcc9528d2e03b1c08f950`
- final verification base / merge-base: `f305ab2fe81a5268ed701e17ef2c9f31974a7bea`（最新 `origin/main` を fast-forward で取り込み済み）
- implementation target: `b396341f2c39a1b6eb8198b397197e7118a36805`
- OS/arch: Windows x86_64, MINGW64
- Rust: `rustc 1.99.1 (58cf8f9c3 2026-10-13)`, `cargo 1.99.1 (5f94df478 2026-08-27)`
- Ruviform resolved rev: `437aaa8ab81a23c92915573dcd56c50fbb817899`
- machine-readable rows: `evidence/sv128/tim04_restore_external_dependency_evidence.jsonl`

## 実装結果

- external dependency evidence の authoritative owner を `synvelis-project::plugin_state` に置き、`Pinned`、`Unpinned`、`Live`、`Unresolvable`、`Unknown` の asset pin と、`SelfContained`、`Referenced`、`Unknown` の processor evidenceを typed model化した。
- capture成功時の evidence を `PluginStateRecord` へ persisted field として保存し、restore receipt recordへ引き継ぐ。schema versionは v1のまま、field absence は `Unknown`、`Unknown` serialization は省略する。evidenceを持つ新 bytesを旧 `deny_unknown_fields` readerが rejectする境界は fail-closed として設計文書へ明記した。
- Strict restore は `Unknown`、空 inventory、pin `Unknown`、`Unpinned`、`Live`、`Unresolvable` を whole-manifest admission rejectionにし、最初の `PluginStatePort::restore` 前に停止する。複数 processorの partial mutationも起きない。
- Standard restore は従来の conditional per-record semanticsを維持する。`Restored` は byte application factだけを表し、dependency evidenceを receiptへ残して exact/BitExact/self-containedへ昇格しない。
- `recipe_eligibility` は独立 inputではなく persisted `PluginStateRecord.external_dependencies` を authoritative inputとして consumer側で評価する。owner mismatchや duplicate referenceは input error、non-exact evidenceは `ExternalDependencyNotExact` に留める。
- player adapterは Ruviform host/plugin APIが dependency evidenceを返さないため常に `Unknown` を返す。空情報や state hook成功を `SelfContained`/`Pinned` へ変換しない。
- render persisted-state projectionは non-exact dependency evidenceを `CapturedWithNonExactDependencies` として保持し、recipe resolutionでは `PluginStateUnknown` に写像する。exact evidenceや BitExactへ昇格しない。

## Canonical verification lanes

すべて final verification base `f305ab2fe81a5268ed701e17ef2c9f31974a7bea` 取り込み後に実行した。`mise run fmt-check` 以外は exit 0。

| lane | exit | verdict | observed |
| --- | ---: | --- | --- |
| `mise run fmt-check` | 1 | InfrastructureFailure | `ファイル名または拡張子が長すぎます。 (os error 206)`。canonical workspace laneは Passと記録しない |
| `mise run check synvelis-project` | 0 | Pass | `cargo check --locked --all-targets -p synvelis-project` |
| `mise run lint synvelis-project` | 0 | Pass | clippy exit 0 |
| `mise run test synvelis-project --test plugin_state` | 0 | Pass | 41 passed / 0 failed |
| `mise run test synvelis-project --test recipe_eligibility` | 0 | Pass | 6 passed / 0 failed |
| `mise run test synvelis-project` | 0 | Pass | 71 binaries、780 passed / 0 failed / 3 ignored |
| `mise run check synvelis-player` | 0 | Pass | `cargo check --locked --all-targets -p synvelis-player` |
| `mise run lint synvelis-player` | 0 | Pass | clippy exit 0 |
| `mise run test synvelis-player --test tim04_plugin_state` | 0 | Pass | 12 passed / 0 failed |
| `mise run check synvelis-render` | 0 | Pass | `cargo check --locked --all-targets -p synvelis-render` |
| `mise run test-project-real-fs` | 0 | Pass | 3 passed / 0 failed |
| `mise run test-rt` | 0 | Pass | 395 binaries、193 passed / 0 failed / 14 ignored。ignored artifact-dependent testsを Passとはみなさない |
| `mise run check-headless-deps` | 0 | Pass | `no GUI framework deps in 12 headless crates` |

追加の比例検証（render production codeを変更したため）:

| lane | exit | verdict | observed |
| --- | ---: | --- | --- |
| `mise run lint synvelis-render` | 0 | Pass | clippy exit 0 |
| `mise run test synvelis-render --test tim04_rcp01_state_projection` | 0 | Pass | 11 passed / 0 failed |

補助証拠（canonical = mise）:

| command | exit | verdict | purpose |
| --- | ---: | --- | --- |
| `mise exec -- cargo fmt -p synvelis-project -p synvelis-player -p synvelis-render -- --check` | 0 | Pass | `fmt-check` の Windows `os error 206` を切り分ける scoped rustfmt check。canonical laneの代替Passではない |

## Acceptance mapping

- schema roundtrip/absence: `external_dependency_evidence_schema_v1_roundtrip_and_absence_is_unknown` が typed roundtrip、Unknown省略、legacy absence=`Unknown` を観測。
- Strict fail-closed: `strict_restore_rejects_non_exact_external_dependency_before_any_restore` が unknown/empty/pin-unknown/unpinned/live/unresolvableで restore呼出0と typed reasonを観測。
- Strict positive path: `strict_restore_accepts_pinned_inventory_and_restores_verified_bytes` が all-pinned inventoryと verified bytes到達を観測。
- Standard conditional continuation: `standard_restore_continues_non_exact_dependency_with_typed_receipt` が byte applyと unpinned evidence保持を観測。
- legacy schema v1: `legacy_manifest_without_dependency_evidence_is_unknown_in_strict_and_standard` が Strict `EvidenceUnknown` rejectionと Standard `Unknown` receiptを観測。
- 既存 admission非回帰: `mise run test synvelis-project` が 780 passed / 0 failed。blob corruption/missing、store denial、Unsupported/NotCaptured、missing_states、identity rebind、duplicate/count/coverageの既存 testsを含む。
- player honest unknown: `mise run test synvelis-player --test tim04_plugin_state` が 12 passed / 0 failed。
- recipe consumer: `recipe_eligibility` 6 testsが all-pinned positive、non-pinned/unknown/live/unresolvable negative、構造不整合 fail-closedを観測。
- render non-promotion: `non_exact_external_dependency_projection_is_unknown_not_exact` が `CapturedWithNonExactDependencies` から `PluginStateUnknown` への写像を観測。
- RT/headless boundary: `mise run test-rt` と `mise run check-headless-deps` が exit 0。RT callback/state-save pathへ filesystem IOは追加していない。

## NotRun / Unsupported / acceptanceに使わない lane

- branch CI: NotRun。`ci.yml` は `workflow_dispatch` 専用で push/PR triggerがないため routine gateにしない。統合検証は merge後の main SHAに対する CI evidence。
- real ABI / EXT-L3: NotRun。実 plugin dependency discoveryと real ABI evidenceは本 sliceの scope外であり、artifact-dependent laneを受入根拠にしない。
- `*-full`、Feature Matrix、MSRV、3OS横断、GUI: NotRun。探索指定により日常必須検証に含めない。
- 上記 NotRunは失敗ではなく、local headless Passを実 plugin ABI、Windows virtual-first製品受入、3OS final acceptance、Issue #128 closeへ昇格しないことを意味する。

## Lease deviation の記録

当初 lease外だった次の5ファイルを変更した: `crates/synvelis-project/tests/tim04_vcs_history_manifest_correlation.rs`、`crates/synvelis-project/tests/vcs06_plugin_instance_matrix.rs`、`crates/synvelis-project/tests/vcs06_restore_matrix.rs`、`crates/synvelis-render/src/dependency.rs`、`crates/synvelis-render/src/plugin_state.rs`。Coordinatorは事後に lease を拡張して scope を正規化したが、逸脱があった事実は残るため透明に記録する。

`crates/synvelis-render/src/dependency.rs` と `crates/synvelis-render/src/plugin_state.rs` の production 変更は、render non-promotion 受入に semantic 上必要だった。persisted plugin state が non-exact external dependency evidenceを持つ場合、従来の render projection/resolver は capture bytesと qualityだけを見て exact evidenceへ通す構造であり、testだけでは consumer behaviorを変えられない。`plugin_state.rs` で typed に `CapturedWithNonExactDependencies` を保持し、`dependency.rs` で exact recipe inputへ昇格せず `PluginStateUnknown` へ写像する必要があった。これは実 plugin discoveryや BitExact宣言ではなく、project が供給する typed evidenceの consumerとして必要な最小実装である。

project test fixture 3ファイルは、`PluginStateRecord` に必須 fieldが増えたことで `cargo check --all-targets` が通らなくなる struct literal更新であり、受入意味を弱める変更ではない。

lease拡張の必要性は実装中に判明し、事前に確定した拡張承認を得ないまま consumer implementationへ進んだ。途中で Coordinatorへ lease拡張を問い合わせたが回答がなく Coordinator停止の通知を受けたため、Orcaの指示に従い保守的な最小拡張を自分で判断した。`crates/synvelis-app/**`、docs index、CI/mise/Cargo metadata、Ruviformには触れていない。

## 残件と非保証

- undo/history runtime re-apply、project-switch re-attach、restore execution orchestration、parameter re-enumeration、quiescence/atomicity receipt。
- manifest ordering key migration、schema v1 ordering ambiguityの解消。
- 実 plugin dependency discovery、Ruviform host/plugin API拡張、real ABI evidence、GUI/UX/wire API、app composition接続。
- commercial plugin、physical equipment、3OS acceptance、AudioLens cross-gate。
- docs indexは生成物であり Coordinatorが統合時に整備する。

ローカル検証は変更範囲の検証であり、merge後の対象 SHAに対する CI結果が統合検証の証拠である。本 evidenceは Issue #128全体の close条件を満たさない。
