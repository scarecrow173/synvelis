---
id: "SPEC-SV28ObsNoninterference01"
type: "spec"
status: "approved"
title: "SV28 OBS PCM/RT/Project non-interference canonical headless oracle"
created: "2026-12-04"
updated: "2026-12-04"
owners: ["scarecrow173"]
relations:
  source: ["https://github.com/scarecrow173/synvelis/issues/28"]
---

# SV28 OBS non-interference oracle 仕様

## What Should Be Built

canonical file `crates/synvelis-app/tests/obs_noninterference.rs` を新規作成し、canonical command `mise run test synvelis-app --test obs_noninterference` で deterministic backend の headless oracle を実行する。logging OFF、scoped ON、degraded file sink の 3 状態で、同一 recording scenario の PCM、journal、project snapshot、commit report、reload 結果が一致することを検証する。scoped ON/degraded では witness event が sink に到達したことを health/file content で確認し、 observability が本当に active だったことを前提にする。

RT measurement window では callback path の allocation/drop が logging OFF baseline に対して scoped ON/degraded で増えないことを検証する。sentinel PCM、secret 文字列、sentinel path component が stdout/stderr capture と file sink に出ないことを検証する。test は lane/case/expected/observed/result を持つ stdout JSONL を best-effort で出力する。

## Acceptance Criteria

- [ ] 3 状態で PCM media bytes、journal bytes、project snapshot bytes、commit result、reload result が一致する。
- [ ] scoped ON では rolling file sink と stderr sink の両方に witness event が書かれ、degraded file sink では file sink が explicit degraded になりつつ処理が継続する。
- [ ] RT measurement window の allocation/drop が baseline を超えない。
- [ ] sentinel PCM/secret/path が sink 出力に現れない。
- [ ] stdout JSONL の各行が parse 可能で lane/case/expected/observed/result を持つ。
- [ ] 既存 `logging` test と rf628 oracle 2 件の非回帰を確認する。

## Non-Goals

GUI-L2、EXT-L3、physical device、real plugin、macOS/Linux runtime、ruviform pin update、consumer-verify workflow 変更、ruviform 側 ingest、production src 変更、Issue #28 の close。headless Pass を製品最終受入に昇格しない。
