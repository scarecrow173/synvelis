---
id: "DESIGN-Sv128Tim04UndoHistoryPluginState01"
type: "design"
status: "approved"
title: "sv128 TIM-04 undo/history plugin-state semantics 設計"
created: "2026-12-06"
updated: "2026-12-06"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/128"
  depends-on:
    - "docs/designs/tim04-save-path-wiring.md"
    - "docs/designs/tim-04-vcs-history-manifest-correlation.md"
---

# sv128 TIM-04 undo/history plugin-state semantics design

## 目的と決裁状態

本書は、undo、redo、history navigation、VCS/merge/copy 系の project content restoration で、project content 上は同じ stable identity を持つ plugin instance が削除後に再生成される場合の plugin-state semantics を定める。対象は設計だけであり、実装、wire/API shape、UX、schema migration、real ABI evidence は含めない。

本書はユーザー決裁を反映した approved design である。採用決定は Option B（admission-based conditional re-apply）であり、project content undo の成功と runtime plugin-state restoration は別々の正直な保証として扱う。re-apply は証拠モデルの必要証拠と policy 固有証拠がそろった場合にだけ行い、そろわない場合は typed loss receipt を返す。external dependency evidence requirement は restoration-contract follow-up concern、schema v1 ordering migration は compatibility-implementation follow-up concern として、それぞれ独立 slice で扱う。

## 適用範囲と事件の区別

対象事件は二種類に分ける。

1. **parameter edit の undo**。plugin instance を削除せず、project 内の parameter/control data だけを戻す操作である。runtime instance が残る限り、plugin-state snapshot の re-apply 問題ではない。graph rebuild で instance が作り直された場合だけ、次の recreation 事件として扱う。
2. **plugin instance recreation を伴う restoration**。processor 削除の undo/redo、history navigation、VCS restore as copy、merge result の apply、Creative Branch/Adopt、Gateway 経由の project mutation で、同じ `ProcessorId` と persisted `PluginInstanceId` を持つ processor が project content へ戻り、runtime plugin instance が新たに connect される操作である。

project content が同じ stable identity を持つことと、runtime instance が同一であることは別の事実である。`PluginInstanceId` は save→reload と engine restart をまたぐ persisted identity であり、host handle、runtime instance、graph generation の同一性ではない。

## 既存契約

設計の前提となる現行契約は次のとおりである。

- PR #883 / `docs/designs/tim04-save-path-wiring.md` は、undo/redo/history navigation で削除済み plugin instance を再生成しても、保存済み state を暗黙に再適用しないことを固定した。証明がない限り state loss を隠して `Restored` と表示しない。本書の conditional re-apply は、この既定を弱めるのではなく、明示的な admission evidence がそろった場合にだけ後続 implementation が使える選択肢を定義する。
- `crates/synvelis-project/src/controller.rs` の undo/redo は project content snapshot を戻すが、live revision は前進する。undo/redo は runtime plugin state を扱わず、失敗しない content operation である。
- `crates/synvelis-workspace/src/session.rs` は undo/redo 成功時に committed revision を engine へ通知し、graph rebuild の契機になる。project content restoration と runtime instance recreation は同じ通知に含まれていても、保証は別である。
- `crates/synvelis-app/src/composition.rs` の `restore_plugin_state_quiesced` は、active generation endpoint を確認し、stop/deactivate/restore/parameter re-enumeration/activate/start を control plane で行う seam である。production undo path には接続されていない。
- `crates/synvelis-project/src/plugin_state.rs` の Strict restore admission は、quality、coverage、duplicate、count、stable authored identity、blob integrity を restore 前に検査する。`host_runtime_instance` と `graph_generation` は volatile として照合しない。
- `docs/designs/tim-04-vcs-history-manifest-correlation.md` は、VCS bytes から saved HEAD 名を導けないため head-insensitive matching を採用する。schema v1 には同一 revision 内 ordering key がなく、複数一致は fail-closed ambiguity である。
- project open/new 後の project-switch engine re-attach、boot/attach-time plugin-state restore-at-attach production implementation slice は、本設計時点で独立 Issue 番号を確認できない。後続 implementation は、この summary の slice が engine re-attach と attach-time restore の production 前提を担うものとして扱う。

