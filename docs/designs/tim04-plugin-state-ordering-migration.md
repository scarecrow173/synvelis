---
id: "DESIGN-Tim04PluginStateOrderingMigration01"
type: "design"
status: "approved"
title: "TIM-04 plugin state ordering migration design"
created: "2026-12-06"
updated: "2026-12-06"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/128"
---

# TIM-04 plugin state ordering migration design

## 選択肢と採用案

### schema v1 additive optional field（採用）

schema v1 に optional `ordering_key` を追加する。new reader は legacy unordered bytes と ordered bytes の両方を読める。既存の evidence-free/evidence-bearing v1 bytes を rewrite せずに保存でき、copy/VCS restore の immutable object 意味論を維持できる。schema version を上げないため、render projection の exact-version consumer を additive parser へ最小変更するだけで済む。

欠点は old reader が unknown field を拒否して ordered bytes を読めないことである。これは silent data loss ではなく fail-closed incompatibility として受け入れる。配布済み旧版が新 bytes を読む運用互換は保証しない。

### schema v2 bump（不採用）

v2 bump は ordered form を明示できるが、v1 legacy と v2 ordered の supported matrix、render exact-version reader、migration ladder を同時に広げる。本 slice は compatibility implementation であり、copy bytes rewrite を禁止する条件では v2 化しても legacy v1 ambiguity を消せない。必要な ordering semantics は v1 optional field で表現できるため、変更面の大きい v2 bump は採用しない。

### per-record ordering / random id / timestamp（不採用）

ordering は manifest 全体の選択順序であり、per-record schema は必要ない。random id は全順序を意味しない。wall-clock timestamp は tie、clock skew、保存時刻と publish 順序の不一致を含み、決定的な total order owner を構成できない。digest、file name、enumeration order は順序の証拠ではない。

## ordering key の型と owner

`PluginStateOrderingKey` は nonzero u64 sequence を包む typed metadata とする。serde 上は manifest-level JSON number として表現する。0、文字列、null、非 integer は malformed であり、`parse_plugin_state_manifest` が fail-closed に拒否する。field 欠落のみ legacy unordered を意味する。

owner は `PluginStateSession` とする。`PluginStateSaveRequest` や app-facing API caller に ordering key を渡させず、保存対象 project の identity/revision から採番 scope を導く。採番は publish 前に行い、manifest bytes へ入れる。

## 採番規則

採番 scope は `(project_id, project_revision)` とする。project revision が進んだ保存は新しい scope であり、同一 project の過去 revision manifest に引きずられない。同一 scope 内では store から見える ordered manifest の最大 sequence に 1 を加える。最初の save は 1、欠番は有効である。u64 nonzero 上限を超える場合は checked arithmetic で失敗する。

writer は 既存の additive seam である `PluginStateStore::manifest_names` default API を通じて見える manifest を列挙する。directory/in-memory/test implementor の required implementation は変更しない。見えた各 manifest について、content-derived name、JSON parse、schema version、project metadata を検査する。unreadable/malformed/unsupported/name mismatch が 1 件でもあれば採番を失敗させる。これは、壊れた visible candidate を skip して新旧関係を推測しないためである。

列挙は採番時点の観測であり、複数 writer 間の中央集権 serialization は導入しない。同時 writer は同じ sequence を採番し得る。その場合、publish 後の bytes は immutable なので訂正せず、reader/restore 側で duplicate ordering key を fail-closed ambiguity とする。arrival order や name/digest/time での解決は設計上禁止する。

## side branch と concurrent save

HEAD 更新前に残る side branch manifest も、store から見える限り採番入力に含める。これにより、同一 project/revision の過去 branch へ後から戻っても sequence が再利用されにくい。HEAD が見えない、または side branch の参照が enumeration に現れない store では観測できないため、完全な跨 writer 一意性は保証しない。この限界を隠さず、collision を fail-closed で検出する設計に留める。

immutable publish 済み bytes は rewrite しない。ordering migration reader は in-memory parse 時に optional field を typed へ落とすだけで、source manifest bytes、blob bytes、content-derived naming rule を変更しない。

## selection algorithm

`crates/synvelis-project/src/restore/mod.rs` が唯一の authoritative selection implementation である。correlation の前段で project/revision/head を従来どおり照合し、その後で ordering を解釈する。

1. 0 件: no match。
2. 1 件: ordering key 有無にかかわらず選択。
3. 複数件: ordering key 欠落が 1 件でもあれば失敗。全件欠落は legacy ambiguity、部分的欠落は mixed comparison failure である。
4. 全件 ordered でも duplicate key があれば失敗。
5. 全件 ordered で key が一意なら最大 key を選択。

candidate vector の列挙順は選択へ影響しない。選択後の manifest bytes は source object の bytes を verbatim copy し、blob preflight と digest 検証を弱めない。

## schema compatibility matrix

| writer / bytes | new reader | old reader |
| --- | --- | --- |
| evidence-free legacy v1 unordered | legacy として受理。dependency evidence は Unknown | 従来どおり受理 |
| evidence-bearing v1 unordered | evidence を保持して受理 | 従来どおり受理 |
| evidence-free ordered v1 | ordered として受理。dependency evidence は Unknown | unknown field で fail-closed reject |
| evidence-bearing ordered v1 | ordered/evidence を保持して受理 | unknown field で fail-closed reject |
| schema != supported version | reject | reject |
| malformed ordering metadata | reject | field が unknown なら reject。型不一致は parse 失敗 |

render persisted projection は canonical parser `parse_plugin_state_manifest` を使う schema consumer とする。recipe shape、dependency resolver、exactness promotion rule は変更しない。non-exact evidence を exact へ昇格しない。

## fail-closed と責務境界

session restore、copy restore、render projection はいずれも malformed bytes を silently skip しない。copy restore の visible candidate poison semantics は維持する。ordering key は選択順序だけを意味し、capture quality、exactness、BitExact、save completion、RT active の証拠へ格上げしない。Strict admission、blob preflight、stable identity、coverage、duplicate processor admission は ordering key の有無で変化しない。

`PluginStateStore` trait の required implementation は変更しない。既存の additive default API を利用し、破壊的変更は行わない。`synvelis-render` の変更は persisted manifest bytes consumer の parser 共有に限定し、render dependency resolver や canonical recipe shape へ踏み込まない。

## 残存する限界

独立 writer の同時採番は同一 sequence を生成し得る。restore はこれを検出して失敗するが、writer 側で防止しない。central allocation service、transactional store API、per-store lock は本 slice scope 外である。ordered selection は restore continuity や exactness の成功証拠ではない。
