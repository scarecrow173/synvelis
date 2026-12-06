"""Render the slice 36 evidence report from the recorded run ledgers."""

import gzip
import json
import re
from pathlib import Path

root = Path(__file__).resolve().parent


def read_jsonl(path):
    if not path.exists():
        return []
    return [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines() if line.strip()]


def read_gzip_text(path):
    if not path.exists():
        return ""
    return gzip.decompress(path.read_bytes()).decode("utf-8", "replace")


def seconds(value):
    return "-" if value is None else f"{float(value):.6f}".rstrip("0").rstrip(".") + "s"


def integer(value):
    return "-" if value is None else f"{int(value):,}"


def latest_by_context(entries):
    result = {}
    for entry in entries:
        result[entry.get("context", "")] = entry
    return result


def verification_stats(entry):
    rows = entry.get("harness_results") or []
    times = [row.get("verification_seconds") for row in rows if row.get("verification_seconds") is not None]
    return {
        "count": len(rows),
        "sum": sum(times) if times else None,
        "max": max(times) if times else None,
    }


def parent_summary_rows(entries):
    rows = []
    for context in ["slice36-p12-t00", "slice36-p05-t08", "slice36-p08-t14"]:
        entry = entries.get(context, {})
        stats = verification_stats(entry)
        rows.append(
            "| `{context}` | {verdict} | {exit} | {count} | {sumvt} / {maxvt} | {wall} | {tree} / {cbmc} KiB |".format(
                context=context.removeprefix("slice36-"),
                verdict=entry.get("proof_verdict", "NotRun"),
                exit=entry.get("exit_code", "-"),
                count=stats["count"] or "-",
                sumvt=seconds(stats["sum"]),
                maxvt=seconds(stats["max"]),
                wall=seconds(entry.get("shell_elapsed_seconds")),
                tree=integer(entry.get("sampled_tree_peak_rss_kib")),
                cbmc=integer(entry.get("sampled_cbmc_peak_rss_kib")),
            )
        )
    return "\n".join(rows)


def child_rows(entries):
    rows = []
    emitted = set()
    contexts = [
        ("slice36-p12-t00", "p12-t00"),
        ("slice36-p05-t08", "p05-t08"),
        ("slice36-p08-t14", "p08-t14"),
    ]
    for context in sorted(entries):
        if context.startswith(("slice36-p12-t00-", "slice36-p05-t08-", "slice36-p08-t14-")):
            contexts.append((context, context.removeprefix("slice36-")))
    for context, label in contexts:
        entry = entries.get(context, {})
        for result in entry.get("harness_results") or []:
            harness = result.get("harness", "")
            key = (harness, result.get("verdict"), result.get("verification_seconds"))
            if key in emitted:
                continue
            emitted.add(key)
            name = harness.split("::")[-1]
            rows.append(
                f"| {label} | `{name}` | {result.get('verdict', 'NotRun')} | {seconds(result.get('verification_seconds'))} |"
            )
    return chr(10).join(rows)


REGRESSIONS = [
    ("slice36-exact-len00-09", "len00〜09", "replay_exact_len0"),
    ("slice36-exact-len10-19", "len10〜19", "replay_exact_len1"),
    ("slice36-bad-header", "先頭ヘッダー拒否", "replay_partition_bad_header_bounded"),
    ("slice36-incomplete-first", "先頭フレーム不足", "replay_partition_incomplete_first_frame_bounded"),
    ("slice36-kgj02", "K-GJ-02", "encode_replay_roundtrip_bounded"),
    ("slice36-kgj03", "K-GJ-03", "nonzero_seq_is_gap_bounded"),
    ("slice36-class-p00-bad-checksum", "class outcome 代表", "proofs::replay_class_payload00_outcomes::bad_checksum"),
    ("slice36-slice20-representative", "slice20代表", "trailing::outcomes::p20_t04::first_bad_checksum"),
    ("slice36-slice21-representative", "slice21代表", "trailing::outcomes::p00_t16::accepted_declared_length"),
    ("slice36-slice22-representative", "slice22代表", "trailing::outcomes::p01_t17::accepted_bad_version"),
    ("slice36-slice23-representative", "slice23代表", "trailing::outcomes::p05_t07::first_sequence_gap"),
    ("slice36-slice24-representative", "slice24代表", "trailing::outcomes::p01_t00::first_bad_checksum"),
    ("slice36-slice25-representative", "slice25代表", "trailing::outcomes::p02_t00::first_accepted"),
    ("slice36-slice26-representative", "slice26代表", "proofs::replay_class_payload24_outcomes::accepted"),
    ("slice36-slice27-representative", "slice27代表", "trailing::outcomes::p03_t00::first_accepted"),
    ("slice36-slice28-representative", "slice28代表", "trailing::outcomes::p04_t00::first_bad_checksum"),
    ("slice36-slice29-representative", "slice29代表", "trailing::outcomes::p05_t00::first_bad_checksum"),
    ("slice36-slice30-representative", "slice30代表", "trailing::outcomes::p06_t00::first_bad_checksum"),
    ("slice36-slice31-representative", "slice31代表", "trailing::outcomes::p07_t00::first_bad_checksum"),
    ("slice36-slice32-representative", "slice32代表", "trailing::outcomes::p08_t00::first_bad_checksum"),
    ("slice36-slice33-representative", "slice33代表", "trailing::outcomes::p09_t00::first_bad_checksum"),
    ("slice36-slice34-representative", "slice34代表", "trailing::outcomes::p10_t00::first_bad_checksum"),
    ("slice36-slice35-representative", "slice35代表", "trailing::outcomes::p11_t00::first_bad_checksum"),
]