## 事実の分離

receipt と UX は次の事実を混同しない。

| 事実 | 意味 | 混同してはいけないもの |
| --- | --- | --- |
| project content restored | controller が project content snapshot を適用し、live revision が前進した | plugin runtime state の復元 |
| instance recreated | engine/graph が processor に対応する runtime instance を connect した | project 上の stable identity の継続 |
| saved state re-applied | manifest/blob の bytes が admission を通り、plugin restore hook が成功した | capture 時点と bit 同一の音響状態 |
| parameter authority current | restore 後の parameter re-enumeration が成功し、新しい capability generation が有効になった | project parameter edit の undo 成功 |
| RT active | routing generation が RT 側で active になった | save 完了、plugin-state exact |
| save completed | project snapshot/sidecar/project file が保存された | plugin state が exact に保存・復元された |

`BestEffort` から `BitExact`、`Exact`、`Restored` を主張しない。`Restored` は port への bytes 適用が成功した事実だけを表し、外部 asset、非決定入力、host runtime 差異まで保証しない。

## 設計選択肢

| 選択肢 | 内容 | 利点 | 欠点・失敗時の挙動 | 既存契約との整合 |
| --- | --- | --- | --- | --- |
| A. recreation 後は常に re-apply しない | PR #883 の既定を恒久化する。recreated instance は初期状態のままにし、loss receipt だけを出す | 実装が単純で、誤った state を別 plugin へ適用する危険がない。honest loss を保ちやすい | undo が plugin state を戻さないため、ユーザーが期待する編集操作の可逆性を満たさない。Issue #128 の Undo/History/Copy Restore で品質維持する受入条件に近づかない | 現行既定と一致するが、後続の実装価値を閉じる |
| B. admission 付き conditional re-apply | stable identity、一意な manifest correlation、blob integrity、quiescence、parameter re-enumeration を満たす場合だけ re-apply する。満たさない場合は content restoration を成功とし、typed loss receipt を出す | PR #883 の「暗黙に再適用しない」を保ったまま、証明できる場合だけ状態継続を提供できる。Strict/Standard の差を receipt で表せる | 実装範囲が増える。runtime recreation の検出、history provenance、quiesced restore、receipt 集約が必要。条件を満たさない場合は state loss が残る | 現行既定と矛盾しない。re-apply は implicit default ではなく explicit admission result になる |
| C. state を戻せなければ undo 全体を rollback する | runtime re-apply が失敗したら project content undo も失敗へ巻き戻す | ユーザーには atomic undo に見える | plugin restore は副作用を持ち、一部成功した plugin mutation を確実に巻き戻せない。rollback 自体が失敗すると content/runtime の不一致を増やす。controller の content-only undo を runtime atomicity へ拡張する必要がある | 現行 controller/session の責務分離と衝突する。atomic に見せて実際には partial runtime mutation を隠す危険がある |
| D. schema migration 完了まで re-apply しない | ordering key、stable instance id、external dependency closure を manifest schema へ入れてから実装する | 長期的な証拠力は高い。manifest 単体で identity/dependency を検査しやすい | schema v1 と project schema の migration、互換性、copy restore 更新が必要で、undo semantics の確定が遅れる。本 slice の non-goal に反する | 既存 schema v1 の fail-closed 制限を先に解消する案であり、本 slice では採用しない |

採用案は **B** である。理由は、project content undo の atomicity と plugin runtime state の再現性を別保証として正直に表せるためである。C は atomicity の外観を優先するが、plugin の副作用を取り消せないため、失敗時に弱い保証を強く見せる。D は schema migration を undo semantics の前提にするため採用しない。ただし schema v1 ordering migration 自体は compatibility-implementation follow-up concern として別 slice で扱う方向が採用された。

external dependency evidence requirement は Strict policy で要求する方向が採用された。この条件は undo/history 固有の問題ではなく、restore admission contract design/evolution が所有する restoration-contract follow-up concern である。undo/history continuity はその contract を消費するだけであり、本書は contract schema や保存形式を変更しない。

## re-apply admission の証拠モデル

