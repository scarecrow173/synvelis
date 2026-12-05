---
id: "IMPL-m3qdI7HgRY0oWawBlgkntX"
type: "impl"
status: "approved"
title: "CTL-02 channel conversion oracle implementation record"
created: "2026-12-05"
updated: "2026-12-05"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/122"
  changes:
    added: []
    modified: []
    deleted: []
    renamed: []
    moved: []
    generated: []
  implements:
    - "docs/specs/ctl-02-channel-conversion-oracle.md"
  implemented-by: []
  depends-on:
    - "docs/designs/ctl-02-channel-conversion-oracle.md"
  blocks: []
  supersedes: []
  superseded-by: []
  related:
    - "docs/test-specs/ctl-02-channel-conversion-oracle.md"
  refines: []
  refined-by: []
  derives-from:
    - "https://github.com/scarecrow173/synvelis/issues/122"
  derived-by: []
  verifies: []
  verified-by: []
  references:
    - "evidence/sv122/channel-conversion-oracle/verification.md"
  defers: []
  deferred-by: []
---

# CTL-02 channel conversion oracle implementation record

## 実装内容

- `crates/synvelis-project/src/routing.rs` に crate 内専用の `ChannelMapShapeError` と `validate_connection_channel_shape` を追加した。ここが mismatch + no map、empty map、destination length mismatch、source index out-of-range を判定する単一権威である。duplicate entries は合法で、fold map `[0, 0]` を malformed にしない。
- `RoutingModel::validate` の connection loop を central persisted oracle として拡張し、enabled/disabled を問わず全 persisted connection に同じ helper を適用するようにした。違反は connection id・source/destination channel count・問題の length または entry index/value を追跡できる `Error::Validation` にする。
- `crates/synvelis-project/src/routing_tx.rs` の `check_channel_policy` を shared helper 呼び出しへ置き換えた。未承認 map を `RequiresUserDecision` とする consent 判定は transaction 層に残し、`MissingForMismatch` を `RequiresUserDecision`、malformed shape を `UnsupportedChannelMap` へ写像する。shape logic は複製していない。
- `crates/synvelis-project/src/ops.rs` で direct `AddConnection` と direct `SetConnectionChannelMap` が endpoint 解決後に shared helper を実行するようにした。direct op surface には consent judgement を持ち込まず、`Error::Validation` への写像だけを持つ。
- `crates/synvelis-project/tests/ctl02_channel_conversion_oracle.rs` を追加し、central oracle、transaction consent classification、direct op matrix、save/load round-trip、malformed snapshot reject、migration の非 invention、undo/redo atomicity を production API 経由で pin した。round1 では 31/32/33 channel 周辺、33ch→34ch fold、`u16::MAX` を超える source index、zero-channel edge、wide malformed/mismatch verdict 一致を追加した。
- round1 では `routing_tx.rs` の generic graph projection から channel conversion validity を外した。`layout_for` の 32bit mask 化と `(u16, u16)` projection を廃止し、全 port に同一 nominal mono format の structural placeholder を使い、channel map は projection へ送らない。central shape oracle が full `u32` 範囲の唯一の conversion authority、generic validator は direction/domain/multiplicity/cycle の構造検査を担う。
- `tests/sf_02.rs`、`tests/ctl_02.rs`、`crates/synvelis-player/tests/sf_xr_01.rs` は編集せず、既存 non-regression lane として実行した。

## 設計判断

- persisted `Some(channel_map)` は central oracle から見て承認済み conversion の record である。central oracle と direct op は shape/compatibility だけを判定し、approval の成立経路を推測しない。
- same-layout explicit swap `[1, 0]` と mono→stereo fold `[0, 0]` は valid shape として残す。identity/bijection/uniqueness 要件は追加していない。
- schema version、serde shape、migration ladder、ruviform-graph validator、playback/source/sink conversion は変更していない。migration は identity/fold/swap map を発明せず、malformed snapshot を silent repair しない。
- 公開 typed error API は追加せず、`ChannelMapShapeError` は `pub(crate)` に留めた。外部 contract を変えず crate 内の rule 共有に限定するためである。
- 全範囲 support を採用し、channel count/index の新しい製品上限は設けなかった。 persisted model が既に `u32` を許し、前 round の spec が 33ch→34ch fold を valid としていたため、上限新設は製品契約の後退になると判断した。ruviform 側契約拡張は行わず、表現不能な generic projection に validity を委ねない境界で一致させた。
- zero channelについて、0ch 同士の map なし接続は現行 shape algebra では valid、0ch を含む conversion は invalid と明示した。これは runtime lowering の zero-channel signal 対応を意味しない。

## 実測サマリ

最終的な canonical lane、exit code、mutation 証跡、pstack Verification 分類は [evidence](../../evidence/sv122/channel-conversion-oracle/verification.md) を正本とする。ローカル検証は変更範囲の検証であり、統合検証は merge 後 main SHA に対する必須 CI 結果で確認する。

## 残件

GUI approval prompt、Mixer/Inspector 表示、mixed-layout DSP conversion、SourceMap/ControlTrace 統合、graph generation 照合、誤配送ゼロ最終受入、Realtime/Offline/2Window、AudioLens、GUI-L2/EXT-L3/実 plugin/3OS/provisioned runner、docs index 整備（Coordinator）。