def regression_rows(entries):
    rows = []
    for context, label, harness_filter in REGRESSIONS:
        entry = entries.get(context, {})
        stats = verification_stats(entry)
        rows.append(
            "| {label} | `{filter}` | {verdict} | {exit} | {count} | {maxvt} / {sumvt} | {wall} | {cause} |".format(
                label=label,
                filter=harness_filter,
                verdict=entry.get("proof_verdict", "NotRun"),
                exit=entry.get("exit_code", "-"),
                count=stats["count"] or "-",
                maxvt=seconds(stats["max"]),
                sumvt=seconds(stats["sum"]),
                wall=seconds(entry.get("shell_elapsed_seconds")),
                cause=entry.get("cause_class") or "-",
            )
        )
    return "\n".join(rows)


def resource_summary(entries):
    candidates = [entry for entry in entries.values() if entry.get("context", "").startswith("slice36-")]
    tree_entry = max(candidates, key=lambda entry: entry.get("sampled_tree_peak_rss_kib") or 0, default={})
    cbmc_entry = max(candidates, key=lambda entry: entry.get("sampled_cbmc_peak_rss_kib") or 0, default={})
    return tree_entry, cbmc_entry


def native_rows():
    text = read_gzip_text(root / "slice36-native.log.gz")
    rows = []
    matches = list(re.finditer(r"(?:^|\n)\$ ([^\n]+)\n(.*?)(?=\n\$ |\Z)", text, re.S))
    labels = {
        "mise run fmt-check": ("`mise run fmt-check`", "InfrastructureFailure。Windows os error 206 の場合は runner 自体が起動できない環境制約であり、proof failure や product failure ではない"),
        "mise exec -- cargo fmt -p synvelis-gateway -- --check": ("`mise exec -- cargo fmt -p synvelis-gateway -- --check`", "補助証拠（canonical = mise）"),
        "mise run check synvelis-gateway": ("`mise run check synvelis-gateway`", "OS-L1"),
        "mise run lint synvelis-gateway": ("`mise run lint synvelis-gateway`", "OS-L1"),
        "mise run test synvelis-gateway": ("`mise run test synvelis-gateway`", "OS-L1"),
        "mise run test-formal": ("`mise run test-formal`", "OS-L1。gateway formal journal 63件、recording formal journal 16件"),
    }
    for match in matches:
        command, body = match.group(1), match.group(2)
        exit_match = re.search(r"exit=(\d+)", body)
        exit_code = int(exit_match.group(1)) if exit_match else None
        label, classification = labels.get(command, (f"`{command}`", ""))
        if command == "mise run fmt-check" and exit_code != 0 and "os error 206" in body:
            verdict = "NotRun"
        else:
            verdict = "Pass" if exit_code == 0 else "Fail"
        rows.append(f"| {label} | {verdict} | {exit_code if exit_code is not None else '-'} | {classification} | `slice36-native.log.gz` |")
    prek = read_gzip_text(root / "slice36-prek.log.gz")
    prek_exit = re.search(r"slice36-prek-exit=(\d+)", prek)
    if prek_exit:
        code = int(prek_exit.group(1))
        rows.append(f"| `mise exec -- prek run --all-files` | {'Pass' if code == 0 else 'Fail'} | {code} | staged-file hygiene / actionlint | `slice36-prek.log.gz` |")
    else:
        rows.append("| `mise exec -- prek run --all-files` | NotRun | - | 実行ログなし | - |")
    return "\n".join(rows)