re-apply は単一条件では許可しない。必要証拠がそろい、policy 固有の品質条件を満たした場合にだけ許可する。各条件を次の三類に分ける。

- **必要証拠**: 欠けた場合はどの policy でも re-apply しない。
- **Strict 必要証拠**: Strict では欠けた場合に fail-closed、Standard では conditional continuation を許可するが receipt で downgrade/uncertainty を示す。
- **補助証拠**: 判断を強めるが、単独では re-apply を許可しない。

| 条件 | 分類 | 判定 |
| --- | --- | --- |
| restoration event が undo/redo/history/VCS/merge/copy のどれかを typed に識別できる | 必要証拠 | 不明な event source では receipt を作れないため不許可 |
| project content 上の `ProcessorId` と persisted `PluginInstanceId` が restoration 後に存在し、recreated runtime instance に結び付く | 必要証拠 | processor identity を保存できない場合は不許可 |
| capture 時点の stable instance witness と restoration 後の `PluginInstanceId`/`ProcessorId` が一致する | 必要証拠 | schema v1 manifest は `PluginInstanceId` を持たないため、相関付いた historical project snapshot または history provenance を witness に使う。witness がない場合は不許可 |
| captured binding と現在 project binding、live `PluginStatePort::describe` の descriptor/version/capability revision が一致する | 必要証拠 | 既存 restore admission と同じ stable authored identity 条件。不一致は `NeedsRebind` 系の loss |
| manifest が一意に選択できる | 必要証拠 | no-match、複数一致、ordering ambiguity、correlation metadata 不在は不許可 |
| manifest name/bytes/schema と blob digest/bytes が検証できる | 必要証拠 | parse failure、unsupported schema、missing/corrupt blob は不許可 |
| restore 実行時に active endpoint/generation が確認でき、audio driver quiescence と stop/deactivate/restore/re-enumerate/activate/start の atomic sequence を control plane で実行できる | 必要証拠 | stale endpoint、reattach 未完了、quiescence を証明できない場合は不許可。RT callback から実行しない |
| restore 後の parameter re-enumeration が成功し、parameter authority が新しい generation で current になる | 必要証拠 | invalidated/unsupported/unknown、scan failure、capability mismatch は不許可または typed loss |
| capture quality が全対象 record で `Coordinated`/`Quiescent` であり、coverage/count/duplicate が Strict restore admission を通る | Strict 必要証拠 | Strict では `BestEffort`/`Unsupported`/`Failed`、missing coverage を reject。Standard では `BestEffort` blob の conditional apply を許可できるが exact と表示しない |
| external asset/preset/sample dependency が pinned、または plugin state が self-contained である証拠がある | Strict 必要証拠 | Strict では unpinned/unknown を fail-closed。Standard では re-apply を許可してもよいが `external_dependency_unpinned` または `external_dependency_unknown` を receipt に残す |
| capture generation、host runtime instance、project content digest、source copy lineage、state hash/PCM oracle | 補助証拠 | 監査と切り分けに使う。volatile identity や音響一致の単独証拠として re-apply を許可しない |

「十分条件」は個々の条件ではなく、必要証拠と policy 固有証拠の全部がそろった合成状態だけである。特に stable descriptor/version/capability revision の一致は必要だが十分ではない。manifest revision/head correlation、blob integrity、quiescence、parameter re-enumeration を欠いたまま re-apply を許可しない。

## Undo/redo/history の correlation

undo/redo は live revision を前進させるため、restoration 後の新しい live revision と capture manifest の `project_revision` を直接比較してはいけない。例えば revision 20 で保存した state を持つ content へ undo で戻っても、undo 後の live revision は 21 以降になる。この新 revision は capture 時点ではなく、undo event 時点を表す。

現行 controller の undo/redo stack は `Project` snapshot だけを保持し、各 snapshot がどの live revision/saved head に対応したかを保持しない。content equality から revision を推測すると、同じ content が複数 revision に現れた場合や watermark 差だけがある場合に誤る。したがって現行 data model のままでは undo/redo re-apply を許可しない。

後続 implementation は、project schema を変えずに session/history metadata へ少なくとも次を保持する必要がある。

