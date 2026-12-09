# slice40 report — Recovery/ordering explicit-state model

生成時刻: 2026-12-09T20:49:06Z（canonical model JSON の `ran_at`）

## 対象と保証範囲

slice 40 は design §8 の Recovery/ordering necessity に対し、TLA+/TLC の代わりとなる有限 explicit-state model `tools/check-recovery-ordering-model.mjs` を追加した。対象は recording checkpoint/recovery ordering と recording commit idempotency ordering で、media 2 chunk、commit 2 attempt、run あたり高々 1 crash、crash は terminal recording-finalized state 前の atomic action boundary、未同期 journal/media suffix と unsynced atomic publication の kept/lost 分岐を探索する。

この Pass は有限状態空間内の safety invariant に限る。byte-level CRC、torn record decode、payload cap、sequence gap、複数 stream、RT 入力、並行 writer、OS ごとの fsync 意味論差、directory entry が未確定な新規作成、manifest hash 衝突、gateway commit journal、Authorization budget/revoke 並行性、liveness、製品全体の保証へ転用しない。commit 成功は live project mutation と directory-sync 済み marker publication を意味し、project save 完了を意味しない。`applied_commits` entry は同じ project mutation に含まれ、未保存 mutation と一体として crash で消える。

## 正規 lane と verdict

| lane / command | exit / verdict | artifact |
| --- | --- | --- |
| `mise run test-formal-recovery-model -- --out evidence/sv659/slice40-recovery-ordering-model.json` | 0 / Pass | [model JSON](slice40-recovery-ordering-model.json), [log](slice40-lanes/test-formal-recovery-model.txt), [consistency audit](slice40-audit.txt) |

canonical model 2 件は両方 Pass、negative control 6 件はすべて killed。lane wall-clock は 0.057764 秒、最大 sampled RSS は 57,507,840 byte。sampled RSS は checker process 内の定期観測値であり OS-level peak ではない。`peak_memory_bytes` は `unmeasured` と記録し、未計測を Pass 根拠にしない。

| canonical model | verdict | states | transitions | elapsed sec | max sampled RSS bytes |
| --- | --- | ---: | ---: | ---: | ---: |
| recording-checkpoint-recovery | pass | 1393 | 1540 | 0.034 | 55541760 |
| recording-commit-idempotency | pass | 326 | 461 | 0.005 | 54231040 |

| negative control | verdict | detected property | states | elapsed sec |
| --- | --- | --- | ---: | ---: |
| M-ROM-CP-NO-MEDIA-SYNC | killed | ROP-1 | 43 | 0.001 |
| M-ROM-RESUME-SEQ-COLLISION | killed | ROP-6 | 213 | 0.003 |
| M-ROM-SCAN-DROPS-DURABLE-FRONTIER | killed | ROP-2 | 500 | 0.007 |
| M-ROM-FINALIZE-ILLEGAL-SESSION | killed | ROP-5 | 335 | 0.006 |
| M-ROM-COMMIT-RETRY-IGNORES-REGISTRY | killed | ROP-4 | 185 | 0.002 |
| M-ROM-COMMIT-APPLY-WITHOUT-REGISTRY | killed | ROP-4 | 14 | 0.000 |

negative control は model oracle の mutation-fail 相当証拠である。production Rust code は変更していないため、本 slice では新たな production mutation を適用していない。control を `killed` と判定する条件は checker が対応する ROP invariant violation で停止することであり、`survived` が1件でもあれば lane は Fail となる。

## atomic action と製品実装対応

`StreamWriter` の chunk 取り込みは media append → journal Chunk record append、`StreamWriter::checkpoint` は media `sync_data` → Checkpoint record append → journal `sync_data` → capability 時の parent dir sync に写像した。journal sync 成功後にだけ `DurableFrontier` が進む。`StreamWriter::finalize` / `recovery::recover_stream_finalize` は `verify_stream` が durable frontier まで検証した後にだけ finalized ref を `publish_atomic` で公開する。commit は `prepare_manifest` の manifest 原子公開、`commit_session` 内の単一 `CommitRecording` mutation、`commit.json` marker publication に分けた。`apply_commit` は entity 登録・session Finalized 化・`applied_commits` 挿入を同一 mutation 内で行うため、model の registry atomicity と対応する。`JournalAppender::resumed` は scan の `last_seq + 1` から採番し、空でない journal への直接 `StreamWriter::create` は拒否される。

CP4 の directory sync は製品実装でも durable frontier 確定の条件ではなく evidence 記録であるため、model では stream file の directory entry が安定していると仮定し、namespace loss model へ拡大しなかった。この仮定は保証境界に明記し、CP4 の未解決リスクを消さない。

## 独立 oracle / package lane

