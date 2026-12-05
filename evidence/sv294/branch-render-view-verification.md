# Verification — synvelis#294 RCP-05 BranchRenderView headless projection slice

Date: 2026-12-05. Slice: branch authority pin から context identity、boundary、fresh recipe、artifact lookup/reference state、validity、coverage までを合成する read-only projection。canonical 検証は `mise run` 経由。base / final verification base SHA は `031cbc46cecb26fe9927901fd656f7ddf4eccbcb`（`git fetch origin` 後も origin/main と同一）。本 evidence は commit に含まれるため final commit SHA を自己参照できない。final head は PR branch head を参照し、ここでは `031cbc46 + 本 slice 差分` を検証対象 tree として記録する。Cargo.lock / Ruviform pin `29ee79587b4c80327e7a6532722a7a519a976c52`、Cargo.lock 差分なし。

## 計測環境

| 項目 | 値 |
| --- | --- |
| OS / FS | Windows 11 x64 / NTFS（MINGW64_NT-10.0-26300, x86_64） |
| Toolchain | rustc 1.99.1 (`58cf8f9c3`, 2026-10-13), git 2.54.0.windows.1 |
| Ruviform resolved rev | `29ee79587b4c80327e7a6532722a7a519a976c52` |
| Project schema | 現行 `SCHEMA_VERSION`（本 slice は変更なし） |
| slice 種別 | headless read-only projection。GUI/RT/実 PCM/consumer acceptance ではない |

## 実行結果（canonical = mise、最終 tree）

| コマンド | exit | 結果 |
| --- | ---: | --- |
| `mise run fmt-check` | 1 | **InfrastructureFailure** — `cargo fmt --all` が Windows `os error 206`（コマンドライン長）で起動停止。Pass にしない。lease 外 `mise.toml` は未変更 |
| `mise run check synvelis-project` | 0 | Pass |
| `mise run lint synvelis-project` | 0 | Pass |
| `mise run test synvelis-project --test rcp05_branch_render` | 0 | Pass — 5 passed / 0 failed |
| `mise run test synvelis-project` | 0 | Pass — package suite 全緑 |
| `mise run check synvelis-render` | 0 | Pass |
| `mise run lint synvelis-render` | 0 | Pass |
| `mise run test synvelis-render --test rcp05_branch_render` | 0 | Pass — 7 passed / 0 failed |
| `mise run test synvelis-render --test rcp01_recipe` | 0 | Pass — 11 passed / 0 failed（RCP-01 非退行） |
| `mise run test synvelis-render --test rcp02_artifact` | 0 | Pass — 20 passed / 0 failed（RCP-02 非退行） |
| `mise run test synvelis-render --test rcp07_gate` | 0 | Pass — 7 passed / 0 failed（GATE 非退行） |
| `mise run test synvelis-render` | 0 | Pass — package suite 全緑 |
| `mise run check synvelis-workspace` | 0 | Pass |
| `mise run lint synvelis-workspace` | 0 | Pass |
| `mise run test synvelis-workspace --test rcp05_branch_render` | — | **NotApplicable** — workspace adapter/test file を作らない確定判断（design D7）。GUI consumer がなく typed projection の再投影は責務重複 |
| `mise run test synvelis-workspace` | 0 | Pass — workspace package 非退行 |
| `mise run test-project-real-fs` | 0 | Pass — Save/Reload persistence の実 FS 補強 lane |
| `mise run test-rt` | 0 | Pass — RT 境界非侵入の headless lane。RT activation/PCM 計測 pass ではない |
| `mise run check-headless-deps` | 0 | Pass |
| `mise exec -- prek run --all-files` | 0 | Pass — whitespace/YAML/TOML/line ending/BOM/private key/actionlint hooks |
| docs/impl audit script | — | **NotApplicable** — worktree に該当 script が存在しない |

## 補助証拠（canonical = mise）

- `mise exec -- cargo fmt -p synvelis-project -p synvelis-render -- --check`: exit 0。`fmt-check` の Windows `os error 206` に対する package-scoped rustfmt の補助観測であり、canonical fmt-check の Pass とは記録しない。
- 直接 cargo 実行は canonical verdict に使っていない。

## pstack Verification