- 各 history entry が表す content revision。
- その content が saved snapshot に対応する場合の saved head。
- capture/publish済み plugin-state manifest との一意な相関、または未保存・未 capture の事実。
- canonical content digest（補助証拠）。

この metadata がない、複数 candidate がある、同一 revision 内の save ordering を区別できない場合は fail-closed とする。schema v1 に ordering key がない制限は、undo/history でも隠さない。ordering migration は採用案 B の前提にしない。複数一致を失敗として扱える限り schema v1 のまま実装でき、ordering migration は compatibility-implementation follow-up concern として独立に扱う。

parameter-only undo では runtime recreation が発生しなければ manifest selection を行わない。recreation が発生した場合だけ、上記の history provenance を使って再生成後 state continuity を判定する。

## VCS/merge/copy restoration の correlation

VCS/merge/copy 系では、既存の copy restore correlation を越える推測をしない。VCS bytes から saved HEAD 名は導けないため、VCS snapshot では owning `project_id` と source envelope revision に一致する immutable manifest を数え、1件だけを選択する。複数一致は ordering を推測せず fail-closed ambiguity とする。

copy restore は新しい `ProjectId` を持つ independent project を作る。copied manifest は source project で capture された provenance evidence であり、manifest `project_id` が destination project の所有を示すものではない。runtime re-apply の可否は、manifest の project ownership ではなく、destination project content に保存された `ProcessorId`/`PluginInstanceId`、authored plugin identity、blob integrity、quiescence、parameter re-enumeration で判定する。copy manifest を verbatim copy した事実は、runtime state restored を意味しない。

merge apply は複数の親状態を持ち得るため、undo/history より correlation が弱い。後続 implementation は merge input provenance と selected snapshot revision を receipt に記録し、一意な manifest を選べない場合は re-apply しない。synvelis#231 の VCS write/3-way merge、synvelis#288 の Creative Branch/Adopt、synvelis#122 の Strip/Send Host Parameter authority、synvelis#46 の AI/Gateway surface は、同じ loss/re-apply receipt semantics を消費し得る境界である。本書はこれらの Issue 本体を実装しない。

## re-apply を禁止する条件

次のいずれかでは re-apply しない。黙った fallback、空 state の成功扱い、別 revision の state の近似適用、empty blob の合成を禁止する。

- plugin が missing、crashed、timeout、permission denied、unavailable。
- descriptor/version/capability revision が captured/project/live のどれかで不一致。
- `ProcessorId` または persisted `PluginInstanceId` の witness がない、または一致しない。
- manifest が存在しない、複数一致する、同一 revision 内 ordering を区別できない、head/revision correlation metadata がない。
- manifest/blob が欠損している、digest mismatch、unsupported schema、content-derived name mismatch。
- engine re-attach が完了していない、endpoint が stale、active generation を証明できない。
- quiescence/atomicity を証明できない。restore sequence の途中失敗を成功へ巻き取らない。
- parameter re-enumeration が失敗する、invalidated/unsupported/unknown のまま、capability generation が更新されない。
- Strict で quality/coverage/count/duplicate/identity/blob admission を満たさない。
- Strict で external asset/preset/sample dependency が unpinned/unknown。
- save-time outcome が `Unsupported` または blob-less `Failed` で、適用できる bytes がない。

Standard でも、identity、blob integrity、stable instance witness、quiescence、parameter re-enumeration の必要証拠は緩めない。Standard が緩めるのは capture quality と external dependency の確度だけであり、その場合でも receipt は conditional であり exact を主張しない。

## undo atomicity の意味

project content undo の atomicity は、single writer、validation-before-mutation、one undo entry、live revision advance の範囲である。plugin runtime state の再現性は、この atomicity に含まれない。

runtime re-apply が失敗した場合の選択肢は次の二つである。

| 方式 | 失敗時の挙動 | 評価 |
| --- | --- | --- |
| undo 全体を rollback する | content restoration を取り消し、undo failure にする | plugin restore の副作用を確実に取り消せない。rollback が成功したように見せると、content/runtime の不整合を隠す |
| content は成功とし、state loss receipt を返す | project content restored、instance recreated、state re-apply failed/not attempted を別 fact として返す | 保証の境界が正直である。ユーザーは content undo の効果を失わず、state loss を recovery action へ進められる |

