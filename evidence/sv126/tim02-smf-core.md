# TIM-02 SMF Format 0/1 core roundtrip・構造負例 証跡

- Base: `3cd69aedd02d35e2a1429021eb1d7f2d4de2a5c2`
- 検証対象の実装 head: `8969daa855cdd135f221a2311fe25d27907e5f38`（`623056e2` validate 規則 + `8969daa8` テスト）。後続 commit は証跡のみ。PR head は PR 本文に記録する。
- Ruviform resolved rev: `c7f9ed8d9820e6791f97321a69d60137c8edf1eb`
- 環境: Windows `10.0.26300` x86_64、Rust `1.99.0` MSVC、mise `2026.11.2`

## 対象契約（本 slice で閉じた範囲）

headless deterministic な MIDI 1.0 / SMF Format 0・1 の
Import → Project → Save → Export → 再 Import。Native Tick/PPQN、
Tempo、CC64、Note 順序、Format0/1・多 Track/Channel、
malformed/overflow/unsupported の型付き負例。
SMPTE division・Format 2・MIDI 2.0・実 OS device・GUI-L2/EXT-L3 は対象外。

## Headless fixture / 負例

| Case | 判定 | 観測 |
| --- | --- | --- |
| Format 0 全 chain（import@480 → PPQN960 project → save/load → export@480 → 再 import） | Pass | division 480 の source-native を保持。note 4 件（k60 [120,360)、k64ch1 [240,600)、k62 [360,480)+retrigger [480,960)）、tempo×2・CC64×3・track/event 順序が save/load・export・再 parse・再 import を通じて一致。export は全 exact・決定的 |
| Format 0 480 → 960 up-conversion | Pass | 全 event tick が正確に ×2。report exact=event_count、max_error 0/1。再 import の note tuple も ×2 |
| Format 0 960 → 480 down-conversion（lossy） | Pass | report event 5 / exact 2 / rounded 3 / max_error 1/2。再 parse tick は報告値 [0,2,3,5,5]、再 import note は (60,100,0,2)(62,90,3,2) — 丸め後 tick に一致し source-native に退化しない |
| Format 1 → Format 0 merge → 再 import | Pass | conductor+2 event track を 1 track に決定的 merge。非 EOT event multiset・`controller_events()`・note tuple が一致 |
| Format 0 → Format 1 → 再 import | Pass | 設計上の single-track Format 1 形状を維持。multiset・controller・note が一致 |
| Format 0 複数 MTrk 負例 | Pass | parse・serde snapshot load・`SmfDocument::validate()` の 3 経路すべて型付き拒否（`SmfError::Malformed` / `Error::Validation`）。Format 0 = 単一 MTrk の不変条件を document boundary で fail-closed 化 |
| varlen > 8 byte | Pass | `SmfError::Malformed`（i64 domain 超過を拒否） |
| truncated meta / sysex、meta type byte 欠落 | Pass | すべて `SmfError::Malformed` |
| EOT with payload（`FF 2F <len> <data>`） | Pass | EndOfTrack と誤認せず `MetaOther` として verbatim 保存、export→parse で byte 同一 |
| division 境界 1 / 32767 | Pass | parse・paired_notes・export（同値・変換値）すべて受理。0・32768・u16::MAX 超は従来どおり拒否 |

## 正規検証

| コマンド | Exit | 結果 |
| --- | ---: | --- |
| `mise run fmt-check` | 0 | Pass（前 slice で観測された Windows `os error 206` は本環境では再現せず） |
| `mise run check synvelis-project` | 0 | Pass |
| `mise run lint synvelis-project` | 0 | Pass。warnings denied。初回 `clippy::doc_markdown`（`NoteOff`/`NoteOn` の backtick）と dead_code `mt` helper を修正して解消 |
| `mise run test synvelis-project` | 0 | Pass。743 passed / 0 failed（63 result 行、doc-test 含む）。新規: `tim_02_smf` 33 件（+5）、`tim_02_smf_roundtrip` 5 件 |
| `mise run test synvelis-player` | 0 | Pass。`tim02_midi_playback` 10 件（`tim02_smf_channel_provenance` 含む）を含む全緑 |
| `mise run test synvelis-recording` | 0 | Pass。`tim_02_midi_phrase` 2 件を含む全緑 |
| `mise run test synvelis-gateway` | 0 | Pass。`prepare.rs` sv561 SMF provenance 系を含む全緑 |

追加したテスト名:

- `tests/tim_02_smf_roundtrip.rs`: `smf_format0_import_save_export_reimport_chain`、`smf_format0_export_upconversion_reimports_exact`、`smf_format0_export_downconversion_reimport_matches_report`、`smf_format1_export_format0_merge_reimport`、`smf_format0_export_format1_reimport`
- `tests/tim_02_smf.rs`: `smf_format0_with_multiple_tracks_is_malformed`、`smf_varlen_longer_than_eight_bytes_is_malformed`、`smf_truncated_meta_and_sysex_payloads_are_malformed`、`smf_eot_with_payload_is_meta_other_and_roundtrips`、`smf_division_boundaries_parse_and_export`

## 非対象と残件

実 OS device / GUI-L2 / EXT-L3 / Test Instrument ABI、RT・Offline の実機配送、
macOS/Linux OS MIDI backend、SMPTE division・SMF Format 2・MIDI 2.0 は
NotRun または既存契約上 Unsupported であり Pass に含めない。
app-level lane `test-tim02-os-endpoint` は provisioned endpoint 前提の opt-in で NotRun。
Ruviform Generic MIDI Event / OS Backend / VST3 MIDI 翻訳の製品側複製は行っていない。
統合検証には merge 後の対象 SHA に対する既存 CI 証拠が必要。
