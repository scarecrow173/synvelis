# TIM-02 MIDI transport production matrix 実行記録

1. production control surface と player staging の両方を読み、
   `stage_midi_plan` が `Play` を content install 前に push する
   ownership 衝突を再現条件なしの構造的事実として特定した。
2. 先に `tim02_midi_transport.rs` の ownership test を作り、
   staging 直後に event 配送が起きる失敗と generation swap 後の
   `TransportStatus::Playing` を赤で確認した。
3. `stage_midi_plan` から `Play` push と mirror 記録を除いた。
   既存 delivery/node delivery test は explicit transport seamへ
   追従した。
4. controller chase を loop/seek で検証しようとした実行で、
   NoteOff→NoteOn は出るが CC state が discontinuity で再送
   されないことを観測した。Ruviform `ruviform-plugin-core::transport_bridge` の
   「non-note payload chase は deferred」という契約を確認し、
   Synvelis 側 workaround ではなく Unsupported として分離した。
5. loop fixture では sustained boundary note、interior note、
   in-loop controller event の refire、ClearLoop 後 natural off、
   terminal CC123 を同一 `EventList` で固定した。

最終検証表は `evidence/sv126/tim02-midi-transport-production.md`
を参照。real OS MIDI、GUI、offline render、MIDI 2.0、dynamic
controller-state chase、独立 Panic command は本 slice の Pass に
しない。docs index は統合時に整備する。