| command | exit | artifact |
| --- | ---: | --- |
| `mise run fmt-check` | 0 | [log](slice40-lanes/fmt-check.txt) |
| `mise run check synvelis-recording` | 0 | [log](slice40-lanes/check-synvelis-recording.txt) |
| `mise run lint synvelis-recording` | 0 | [log](slice40-lanes/lint-synvelis-recording.txt) |
| `mise run test synvelis-recording` | 0 | [log](slice40-lanes/test-synvelis-recording.txt) |
| `mise run check synvelis-gateway` | 0 | [log](slice40-lanes/check-synvelis-gateway.txt) |
| `mise run lint synvelis-gateway` | 0 | [log](slice40-lanes/lint-synvelis-gateway.txt) |
| `mise run test synvelis-gateway` | 0 | [log](slice40-lanes/test-synvelis-gateway.txt) |
| `mise run test-formal` | 0 | [log](slice40-lanes/test-formal.txt) |
| `timeout 360 env KANI_PACKAGE=synvelis-recording KANI_HARNESS=session_transitions_exhaustive KANI_JOBS=1 mise run test-formal-kani` | 0 | [log](slice40-lanes/test-formal-kani-session-transitions.txt) |
| `mise exec -- prek run --all-files` | 0 | [log](slice40-lanes/prek-all-files.txt) |

最終 lane 実行前に `origin/main` `bd25f04f30086cfae774fc2e066b70d7d3c8e306` を fast-forward で取り込んだ。この取込みは `Cargo.lock` の ruviform pin 更新のみであり、本 slice の source/model/docs 差分と競合しなかった。最終 lane は merge 後 HEAD で実行した。

`mise run test-formal` は gateway/recording の独立 oracle 回帰で、recording formal suite 16件を含めて Pass した。Rust 製品コードと gateway 側境界は本 slice で変更していないが、gateway package lane も境界変更がないことの回帰確認として実行した。selective Kani は WSL2 Ubuntu、runner verdict pass、exit 0、`proofs::session_transitions_exhaustive` 1件一致、0/269 failed（4 unreachable）、`VERIFICATION:- SUCCESSFUL`、Kani Verification Time 5.1481223 秒、runner elapsed 58.579 秒、shell wall-clock 61 秒だった。外側 `timeout 360` は発火していない。Kani の peak memory は runner に計測基盤がなく未計測であり、失敗分類・timeout は発生しなかった。

## コスト比較と再実行方法

Recovery/ordering model lane は wall-clock 0.057764 秒・最大 sampled RSS 57,507,840 byte で、6 negative control を含む。同一sliceで実行した有限 session Kani proof は Verification Time 5.1481223 秒だが compile/loading を含む runner elapsed は 58.579 秒だった。これは対象が違うため性能優劣の直接比較ではない。比較から言えるのは、crash/interleaving を表現できない codec/session local proof の代わりに、今回の小さな有限領域では explicit-state exploration が solver 起動を伴わず低コストで Required ordering oracle を反復できることだけである。全 Required proof の cost dominator、K-GJ-01 shard 群を含む新旧総コスト、選択実行行列の全域整備は未完了であり、AC13 の全域 cost comparison と Sync Commit 更新は行わない。

再実行は次の正規入口を使う。

```sh
mise run test-formal-recovery-model
mise run test-formal-recovery-model -- --out evidence/sv659/slice40-recovery-ordering-model.json
```

direct `node tools/check-recovery-ordering-model.mjs` 実行は補助証拠にとどめる。`--no-controls` は debug 用であり、acceptance 証拠には使わない。

## 受入との関係

AC7 に対応する必要性判定、状態空間、atomic action、製品実装対応、Required model の実走、検出能力証拠はこの slice で追加した。ただし Issue #659 は AC3（K-GJ-01 等の代表 proof 全域）、AC6（Authorization Required/Deferred の残り）、AC12（残余未証明領域の管理を含む Required proof 全体）、AC13（全域 cost comparison/Sync Commit）が未完了のため close しない。slice 40 の model pass をそれらの完了や製品全体保証へ転用しない。全域 Sync Commit は更新しない。

## Authorization scope boundary（本 slice の非対象確認）

本 slice は Authorization implementation・proof harness・matrix を変更していない。既存 [authorization boundary matrix](authorization-boundary-matrix.json) の確認では、Required 分類の GW-P01/GW-P04/GW-P05/GW-P06 と GP-P01/GP-P02/GP-P03/GP-P04/GP-P05/GP-P12 は proof verdict Pass、Required候補の GP-P08/GP-P09/GP-P10 は bounded representative Pass、Deferred BE の GW-P02/GW-P03/GW-P08/GP-P11 は NotRun、PT十分の GW-P07/GW-P09/GP-P06/GP-P07 は理由付き PT 維持である。Required候補の bounded representative Pass を全域保証や製品全体の認可証明へ読み替えず、Deferred BE の残件を本 slice の Recovery model Pass で埋めない。したがって AC6 の再分類・完了判定は本 slice 外の残件である。

## 残留リスク / 未証明領域

- media 2 chunk・commit 2 attempt を超える反復、複数 stream、並行 writer、liveness、fairness、実時間制約は未証明。
- byte-level codec、CRC、torn record の bit/byte 単位の意味、payload cap、sequence gap の decode は codec Property Test/Kani proof の保証に依存し、この model はそれらを原子 record として抽象する。
- stream file の directory entry は安定していると仮定した。atomic publication 自体は unsynced の場合 kept/lost を探索するが、新規 file creation の namespace 喪失全般は保証外。
- project save/host integration、undo/redo、revision conflict の並行制御、manifest content hash 衝突、実 filesystem の全挙動は保証外。
- gateway commit journal、Authorization budget/revoke 並行性、K-GJ-01 residual parent、runner cause classifier/exact peak memory、cost dominator 分析は残件。
