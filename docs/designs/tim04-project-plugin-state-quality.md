---
id: "DESIGN-TIM04ProjectPluginStateQuality128"
type: "design"
status: "active"
title: "TIM-04 project plugin-state quality matrix design"
created: "2026-12-05"
updated: "2026-12-05"
owners: ["scarecrow173"]
relations:
  implements: ["docs/specs/tim04-project-plugin-state-quality.md"]
  related:
    - "docs/designs/tim-04-plugin-state-snapshot-consistency-design.md"
    - "docs/designs/tim-04-restore-admission.md"
    - "docs/designs/tim-04-vcs-history-manifest-correlation.md"
---

# TIM-04 project plugin-state quality matrix design

## 設計判断

matrix の fault injection は deterministic な headless seam に限定する。plugin-port crash/timeout/permission は typed failure injection、store permission は operation denial injection、blob corruption は content digest mismatch、missing は bytes 不在として扱う。実 OS permission、実 process crash、timer-dependent timeout、real ABI fixture capability の証拠へ転用しない。

## Strict restore の blob integrity preflight

baseline design では Standard restore が record ごとに blob を読み、digest mismatch を per-record `Corrupt` として扱う。この conditional semantics は維持する。一方 Strict restore は exact/fail-closed を要求する policy なので、既知の corrupt/missing blob を含む manifest で一部 plugin だけを mutate してはならない。

この責務は `crates/synvelis-project/src/plugin_state.rs` の `PluginStateSession::restore_with_policy` に置く。Strict admission は quality、live coverage、duplicate record、count consistency、stable binding identityの評価に加え、最初の `PluginStatePort::restore` 前に全 captured blob を読み、sha256 digest を照合する。blob integrity failure は他の admission failure と同じ `RestoreAdmissionRejected` へ集約する。digest mismatch は `PluginStateRestoreAdmissionFailure::BlobCorrupt`、blob 不在は `BlobMissing` として集約し、`RestoreAdmissionRejected` で返す。`BlobRead` permission denial などの store error は admission failure に潰さず、typed `PluginStateError::Store` のまま返す。

preflight で検証した bytes は digest をキーにした局所 cache へ保持し、後続 restore はその bytes だけを port へ渡す。cache 不在を空 bytes や成功へ偽造せず fail-closed `Missing` とする。identity admission は bytes 使用境界でも再評価し、volatile `host_runtime_instance`/`graph_generation` ではなく stable descriptor/version/capability revision を使う既存契約を変えない。manifest schema、`PLUGIN_STATE_SCHEMA_VERSION`、canonical recipe shape、HEAD/readback/publish atomicity は変更しない。

## Matrix oracle の構造

`crates/synvelis-project/tests/plugin_state.rs` は個別 example を増やすのではなく、case を生成する入力 enum と assertion helper で観測する。save matrix は capture quality/typed failure × Standard/Strict を回し、manifest/receipt/summary/store 集合/port 呼出しを検証する。restore matrixは valid control、plugin-port fault、blob corruption/missing、store read denialを型別に検証する。Strict blob integrity matrixは corrupt/missing blob が plugin mutation 前の admission failureになることを検証し、Standard が per-record outcome を維持することを対照にする。

test helper は観測と組立てを行う。save matrix の期待値は独立に列挙した oracle table であり、production の quality rule を期待値生成へそのまま再利用して自己参照しない。domain rule の追加・変更は `src/plugin_state.rs` に限定する。

## Undo/History/Copy Restore

baseline の Risks and Trade-offs に従い、project undo/redo は plugin state を暗黙に再 capture/restore しない。project-side の保証は immutable evidence の保存である。test は `ProjectController` の undo/redo/history snapshot 前後で、plugin-state HEAD、manifest 集合、blob 集合、manifest bytes、entries、port 呼出しが不変であることを観測する。

copy restore oracle は immutable store copy が独立していることを確認し、copy 先で digest/bytes/manifest bytes/quality/failure kind/Strict/Standard 判定が維持されることを見る。copy 先 blob を壊した場合は Strict が `BlobCorrupt`/`BlobMissing` admission failure、Standard が per-record `Corrupt`/`Missing` を返し、壊れた bytes は port へ届かない。HEAD advance 後の旧 manifest readability は既存 immutable manifest 契約として検証する。mutable HEAD を historical evidence と混同しない。

## 対象外

production Undo/History UI、composition-root wiring、`restore_as_copy` 本体、render/player/app seam、offline render、GUI、real ABI、OS permission/ACL probe、RT callback からの filesystem IO、外部依存・内部 dependency edge 追加は行わない。plugin-originated permission denial を実 ABI で測るには ruviform fixture capability が必要であり、本 slice の headless matrix はその証拠ではない。
