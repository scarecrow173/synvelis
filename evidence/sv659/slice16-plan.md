# slice 16 gateway replay proof 分解

開始 base は `96b5eede8a31d76d1d4340734b62ebe868b7518e`、担当ブランチは `proof/659-gateway-replay-decomposition`。
対象は GJ-P01/K-GJ-01。#659 は umbrella のまま維持する。

## 入力と oracle

旧 harness は完全任意の 44 byte backing array と `len <= 44` である。
候補は長さ 0..=44 の固定長 array 45 件で、byte 内容に assume を置かない。
各 shard の union は元の入力領域を覆う。
各 shard は production `replay` を呼び、panic なし、prefix 上限、CleanEnd iff 全 byte 検証、seq の 0 起点連番、verified prefix 再 replay の CleanEnd を維持する。
probe と候補は追加で再 replay の records 同一性も検査する。
class oracle は補助であり、任意 byte matrix の代替にはしない。

最小 valid frame は 20 byte。44 byte 内では空 payload の valid frame、非空 payload の valid frame、2 件の record、非空 verified prefix と allocation に到達する。
recording のように records が常に空という前提は置かない。
header の payload length フィールド自体は任意なので、cap 超過の拒否にも到達する。
cap 近傍の有効 payload や 44 byte 超 stream、file/FS/recovery、Authorization、製品全体の保証へ転用しない。

## 候補と予算

最初の候補は harness の長さ分割のみで、製品実装を変更しない。
比較候補は production parser の borrowed frame と allocation の分離であり、初回 replay 単独でも未完走なら境界を再検討する。
実走後は、先に production の進行回数を `len / 20 + 1` に明示する境界を選んだ。wire/CRC/allocation は置換しない。全任意 byte の fixed44 と exact20 はなお未完走である。
class と exact20 では、検証済み prefix 候補ごとに値を assert してから固定長で production replay を呼ぶ候補も検証する。期待 prefix を assume せず、不正な prefix は assertion/unreachable failure とする。元の prefix 再 replay oracle を省略しない。
proof-only parser model や CRC stub は導入しない。
各 CBMC プロセスは 300 秒で外側から停止する。compile/loading と CBMC の計算時間を分ける。
成功は raw output の `VERIFICATION:- SUCCESSFUL`、runner pass、matched harness、exit 0 を照合する。
未完走は反例・unwind failure と区別し、Pass にしない。

## 計測

正規入口は `KANI_PACKAGE=synvelis-gateway KANI_HARNESS=<filter> KANI_JOBS=1 mise run test-formal-kani`。
`slice16-kani.ps1` はこの入口を変更せず、source hash、head、wall-clock、exit と raw output を記録する。
`slice16-watch.py` は WSL `/proc` で当該 worktree の cargo-kani と子孫だけを追跡し、1 秒ごとの RSS/CPU を採取する。
RSS は sampled tree sum で、正確な peak や重複 page を除いた物理 memory ではない。
canonical runner が管理する target の設定を追加・変更しない。
最初の probe は監視開始より compile が先行しているため、計測開始前の peak は不明である。
時間は単発のコスト記録であり、性能改善の因果・再現性は主張しない。

## 工程上の境界

task の自己完結・subagent 禁止指定を優先し、独立 swarm / Comment Sicko / cross-model trail review は実行しない。
自己点検を独立レビューの Pass としない。独立レビューと merge 後 SHA の統合 CI は Coordinator が別途判定する。
docs index は編集・生成せず、Coordinator が統合時に整備する。

Versioned text logs have only trailing whitespace and line endings normalized by repository hooks; results, numeric receipts and source hashes are unchanged. Process samples are archived losslessly as .process.jsonl.gz.
