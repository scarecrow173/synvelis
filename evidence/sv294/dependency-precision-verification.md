# Verification — synvelis#294 RCP-05 dependency precision slice

Date: 2026-12-05. Slice: boundary-independent な conservative branch pin digest を canonical key input の precision authority から外し、typed dependency closure / `inputs_digest` による false-positive・false-negative invalidation precision を headless に検証する。canonical 検証は `mise run` 経由。診断 base は `4b9e28ec5b98591f3e8f72ec367afb81b4e7d4d1`、最終検証前に consume した origin/main は `a6b73aa427d01c880cc5bdeecf3d580bbe8bdc4b`（差分は docs/evidence のみ）。本 evidence は commit に含まれるため final commit SHA を自己参照できない。final head は PR branch head を参照し、ここでは `a6b73aa + 本 slice 差分` を検証対象 tree として記録する。Cargo.lock / Ruviform pin `8ed7cd7dd8e5e42eb43fe9bc280ed77f1eabd677`、Cargo.lock 差分なし。

## 計測環境

| 項目 | 値 |
| --- | --- |
| OS / FS | Windows 11 x64 / NTFS（MINGW64_NT-10.0-26300, x86_64） |
| Toolchain | rustc 1.99.1 (`58cf8f9c3`, 2026-10-13) |
| Ruviform resolved rev | `8ed7cd7dd8e5e42eb43fe9bc280ed77f1eabd677` |
| slice 種別 | headless dependency precision。GUI/RT/実 PCM/consumer acceptance ではない |

## 実行結果（canonical = mise、最終 tree）

| コマンド | exit | 結果 |
| --- | ---: | --- |
| `mise run fmt-check` | 1 | **InfrastructureFailure** — `cargo fmt --all` が Windows `os error 206`（コマンドライン長）で起動停止。Pass にしない。lease 外 `mise.toml` は未変更 |
| `mise run check synvelis-project` | 0 | Pass |
| `mise run lint synvelis-project` | 0 | Pass |
| `mise run test synvelis-project --test rcp05_branch_render` | 0 | Pass — 6 passed / 0 failed |
| `mise run test synvelis-project` | 0 | Pass — package suite 全緑 |
| `mise run check synvelis-render` | 0 | Pass |
| `mise run lint synvelis-render` | 0 | Pass |
| `mise run test synvelis-render --test rcp05_branch_render` | 0 | Pass — 9 passed / 0 failed |
| `mise run test synvelis-render --test rcp01_recipe` | 0 | Pass — 12 passed / 0 failed |
| `mise run test synvelis-render --test rcp02_artifact` | 0 | Pass — 20 passed / 0 failed |
| `mise run test synvelis-render --test rcp07_gate` | 0 | Pass — 7 passed / 0 failed |
| `mise run test synvelis-render` | 0 | Pass — package suite 全緑。`tim04_rcp01_state_projection::exact_evidence_shape_and_recipe_versions_are_unchanged` と cb06 lanes を含む |
| `mise run test-project-real-fs` | 0 | Pass — Save/Reload persistence の実 FS 補強 lane |
| `mise run test-rt` | 0 | Pass — RT 境界非侵入の headless lane。RT activation/PCM 計測 pass ではない |
| `mise run check-headless-deps` | 0 | Pass |
| `mise exec -- prek run --all-files` | 0 | Pass — whitespace/YAML/TOML/line ending/BOM/private key/actionlint hooks |
| docs/impl audit script | — | **NotApplicable** — worktree に該当 script が存在しない |

## 補助証拠（canonical = mise）

- `mise exec -- cargo fmt -p synvelis-project -p synvelis-render -- --check`: exit 0。`fmt-check` の Windows `os error 206` に対する package-scoped rustfmt の補助観測であり、canonical fmt-check の Pass とは記録しない。
- verbose 観測では `cargo fmt --all` が 396 個の Rust source pathを1つの rustfmt invocationへ連結し、約40,261 charsに達していた。個別 path は Windows limit 未満で、aggregate command-line length が infrastructure cause。
- 直接 cargo 実行は canonical verdict に使っていない。

## pstack Verification

| 分類 | 判定 | 根拠 |
| --- | --- | --- |
| Runtime Verification | **Pass（headless scoped）** | 上表の canonical mise lane。対象 crate/full package tests、RCP-01/02/07 非退行、real-fs persistence、RT boundary、headless deps、prek。GUI/RT/実 PCM/consumer を意味しない |
| Formal Verification | **NotRun** | 形式証明・model checking は実施していない。canonical tests を formal proof と主張しない |
| Session subagent / reviewer lane | **NotRun** | 本 Dispatch では helper worker/sub-dispatch を使わず、worker 自身で実装・検証した |
| GUI-L2 / EXT-L3 / real plugin / real OS matrix / real PCM | **NotRun / Deferred** | 後続 gate・Daily/手動 Full CI・実機 lane へ委譲。headless evidence から昇格しない |