def kani_artifact_stats(name):
    text = read_gzip_text(root / name)
    vt = re.search(r"Verification Time:\s*([\d.]+)s", text)
    checks = re.search(r"\*\* (\d+) of (\d+) failed", text)
    return {
        "vt": seconds(float(vt.group(1))) if vt else "-",
        "failed": checks.group(1) if checks else "-",
        "total": checks.group(2) if checks else "-",
        "successful": "VERIFICATION:- SUCCESSFUL" in text,
        "failed_verification": "VERIFICATION:- FAILED" in text,
    }


def mutation_section():
    entries = [entry for entry in read_jsonl(root / "mutation-runs.jsonl") if entry.get("mutation_id") == "M-SV659-GATEWAY-CRC-PRIORITY-SLICE36"]
    if not entries:
        return "mutation は NotRun であり、理由を PR 本文へ記録する。"
    entry = entries[-1]
    mutant = entry.get("mutant", {})
    revert = entry.get("revert", {})
    return f"""mutation は `crates/synvelis-gateway/src/journal.rs` の first-frame wire inspection order を一時的に逆転し、sequence gap を checksum mismatch より先に返す変異を使った。恒久 production 変更ではなく、最終 diff には残っていない。mutation diff は `slice36-crc-priority-mutation.diff`、ledger entry は `M-SV659-GATEWAY-CRC-PRIORITY-SLICE36` である。

| lane | 結果 | 検出/再確認 |
| --- | --- | --- |
| mutant native `mise run test-formal` | exit {mutant.get('native_exit', '-')} / {'Fail' if mutant.get('native_detected') else 'Passまたは未完走'} | `payload00_classification_and_nonempty_prefix` 等の native oracle 結果を `slice36-mutation-native.log.gz` に記録 |
| mutant Kani `trailing::outcomes::p12_t00::first_bad_checksum` | exit {mutant.get('kani_exit', '-')} / {mutant.get('kani_status', 'missing')} | {kani_artifact_stats('slice36-mutant-p12-t00-first-crc.log.gz')['failed']} failed checks、VT {kani_artifact_stats('slice36-mutant-p12-t00-first-crc.log.gz')['vt']}、raw log に反例を記録 |
| byte-exact revert | {'Pass' if revert.get('byte_equal') else 'Fail'} | baseline/revert SHA256 の一致と `git diff` exit を `slice36-mutation-native.log.gz` に記録。revert SHA256 は `{revert.get('sha256', '-')}` |
| post-revert native `mise run test-formal` | exit {revert.get('native_exit', '-')} / {'Pass' if revert.get('native_exit') == 0 else 'Failまたは未完走'} | 同一 native lane の再実行 |
| post-revert Kani 同 child | exit {revert.get('kani_exit', '-')} / {revert.get('kani_status', 'missing')} | {kani_artifact_stats('slice36-postrevert-p12-t00-first-crc.log.gz')['failed']} failed checks、VT {kani_artifact_stats('slice36-postrevert-p12-t00-first-crc.log.gz')['vt']} |

mutant SHA256 は `{mutant.get('sha256', '-')}` だった。mutation ledger verdict は `{entry.get('verdict', 'not-killed-or-incomplete')}` であり、両 lane が検出し、byte-exact revert 後の両 lane が再 Pass した場合にだけ `killed` とする条件を使う。"""


