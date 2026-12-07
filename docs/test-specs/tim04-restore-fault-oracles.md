---
id: "TSPEC-Sv128Tim04RestoreFaultOracles01"
type: "test-spec"
status: "approved"
title: "sv128 TIM-04 restore fault oracles test spec"
created: "2026-12-07"
updated: "2026-12-07"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/128"
  verifies:
    - "docs/specs/tim04-restore-fault-oracles.md"
    - "docs/designs/tim04-restore-fault-oracles.md"
---

# sv128 TIM-04 restore fault oracles test spec

## Purpose

restore-at-attachの fault oracleが vacuousでないことを検証する。driverは `crates/synvelis-app/src/composition.rs` の unit seam、`crates/synvelis-app/tests/tim04_restore_at_attach.rs` の production経路 integration test、`crates/synvelis-project/tests/plugin_state.rs` の directory store testとする。real ABI fixture、GUI、外部プロセスへ依存しない。

## Rules

- R1: 各 negative oracleは少なくとも1回の fault injection、実 filesystem error、coverage mismatch、または non-current enumerationを実際に発生させる。
- R2: 各 oracleは positive controlを持ち、faultなし pathが期待どおり成功または degradedにならないことを比較する。
- R3: lifecycle順序は receipt self-reportではなく test pluginの independent hook logで検証する。
- R4: skip/ignored/artifact absent/timeout/inconclusiveを Passに数えない。
- R5: pinned ruviformに存在しない `ParameterEnumerationStatus::Failed` を constructしない。receipt側 `Failed` は re-enumerate Err経路だけで検証する。
- R6: coverage-only oracleは endpoint absent/control generation mismatchを混ぜない。coverage gapがある receiptを `restored` や empty successにしない。
- R7: store filesystem faultは fault前read、fault注入操作、fault後の typed errorを順に観測する。OS差のある exact `ErrorKind` を固定しない。
- R8: fault injection stream、restore hook bytes、mock status/error、coverage issue stream、filesystem fault前後read、receipt rowsの実測値を evidenceへ転記する。

## Cases

| case | oracle | expected observation |
| --- | --- | --- |
| TIM04-RFO-E01 | enumeration `Invalidated` individual | bytesが restore hookへ届き、record `invalidated`、top-level degraded |
| TIM04-RFO-E02 | enumeration `Unknown` individual | bytesが restore hookへ届き、record `unknown`、top-level degraded |
| TIM04-RFO-E03 | enumeration re-enumerate Err | stage `reenumerate_parameters`、record enumeration `failed`、activate/start未到達 |
| TIM04-RFO-E04 | enumeration positive control / `Unsupported` 非回帰 | currentは restored、unsupportedは従来どおり degraded |
| TIM04-RFO-C01 | coverage-gap-only | `EndpointWithoutProjectProcessor`、coverage count 1、bytes適用、verdict/execution degraded |
| TIM04-RFO-L01 | activate failure prefix | logが activateで停止、startなし、receipt stage `activate` |
| TIM04-RFO-L02 | start failure prefix | logが start_processingで停止、receipt stage `start_processing` |
| TIM04-RFO-S01 | directory store実 filesystem fault | positive read後、blob path directory化、`StoreFailed/blob_read`、missingと区別 |
| TIM04-RFO-S02 | production bundle blob実 filesystem fault | faultなし restore成功後、blob path directory化、exact cause/top-level `store_failed`、restore hook未到達 |
| TIM04-RFO-N01 | 既存 negative oracle非回帰 | endpoint unavailable、stale generation、restore hook failure、BestEffort、mixed partial、missing/corrupt blobの分類を維持 |

## Canonical lanes

canonical verificationはリポジトリ `mise.toml` の taskだけを使う。対象 laneは task specの 14行表どおりであり、direct cargoの成功を canonical Passの代替にしない。raw outputと exit integerを laneごとに保存し、ledger verdictと機械照合する。
