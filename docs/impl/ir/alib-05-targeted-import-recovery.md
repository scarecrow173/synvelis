---
id: "IMPL-Sv89Alib05TargetedRecovery01"
type: "impl"
status: "in-progress"
title: "ALIB-05 targeted import recovery — durable manifest からの explicit retry/rebase（synvelis#89）"
created: "2026-12-13"
updated: "2026-12-13"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/89"
  changes:
    added:
      - type: "file"
        path: "docs/impl/ir/alib-05-targeted-import-recovery.md"
      - type: "file"
        path: "crates/synvelis-app/tests/sv89_manifest_recovery.rs"
    modified:
      - type: "file"
        path: "crates/synvelis-library/src/import.rs"
      - type: "file"
        path: "crates/synvelis-library/src/lib.rs"
      - type: "file"
        path: "crates/synvelis-library/src/refs.rs"
      - type: "file"
        path: "crates/synvelis-library/tests/import.rs"
      - type: "file"
        path: "crates/synvelis-library/tests/import_recovery.rs"
      - type: "file"
        path: "crates/synvelis-project/src/project.rs"
      - type: "file"
        path: "crates/synvelis-project/src/store.rs"
      - type: "file"
        path: "crates/synvelis-project/src/migration.rs"
      - type: "file"
        path: "crates/synvelis-project/tests/alib02_digest.rs"
      - type: "file"
        path: "crates/synvelis-player/src/import.rs"
      - type: "file"
        path: "crates/synvelis-workspace/src/library_ui.rs"
      - type: "file"
        path: "crates/synvelis-app/src/library_jobs.rs"
      - type: "file"
        path: "crates/synvelis-app/src/ui_ops.rs"
      - type: "file"
        path: "crates/synvelis-app/src/service.rs"
      - type: "file"
        path: "crates/synvelis-app/tests/common/library.rs"
      - type: "file"
        path: "docs/test-specs/alib-05-browser-import-ux.md"
      - type: "file"
        path: "evidence/sv89/verification.md"
      - type: "file"
        path: "evidence/sv89/acceptance-ledger.md"
    deleted: []
    renamed: []
    moved: []
    generated: []
  implements:
    - "docs/test-specs/alib-05-browser-import-ux.md"
  implemented-by: []
  depends-on:
    - "docs/impl/ir/alib-05-import-jobs.md"
    - "docs/impl/ir/alib-05-jobs-ledger-residual.md"
    - "docs/impl/ir/alib-05-pending-commit-replay.md"
  blocks: []
  supersedes: []
  superseded-by: []
  related:
    - "docs/test-specs/alib-05-browser-import-ux.md"
    - "evidence/sv89/verification.md"
    - "evidence/sv89/acceptance-ledger.md"
  refines:
    - "docs/impl/ir/alib-05-pending-commit-replay.md"
  refined-by: []
  derives-from:
    - "docs/designs/asset-library-design.md"
  derived-by: []
  verifies: []
  verified-by:
    - "crates/synvelis-library/tests/import.rs"
    - "crates/synvelis-app/tests/sv89_manifest_recovery.rs"
  references:
    - "evidence/sv89/verification.md"
    - "evidence/sv89/acceptance-ledger.md"
  defers:
    - "https://github.com/scarecrow173/synvelis/issues/114"
    - "https://github.com/scarecrow173/synvelis/issues/91"
    - "https://github.com/scarecrow173/synvelis/issues/86"
  deferred-by: []
---

# ALIB-05 targeted import recovery — durable manifest からの explicit retry/rebase（synvelis#89）

## Summary

再起動後に durable `ImportManifest` だけが残った import を、
memory-only の pending intent なしにユーザーが explicit
`import_id` で回収できるようにした。`synvelis-library` に strict
recovery-read API（`ImportRecovery`・`ImportRecoveryError`・
`read_import_recovery`）を追加し、workspace は `import.retry` の
optional `import_id` と pending-less `import.rebase` adoption を
実装、app は既存の deterministic `import:<tagged-import-id>`
ledger key・begin/dedup/epoch・job/commit split にそのまま載せる。
provider は manifest pin の `intent.source.asset.provider` から
解決し、retry は新しい pin を mint しない。queued/running worker
の auto-resume は追加しない。

## Context

ALIB-05 job lane 以降、`import.retry` は view の memory-only
`pending_import` を必要とし、process restart で失われた。
sv643/sv646 は sidecar job ledger を復元し、`commit-pending` だけ
は manifest から intent を再構成して live reinsert するが、他の
中断 import は typed terminal で終わり、ユーザーが retry/rebase
する経路を持たなかった。一方 `ImportManifest` には import id、
pin、target、reserved ids、expected project revision、digest、
stage、publish evidence が残っている。不足していたのは、その
manifest を単一 import について厳密に検証して recovery intent
へ戻す library boundary と、その intent を既存 job pipeline に
明示 target で投入する経路である。

