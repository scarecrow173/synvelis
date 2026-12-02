# TIM-02 MIDI transport production matrix 証跡

- Base: `86095c6a8ed0b2ec09d0a25574249f5fb5915f08`
- 検証対象の実装 head: `f269d9fb94050e49d8cdfa7c923dc6ff20d9c07c`。後続 commit は文書と証跡のみ。PR head は PR 本文に記録する。
- Ruviform resolved rev: `c6d87d19167aa56f23d9eaa46f02e85f2faf1fa7`
- 環境: Windows `10.0.26300` x86_64、Rust `1.99.1` MSVC、mise `2026.11.2`

## Headless fixture

| Case | 判定 | 観測 |
| --- | --- | --- |
| staging ownership | Pass | staging 直後の `EventList` は空。app-owned `control_apply_transport(Play)` 後に同じ staged content が配送 |
| generation swap | Pass | fresh routing generation への再 staging 後、observed transport status は `Stopped` |
| same-tick ordering | Pass | frame 0 で CC chase → NoteOn、frame 2400 で NoteOff → CC → NoteOn×2。terminal CC123 を配送 |
| seek into sustained note | Pass | frame 10000 で NoteOff → NoteOn。retriggered note は frame 19000 で自然に off |
| pause/resume | Pass | frame 2560 で release。pause 中の追加 event 0、resume で同位置 retrigger |
| stop → seek/play | Pass | Stop は position 0 の release のみ。後続 Seek+Play は frame 10000 で sustained note を再構成 |
| loop/clear | Pass | loop start frame 5000 で release → retrigger、interior note と in-loop CC が lap ごとに refire。ClearLoop 後 frame 20000 natural off、frame 25000 terminal CC123 |
| hanging voices | Pass | 検証した key 60/62/64 について NoteOn/NoteOff 数が一致し 0 hanging |
| dynamic controller-state chase | Unsupported | Ruviform `ruviform-plugin-core::transport_bridge::chase_span_events` が discontinuity 後の non-note payload chase を deferred。Pass 主張しない |
| independent Panic command | Unsupported | production `TransportApplicationCommand` に独立 variant なし。Stop release と driver-level panic/resume を区別 |

## 正規検証

| コマンド | Exit | 結果 |
| --- | ---: | --- |
| `mise run fmt-check` | 1 | NotRun。Windows `os error 206` で aggregate rustfmt process が起動せず。verbose log では全 workspace target を 1 つの rustfmt コマンドへ連結。既存 `tim02-ppqn-smf-app-cross.md` でも base 側再現が記録済み |
| `mise run check synvelis-player` | 0 | Pass |
| `mise run lint synvelis-player` | 0 | Pass。warnings denied |
| `mise run test synvelis-player --test tim02_midi_playback` | 0 | Pass。10 passed / 0 failed |
| `mise run test synvelis-player --test tim02_midi_node_delivery` | 0 | Pass。8 passed / 0 failed |
| `mise run check synvelis-app` | 0 | Pass |
| `mise run lint synvelis-app` | 0 | Pass。warnings denied |
| `mise run test synvelis-app --test tim02_smf_app` | 0 | Pass。14 passed / 0 failed |
| `mise run test synvelis-app --test tim02_midi_delivery` | 0 | Pass。4 passed / 0 failed |
| `mise run test synvelis-app --test tim02_midi_transport` | 0 | Pass。same-tick CC ordering 追加後の最終内容で 7 passed / 0 failed |
| `mise run test-rt` | 0 | Pass。183 passed / 0 failed。12 ignored は NotRun |
| `mise run check-app-native` | 0 | Pass。`native` 全ターゲット型チェック。既存依存 `proc-macro-error2` の future-compat warning を出力 |
| `mise run lint-app-native` | 0 | Pass。`native` 全ターゲット Clippy warnings denied。同じ future-compat warning を出力 |
| `mise exec -- prek run --all-files` | 0 | Pass |

補助証拠（canonical = mise）: `mise exec -- cargo fmt -p synvelis-player
-p synvelis-app -- --check` は exit 0。さらに 16 workspace package を
`cargo fmt -p <package> -- --check` で個別確認した補助走査も exit 0。
いずれも workspace `fmt-check` の代替とはしない。

## 非対象と残件

offline render、real OS MIDI backend、GUI、MIDI 2.0、物理機材、
merge 後 main SHA の CI は本 slice の Pass にしない。dynamic
controller-state chase と独立 Panic command は後続/upstream gate。
generation swap への transport state 引継ぎは行わない。既存
`tim-02-midi-node-delivery` docs には旧 Play push 契約の記述が残るが、
lease 外なので本 PR では変更せず、本 spec/design/test-spec を優先
する旨を PR に記録する。docs index は Coordinator が統合時に整備する。
