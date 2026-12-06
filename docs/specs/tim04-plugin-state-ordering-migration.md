---
id: "SPEC-Tim04PluginStateOrderingMigration01"
type: "spec"
status: "approved"
title: "TIM-04 plugin state ordering migration spec"
created: "2026-12-06"
updated: "2026-12-06"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/128"
---

# TIM-04 plugin state ordering migration spec

## 目的と scope

本 spec は TIM04-CM-O01/O02 の compatibility implementation を定義する。対象は plugin-state manifest schema、writer、reader、session restore、copy/VCS restore candidate selection、render persisted projection の schema consumer 互換である。

undo/history runtime re-apply、project-switch reattach、restore execution orchestration、external dependency discovery、Project schema migration、RT filesystem IO、Ruviform、wire/API/GUI、render recipe shape、CI/mise/Cargo metadata は対象外である。`PluginStateSaveRequest` と app-facing save API の caller-visible shape は変更しない。

## schema / ordering contract

schema compatibility strategy は schema v1 additive optional field とする。schema version は 1 のまま、`PluginStateManifest.ordering_key` を manifest-level metadata として追加する。per-record schema へ拡大しない。

`ordering_key` は 1 以上の符号なし 64 bit integer の sequence を typed に保持する。0、負数、文字列、浮動小数点、オブジェクト、明示的な null は malformed とする。field 欠落だけは legacy unordered manifest を意味する。ordering key は順序関係だけを意味し、capture quality、external dependency exactness、save success、RT active、Exact/BitExact の証拠ではない。

timestamp 文字列、content digest、manifest file name、store enumeration order で順序を推測しない。ordering key は publish 前に project/store/session 内部で採番し、immutable な既存 source bytes は rewrite しない。

## reader/writer compatibility matrix

| bytes / reader | 結果 |
| --- | --- |
| ordering key を持たない schema v1 / new reader | legacy unordered として受理する。単一 candidate では従来どおり restoreできる。複数同一 project/revision candidate では fail-closed ambiguous |
| ordering key を持つ schema v1 / new reader | ordered v1 として受理する。複数 candidate では key の全順序で一意選択できる |
| evidence-free legacy v1 / new reader | legacy unordered として受理し、external dependency evidence absence は Unknown になる |
| evidence-bearing v1 / new reader | ordering key の有無とは独立に typed evidence を保持する |
| ordered/new bytes / old reader | unknown field を拒否して fail-closed に失敗する。silent data loss にはしない |
| unsupported schema version / old/new reader | session restore、copy restore、render projection で reject する |
| malformed bytes、content-derived name mismatch、malformed ordering key / old/new reader | reject し、黙って skip しない |

## writer allocation contract

ordering key の owner は `PluginStateSession` であり、採番は保存対象の `(project_id, project_revision)` を scope とする。writer は publish 前に store から見える manifest を検査し、同一 scope の最高 sequence に 1 を加える。最初の ordered save は 1 とする。欠番は許可する。採番時に見える manifest が unreadable、malformed、unsupported schema、content-derived name mismatch なら save を失敗させ、壊れた証拠の上に順序を推測しない。

独立した writer が同時に採番すると同じ sequence になり得る。これは writer 側で中央集権 lock を導入しない compatibility implementation の限界であり、restore は同一 sequence の衝突を ambiguity failure として fail-closed に扱う。arrival order、manifest name、digest、時刻で tie-break しない。

## restore selection contract

copy/VCS restore candidate correlation と ordering-aware selection の authoritative implementation は `crates/synvelis-project/src/restore/mod.rs` に置く。project/revision/head correlation の前段フィルタは変更しない。Live/Saved/Recovery の project-head correlation、VCS staged/committed の head-insensitive revision correlation も変更しない。

一致 candidate が 1 件なら、ordering key の有無にかかわらず従来どおり選択する。複数一致では次を適用する。

1. すべての candidate が ordering key を持たない場合は TIM04-CM-O01 の legacy schema v1 ambiguity failure を維持する。
2. 一部だけ ordering key を持つ mixed set は比較不能として失敗する。
3. 2 件以上が同一 ordering key を持つ場合は失敗する。
4. すべてが一意な ordering key を持つ場合だけ、最大 key の candidate を deterministic に選択する。
5. 選択した manifest bytes と blob bytesは verbatim copy し、content-derived name と bytes の一致検証を弱めない。

## fail-closed semantics

unsupported schema、malformed bytes、content-derived name mismatch、duplicate/malformed ordering metadata、ordering metadata 欠落を含む複数 candidate を成功へ読み替えない。visible malformed candidate を黙って skip しない。ordering key の有無で Strict restore admission、blob preflight、stable identity、coverage、duplicate processor admission を緩めない。

slice0 contract を維持する。legacy evidence absence は Unknown、Unknown serialization omit、Strict non-exact dependency は mutation 前 admission reject、Standard は typed conditional receipt、render は non-exact evidence を exact へ昇格しない。

## 検証観点

- ordered save manifest roundtrip、同一 scope での単調増加、独立 scope の独立性。
- evidence-free legacy v1、evidence-bearing v1、ordered v1、unsupported schema、old/new reader-writer compatibility。
- legacy unordered 複数一致の TIM04-CM-O01 非回帰。
- ordered candidate の最大 key 一意選択と列挙順非依存性（TIM04-CM-O02）。
- duplicate/malformed/mixed ordering metadata の fail-closed。
- copy/VCS restore verbatim copy、corrupt visible candidate、foreign project/no match の非回帰。
- render persisted projection の legacy/ordered bytes 互換と non-exact evidence non-promotion。
