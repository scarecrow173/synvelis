---
id: "SPEC-Sv128Tim04SavePathWiring01"
type: "spec"
status: "approved"
title: "sv128 TIM-04 plugin-state save-path wiring"
created: "2026-12-06"
updated: "2026-12-06"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/128"
---

# sv128 TIM-04 plugin-state save-path wiring

## What Should Be Built

Issue #128 の partial slice A として、production の `syn.project.save` が live capture-capable routing composition を持つ場合に、active routing generation の plugin endpoint から non-RT に plugin state を captureし、project bundle の `plugin-state/` subtree へ `PluginStateSession` / `DirectoryPluginStateStore` 契約で保存する。保存された manifest は、その project save が実際に採用した `SavedState.revision` と `SavedState.head` に相関しなければならない。

この slice が追加するのは save path の production wiring であり、restore path、offline render 実行、Undo/History production implementation ではない。`syn.project.save` の応答 JSON、および同じセッション内の `syn.project.info` の応答 JSONには、直近の plugin-state save receipt を additive に含める。`saved=true` は project snapshot の保存完了だけを意味し、plugin state の exactness を意味しない。

## Capture target and quality requirement

capture 対象は、live project の routing processor と、active な published routing generation が vend した plugin-state endpoint の一致である。project processor に対応する endpoint がない、endpoint に対応する project processor がない、processor binding が unresolved、stable plugin instance identity が processor bindingと一致しない、generation が active でない場合は、暗黙に skip せず typed coverage issue または capture outcome として区別する。

capture quality は `PluginStateSession` と `PluginStateHost` の既存 semantics に従う。`Coordinated`/`Quiescent`/`BestEffort`/`Unsupported` を receipt で区別し、capture failure は blob-less の typed failure record にする。`BestEffort` を exact-eligible に昇格しない。RT callback から filesystem IO・state capture・manifest publish を呼ばない。

## Save ordering requirement

plugin-state manifest の publish は、project snapshot、app sidecar、VCS 向け project file の保存がすべて成功したあとに実行する。manifest の `project_revision`/`project_head` には、その save が返した `SavedState.revision`/`SavedState.head` を使う。project save、sidecar save、project file refresh が失敗した場合は plugin-state manifest と `plugin-state/HEAD` を新たに publish しない。

plugin-state capture/publish が失敗しても、すでに成功した project save を取り消さない。応答は project save の成功と plugin-state の状態を分離し、一つの boolean に潰さない。indeterminate publish は `PluginStateSession` の HEAD/blob/manifest readback reconcile だけで判定し、readback なしに成功または未publishとみなさない。immutable orphan blob が残る場合があり得るが、orphan blob は HEAD/manifest の成功証拠ではない。

## Bundle layout requirement

production bundle の plugin-state layout は `<bundle>/plugin-state/manifests/`、`<bundle>/plugin-state/blobs/`、`<bundle>/plugin-state/HEAD` とする。この layout の owner は `synvelis-project` の `DirectoryBundleStore` とし、app は bundle path を組み立てず、`DirectoryBundleStore` が提供する plugin-state store factory を通じて `DirectoryPluginStateStore` を取得する。layout 知識を app/composition/project の複数箇所に複製しない。

## Receipt requirement

`syn.project.save` の JSON は、既存 field を壊さず `plugin_state` object を追加する。同じ process の `syn.project.info` も直近 save の receipt を返す。project open 直後など、まだ save receipt がない場合は field を付けない。receipt には少なくとも次を含める。

- `status`: `published` / `not_captured` / `failed` / `quality_rejected`。
- `policy`: 実行した `StateQualityPolicy`。
- `project_revision` / `project_head`: manifest correlation に使った値。
- `capture_generation`: captureに使った active routing generation。captureできなかった場合は省略。
- `manifest_name` / `manifest_digest`: publishに成功した場合だけ存在。
- `summary`: processors/exact/degraded/unsupported/failed の counts。
- `records`: manifestへ書いた per-processor outcome。成功した save では manifestと一致する。
- `reconciled`: indeterminate publish を readbackで reconcileした事実。未 reconcile 時に true にしない。
- `not_captured_reason`: `no_capture_composition` / `no_active_generation` / `no_plugin_processors` の typed reason。
- `failure`: store/readback/manifest failure の typed kind、store operation、診断 detail。
- `coverage_issues`: project processorと endpoint の不一致、endpointの孤立、identity mismatch。