## Implementation

### Changes

- `crates/synvelis-library/src/import.rs`:
  `ImportRecovery`・`ImportRecoveryError`・
  `read_import_recovery(store, import_id)` を追加した。reader は
  manifest を 1 件だけ読み、format version、embedded import id、
  target/reserved clip id、stage と digest/byte length、publish
  evidence に加えて、pin が客観的に検査できる関係
  （`digest_hint`・`ContentHash` proof と measured digest、
  `expected_size` と byte length）を検証する。`object_identity`
  は provider-opaque であり、sha256 形でも content digest へ
  再解釈しない。live fetch では pin・`FetchClaims`・
  `FetchReceipt` の object identity の byte-for-byte equality
  だけを強制する。manifest serde は unknown field を fail-closed
  に拒否し、additive な layout 変更は `format_version` を上げる
  契約にする。missing/corrupt/foreign-id/unknown-format/IO は
  別 typed error で、receipt や commit を合成しない。`ImportRecovery::intent()` は manifest の pin・
  target・expected revision をそのまま返し、pin も id も新規
  発行しない。`rebase_import` は manifest 読解をこの API に
  委譲し、検証済み manifest の `expected_project_revision` だけを
  書き換える。`import_verified` 自身も既存 manifest の消費境界で
  同じ strict validation を実行するため、caller-side precheck や
  direct replay が検証を迂回しない。commit 前には Published+
  resume でも content-addressed path を stat するだけでなく blob
  bytes を再読し、digest と byte length を再検証する。already
  applied replay でも reuse receipt を出す前に同じ blob byte
  verification を行い、blob が無ければ staged bytes から repair
  して再検証し、bitrot は typed failure にする。materialization・
  durability・directory-sync evidence が無い receipt を default
  `Reused` や空文字で捏造しない。`AppliedImport` は schema v18
  で `commit_revision: Option<u64>` を記録し、reuse receipt は
  recorded revision だけを報告する。pre-v18 row は migration で
  `None` になり、receipt revision も unknown/null であって、
  retry 時点の revision や manifest base revision + 1 を捏造
  しない。
- `crates/synvelis-workspace/src/library_ui.rs`:
  `LibraryAction::ImportRetry` に optional `import_id` を追加した。
  省略時は従来の pending-intent replay、指定時は strict manifest
  read に成功した import だけを pending intent として adopt する。
  `import.rebase` は pending intent が無い場合に explicit target
  の manifest intent を adopt できる。provider 解決を
  `provider_for(ProviderId)` に集約し、recovery は selected
  provider ではなく pin の provider id を引く。job 化前の
  `prepare_import_retry` も同じ adoption/provider 規則を使う。
  ledger には read-only の `is_in_flight` 判定を追加し、action
  layer が job を登録せずに overlap を拒否できるようにした。
- `crates/synvelis-app/src/ui_ops.rs`: explicit `import_id` を
  parse して deterministic ledger key `import:<tagged>` を作り、
  `prepare_import_retry` へ渡す。same-key in-flight は既存
  `LibraryJobBegin::InFlight` のまま dedup し、worker を二重に
  起こさない。`import.rebase` も同じ key が non-Done の間は
  `in-flight` で拒否し、worker が持つ古い in-memory manifest が
  受理済み rebase を上書きする race を防ぐ。`syn.library.imports`
  には additive な `recovery:{manifest_valid,targeted_retry,
  targeted_rebase,rebase_required,job_in_flight}` を投影する。
  single recoverable import の推測や implicit target 化はしない。
- `crates/synvelis-app/src/library_jobs.rs`: sv646 の
  `pending_commit` intent 再構成を `read_import_recovery` 経由に
  置き換え、app 側の manifest filename/format mirror を削除した。
  `Published` 未満または strict read に失敗する manifest は live
  commit-pending replay に使わず、receipt を捏造しない。
  commit-pending を含む restored job についても、resumability は
  sidecar の claim や lenient row presence ではなく import ごとの
  strict recovery read に成功した場合だけ true になる。corrupt/
  foreign/missing manifest は `Recoverable` や
  `Cancelled{resumable:true}` を主張しない。
- `crates/synvelis-app/tests/sv89_manifest_recovery.rs`:
  restart を store/session reassembly で再現する headless
  acceptance 11 件に拡張した。`tests/common/library.rs` の
  `FakeProvider` に pin/open counter を追加し、retry が新しい pin
  を mint しないことと、verify 後 retry が source stream を
  やり直さないことを観測できるようにした。in-flight rebase
  rejection、corrupt manifest を持つ restored non-commit/
  commit-pending job、unrelated edit 後の reused receipt revision
  を固定する。`sv646_pending_commit_replay.rs` の missing/corrupt
  commit-pending case も strict resumability に合わせ、sidecar
  claim だけでは `recoverable` にしない terminal を固定する。
