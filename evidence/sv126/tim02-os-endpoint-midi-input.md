# TIM-02 OS-endpoint live MIDI input lane 証跡

- 検証対象の実装 head: `a9ef193c9ff246df45bb3def073b2ce0a5da3243`。後続 commit は証跡のみ。
- Ruviform resolved rev: `b252684211675b7bcc1f5cfd0a0611f7858d9165`
- 環境: Windows x86_64、Rust 1.99 系 MSVC、mise 管理タスク。
- 前提: PR #796 player seam・#802 app composition wiring は main に merge 済み。

## Slice の範囲

synvelis 側に欠けていた「real OS MIDI endpoint → live-input composition →
real ABI instrument」の production 経路を 1 つの coherent slice として実装:

- production composition seam `compose_routing_engine_with_out_of_process_and_live_inputs`
  （`processors_for_routes` + `finish_composition_with_live_inputs` の合成。
  ownership/anchor ロジックの複製なし）。
- `tests/tim02_os_endpoint_midi_input.rs`: non-ignored smoke（in-process 契約の
  regression net）+ `#[ignore]` fail-closed L3 lane。
- `ruviform-midi-device` は test-only dev-dep。production 依存なし。
- mise task `test-tim02-os-endpoint`（CI 対象外の opt-in lane）。

## Headless fixture（smoke・CI 常時）

| Case | 判定 | 観測 |
| --- | --- | --- |
| 新 seam の in-process 契約 | Pass | `out_of_process_live_input_seam_in_process_contract`: pre-attach registration、generation1 handle、anchor publish、non-RT `ui_pump`、ordered delivery frame 32 NoteOn(60) → 160 NoteOff(60) → 160 NoteOn(62)、RT run 単独では backend queue 非消費 |

## OS-endpoint L3 lane（実機）

| Case | 判定 | 観測 |
| --- | --- | --- |
| real OS endpoint → production composition → real ABI `test_instrument` | NotRun | この環境は WinMM input device 0 件（output は Microsoft GS Wavetable Synth のみ）。endpoint 解決は遅延 NotRun として扱われ、lane は mock-backed subscription で production composition・project revision publish・out-of-process attach・subscription wiring を検証したうえで `composition: revision publish + out-of-process attach + subscription wiring verified (mock-backed input; no OS endpoint)` と `verdict: NotRun: no name-matched input/output pair (inputs=0, outputs=1)` を出力して exit 0。fail-closed 設計どおり。Pass 主張なし |

lane の oracle（実走環境で評価される設計）: scripted sequence（NoteOn/CC64/PitchBend/NoteOff）
の ordered subsequence 到達、WinMM ms stamp 契約（declared domain・Carried・単調非減少）、
onset = stamped note-on frame + L1 lookahead（2 block × 256 frame）strict silence 境界、
exact landing 時 attack bit-exact、release envelope 内完了・no hanging voice。
WinMM 名前一致は candidate であり仮想 endpoint の証明ではない:
`MidiPortOrigin::Unknown` では `environment_kind=real-os-api-roundtrip-candidate` と記録する。

## 正規検証

| コマンド | Exit | 結果 |
| --- | ---: | --- |
| `mise run fmt-check` | 0 | Pass |
| `mise run check synvelis-app` | 0 | Pass |
| `mise run lint synvelis-app` | 0 | Pass（warnings denied） |
| `mise run test synvelis-app` | 0 | Pass。`tim02_os_endpoint_midi_input` smoke を含む全 test binary green |
| `mise run test-rt` | 0 | Pass |
| `mise exec -- cargo test --locked -p synvelis-app --test tim02_os_endpoint_midi_input -- --ignored --test-threads=1 --nocapture` | 0 | lane 起動確認。endpoint 無しで `verdict: NotRun` を出力（補助証拠。canonical lane は `mise run test-tim02-os-endpoint`） |

## Artifact manifest

opt-in lane の raw console log と exit code を head に束縛して保存した
（sv128 `verification-logs` と同じ形式）。manifest は
`verification-logs/tim02-os-endpoint-midi-input/machine-audit.json`。

| artifact | SHA-256 |
| --- | --- |
| `lane01-test-tim02-os-endpoint.log.txt` | `ffc18eadca3020769c0019a15b742c66b2d1dcf38c73014c5dfa3fb5b1226460` |
| `lane01-test-tim02-os-endpoint.exit` | `9a271f2a916b0b6ee6cecb2426f0b3206ef074578be55d9bc94f6f3fe3ab86aa` |

- measurement head / lane start・end head: `a9ef193c9ff246df45bb3def073b2ce0a5da3243`（一致）
- lane exit code: `0`（`verdict: NotRun` 出力どおり。Pass 主張なし）
- OS/arch: Windows / AMD64

## 境界と残件

- lane の実走 Pass には provisioned な WinMM 仮想 loopback pair（例: loopMIDI 等の
  provisioning provenance 付き）が必要。この環境では未実走（NotRun）。
- upstream `ruviform-plugin-core::transport_bridge::chase_span_events` の dynamic
  controller-state chase は upstream defer のまま（回避策なし）。
- 独立 Panic transport command は production `TransportApplicationCommand` に存在しない
  （この slice 外。未達項目として audit matrix に記録）。
- recording arm/monitor、track input routing UX、GUI、MIDI 2.0/UMP、dynamic
  re-subscription は対象外。