採用案 B は後者である。Strict は re-apply admission を fail-closed にするが、content undo 自体を runtime state 失敗で巻き戻す意味にはしない。Strict の fail-closed は「degraded state を黙って適用しない」ことであり、「project content undo を runtime atomicity へ偽装する」ことではない。

## receipt semantics

receipt は三層の責務に分ける。

1. project/workspace は project content restoration の outcome、revision、event kind、history/merge/copy provenance を記録する。
2. app/composition は runtime graph rebuild、instance recreation、endpoint availability、quiesced restore、parameter re-enumeration、plugin port outcome を記録する。
3. plugin-state continuity orchestration は両者を合成し、保存 state が適用されなかった typed reason または re-apply の根拠条件を一つの logical receipt にする。

本 slice では wire/API shape を確定しない。必要な情報モデルだけを定める。

| field 群 | 必須内容 |
| --- | --- |
| event | kind（undo/redo/history/vcs-copy/merge/branch-adopt/gateway）、operation id、before/after live revision、source locatorまたは history provenance |
| content | applied/no-op/failed、restored project revision correlation、saved head があればその名前、content digest（補助） |
| runtime | graph rebuild/notified、instance recreation per processor、endpoint generation、re-attach pending/failed、RT active の独立事実 |
| manifest | selection outcome（not-required/selected/missing/ambiguous/not-attempted）、manifest name/digest、correlation evidence、ordering ambiguity detail |
| per-instance admission | processor id、stable plugin instance id、descriptor/version/capability revision の一致結果、blob integrity、quiescence evidence、external dependency evidence |
| outcome | re-applied/not-applied/failed/unsupported/not-captured、parameter re-enumeration outcome、plugin restore outcome、loss reason |
| policy | Strict/Standard、conditional continuation の有無、BitExact/Exact を主張しない明示的な品質 |

loss reason は typed enum とする。少なくとも `plugin_missing`、`identity_mismatch`、`stable_instance_witness_missing`、`manifest_missing`、`manifest_ambiguous`、`ordering_ambiguous`、`blob_missing`、`blob_corrupt`、`atomicity_unproven`、`reattach_pending`、`parameter_reenumeration_failed`、`external_dependency_unpinned`、`quality_below_policy`、`restore_failed` を表せる必要がある。

surface 方針は次のとおりである。

- session/history surface は undo/redo/history entry の receipt reference を保持する。
- wire/API は additive に typed outcome を返し、boolean success へ潰さない。
- UX/history は state loss を warning として表示し、`Restored` と誤表示しない。
- VCS/copy evidence は manifest/blob の verbatim copy report と runtime continuity receipt を分ける。
- Gateway/AI surface は receipt をそのまま伝え、権限付き操作だからといって loss を成功へ書き換えない。

## Strict/Standard policy

Strict は exact-eligible な capture quality、全 live processor coverage、一意な identity、stable instance witness、blob integrity、quiescence、parameter re-enumeration、external dependency pinned/self-contained evidence を要求する。どれか欠ければ re-apply しない。restore admission rejection は plugin mutation 前に起きるため、partial mutation を作らない。admission 後の port failure は typed restore failure として返す。

Standard は conditional continuation を許可する。`BestEffort` capture、external dependency unknown/unpinned を理由に自動停止はしないが、receipt に downgrade reason を残す。`Unsupported` や blob-less `Failed` には bytes がないため apply できない。BestEffort から BitExact/Exact を主張しない既存原則を維持する。

production wire が現在 parameterless で `Standard` 固定である点は save path と同じである。undo/history restore policy を user-facing に公開するかは後続 slice の決裁事項であり、本書は確定しない。

## 採用済み follow-up concern

次の二件は採用方向が決まったが、undo/history semantics 本体とは責務を分ける。本 slice では実装しない。

