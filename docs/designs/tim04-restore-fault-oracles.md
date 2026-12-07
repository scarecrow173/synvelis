---
id: "DESIGN-Sv128Tim04RestoreFaultOracles01"
type: "design"
status: "approved"
title: "sv128 TIM-04 restore fault oracles design"
created: "2026-12-07"
updated: "2026-12-07"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/128"
  implements:
    - "docs/specs/tim04-restore-fault-oracles.md"
---

# sv128 TIM-04 restore fault oracles design

## 責務境界

restore planning と blob 分類の authoritative rule は `synvelis-project`、lifecycle execution と receipt aggregation の authoritative rule は `synvelis-app/src/composition.rs` に置く。本 slice は fault oracle と、その観測に必要な最小限の seamだけを追加する。endpoint absent、control generation mismatch、coverage mismatch、project-side binding failure、store failureを一つの語へ潰さない。

mock seamは unit test専用であり、mock型が存在すること自体は成功証拠にしない。production経路 integration testでは、test fixtureがcomposition入力へ明示的に渡す fault armだけを使う。環境変数や暗黙の本番分岐は導入しない。

## 1. Enumeration fault matrix

pinned ruviform `437aaa8ab81a23c92915573dcd56c50fbb817899` の `ParameterEnumerationStatus` は `Current`、`Invalidated`、`Unsupported`、`Unknown` だけを持つ。`Failed` variantは存在しない。したがって receipt側 `ProjectEngineStateRestoreParameterEnumeration::Failed` は、ruviform statusを捏造した場合ではなく、control surfaceの `reenumerate_parameters` が `Unsupported` 以外の `Err` を返した lifecycle failureだけを意味する。

| case | mock/control surfaceの実入力 | byte application | lifecycle | record receipt | top-level |
| --- | --- | --- | --- | --- | --- |
| positive control | `Current`（`ParameterGenerationTracker` が実 publicationした status） | 適用される | completed | `applied` + `current` | `restored` / `applied` |
| `Invalidated` | trackerが publication後に `invalidate_structural` した実 status | 適用される | completed | `applied` + `invalidated` | `degraded` / `degraded` |
| `Unknown` | tracker初期状態の実 status | 適用される | completed | `applied` + `unknown` | `degraded` / `degraded` |
| `Unsupported` 非回帰 | `Unsupported` | 適用される | completed | `applied` + `unsupported` | `degraded` / `degraded` |
| re-enumerate Err | `Some(Err(HostError::PluginFailed))` | 適用済み | `reenumerate_parameters` で停止 | `failed` + enumeration `failed` | `failed` / `failed` |

`None` は endpoint/control surface unavailableを意味する別 faultであり、本 oracleの主成功条件にしない。re-enumerate Errでは byte restoreと notice drainまでは進み、activate/startへ進まないことを independent lifecycle logで示す。

## 2. Coverage-gap-only rule

coverage-only oracleの対象 variantは `PluginStateCoverageIssue::EndpointWithoutProjectProcessor` とする。この variantは、project側 processorには対応する endpointが存在する一方で、active generationが project外 processor名の endpointを余分に返した wiring mismatchである。endpoint absentや control generation mismatchではない。

production経路 testでは、test専用の thread-scoped extra processor fault armを composition直前に1件 armする。次の product compositionが同じ threadでその armを consumeし、executorは既存 endpointの有効な handleを借りて project外 processor名の synthetic endpointを coverage binding streamへ追加する。project内 processorの endpoint、manifest record、byte applicationは変えない。これにより、coverage mismatch以外の faultを混ぜずに coverage streamだけを観測する。

aggregation ruleは composition内の finalizer 1箇所に置く。

- coverage issueが0件なら現行 ruleを変えない。
- coverage issueがあり、全 executable recordが current enumerationで applyされた場合は `verdict=degraded`、`execution=degraded`、`failure_reason=coverage_mismatch` とする。
- endpoint absent、pre-execution skip、missing state、lifecycle failureが独立に存在する場合は、それらを coverageで上書きしない。top-levelは既存の優先順位を維持し、coverageは additive `failure_causes` に残る。
- coverage gapがある receiptを `restored` や空の成功へ昇格しない。

`coverage_issue_count` は件数、`coverage_issues` は実測 stream、`failure_causes` は processor単位の typed causeとして receiptへ保持する。