| 分類 | 判定 | 根拠 |
| --- | --- | --- |
| Runtime Verification | **Pass（headless scoped）** | 上表の canonical mise lane。対象 crate/full package tests、RCP-01/02/07 非退行、real-fs persistence、RT boundary、headless deps、prek。GUI/RT/実 PCM/consumer を意味しない |
| Formal Verification | **NotRun** | 形式証明・model checking は実施していない。canonical tests を formal proof と主張しない |
| Session subagent / reviewer lane | **NotRun** | 本 Dispatch では helper worker/sub-dispatch を使わず、worker 自身で実装・検証した |
| GUI-L2 / EXT-L3 / real plugin / real OS matrix / real PCM | **NotRun / Deferred** | 後続 gate・Daily/手動 Full CI・実機 lane へ委譲。headless evidence から昇格しない |

## Case 判定

| Case | 判定 | 根拠 / 正直な境界 |
| --- | --- | --- |
| RCP-BR-01 headless reference/re-resolution part | **Pass（partial slice）** | fork 直後2 branchで同一 RecipeKey/verified artifact/Exact coverage。target scoped edit後、target key/context のみ変化し旧 artifact は current Exact にならず、sibling/live source/PCM/project state は不変 |
| RCP-BR-02 shared edit headless partial | **Pass（実施 kind のみ）** | scoped外 clip mute editで adopted/candidate 両方の shared-context digest/RecipeKey が変化。MIDI/Sidechain/Tempo 全網羅は未実施。unrelated branch precision は現行保守的 shared-context digestでは完了できず Deferred |
| Compare Context pin旧 diff 流用禁止 | **NotRun** | CB-08 comparison session/Signal diff は本 slice で再実装・検証しない |
| RCP-BR-05 Undo/Redo/Save/Reload + GC root headless part | **Pass（partial slice）** | Undo/Redo/Save/Reload で同じ key/artifact/Exact へ再解決。missing payload fail-closed。`Active`/`Pending` root は grace 0 sweep で保持、片方 releaseだけでは collect されず、全 root release後 collect は契約どおり。artifact GC は raw project source digestに触れない |
| old Commit read-only pin / VCS late attach | **NotRun / Unsupported** | VCS commit workflow と late artifact attach は本 slice 対象外。`ExternalManifestEntry` vocabulary は変更していない |
| RCP-BR-03 missing plugin semantic/adopt preview | **Unsupported** | missing-plugin opaque state semantic edit/adopt preview slice ではない |
| RCP-BR-04 runtime publish failure matrix | **Unsupported** | adopt one CAS の headless oracleのみ。runtime activation/publish failure、last-good/pending は対象外 |
| RCP-BR-06 remote share receiver reevaluation | **Unsupported** | remote share/異 OS/異 plugin receiver は対象外 |
| negative coverage oracle | **Pass** | insufficient span は `FitRejection::InsufficientSpan`、quarantine/corrupt は `LookupOutcome::Corrupt` + `NotCovered`。Exact/Valid に昇格しない |
| read-only oracle | **Pass** | projection 前後で `Project`、branch payload store、artifact manifest/blob/reference state が不変。publish/attach/release/pend/sweep は fixture が projection外で実施 |

## 既存 main にあった被覆と本 PR の追加

既存 main は RCP-01 tests で fork直後 key一致・scoped/shared editによる recipe key invalidation、RCP-02 tests で artifact store/lookup/GC、RCP-07 tests で branch-pinned artifact reachable/adopt one CAS の一部を既に検証していた。本 PR が新規に追加したのは、それらをまたぐ `BranchRenderView` read-only projection、reference state の typed 露出、coverage derivation、Undo/Redo/Save/Reload再解決 oracle、missing payload fail-closed、projection の mutation-free oracle、insufficient span/corrupt negative oracle である。

## 残件

- unrelated branch precision: shared-context digest は scope外を保守的に fingerprint する既存契約であり、semantic dependency closure に基づく最小 invalidation は未実装。
- Adopt runtime activation、VCS late attach、remote share、GUI/GPUI、実 plugin/実 OS/RT/PCM acceptance、Semantic Merge/Cherry-pick/Blend、artifact blob 実 render。
- `*-full`、MSRV、3OS、Feature Matrix、実 provider/consumer lane: Daily/手動 Full CIまたは後続 gateへ委譲（NotRun/Deferred）。
- docs index (`docs/**/README.md`) は Worker contract どおり未更新。Coordinator が統合時に整備する。