| concern | 採用方向 | 責務境界 | follow-up slice candidate |
| --- | --- | --- | --- |
| external dependency evidence requirement in Strict policy | Strict では external asset/preset/sample dependency が pinned、または plugin state が self-contained である証拠を要求する。unknown/unpinned は Strict fail-closed とする | restoration-contract concern。restore admission contract design/evolution が evidence 表現、provenance、Standard conditional receipt の意味を所有する。undo/history は consumer に留まる | Strict/Standard restore admission contract evolution。`TIM04-RC-E01`: unknown/unpinned dependency の Strict reject。`TIM04-RC-E02`: Standard conditional continuation が downgrade receipt を残す |
| schema v1 ordering migration | manifest schema evolution/migration を別 slice で扱う。undo semantics は schema v1 の複数一致を引き続き fail-closed ambiguity とし、migration を前提にしない | compatibility-implementation concern。manifest schema compatibility、migration、reader/writer 両側の互換性が所有する。undo/history semantics から独立 | ordering key schema migration。`TIM04-CM-O01`: schema v1 複数一致の fail-closed 非回帰。`TIM04-CM-O02`: migrated ordering key による一意選択 |

## 後続 implementation slices と oracle 案

| slice | 前提 | oracle/case ID 案 |
| --- | --- | --- |
| project-switch engine re-attach / restore-at-attach | project open/new 後に active generation endpoint と capture composition を再構成できること。boot/attach-time restore-at-attach production implementation slice（独立 Issue 番号は未確認） | `TIM04-UH-B00`: open/new 後に endpoint rebind と re-attach receipt が出る |
| production undo/history metadata | session/history entry が content revision/saved head/manifest correlation を保持する | `TIM04-UH-D01`: parameter-only undo で recreation なし。`TIM04-UH-D02`: recreation + Strict admission pass で re-apply。`TIM04-UH-D03`: identity mismatch で no apply |
| restore execution | `restore_plugin_state_quiesced` を production undo path へ接続し、quiescence/atomicity receipt を返す | `TIM04-UH-D04`: ambiguous manifest で fail-closed。`TIM04-UH-D05`: blob corrupt/missing で no apply。`TIM04-UH-D08`: re-enumeration failure |
| policy surface | Strict/Standard を operation input または session policy として明示する | `TIM04-UH-D06`: BestEffort が Strict reject/Standard conditional。`TIM04-UH-D07`: external dependency unpinned が Strict reject/Standard conditional |
| VCS/copy restore execution | 既存 verbatim copy selection を維持し、runtime continuity receipt を別に出す | `TIM04-UH-V01`: committed snapshot から一意 manifest。`TIM04-UH-V02`: 同一 revision 複数 manifest で ambiguity |
| wire/API | continuity receipt を additive に公開する | `TIM04-UH-W01`: wire が content success/state loss を分離する |
| UX/history surface | history entry と警告表示を receipt へ接続する | `TIM04-UH-U01`: state loss が `Restored` と表示されない |
| Gateway/Branch/Adopt integration | synvelis#46/#231/#288/#122 が同じ receipt vocabulary を使う | `TIM04-UH-G01`: gateway が honest loss を偽装しない |
| real ABI/EXT-L3 evidence | RF #630 VST3/CLAP test plugin、本番 host、独立 PCM/state hash oracle | `TIM04-UH-R01`: VST3/CLAP recreation re-apply後の state hash/PCM一致。BestEffortでは BitExact を主張しない |

これらは本 slice では実装しない。`TIM04-RCP-01` の offline recipe evidence とは別に、undo/history continuity receipt が必要である。

## 本設計が主張しない範囲

- Issue #128 全体の close、Windows Virtual-first 製品受入、仮想優先の置換 DoD の最終完了。
- 実装コード、spec/test-spec、wire/API、UI、plugin host、restore engine、composition root、production undo/history implementation、VCS/copy restore execution、real ABI/offline render lane。
- `PluginStateManifest` schema version、Project schema、canonical render recipe shape、RT callback/state-save filesystem IO の変更。
- external dependency evidence requirement の restoration-contract design/evolution 本体。Strict policy で要求する方向は採用済みだが、本 slice では contract schema/implementation を変更しない。
- schema v1 ordering migration の migration design/implementation 本体。採用方向は compatibility-implementation follow-up として記録するが、本 slice では実装しない。
- docs index の更新。docs index は Coordinator が統合時に整備する。
- synvelis#46/#122/#231/#288/#296 など関連 Issue 本体の実装。
