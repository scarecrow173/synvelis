# TIM-03 observability contract adoption 仕様

対象 Issue: `Refs #127`。本書は partial implementation slice `feature/127-tim03-observability-adoption` の scope を定義する。Issue #127 を close しない。

## 目的

pinned ruviform revision `29ee79587b4c80327e7a6532722a7a519a976c52` に入っている次の upstream 契約を、Synvelis production composition/routing/control plane の観測 evidence に接続する。

- rf#1129/#1133: endpoint process outcome provenance と loss-aware drain
- rf#1131/#1138: endpoint detach token/receipt/status lifecycle
- rf#1127: note-off 関連修正が pin に存在する事実への capability matrix 追従

## 要件

1. production control drain は `PluginNodeControl::drain_process_outcomes_with_loss` の single consumer として typed outcome を保持する。`Observed` だけを plugin 由来結果とみなし、`Substituted`/`Unobservable` の fallback `Continue` を成功 evidence にしない。
2. outcome は processor、routing generation、stable instance id、graph node、endpoint detach token、physical call start/frames に対応付ける。overflow before/after・loss while draining・前回 drain からの差分を隠さない。
3. outcome から restart/recovery/UI/degradation policy を導出しない。現行の製品 policy は変更しない。
4. detach token は production control surface から read-only identity として vend し、receipt query/finalize は composition observer 経由の非 RT control/lifecycle plane に限定する。upstream の `Success`/`Failure`/`Unobserved`/`Unknown` 語彙を Synvelis 語彙へ雑に写像しない。
5. capability matrix の `error`・VST3 `bad_time`・`object-detach-receipt` を実測 evidence に基づいて更新する。`note_off/release` については『rf#1127 未 pin』という stale reason を残さず、現在の測定窓で観測できない場合は consumer/test oracle 境界を理由にした Unsupported として記録する。

## 非対象

production scan/registry、same-window multi-event automation、same-instant duplicate、same-plugin simultaneous ordering、arbitrary interior transport command、GUI-L2/EXT-L3、macOS/Linux runtime、3OS CI、AudioLens cross-consumer、degradation/fail-closed/restart/recovery/UI policy、ruviform pin/vendor/Cargo.lock 変更、Issue close。
