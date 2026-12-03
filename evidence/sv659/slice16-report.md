# slice 16 gateway replay decomposition

K-GJ-01 は **Required / NotRun**。45 shard の定義は coverage-preserving だが、実走で Pass した長さは **[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19]（20/45）** に限る。#659 は close しない。

各 shard は byte 内容を完全に任意とし、元の prefix/seq/CleanEnd oracle と records 再 replay 同一性を検査する。未実施行を Pass としない。全域 Sync Commit は更新しない。

## 実行条件

Windows x64 の mise から WSL2 Ubuntu x86_64、Kani 0.68.0、CBMC 6.11.0、KANI_PACKAGE=synvelis-gateway、KANI_JOBS=1。環境詳細・Ruviform resolved revision は [environment](slice16-environment.txt)、各 run の command/head/source hash は metadata.json と [matrix](slice16-cost-mutation-matrix.json) に残す。

canonical runner は変更しない。CBMC 300秒の外側予算で当該 worktree の process tree を停止する。初回 probe は監視を途中で開始したため、開始前の時間・peak は不明。RSS は1秒採取の tree sumで、正確な peak や unique physical memory ではない。Kani 標準の allocation model のままで、runtime allocation failure/OOM の安全性を証明しない。

## Formal Verification / cost

| receipt | verdict / mise exit | completed harnesses | VT sum / max (s) | runner / shell (s) | sampled CBMC / tree RSS (MiB) |
| --- | --- | --- | --- | --- | --- |
| [slice16-probe-exact44](slice16-probe-exact44.txt) | NotRun / 1 | 0/1 matched | 未取得 | 411.969 / 413.979 | 4586.8 / 4599.9 |
| [slice16-probe-single44](slice16-probe-single44.txt) | NotRun / 1 | 0/1 matched | 未取得 | 370.983 / 372.660 | 3623.3 / 3636.0 |
| [slice16-probe-progress-bound44](slice16-probe-progress-bound44.txt) | NotRun / 1 | 0/1 matched | 未取得 | 408.323 / 410.653 | 1873.9 / 1885.8 |
| [slice16-probe-fixed-prefix44](slice16-probe-fixed-prefix44.txt) | NotRun / 1 | 0/1 matched | 未取得 | 464.871 / 469.344 | 5297.3 / 5310.4 |
| [slice16-exact-len00-09](slice16-exact-len00-09.txt) | Pass / 0 | 10/10 matched | 4.422661 / 0.522574 | 64.557 / 66.022 | 49.3 / 879.5 |
| [slice16-final-short-00-09](slice16-final-short-00-09.txt) | Pass / 0 | 10/10 matched | 4.626052 / 0.593194 | 51.008 / 52.247 | 41.2 / 872.8 |
| [slice16-final-short-10-19](slice16-final-short-10-19.txt) | Pass / 0 | 10/10 matched | 89.397004 / 21.815416 | 173.823 / 175.479 | 1195.2 / 1218.2 |
| [slice16-final-exact20](slice16-final-exact20.txt) | NotRun / 1 | 0/1 matched | 未取得 | 357.316 / 358.686 | 5401.2 / 5414.1 |
| [slice16-final-classes](slice16-final-classes.txt) | NotRun / 1 | 0/1 matched | 未取得 | 361.598 / 363.076 | 4951.6 / 4964.5 |
| [slice16-final-kgj02](slice16-final-kgj02.txt) | Pass / 0 | 1/1 matched | 36.805035 / 36.805035 | 82.35 / 83.726 | 1112.9 / 2199.7 |
| [slice16-final-kgj03](slice16-final-kgj03.txt) | Pass / 0 | 1/1 matched | 24.104198 / 24.104198 | 69.63 / 71.061 | 961.1 / 1518.8 |
| [slice16-final-exact20-static-prefix](slice16-final-exact20-static-prefix.txt) | NotRun / 1 | 0/1 matched | 未取得 | 347.112 / 348.438 | 4622.7 / 4636.0 |
| [slice16-final-classes-static-prefix](slice16-final-classes-static-prefix.txt) | NotRun / 1 | 0/1 matched | 未取得 | 350.438 / 351.800 | 10713.8 / 10727.2 |
| [slice16-final-short-static-00-09](slice16-final-short-static-00-09.txt) | Pass / 0 | 10/10 matched | 4.416194 / 0.456948 | 53.011 / 54.365 | 49.6 / 944.2 |
| [slice16-final-short-static-10-19](slice16-final-short-static-10-19.txt) | Pass / 0 | 10/10 matched | 92.584948 / 22.895298 | 144.474 / 145.771 | 1205.0 / 1229.5 |
| [slice16-final-bounded-matrix](slice16-final-bounded-matrix.txt) | NotRun / 1 | 0/1 matched | 未取得 | 378.09 / 379.305 | 5958.5 / 5971.5 |
| [slice16-final-bounded-payload00](slice16-final-bounded-payload00.txt) | Pass / 0 | 1/1 matched | 65.344734 / 65.344734 | 114.979 / 116.330 | 2144.0 / 3601.5 |
| [slice16-final-bounded-classes](slice16-final-bounded-classes.txt) | Pass / 0 | 8/8 matched | 1054.014726 / 174.442260 | 1146.078 / 1147.437 | 5355.1 / 8696.0 |
| [slice16-final-frozen-short00](slice16-final-frozen-short00.txt) | Pass / 0 | 10/10 matched | 4.501507 / 0.462713 | 53.014 / 54.297 | 48.7 / 930.5 |
| [slice16-final-frozen-short10](slice16-final-frozen-short10.txt) | Pass / 0 | 10/10 matched | 99.258232 / 24.224558 | 151.613 / 152.872 | 1199.8 / 1227.9 |
| [slice16-mutant-payload00](slice16-mutant-payload00.txt) | Fail / 1 | 0/1 matched | 55.058277 / 55.058277 | 99.699 / 100.881 | 2096.5 / 3089.9 |
| [slice16-postrevert-payload00](slice16-postrevert-payload00.txt) | Pass / 0 | 1/1 matched | 65.134150 / 65.134150 | 110.855 / 112.058 | 2147.6 / 3444.0 |

