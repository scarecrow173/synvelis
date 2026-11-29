---
id: "DESIGN-Tim04HistoryManifestCorrelation01"
type: "design"
status: "approved"
title: "TIM-04 history manifest correlation design"
created: "2026-11-29"
updated: "2026-11-29"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/128"
---

# TIM-04 history manifest correlation design

## 責務境界

correlation と candidate selection の authoritative implementation は `synvelis-project` の restore 実装内に置く。test や caller 側で同じ revision/head 判定を複製しない。`PluginStateStore` は immutable manifest object の persistence と列挙を担い、`RestorePluginStateSource` は copy restore が source store を読む境界を担う。restore engine はこの2つの port から得た bytes を domain object に parse し、snapshot locator と照合する。

## Additive seam

`PluginStateStore` には `manifest_names` を追加する。戻り値は store が visible な immutable manifest object の名前集合である。既存 implementor を壊さないため、default implementation は HEAD のみを返す互換 fallback とするが、`InMemoryPluginStateStore` と `DirectoryPluginStateStore` は実際に保持する valid manifest 名を列挙する。Directory store は `manifests/` 配下の valid な `ps-<16 hex>.json` だけを対象とし、staging temp や foreign file を manifest candidate に昇格させない。列挙失敗は既存の `PluginStateStoreOperation::ManifestRead` に分類する。public enum へ variant を追加すると downstream の exhaustive match を壊すため、この slice では operation enum を拡張しない。

`RestorePluginStateSource` には `manifest_names`、`read_manifest`、`manifest_candidates` を追加する。既存 implementor を壊さないため、`manifest_names` は HEAD-only fallback、`read_manifest` は HEAD 一致だけを返す fallback とする。historical copy が必要な adapter は両方を override できる。`manifest_candidates` は列挙した名前を読み、`(name, bytes)` を返す convenience であり、selection 判定は持たない。`DirectoryPluginStateStore` と `InMemoryPluginStateStore` にはこの read port を実装し、実 store の immutable object をそのまま copy restore へ供給できるようにする。

## Selection algorithm

selection は次の順で行う。

1. snapshot locator から correlation key を導く。`Live` は revision、`Saved` は revision + head、`Recovery` は canonical checkpoint から導ける revisionだけを使う。`VcsStaged`/`VcsCommitted` と非 canonical 名は stable key を導けないので typed unsupported にする。
2. source port の candidate をすべて読む。name format、content-derived name、JSON parse、schema version を検証し、1件でも不正なら失敗にする。parse できない bytes は相関の有無を判定できないため、無関係な candidate として黙って捨てない。
3. owning `project_id` が違う candidate を外す。残りについて `project_revision` と、locator が要求する `project_head` を照合する。
4. 一致が 1 件ならその `(name, bytes, parsed manifest)` を返す。0 件なら no-match、2件以上なら ambiguous とする。

manifest の保存済み quality や plugin binding は selection key に入れない。quality は capture 時の観測結果、stable authored identity は restore admission の検査対象であり、どちらも「どの時点の state か」を示す情報ではない。`host_runtime_instance` と `graph_generation` は volatile なので照合しない。`descriptor`、`version`、`capability_revision` を無視してよいのは時間相関の層だけであり、PR #711 が導入した restore admission の stable identity 照合は変更しない。

## Copy path integration

preflight と materialize は同じ selection helper を使う。preflight は failure を早く返し、materialize は選んだ manifest bytes を destination の `DirectoryPluginStateStore` へ verbatim publish する。manifest は immutable なので、source HEAD が restore 中に進んでも選んだ bytes 自体は変わらない。reverse に、新しい matching manifest が追加されて一意性が崩れた場合は materialize または resume が fail-closed に失敗する。古い staging を新しい candidate へ黙って付け替えない限り、この保守的な失敗は誤った copy より安全である。

`save_manifest` は destination store の HEAD を selected manifest へ向ける。source store の HEAD は read-only であり、進めたり巻き戻したりしない。blob bytes は manifest の digest と照合してから copy し、staged bundle の readback validation は従来どおり行う。

## Typed failure surface

selection 固有の失敗は `RestoreError::PluginStateSelection { detail }` にする。unsupported locator、stable revision を導けない locator、相関候補なし、ambiguous candidate、不正な candidate name/digest/parse/schema をこの分類に含める。plugin-state source そのものがない場合と、candidate が 1件もない empty store は、既存契約に近い `PluginStateRequired` を維持する。blob transport failure は `Io`、blob digest mismatch は `Validation` であり、いずれも publish 前に失敗する。

## 設計上の残件

現行 schema には同一 revision に保存された複数 manifest の順序がない。したがって ambiguous failure は制限であり、schema migration で解消すべきかどうかは本 slice の対象外である。VCS locator に project revision/head を持たせる設計、production Undo/History からの policy exposure、destination project での rebind/restore 実行も後続である。