## precision oracle と closure evidence

| Case | 判定 | expected / actual |
| --- | --- | --- |
| false-positive rejection: closure外 unrelated shared source | **Pass** | fixture source は before/after 両方で `recipe.closure.nodes` にないことを assert。source state editで project-side broad shared digestは変わるが、`RecipeKey`・precision context・`inputs_digest`・Exact artifact reuseは不変。`classify_invalidation` は affected/dirty/full を作らない |
| false-negative rejection: closure内 render-affecting control/parameter | **Pass** | strip fader `ParameterTarget` が closure nodeにあることを assert。base edit後に precision context・`inputs_digest`・`RecipeKey` が変わり、旧 artifact は current Exact に流用されず Missing/NotCovered。unknown temporal extent は full invalidation |
| closure completeness / under-invalidation guard | **Pass（fixture vocabulary scoped）** | 既存 `rec03_closure_covers_signal_and_unrelated_subgraph_isolated` が Project/Bus/Strip/ProcessorChain/Processor/SemanticPort/Track/Lane/Clip/MediaSource/Asset/ParameterTarget/RoutingModel と typed edge kindsを closureに要求。shared clip edit、control/parameter edit、cb06 sidechain editが keyを動かす positive evidenceがあり、closureへ入るべきこれらの object を除外する変更は混入していない |
| branch/live namespace非退行 | **Pass** | `rcp07_gate05_branch_edit_moves_key_adopt_pins_live` を含む rcp07 7 tests。pin presenceは残り、digest値だけが射影される |
| serialized pin public contract非退行 | **Pass** | full render suite内の cb06 lanes。`RecipeBranchPin` は project pinを保持し、canonical key inputだけが射影される |
| read-only / temporal invalidation一致 | **Pass** | projection前後で project、branch payload、artifact manifest/blob/reference stateが不変。closure外変更は dirty にせず、closure内 unknown extentは full invalidation |

## derivation semantics / version判断 / reuse安全性

canonical key の derivation semantics は broad pin digest から closure authority へ変わる。一方、canonical byte encoding/layout/ordering は変更していない。`CANONICALIZATION_VERSION` は encoding format drift guardであり、formatが byte同一なら bump自体が虚偽表示になるため、schema/canonicalization versionは 1 に維持した（lease外 `tim04` pin testも pass）。

pre-fix recordは migration/rewriteしない。stored canonical bytesはそのまま self-verify対象であり、fresh precision keyで broad-key recordを exactへ昇格させない。射影後の derivationでは broad digestではなく closure/`inputs_digest` の同一性が key一致条件になる。false-positive oracleは、publish済み artifactと同一 closureのまま unrelated objectだけが変わった場合に同じ key・Exact reuseへ到達することを示す。closureが同じなら renderに到達する入力因果は同じであり、closure内 render-affecting editでは positive oracleどおり keyが変わるため、この reuseは under-invalidationではない。closure completeness は fixtureで表現できる object/edge vocabularyに対する test evidenceであり、全将来 object kindの形式証明ではない。

## 既存 main にあった被覆と本 PR の追加

既存 main は RCP-01 tests で fork直後 key一致・scoped/shared edit invalidation・closure coverage/fail-closed、RCP-02 testsで artifact store/lookup/GC、RCP-07 testsで branch/live cache namespace、cb06 testsで serialized pin/payload/reference contractを検証していた。本 PR が追加したのは、closure外 unrelated objectの false-positive rejection、closure内 control/parameterの false-negative rejection、precision context partition、canonical pin projection、version判断、project-side broad digestが unrelated objectを観測することの分離証拠、read-only/temporal整合 oracleである。

## 残件

- RCP-BR-03/RCP-BR-04/RCP-BR-06、Adopt runtime activation/publish、VCS late attach workflow、remote share receiver reevaluation、GUI/GPUI、実 plugin/実 OS/RT/PCM acceptance、Semantic Merge/Cherry-pick/Blend、artifact blob 実 render。
- closure の object granularity より細かい field-level precision。closureに入る object内の acousticに関係しない field差は、本 slice では conservative に invalidationしうる。
- `*-full`、MSRV、3OS、Feature Matrix、実 provider/consumer lane: Daily/手動 Full CIまたは後続 gateへ委譲（NotRun/Deferred）。
- docs index (`docs/**/README.md`) は Worker contract どおり未更新。Coordinator が統合時に整備する。
