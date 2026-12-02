---
id: "DESIGN-Cb06StripRenderCache01"
type: "design"
status: "approved"
title: "CB-06 Strip render cache identity — headless design"
created: "2026-12-03"
updated: "2026-12-03"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/283"
---

# CB-06 Strip render cache identity — headless design

## 設計方針

責務は 4 層に分ける。project/variant 層は `StripFieldsAdapter` と `scope_objects` が strip scope ownership を決める。render-input read adapter は captured candidate を live shared context へ transplant した effective project を構成する。render 層は boundary から typed dependency closure を逆走査して canonical recipe/key を作る。artifact 層は verified publish manifest、recipe index、eligibility を評価する。本 slice は既存責務を変えず、結合部の invariant を headless test で固定する。

## 採用した構成

1. fixture は実 `ProjectController` op、実 `StripFieldsAdapter`、in-memory branch content store、`resolve_render_project`、実 `resolve_recipe`、実 verified artifact publish/lookup を通す。cache reuse を模倣する test-only seam は追加しない。
2. branch pin は `scope_digest` と `shared_context_digest` に分かれる。scope 内編集は candidate のみを動かし、shared sidechain upstream 編集は両 branch の composed view に伝播することを別々に観測する。
3. recipe key と provenance を混同しない。branch revision と payload digest は audit provenance、recipe identity は canonical target/closure/temporal/renderer/output contract である。no-op 編集で revision が進んでも key reuse が維持されることを確認する。
4. artifact lookup は `IntendedUse::Exact`、required ports、requested span、compatibility profile、trust scope を明示した typed eligibility として検証する。旧 key の artifact を新 resolution で Exact/Preview に見せないことを確認する。
5. 現行 main が必要な invariant を満たしたため、lease 内 production source への変更はない。

## 非対象

RT render orchestration、実 PCM/実 plugin 実行、RCP-05/#294 の broad BranchRenderView、GUI、3OS acceptance、CB-STRIP-05 の RT/PCM oracle Pass は本 slice に含めない。
