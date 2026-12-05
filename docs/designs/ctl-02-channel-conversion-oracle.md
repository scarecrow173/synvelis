---
id: "DESIGN-35XOPwqzA0qjMI9NkQNEzx"
type: "design"
status: "approved"
title: "CTL-02 channel conversion oracle 設計"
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
    - "docs/specs/ctl-02-channel-conversion-oracle.md"
    - "docs/designs/sf-02-routing-transaction-design.md"
  blocks: []
  supersedes: []
  superseded-by: []
  related: []
  refines: []
  refined-by: []
  derives-from:
    - "docs/specs/ctl-02-channel-conversion-oracle.md"
  derived-by: []
  verifies: []
  verified-by: []
  references:
    - "docs/designs/ctl-02-canonical-persistence.md"
  defers: []
  deferred-by: []
---

# CTL-02 channel conversion oracle 設計

## Context

SF-02 の persisted model は、layout mismatch がある connection に explicit conversion map が必要であることを定義していた。一方で central `RoutingModel::validate` は empty map だけを検査し、layout mismatch、map length、source index range を見ていなかった。shape rule は transaction preflight に閉じていたため、direct op や旧 snapshot が central oracle を回避し得た。

本設計は shape/compatibility 判定の単一権威を `routing.rs` に置き、transaction/direct op/central oracle/load が同じ rule を共有する。approval judgement は routing transaction に残す。

## Components and Boundaries

### Shared shape helper（`routing.rs`）

```rust
pub(crate) fn validate_connection_channel_shape(
    source_channels: u32,
    destination_channels: u32,
    channel_map: Option<&ExplicitChannelMap>,
) -> Result<(), ChannelMapShapeError>
```

`ChannelMapShapeError` は crate 内専用で、次の 4 種類だけを持つ。

- `MissingForMismatch`
- `Empty`
- `LengthMismatch`
- `SourceIndexOutOfRange`

すべての variant は source/destination channel count を保持し、Display が両方の count を出力する。map length mismatch は entries 数、index range 違反は destination index と source index value も保持する。typed error を公開 API にしないのは、persisted schema と外部 contract を変えず、crate 内の rule 共有に限定するためである。

helper は duplicate entries を許可する。`entries[i]` の意味は「destination channel `i` reads source channel `entries[i]`」であり、identity/bijection/uniqueness を要求しない。これにより mono→stereo fold `[0, 0]` は valid な explicit conversion、same-layout swap `[1, 0]` は valid な reordering として残る。

### Central persisted oracle（`routing.rs`）

`RoutingModel::validate` は endpoint を resolve した後、全 persisted connection に helper を適用する。違反は connection id と shape detail を含む `Error::Validation` にする。enabled/disabled で分岐しない。

central oracle は `Some(channel_map)` を approval record として扱うが、approval の成立経路を推測しない。中央検査は persisted state の shape/compatibility に限定する。

### Routing transaction（`routing_tx.rs`）

`check_channel_policy` は最初に既存 consent rule を適用する。`Some(channel_map)` かつ `approved != Approved` なら `RequiresUserDecision` で拒否する。承認済みまたは map なしの場合だけ shared helper を呼び、結果を既存 typed rejection へ写像する。

- `MissingForMismatch` → `RequiresUserDecision`
- `Empty` / `LengthMismatch` / `SourceIndexOutOfRange` → `UnsupportedChannelMap`

shape 判定自体は transaction に複製しない。これにより sf_02 の consent matrix を維持しながら、central oracle と同じ shape rule を使う。

generic `ruviform-graph` projection とは責務を分ける。ruviform の layout は 32bit speaker mask、graph channel map index は `u16` なので、persisted model の full `u32` 契約を lossless に表現できない。以前の projection は count > 32 を 32bit mask へ潰し、map index を `u16::MAX` へ丸めていたため、central oracle が valid と判定した wide conversion を generic validator が誤拒否した。現行設計では `layout_for` を廃止し、全 port に同一の nominal mono format を structural placeholder として与え、channel map は projection へ送らない。この placeholder は `SemanticPort.channels` の意味を表さず、conversion verdict には使わない。generic validator には direction/domain/multiplicity/cycle など channel conversion と独立した構造検査だけを担わせる。

### Full-width channel contract

製品契約として新しい channel count/index 上限は設けない。central oracle、direct op、routing transaction、save/load は同じ full `u32` shape rule を使う。allocation 上不可能な巨大 destination count を実際に確保できるかは個別の resource 問題であり、shape validity の定義とは分ける。zero channel は変換元/変換先として conversion map を構成できない。0ch 同士の map なし接続だけを shape 上 valid とし、runtime の zero-channel signal 処理は別契約に残す。

### Direct ops（`ops.rs`）

`ProjectOp::AddConnection::validate` は endpoint 解決後に shared helper を呼ぶ。`ProjectOp::SetConnectionChannelMap::validate` は target connection の現在 endpoints を resolve し、proposed map に同じ helper を適用する。どちらも `Error::Validation` へ写像し、`RequiresUserDecision` や `ExplicitConversionPolicy` を direct op surface に持ち込まない。

direct op の preflight は commit 前の早期拒否である。post-apply の `RoutingModel::validate` は最終権威として残し、両者で shape logic を複製しない。generic `ruviform-graph` validator を direct op へ新たに呼ばない。

### Atomicity

controller の `apply` は既存どおり candidate clone 上で op を適用し、失敗時に candidate を破棄する。本設計はこの境界を弱めない。失敗した routing transaction/direct op が project exact bytes、revision、undo/redo 履歴を変えないことを behavior test で pin する。load reject も既存の controller live state 保持契約を変更しない。

### Migration and load

schema version、migration ladder、serde shape は変更しない。migration は legacy connection に identity/fold/swap map を発明しない。default route は `channel_map: None` のまま投影される。current snapshot が invariant に違反する場合は修復せず load error にする。

## Error Design

error text は少なくとも次を含む。

- central/op path では connection id または新規 endpoints
- source/destination channel count
- malformed map の length または entry index/value

routing transaction error は typed class を維持するため、detail text は shared helper の Display を使う。新しい公開 typed error API は追加しない。

## Non-goals

- mixed-layout DSP conversion、runtime lowering、playback/source/sink conversion の変更。
- GUI approval UX と表示分離。
- 3OS、GUI-L2、EXT-L3、AudioLens、Realtime/Offline、2Window の最終受入。
