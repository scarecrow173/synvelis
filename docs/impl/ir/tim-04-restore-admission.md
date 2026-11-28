---
id: "IR-Tim04RestoreAdmission01"
type: "impl"
status: "approved"
title: "TIM-04 restore admission implementation record"
created: "2026-11-29"
updated: "2026-11-29"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/128"
---

# TIM-04 restore admission implementation record

## Implementation boundaries

対象 crate は `synvelis-project` に限定し、authoritative logic は `PluginStateSession` 内部に置いた。player/render caller へ判定を複製していない。manifest schema、Project schema、render recipe shape は変更していない。RT callback や state-save path から filesystem IO を追加していない。

## Implemented data/control flow

`PluginStateSession::restore` は `restore_with_policy(request, StateQualityPolicy::Standard)` へ委譲する。`restore_with_policy` は manifest/schema validation と HEAD selection を従来どおり行い、policy によって分岐する。

Standard は record ごとの conditional restore を維持する。Captured record だけが identity admission を受け、rejection なら blob read の前に `NeedsRebind { reason }` を返す。Unsupported/Failed record は従来どおりであり、bytes を持たないため identity admission の対象にしない。

Strict は per-record restore loop の前に manifest 全体を preflight する。preflight は duplicate scan、distinct processor coverage、live processor count、quality summary、Captured record identity を集約し、1件でも不合格なら `PluginStateError::RestoreAdmissionRejected` で返る。この経路では `PluginStatePort::restore` を一度も呼ばない。preflight 通過後の blob integrity や port failure は、従来どおり record outcome である。

## Typed surface

`PluginStateRebindReason` は missing captured binding、removed processor、unresolved project binding、absent live binding、descriptor/version/capability mismatch を表す。`host_runtime_instance` と `graph_generation` は volatile なので比較しない。

`PluginStateRestoreOutcome::NeedsRebind` は blocked substitution を成功 restore や通常 failure と区別する。`PluginStateRestoreAdmissionFailure` は Strict preflight の原因を quality、coverage、duplicate/count、identity に分けて保持する。

## Validation boundary

identity admission は capture 時 binding を2つの current factと比較する。project factは `ProcessorBinding::Resolved(PluginRef)`、live factは `PluginStatePort::describe` である。片方が missing/unresolved なら fail-closed とし、stable field がどちらか片方とでも異なれば mismatch とする。

## Residual limitations

- admission rejection 自体は no partial mutation を保証するが、admission 後の blob corruption や port failure による per-record failure まで atomic にするものではない。
- production composition-root から policy を選ぶ経路はまだない。
- cross-project/copy/HEAD correlation と Undo/History の manifest selection semantics は未解決である。
- real ABI、GUI、offline render 実 plugin、EXT-L3 acceptance は本 record の対象外である。