def main():
    entries = latest_by_context(read_jsonl(root / "formal-proof-runs.jsonl"))
    tree_entry, cbmc_entry = resource_summary(entries)
    coverage = json.loads((root / "slice36-coverage-audit.json").read_text(encoding="utf-8")) if (root / "slice36-coverage-audit.json").exists() else {}
    if coverage.get("all_replacement_rows_pass") is True:
        shard_summary = "新規9 shard はすべて Required / Pass であり、Verification Time 300秒以内、failed checks 0、exit 0、`VERIFICATION:- SUCCESSFUL` を満たす。"
    else:
        shard_summary = "新規9 shard の verdict は `slice36-matrix.tsv` の actual verdictどおりであり、未完走は Pass や achieved coverage に数えていない。"
    report = f"""# slice36 evidence report — K-GJ-01 gateway replay proof decomposition

## 概要

slice36 では、fixed-length short-tail の3 parent `trailing::p12::t00`、`trailing::p05::t08`、`trailing::p08::t14` を、既存 `short_tail_outcomes!` macro を再利用して first outcome shard へ coverage-preserving に分解した。{shard_summary}K-GJ-01 全域、44 byte超、cap 近傍、file/FS/recovery、Authorization/Recovery、全域 Sync Commit はこの slice の保証範囲外であり、Required / NotRun のままである。

coverage accounting は、slice35 の505行から親3行を外した502行へ子9行を加え、{coverage.get('merged_rows', '-')}行・{coverage.get('merged_pass_rows', '-')} Pass / {coverage.get('merged_required_notrun_rows', '-')} Required or NotRun / {coverage.get('merged_fail_rows', '-')} Fail である。親行と子行の二重計上はない。詳細は `slice36-coverage-audit.json` と `slice36-matrix.tsv` を参照する。T=15 系列（P00〜P09）は slice34 で完結済みであり、slice36 で新たに完了させる系列ではない。`trailing::p12::t00` が Pass 側へ移っても T=0 には P13〜P22 が残り、`trailing::p05::t08` が Pass 側へ移っても T=8 には P00〜P04 が残り、`trailing::p08::t14` が Pass 側へ移っても T=14 には P00〜P07 が残るため、いずれの系列も完了宣言しない。

## target freeze と main 追従

proof code 変更前に `slice36-target-audit.json` へ exact shard ID を freeze した。対象は次の通りである。

- `trailing::p12::t00`（n=32、P=12、T=0）→ `trailing::outcomes::p12_t00::*`
- `trailing::p05::t08`（n=33、P=5、T=8）→ `trailing::outcomes::p05_t08::*`
- `trailing::p08::t14`（n=42、P=8、T=14）→ `trailing::outcomes::p08_t14::*`

いずれも source matrix で Required / NotRun の trailing parent であり、slice19〜35 の replacement matrix と既存 outcome macro invocation に存在しなかった。T < 16 では受理後に第2ヘッダーへ到達しない。完全な先頭フレームについて、格納 checksum S、独立 CRC C、wire seq s に対し、S ≠ C、S = C かつ s ≠ 0、S = C かつ s = 0 の3領域は排他的かつ網羅的である。受理時は T=0 なら `CleanEnd`、T>0 なら `TornTail` で停止する。

dispatch 時の `origin/main` は `48266559c79dc9d3c70eb74dcbff338d4b256a16` だった。最終 fetch では `a26dff2fc0f9ee94ec39bfe344ff702e374ca57f` へ進み、TIM-04 の project/player/render/app・関連 docs/evidence を取り込んだが、formal journal、`journal.rs`、slice36 docs/evidence への変更はなかった。したがって target freeze の無効化はない。proof lane は drift 前 base で実行したため、`a83479559b05b3596395ddcbbee404799eee709a` への fast-followup 後に `trailing::outcomes::p12_t00::first_bad_checksum` の selective Kani smoke と Windows native/prek を再実行し、post-drift compile/verification を確認した。その後の `a26dff2fc0f9ee94ec39bfe344ff702e374ca57f` は app 側変更であり、gateway の依存方向へ入らない。proof 対象ファイルの hash は ledger metadata、最終 fetch 記録は `slice36-main-followup.txt` にある。

## 実行環境と Pass 判定

Kani は WSL2 Ubuntu、Kani 0.68.0、CBMC 6.11.0 で実行した。すべての selective lane は `KANI_JOBS=1` で直列であり、audio-lens#274、他の Kani slice、手動 CBMC と同時実行していない。実行前の WSL memory 観測では available memory は約30 GiB で、31 GiB 級の競合 process はなかった。記録は `slice36-wsl-precheck.txt` を参照する。

子 shard を Pass と記録した条件は、exit 0、runner verdict pass、failed checks 0、raw output の `VERIFICATION:- SUCCESSFUL`、Kani Verification Time 300秒以内、かつ少なくとも1件の harness match である。zero match、timeout、inconclusive、external stop、OOM、unwinding failure は Pass にしていない。runner/shell wall-clock には compile/loading を含むため Verification Time と混同しない。

resource saturation は `.process.jsonl.gz` に1秒間隔で記録した。全 lane の最大 sampled tree RSS は `{tree_entry.get('context', '-')}` の {integer(tree_entry.get('sampled_tree_peak_rss_kib'))} KiB、最大 sampled CBMC RSS は `{cbmc_entry.get('context', '-')}` の {integer(cbmc_entry.get('sampled_cbmc_peak_rss_kib'))} KiB であった。これらは sampling peak であり、true instantaneous peak の下界である。外部 process や compile lock だけから性能因果は主張しない。shell wall には compile/loading を含む。

## 新規 parent batch

| parent context | verdict | exit | harness | Verification Time 合計 / 最大 | shell wall | sampled tree / CBMC peak RSS |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
{parent_summary_rows(entries)}

### child shard の Verification Time

| parent | child | verdict | Verification Time |
| --- | --- | --- | ---: |
{child_rows(entries)}

Verification Time は payload 長・停止位置・symbolic byte 数だけから一意に因果を断定できるものではない。ここでは因果を主張せず実測値だけを記録する。

## regression lanes

| lane | filter | verdict | exit | harness | VT max / sum | shell wall | cause |
| --- | --- | --- | ---: | ---: | ---: | ---: | --- |
{regression_rows(entries)}

未完走があった lane は Required or NotRun と cause 分類へ残し、achieved coverage や Pass に数えない方針である。

## mutation / revert

{mutation_section()}

## Windows OS-L1 native/package 検証

| lane | verdict | exit | 分類 | 証跡 |
| --- | --- | ---: | --- | --- |
{native_rows()}

## coverage accounting と残り系列

`slice36-coverage-audit.json` の merge accounting は actual verdict に従う。全9件 Pass の場合は511行・192 Pass / 319 Required or NotRun / 0 Fail で、short-tail Required/NotRun は236件、T別内訳は T00=10、T01=22、T02=23、T03=22、T04=20、T05=20、T06=19、T07=17、T08=5、T09=16、T10=15、T11=14、T12=13、T13=12、T14=8、T15=0 である。途中結果や未完走がある場合は、この期待値を達成済み coverage とみなさない。

T=15 系列（P00〜P09）は slice34 で完結した。次の選定規則拡張案は、T=0 lane を P12→P22 へ昇順継続し、T=8 lane は P16 までの上端 residual を閉じた後に既分解 block P06〜P16 へ接続する向きで P05→P00 の下側 residual を降順で閉じ、T=14 lane は P10/P09 に続き P08→P00 へ降順継続する形である。T=14 完了後に同じ boundary-descending rule を T=13 以降へ拡張するか、cost 上の blocker が出た時点で header_without_crc / second_complete parent へ振り替えるかは、slice36 の実測を見て Coordinator が freeze する。slice36 は short-tail 以外の parent を対象にしていない。

## pstack Verification 分類

- Runtime Verification: 実行結果は Windows OS-L1 native/package 検証の表どおりである。`fmt-check` が Windows os error 206 で失敗した場合は InfrastructureFailure であり、`cargo fmt -p synvelis-gateway -- --check` の補助証拠と混同しない。
- Formal Verification: 新規9 outcome shard、len00〜19、先頭ヘッダー拒否、先頭フレーム不足、K-GJ-02、K-GJ-03、class outcome 代表、slice20〜35代表を selective に実走した。個々の lane verdict は上の表どおりであり、未完走は Pass に数えない。
- Mutation Verification: mutation ledger verdict と native/Kani の検出、byte-exact revert、post-revert 再実行の結果は mutation / revert 節のとおりである。
- session-subagent: NotRun。本 task は Orca worker の sub-dispatch 禁止であり、pstack セッション内 subagent による独立検証は実行しなかった。Verification 分類は本 worker が収集した runner JSON、raw log、ledger、process monitor の直接証拠に基づく。

## ローカル検証と統合検証

この report の mise/native/selective Kani/mutation 結果はローカル検証であり、merge 後の main 統合受入ではない。`ci.yml` は `workflow_dispatch` 専用で push/PR trigger がなく、user directive により手動 dispatch を routine gate にしないため、worker branch CI は NotRun とする。main での統合検証は merge 後の Daily CI が担う。PR 本文にも同じ区別を記録する。

## 残件

- K-GJ-01 全域は Required / NotRun。今回の保証は3 parent 分の固定長 short-tail outcome shard と regression representative に限られる。
- 44 byte超、cap 近傍の有効 payload、file/FS/recovery、Authorization/Recovery、製品全体は保証範囲外。
- 全域 Sync Commit は K-GJ-01 が全域 Pass するまで更新しない。
- docs index（`docs/**/README.md`）は worker lease 外であり、Coordinator が統合時に整備する。
"""
    (root / "slice36-report.md").write_text(report, encoding="utf-8", newline="\n")
    print(root / "slice36-report.md")


if __name__ == "__main__":
    main()
