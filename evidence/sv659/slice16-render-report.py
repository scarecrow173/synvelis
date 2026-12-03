"""Render the extracted receipts as a reviewable, task-scoped report."""
import json
from pathlib import Path

root = Path(__file__).resolve().parent
data = json.loads((root / "slice16-cost-mutation-matrix.json").read_text(encoding="utf-8"))
passed = [row["length_bytes"] for row in data["matrix"] if row["verdict"] == "Pass"]
lines = [
    "# slice 16 gateway replay decomposition", "",
    f"K-GJ-01 は **Required / {data['verdict']}**。45 shard の定義は coverage-preserving だが、実走で Pass した長さは **{passed}（{len(passed)}/45）** に限る。#659 は close しない。", "",
    "各 shard は byte 内容を完全に任意とし、元の prefix/seq/CleanEnd oracle と records 再 replay 同一性を検査する。未実施行を Pass としない。全域 Sync Commit は更新しない。", "",
    "## 実行条件", "",
    "Windows x64 の mise から WSL2 Ubuntu x86_64、Kani 0.68.0、CBMC 6.11.0、KANI_PACKAGE=synvelis-gateway、KANI_JOBS=1。環境詳細・Ruviform resolved revision は [environment](slice16-environment.txt)、各 run の command/head/source hash は metadata.json と [matrix](slice16-cost-mutation-matrix.json) に残す。", "",
    "canonical runner は変更しない。CBMC 300秒の外側予算で当該 worktree の process tree を停止する。初回 probe は監視を途中で開始したため、開始前の時間・peak は不明。RSS は1秒採取の tree sumで、正確な peak や unique physical memory ではない。Kani 標準の allocation model のままで、runtime allocation failure/OOM の安全性を証明しない。", "",
    "## Formal Verification / cost", "",
    "| receipt | verdict / mise exit | completed harnesses | VT sum / max (s) | runner / shell (s) | sampled CBMC / tree RSS (MiB) |",
    "| --- | --- | --- | --- | --- | --- |",
]
for run in data["runs"]:
    times = [h["verification_seconds"] for h in run["harnesses"] if h["verification_seconds"] is not None]
    vt = f"{sum(times):.6f} / {max(times):.6f}" if times else "未取得"
    memory = [run[key] for key in ("sampled_cbmc_peak_rss_kib", "sampled_tree_peak_rss_kib")]
    rss = " / ".join(f"{value / 1024:.1f}" if value is not None else "未計測" for value in memory)
    complete = sum(h["verdict"] == "Pass" for h in run["harnesses"])
    lines.append(f"| [{run['name']}]({Path(run['artifact']).name}) | {run['verdict']} / {run['exit_code']} | {complete}/{len(run['harnesses'])} matched | {vt} | {run['runner']['elapsed_seconds']} / {run['shell_elapsed_seconds']:.3f} | {rss} |")
lines += [
    "", f"Kani 関連全 receipt の shell elapsed 合計は **{data['total_kani_shell_elapsed_seconds']:.3f} 秒**。compile/loading、失敗した probe、mutation/revert を含む計測済み run の和で、最終 proof 群だけの再実行時間や性能改善値ではない。単発計測で cache/負荷差があり、速度の因果は断定しない。", "",
    "NotRun の外部停止は Resource Limit と分類する。process JSONL に停止要求と CPU/RSS を残す。terse output だけでは CBMC 内部の Symex/Solver 段階を特定できず、内部 deadlock と断定しない。監視側 SIGTERM/SIGKILL と製品反例・unwind failure・OOM を分離する。0 exit や未取得 VT だけで Proof Pass にしない。", "",
    "## Native / formatting", "",
    "| command | OS | exit | verdict | canonical | artifact |",
    "| --- | --- | --- | --- | --- | --- |",
]
for check in data["native_checks"]:
    lines.append(f"| `{check['command']}` | {check['os']} | {check['exit_code']} | {check['verdict']} | {check['canonical']} | [log]({Path(check['artifact']).name}) |")
lines += [
    "", "fmt-check は Windows os error206 により verification NotRun、command exit1。package fmt は補助証拠であり canonical lane 成功へ読み替えない。GUI-L2/EXT-L3 は本変更では NotApplicable。macOS/Linux の製品 OS-L1 と merge 後 main SHA の統合 CI はこのローカル結果で代替しない。", "",
    "## Mutation / revert", "",
]
mutation = data["mutation"]
lines.append(f"verdict: **{mutation['verdict']}**。詳細は [mutation receipt](slice16-mutation.json)。")
if mutation.get("revert"):
    lines.append(f"復元後 source SHA256 は `{mutation['revert']['sha256']}`、byte-for-byte 一致は `{mutation['revert']['byte_equal']}`。")
lines += [
    "", "## 保証と残件", "",
    "0..19 byte の Pass は valid record、allocation、非空 prefix を保証しない。20 byte 以上の任意入力と、固定 header/length の class oracle の結果は分離する。class の正例は literal wire header と独立 CRC で構築可能で、出力 prefix を assume しない。class oracle は全域 matrix の代替ではない。", "",
    "44 byte 超、cap近傍の有効 payload、file/FS/recovery、Authorization、製品全体は保証外。cap超過 length field の拒否は44 byte内にも存在する。K-GJ-02/03 は既存の固定 payload 長・単一 frame の回帰に限る。", "",
    "次は input length と first payload length を分け、malformed header・cap/torn 域を含めた union を監査する。必要なら production parse/CRC と allocation を分離し、caller の接続条件まで検証する。CRC/seq valid assume で負例を捨てない。詳しい候補は design の slice16 節に記録した。", "",
    "独立 swarm / Comment Sicko / cross-model review は task の subagent 禁止指定により NotRun。自己点検を独立レビューの Pass としない。docs index は Coordinator が統合時に整備する。Authorization/Recovery 等の他の blocking row をこの slice で完了扱いにしない。", "",
]
(root / "slice16-report.md").write_text("\n".join(lines), encoding="utf-8")