- `docs/test-specs/alib-05-browser-import-ux.md`: 旧来の
  pending-only 記述を targeted recovery lane で補正し、strict
  read、explicit target、no-repin、provider 解決、dedup、race
  rejection、restore resumability、already-applied reuse、typed
  failure、actionability metadata を追記した。

### 設計判断と却下案

- **manifest が唯一の recovery authority**: sidecar や ViewSpec
  state に intent を複製すると、save タイミングや projection
  だけの古い値が第二の真実になる。manifest は import pipeline
  自体が crash recovery に使う durable record なので、strict
  reader も library に置く。app は manifest layout を再実装しない。
- **strict read は lenient inspection と分離**:
  `inspect_imports` は corrupt/unknown manifest も recovery 調査用
  に row を残す既存の lenient surface である。これを strict に
  すると可視性を失うため、実行可能な recovery intent の採用だけを
  新 API に分けた。inspect は行を出し、actionability metadata が
  strict read 可否を示す。
- **`import_id` は optional のまま**: 既存の same-process
  `import.retry` wire を破壊しない。ただし restart 後の回復は
  explicit target のみで、projection が単一 recoverable import を
  推測して action に埋め込むことはしない。既存 ViewSpec の
  generic retry button は legacy untargeted action として残し、
  実行可能性 target を推測補完しない。wire contract を pin
  できる actionability metadata は `syn.library.imports` の
  per-row `recovery` object に限定し、consumer はその explicit
  `import_id` を action へ渡す。ViewSpec executable-only
  hardening は別 slice のままとする。
- **bare model は ledger authority ではない**:
  `LibraryViewModel::apply` は ledger を参照できないため、direct
  model application は in-flight rebase rejection を単独では強制
  しない。生産経路では `synvelis-app` の op boundary
  が同 key non-Done を拒否してから dispatch し、direct model API
  は test または同等の exclusion を持つ caller に限定する。
- **byte verification の cost は隠さない**: commit/reuse receipt
  の前に blob を再読するため、retry/commit 1 回ごとに O(blob
  size) の read cost が残る。missing blob repair 後も destination
  を再読する。stat-only の短絡は integrity boundary を満たさない
  ため採用しない。
- **worker auto-resume はしない**: sv643/sv646 の境界どおり、
  process を越えられるのは durable state と typed terminal だけ。
  ユーザーが explicit retry したときだけ新しい worker を起こす。
- **already-applied は専用の成功扱いにしない**: project registry
  が冪等性 authority なので、targeted retry も通常の
  `import_verified` に入れ、same-id/same-content replay の
  `reused:true` だけを返す。rebase は applied import に対して
  従来どおり失敗させ、manifest を書き換えない。reuse receipt の
  revision は schema v18 の `AppliedImport.commit_revision` に
  記録された値だけを使う。legacy row では unknown を表し、
  現在の live revision や manifest base revision + 1 を元の
  commit revision と偽らない。
- **pin から検査できない改ざんは証明しない**: strict validation
  が拒否できるのは、pin が digest・size evidence を持ち、
  manifest 内部で矛盾する場合である。`object_identity` は
  provider-opaque のため digest evidence に数えない。pin が
  content digest を提供しない provider では、manifest 全体を
  矛盾なく書き換えた攻撃を区別する材料がない。この場合でも
  pipeline は参照先 blob bytes が manifest digest/byte length と
  一致することを commit/reuse 前に再検証するが、manifest 自体の
  真正性までは主張しない。

## Verification

library 層は strict read の valid/invalid round-trip に加え、
pin digest/size mismatch、first-import object identity mismatch、
valid blob への digest 差替え、Published blob bitrot、committed
staging GC 後の manifestless reuse/repair/bitrot、pre-v18
`AppliedImport` migration、unrelated edit 後の reused revision を
`tests/import.rs` / `tests/import_recovery.rs` で固定する。app 層は
`sv89_manifest_recovery.rs` の 11 test が、publish 中断、sidecar
欠落、stale revision からの targeted rebase+retry、restored
resumable cancel、invalid manifest taxonomy、missing provider
no-fallback、same-key in-flight dedup、in-flight rebase race、
corrupt manifest を持つ restored non-commit/commit-pending job、
already-applied reuse を headless に固定する。canonical lane と Pass 数の正本は
`evidence/sv89/verification.md`、受入行写像は
`evidence/sv89/acceptance-ledger.md` を参照。

## Deferred / Out of scope

- 実 process kill、実 OS window/GUI、実 provider/network/
  credential、v5 real-data — synvelis#114/#91/#86。
- queued/running/cancel-requested worker の auto-resume。
- `ImportIdConflict`/`SourceChanged` に対する「import as new id /
  new pin」の製品判断。
- runtime 汎用 `job.cancel` wire からの library cancel。
- `run-app-native`/`sv_os_real` interactive lane — Coordinator
  gate のまま NotRun。
