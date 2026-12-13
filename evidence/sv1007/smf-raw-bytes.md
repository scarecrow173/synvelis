# synvelis#1007 SMF raw source bytes / opaque chunk fidelity 証跡

- Base: `b19b7d0592892ae62a57926f317e6613b94c4f3a`
- 検証対象の実装 head: `d6014a543bbc1f4cfa22bf35a8472f77477d7eee`（`9ba71cc3` 実装 + `d6014a54` テスト）。後続 commit は証跡のみ。PR head は PR 本文に記録する。
- Ruviform resolved rev: `60519d022002566c737d53eb7994baef61b3cd4f`
- 環境: Windows `10.0.26300` x86_64、Rust `1.99.0` MSVC、mise `2026.11.2`

## 対象契約（本 slice で閉じた範囲）

headless deterministic な SMF Format 0/1 の Import → Project →
Save → Export → 再 Import において、(1) `parse_smf` が source
file 全体の raw bytes と `MThd` 以降の top-level chunk
inventory を `SmfDocument::provenance` として保持し、(2) 未知
non-`MTrk` chunk を `SmfChunk::Opaque` の byte provenance として
export で元の順序・内容のまま再出力し、(3) 未編集
Import→Export round-trip が byte-exact identity になることを
byte 比較 oracle で証明し、(4) 編集を伴う場合に raw identity が
失われる条件を `SmfDocument::identity_bytes` の型付き契約と
docs（`tim-02-smf-format01-core.md`・`musical-time.md` R-MT-06）
に固定した。編集後の canonical 再シリアライズの byte-exact 化、
SMPTE division・Format 2・MIDI 2.0・実 OS device・GUI-L2/
EXT-L3 は対象外。

## Headless fixture / 契約

| Case | 判定 | 観測 |
| --- | --- | --- |
| Format 1 interleaved fixture（未知 chunk を MTrk 間・前後に配置 + 未知 Meta 0x01/0x7F + SysEx F0/F7） | Pass | parse が source bytes 全体と 8-entry chunk inventory（`MTrk{track}` / `Opaque{id,data}`）を verbatim 捕捉。未知 chunk は semantic event stream に一切漏れない（MetaOther は MTrk 内の 2 件のみ）。未編集 export は `assert_eq!(file.bytes, source)` で byte-exact、report は全 exact・max_error 0/1。再 parse document は provenance 込みで一致、2 回目 export も byte-exact で決定的 |
| Format 0 bracketed fixture | Pass | `PRE!`/`POST` 未知 chunk に挟まれた単一 MTrk が未編集 export で byte-exact |
| provenance の save/load 永続化 | Pass | `ProjectController::save` → `InMemoryStore` → `load` 後も `smf_documents` が provenance 込みで一致し、load 後 export も byte-exact（schema v17、serde `#[serde(default)]`） |
| `identity_bytes` 型付き契約 | Pass | parse 由来・format/division 一致で `Some(source)`、division 960 / Format0 指定で `None`。serde JSON round-trip 後も `Some` を維持。NoteOn velocity 変更で fingerprint 不一致 → `None`。`provenance: None` の document は常に `None` |
| 編集 document の canonical 再出力 | Pass | 編集済み document の export は source bytes と非一致（stale bytes を emit しない）だが、chunk layout は `[ABCD, MTrk, WXYZ, JUNK, MTrk, TEST, MTrk, TAIL]` を完全再現。変更した velocity=99 が wire 上で観測できる |
| re-division 480→960 canonical path | Pass | 全 exact（×2）。opaque chunk の anchor 位置が一致するため chunk stream 形状は source と同一、全 opaque payload が verbatim で存在 |
| Format 1→Format 0 merge | Pass | 3 track → 1 track で後続 anchor は tail に inventory 順 collapse。`[ABCD, MTrk, WXYZ, JUNK, TEST, TAIL]` — chunk は drop されず順序保存。再 parse で Format0/1 track として受理 |

## 正規検証

| コマンド | Exit | 結果 |
| --- | ---: | --- |
| `mise run fmt-check` | 0 | Pass |
| `mise run check synvelis-project` | 0 | Pass |
| `mise run lint synvelis-project` | 0 | Pass。warnings denied。`export_smf` の `too_many_lines` を `identity_export` helper 抽出で解消、`trivially_copy_pass_by_ref`・test lint も修正済み |
| `mise run test synvelis-project` | 0 | Pass。826 passed / 0 failed / 3 ignored（doc-test 含む全 result 行）。新規 `tim_02_smf_raw_bytes` 8 件を含む。既存 semantic round-trip・Format0/1 精度テストは非回帰 |
| `cargo check` synvelis-gateway / synvelis-recording / synvelis-player / synvelis-render | 0 | Pass（公開型利用 caller のコンパイル適合） |
| `cargo test --locked -p synvelis-gateway` | 0 | Pass。583 passed / 0 failed（`prepare.rs` sv561 SMF document 系を含む） |
| `cargo test --locked -p synvelis-recording` | 0 | Pass。240 passed / 0 failed（`tim_02_midi_phrase` 2 件を含む） |
| `cargo test --locked -p synvelis-player tim02` | 0 | Pass。`tim02_midi_playback` 10 件（`tim02_smf_channel_provenance` 含む）を含む filter 一致分すべて緑 |
| `cargo test --locked -p synvelis-app --test tim02_ppqn_smf_app --test tim02_smf_app` | 0 | Pass。16 passed / 0 failed。save/load・再 export の byte 同一性 assert（`import_export_reimport_round_trip`・`import_smf_survives_save_reload`・`exact_ppqn_preserves_source_across_app_round_trip` 等）を含む app-level SMF lane |

追加したテスト名（`tests/tim_02_smf_raw_bytes.rs`）:

- `smf_parse_captures_source_bytes_and_chunk_inventory`
- `smf_unedited_import_export_roundtrip_is_byte_exact`
- `smf_format0_unedited_roundtrip_is_byte_exact`
- `smf_byte_identity_survives_project_save_load`
- `smf_identity_bytes_contract`
- `smf_edited_document_loses_raw_identity_but_keeps_opaque_chunks`
- `smf_redivided_export_preserves_opaque_chunk_positions`
- `smf_format0_merge_keeps_opaque_chunks_in_order`

## 非対象と残件

実 OS device / GUI-L2 / EXT-L3 / Test Instrument ABI、RT・
Offline の実機配送は NotRun であり Pass に含めない。
SMPTE division・SMF Format 2・MIDI 2.0 は既存契約上
Unsupported のまま。編集を伴う export の canonical 再
シリアライズ byte-exact 化は本 slice の対象外であり、必要なら
別 Issue での分離提案とする（opaque chunk の byte 内容と相対
順序は canonical path でも保持される）。v16 以前の snapshot
には provenance が無く byte-identity path を持たない（migration
は pass-through、backfill 不能）。統合検証には merge 後の対象
SHA に対する既存 CI 証拠が必要。