Kani 関連全 receipt の shell elapsed 合計は **5800.487 秒**。compile/loading、失敗した probe、mutation/revert を含む計測済み run の和で、最終 proof 群だけの再実行時間や性能改善値ではない。単発計測で cache/負荷差があり、速度の因果は断定しない。

NotRun の外部停止は Resource Limit と分類する。process JSONL に停止要求と CPU/RSS を残す。terse output だけでは CBMC 内部の Symex/Solver 段階を特定できず、内部 deadlock と断定しない。監視側 SIGTERM/SIGKILL と製品反例・unwind failure・OOM を分離する。0 exit や未取得 VT だけで Proof Pass にしない。

## Native / formatting

| command | OS | exit | verdict | canonical | artifact |
| --- | --- | --- | --- | --- | --- |
| `mise run fmt-check` | Windows x64 | 1 | NotRun | True | [log](slice16-final8-fmt-check.txt) |
| `mise run check synvelis-gateway` | Windows x64 | 0 | Pass | True | [log](slice16-final8-check.txt) |
| `mise run lint synvelis-gateway` | Windows x64 | 0 | Pass | True | [log](slice16-final8-lint.txt) |
| `mise run test synvelis-gateway` | Windows x64 | 0 | Pass | True | [log](slice16-final8-test.txt) |
| `mise run test-formal` | Windows x64 | 0 | Pass | True | [log](slice16-final8-test-formal.txt) |
| `mise exec -- cargo fmt -p synvelis-gateway -- --check` | Windows x64 | 0 | Pass | False | [log](slice16-final8-package-fmt.txt) |

fmt-check は Windows os error206 により verification NotRun、command exit1。package fmt は補助証拠であり canonical lane 成功へ読み替えない。GUI-L2/EXT-L3 は本変更では NotApplicable。macOS/Linux の製品 OS-L1 と merge 後 main SHA の統合 CI はこのローカル結果で代替しない。

## Mutation / revert

verdict: **killed**。詳細は [mutation receipt](slice16-mutation.json)。
復元後 source SHA256 は `199FED50FEC4AD41B92D9246F4C04ECF95F35AD3F66FDE260C54F0A34D1EF0AC`、byte-for-byte 一致は `True`。

## 保証と残件

0..19 byte の Pass は valid record、allocation、非空 prefix を保証しない。20 byte 以上の任意入力と、固定 header/length の class oracle の結果は分離する。class の正例は literal wire header と独立 CRC で構築可能で、出力 prefix を assume しない。class oracle は全域 matrix の代替ではない。

44 byte 超、cap近傍の有効 payload、file/FS/recovery、Authorization、製品全体は保証外。cap超過 length field の拒否は44 byte内にも存在する。K-GJ-02/03 は既存の固定 payload 長・単一 frame の回帰に限る。

次は input length と first payload length を分け、malformed header・cap/torn 域を含めた union を監査する。必要なら production parse/CRC と allocation を分離し、caller の接続条件まで検証する。CRC/seq valid assume で負例を捨てない。詳しい候補は design の slice16 節に記録した。

独立 swarm / Comment Sicko / cross-model review は task の subagent 禁止指定により NotRun。自己点検を独立レビューの Pass としない。docs index は Coordinator が統合時に整備する。Authorization/Recovery 等の他の blocking row をこの slice で完了扱いにしない。
