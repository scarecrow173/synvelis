# TIM-02 MIDI transport production matrix 実装記録

## 変更前の診断

`stage_midi_plan` は MIDI event install の前に `Play(due=0)` を
node control queue へ push し、成功後に `staged_transport` mirrorへ
同じ command を記録していた。一方、app production transport は
`control_apply_transport` が beat→media conversion・loop wrap導出・
boundary oracle staging を所有する。generation swap では rebuild が
fresh control surface を自動 attach/sync して MIDI content を再
staging するため、staging 側の `Play` が app の停止意思なしに復活
し得た。

責務の破れは `RoutingControlDispatch` にあった。app 側で rebuild
後に Stop/Pause を再適用する補正は、caller ごとの重複であり、
順序と状態復元を正しくできない。したがって staging seam から
transport push を除く最小の整合的修正とした。

## 実装

- `crates/synvelis-player/src/routing_control.rs`
  - `stage_midi_plan` 内の `control().request(Play, 0)` を削除。
  - 成功後の `staged_transport.push((Play, 0))` を削除。
  - staging は content install、transport は explicit seam/driver
    とする契約文書へ更新。
- `crates/synvelis-player/src/dispatch.rs`
  - `dispatch_midi` の契約文書で参照していた consumer seam を
    boundary transport stage window へ修正。
- `crates/synvelis-app/tests/tim02_midi_transport.rs`
  - boundary-declared fake instrument と SMF Format 0 fixtureを追加。
  - ownership、generation swap、same-tick ordering、seek、pause、
    stop、loop/clear、hanging voice/terminal CC123 を検証。
- `crates/synvelis-app/tests/tim02_midi_delivery.rs`
  - delivery fixture を boundary declaration + explicit
    `control_apply_transport(Play)` に追従。
- `crates/synvelis-player/tests/tim02_midi_node_delivery.rs`
  - undeclared staging は無音であることを固定。boundary delivery
    test は `boundary_stage_window` で explicit Play を stage。

## 検証への接続

新規 fixture は fake/free instrument の `EventList` を独立 oracle
として、position-domain frame と event kind/order を直接照合する。
controller の通常 event・region-start chase・loop 内 replayは観測
できるが、Seek/loop discontinuity 後の dynamic controller-state
chase は upstream Ruviform `ruviform-plugin-core::transport_bridge::chase_span_events` が non-note payload
を無視する実装であることを確認し、Unsupported として spec/test
spec/PR に分離する。独立 Panic command も production surface に
存在しないため、Stop release と driver-level panic/resume を混同
しない。

詳細な実行結果は `evidence/sv126/tim02-midi-transport-production.md`
を参照。docs index は統合時に Coordinator が整備する。
