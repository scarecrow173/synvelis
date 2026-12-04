# TIM-03 observability adoption 実装メモ

## 実装済み

- `RoutingControlDispatch::drain_process_outcomes` を追加し、upstream `drain_process_outcomes_with_loss` を production control surface で消費するようにした。
- `ProcessOutcomeObservation` に processor/generation/stable instance/node/detach token/call start/frames/result/provenance を保持する。
- `ProcessOutcomeLossBracket` に cumulative before/after・loss while draining・前回 drain からの差分を保持する。
- `PluginReportDrain::drain` が既存 output report drain と同じ pass で outcome drain を駆動し、`ReportDrainReport.process_outcomes` に入れる。
- `SessionRoutingEngine::control_endpoint_detach_token` と `PluginHostFailureObserver::{endpoint_detach_receipt,finalize_endpoint_detach_receipt}` を追加した。
- fault isolation の `error` と VST3 `bad_time` を typed outcome で判定するようにした。両 ABI `error`、VST3 `bad_time` は canonical lane で Pass を実測した。
- stateful boundary lifecycle row で detach token/receipt/finalize/foreign/reattach identity を実測した。retire 後 status は現行 ownership に基づく `Failure(DestroyedBeforeReturn)` であり、成功へ丸めていない。
- capability matrix の `object-detach-receipt`・`full-fault-matrix` を Pass へ更新し、`error`/VST3 `bad_time` の stale reason を除去した。matrix は各 ABI Pass 5 / Unsupported 5 / Unknown 1 / NotRun 1。
- rf#1127 未 pin に依存する note-off 文言を除去した。release PCM は現行 onset fixture の測定窓外なので Unsupported を維持する。

## 変更していないもの

fallback/degradation/restart/recovery/UI policy、production scan/registry、same-window multi-event automation、same-instant duplicate、same-plugin simultaneous ordering、arbitrary interior transport commands、GUI-L2/EXT-L3、macOS/Linux runtime、3OS CI、AudioLens cross-consumer、ruviform source/pin/vendor/Cargo.lock、docs index、Issue close。

## 残件

- detach lifecycle の `Failure(DestroyedBeforeReturn)` は観測契約として区別できるが、望ましい teardown ordering の product design を意味しない。必要なら別 design slice で lease/graph retire ordering を検討する。
- `Expired` receipt status は upstream bounded-retention contract として保持されるが、single-attach production lifecycle case では未実測。
- note_off/release PCM oracle は測定窓と fixture長を設計し直す別 slice が必要。
- docs index は本 slice では更新せず、Coordinator が統合時に整備する。