`published` は manifestが publishされたことだけを意味する。`Unsupported`、blob-less `Failed`、`BestEffort` record を含む manifestは exact evidenceではなく、receipt上も exact へ昇格しない。

## Quality policy requirement

production `syn.project.save` の現行 wire は parameterlessであり、policy opt-inを公開できない。この slice の production save は既存の既定である `Standard` を使う。`Standard` は conditional save と honest degraded receipt を許容する。`Strict` は `PluginStateSession` 既存の fail-closed quality gate を維持し、この slice で弱めない。wire への Strict opt-in公開は `service.rs`/`binding.rs` の変更を必要とするため残件とする。

## Undo/history instance recreation decision

undo/redo/history navigation が削除済み plugin instanceを再生成する場合、この slice は保存済み state を暗黙に再適用しない。re-apply が stable plugin identity、generation、capability revision、ユーザー期待、undo atomicityのすべてで一貫すると証明できないため、既定は honest loss surfacing とする。production Undo/History implementation を行う後続 slice は、再生成された instance に保存 state が適用されないことをユーザーへ示すか、re-apply条件を個別に証明しなければならない。本 slice はその設計判断だけを固定し、Undo/History implementation や evidence を追加しない。

## VCS/copy interaction requirement

copy restore は既存の verbatim copy contract を持ち、`plugin-state/` subtree を別途再実装しない。production save が作る immutable manifest は `project_id`、`project_revision`、`project_head` で copy restore correlation に使われる。mutable `plugin-state/HEAD` は latest pointerであり、historical evidenceではない。同一 project/revision/head に相関する distinct manifestが複数残る場合、既存の schema v1には同一 revision 内 orderingがないため、copy restore は順序を推測せず ambiguous failure になる。この制限を save path で隠さない。

VCS backendは bundle内の project file `main.json` を対象にし、`plugin-state/` treeの個別 object を VCS snapshot identity へ合成しない。copy restoreが source bundleを直接読む場合は `plugin-state/` treeを verbatim copyできるが、VCS bytesだけからは saved HEAD名が導けないため、VCS snapshot correlationは source envelope revisionを使う既存 semantics に従う。

## Out of scope / non-claims

- restore-at-attach full reload、boot project attach-time restore、project open後の engine re-attach、offline render実行、`PluginStateRecipe` への実 data producer接続。
- Undo/History/Copy Restore の production implementation/evidence。
- real-machine/3OS gates、commercial plugins、physical equipment、AudioLens non-regression、最終製品受入、GUI/Native Editor受入。
- ruviform/audio-lens/gpui、`synvelis-player`、`synvelis-render` の変更。
- Strict opt-inの user-facing wire公開。
- PR #873 が所有する Strict restore blob preflightや restore admission semanticsの変更。

## Acceptance mapping

本 spec は Issue #128 のうち production save path wiring、save receipt surfacing、bundle persistence、project head correlation、undo/history instance recreation semantics の設計判断だけを対象とする。Reload/Offline/Crash/Undo production evidence、real ABI product acceptance、Issue #128全体の closeを主張しない。

## 検証結果（実装後同期）

実装は `crates/synvelis-app/src/composition.rs`・`app.rs` と `crates/synvelis-project/src/store.rs` に着地し、本 spec の ordering・receipt・layout owner・undo 判断どおりとなった。検証は `evidence/sv128/tim04-save-path-wiring.md` を正本とし、production path test 7/7 Pass、canonical mise lane はすべて Pass（fmt-check は os error 206 のため pre-approved mirror 実行）。real ABI lane・Restore/Offline/Undo production evidence は引き続き残件。
