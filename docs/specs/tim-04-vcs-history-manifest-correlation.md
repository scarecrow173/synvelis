---
id: "SPEC-Tim04VcsHistoryManifestCorrelation01"
type: "spec"
status: "approved"
title: "TIM-04 VCS history manifest correlation"
created: "2026-12-05"
updated: "2026-12-05"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/128"
---

# TIM-04 VCS history manifest correlation

## What Should Be Built

Issue #128 の partial slice として、`VcsStaged` / `VcsCommitted` snapshot の copy restore が、source bytes に保存された immutable な `SnapshotEnvelope.revision` を使って plugin-state manifest を選択する。対象は `synvelis-project` の headless semantics に限定する。production Undo/History UI、composition-root wiring、destination plugin rebind/restore execution、real ABI/offline render、GUI、creative branch/Adopt/GC semantics は対象外である。

この slice は既存 `tim-04-history-manifest-correlation` chain が残した VCS locator unsupported pin を、意図的な挙動変更として解除する。Live/Saved/Recovery copy restore の既存 semantics は変えない。

## Immutable revision metadata

`SnapshotEnvelope.revision` は source bytes 内の project revision metadata である。VCS commit id、branch/tag/ref 名、repository id、project path、index generation、snapshot capture generation、manifest `stored_at` を project revision や project head に昇格させない。

`SnapshotResolver` は VCS source bytes を parse した時点の envelope revision を、migration 後 projection と区別して immutable snapshot へ保持しなければならない。supported legacy schema から migration した snapshot でも、相関に使うのは migration 後に再計算した値ではなく source bytes に記録された revision である。unsupported legacy schema は従来どおり resolver が fail-closed にし、restore selection へ進めない。

resolver 経由でない snapshot が VCS copy に供給され、revision metadata を持たない場合は、revision zero や locator 文字列へ fallback せず typed failure にする。

## Correlation key

manifest selection の owning identity は snapshot identity の `project_id` とする。VCS snapshot の時間相関キーは source bytes の `SnapshotEnvelope.revision` と manifest `project_revision` の一致である。

VCS project bytes は saved HEAD 名を持たない。したがって VCS copy では manifest `project_head` を照合キーに使わない。`project_head` を持つ manifest と持たない manifest のどちらも candidate に含めるが、同一 project/revision に複数の distinct manifest が一致した場合は順序を推測せず ambiguous failure にする。`project_head` の値そのもので広げたり絞り込んだりしない。

`project_head` mismatch は、head を持つ `Saved` correlation では従来どおり fail-closed の negative oracle である。VCS snapshot には期待 head が存在しないため、VCS に同じ mismatch 概念を持ち込まない。これは quality や exactness の補正ではなく、locator が提供できる metadata の差である。

`host_runtime_instance` と `graph_generation` は correlation key に使わない。`descriptor`、`version`、`capability_revision` は restore admission の stable authored identity であり、時間相関キーではない。

## Selection and failure policy

restore は source port が列挙した immutable manifest candidate を検証する。candidate の file name 形式、name と bytes の content-derived digest 対応、JSON parse、schema version を確認し、1件でも不正なら restore を成功にしない。foreign project candidate は successful correlation の根拠にせず、no-match diagnostics に数えてよい。

一意に相関する manifest が 1 件だけの場合に限り positive copy とする。candidate 0 件、no-match、ambiguous candidates、corrupt/invalid manifest、missing blob、blob digest mismatch、foreign project only、resolver revision metadata 不在は fail-closed とし、destination bundle を publish しない。copy される manifest bytes と blob bytes は verbatim で、destination 用に project identity、revision、head を書き換えない。source store の mutable HEAD は進めも巻き戻しもしない。staged destination の plugin-state HEAD は選択した immutable manifestを指す。

schema v1 には同一 project/revision 内の manifest ordering がない。本 slice は ordering migration を実装せず、複数一致を常に ambiguous failure にする。したがって schema migration は不要である。

## Compatibility and non-goals

既存 Standard restore/copy API、保存済み manifest bytes、`PluginStateManifest` schema version、Project schema、canonical render recipe shape、RT callback/state-save filesystem IO は変更しない。plugin-state quality（Coordinated/Quiescent/BestEffort/Unsupported）の意味と保存済み quality も変更しない。

本 spec は Issue #128 全体の製品受入を主張しない。Windows Virtual-first 製品受入、実 VST3/CLAP、AudioLens cross-gate、最終 3OS acceptance は後続の残件である。