## 3. activate/start failure prefix

integration fixtureの test pluginは instance内に `restore_state_seen` markerを持つ。initial attachでは activate/startを成功させ、`restore_state` を通過した同じ instanceだけで faultを発火する。これにより initial captureや compose自体の失敗と restore phase failureを区別する。

成功順序は `stop_processing` → `deactivate` → `restore_state` → `enumerate_parameters` → `activate` → `start_processing` とする。activate failureでは independent logが `activate` で止まり `start_processing` を含まない。start failureでは `activate` まで進み `start_processing` で止まる。receiptはそれぞれ `lifecycle_stage=activate` / `start_processing`、`rollback=unavailable`、atomicity `non_atomic_rollback_unavailable`、top-level `failed` / `lifecycle_failed` を示す。receiptの stageだけを順序証拠にせず、test plugin自身の時系列 logを独立証拠にする。

## 4. Store read filesystem fault

`DirectoryPluginStateStore` の layoutは `<root>/manifests/ps-*.json`、`<root>/blobs/<hex>`、`<root>/HEAD` とする。OS非依存の faultとして、positive controlで blob bytesを読んだ後、blob fileを削除し、同じ pathへ directoryを作る。path自体は存在するが `fs::read` が fileとして読めないため、missing blobの `NotFound` ではなく実 filesystem read errorになる。

fault注入は3段階で観測する。最初に publish直後の `read_blob` が同じ bytesを返す。次に filesystem操作そのものが成功する。最後に `read_blob` または production restore planningが errorを返す。`ErrorKind` の OS差を exact kindへ固定せず、authoritative観測は `PluginStateRestoreOutcome::StoreFailed { operation: BlobRead, .. }`、missingとの区別、restore hook未到達とする。cleanupでは directory化した blob pathを削除する。

production経路では bundleの `<bundle>/plugin-state/blobs/<digest_hex>` へ同じ faultを入れる。per-record exact causeは `pre_execution` の `store_failed/blob_read`、top-levelは `store_failed` とする。fault前に faultなし restoreが成功した positive controlを同じ testで示す。

## 5. 非 vacuity基準

各 negative oracleは少なくとも1回 faultが発生したことを、receipt assertionの前に観測する。

- enumeration: mockへ供給した実 status/error、restore hookへ届いた bytes、receipt row。
- coverage: coverage issue stream、件数、byte application log、receipt verdict。
- activate/start: phase marker付き fault arm、independent lifecycle event sequence、receipt row。
- store filesystem fault: fault前read、directory化操作、fault後read errorまたは typed planning outcome、restore hook未到達。

positive controlがない、faultが発生しなかった、fault発生を確認する前に期待 receiptだけを見た testは不合格とする。skip/ignored/artifact absentを Passに数えない。

## 6. Evidence JSONL schema

evidence JSONLは1行1 objectとする。必須 keyは `event`、`case`、`verdict`、`lane`、`os`、`arch`、`synvelis_sha`、`observed`、`receipt`、`artifact_sha256` とする。`observed` には fault injection stream、restore hook bytes、lifecycle sequence、mock status/error、coverage issue stream、filesystem fault前後readの実測値を入れる。本 sliceで追加する additive keyは `fault_kind`、`positive_control`、`non_vacuity` とする。値は test出力または receipt JSONから機械抽出し、手作業の写し替えで捏造しない。

## 7. Raw lane artifact規約

canonical lane artifactは `evidence/sv128/verification-logs/tim04-restore-fault-oracles/` に置く。synvelisの `.gitignore` が `*.log` を無視するため、恒久証拠は capture時 raw outputと byte一致する `<lane>.log.txt`、exit integerを保持する `<lane>.exit` とする。ledger verdict、JSONL row、markdown記載、raw output SHA-256、`.exit` integer、OS/arch、開始/終了 HEADを機械照合する。

laneは artifact generation HEAD Xで実行する。evidence/docs-only commit後の final HEAD Yとは一致しないのが通常であるため、「final HEADで実行した」とは書かない。X、rows内 `synvelis_sha`、measurement HEAD、evidence/docs commit群、final HEAD、XからYまで measurement surface diffがゼロであることを確認した commandと結果を evidence markdownへ記録する。
