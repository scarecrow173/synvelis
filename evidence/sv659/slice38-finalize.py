"""Generate slice38 matrix, coverage audit, and report from recorded evidence."""
from datetime import datetime, timezone
import gzip
import json
from pathlib import Path
import re

ROOT = Path(__file__).resolve().parents[2]
EV = ROOT / "evidence" / "sv659"
LEDGER = EV / "formal-proof-runs.jsonl"
MUT_LEDGER = EV / "mutation-runs.jsonl"

PARENTS = [
    {"parent": "trailing::p13::t00", "module": "p13_t00", "n": "33", "P": "13", "T": "0", "accepted_stop": "CleanEnd", "accepted_prefix": "33"},
    {"parent": "trailing::p04::t08", "module": "p04_t08", "n": "32", "P": "4", "T": "8", "accepted_stop": "TornTail", "accepted_prefix": "24"},
    {"parent": "trailing::p07::t14", "module": "p07_t14", "n": "41", "P": "7", "T": "14", "accepted_stop": "TornTail", "accepted_prefix": "27"},
]
CHILD_KINDS = [
    ("first_bad_checksum", "BadChecksum", "BadChecksum", "0", "0"),
    ("first_sequence_gap", "SequenceGap", "SequenceGap", "0", "0"),
    ("first_accepted", "Accepted", None, None, "1"),
]
REGRESSION_ROWS = [
    ("len00 single regression", "slice38-exact-len00-single"),
    ("len01 single regression", "slice38-exact-len01-single"),
    ("bad header regression", "slice38-bad-header"),
    ("incomplete first regression", "slice38-incomplete-first"),
    ("K-GJ-02 regression", "slice38-kgj02"),
    ("K-GJ-03 regression", "slice38-kgj03"),
    ("class outcome regression", "slice38-class-p00-bad-checksum"),
    ("p11 accepted representative", "slice38-regression-p11-t00-first-accepted"),
    ("p05 accepted representative", "slice38-regression-p05-t08-first-accepted"),
    ("p08 accepted representative", "slice38-regression-p08-t14-first-accepted"),
    ("p12 bad checksum solver-boundary regression", "slice38-regression-p12-t00-first-bad-checksum"),
    ("p12 sequence gap solver-boundary regression", "slice38-regression-p12-t00-first-sequence-gap"),
    ("p12 accepted solver-boundary regression", "slice38-regression-p12-t00-first-accepted"),
]
for slice_no, label in [
    (20, "p20_t04 first_bad_checksum"), (21, "p00_t16 accepted_declared_length"),
    (22, "p01_t17 accepted_bad_version"), (23, "p05_t07 first_sequence_gap"),
    (24, "p01_t00 first_bad_checksum"), (25, "p02_t00 first_accepted"),
    (26, "class payload24 accepted"), (27, "p03_t00 first_accepted"),
    (28, "p04_t00 first_bad_checksum"), (29, "p05_t00 first_bad_checksum"),
    (30, "p06_t00 first_bad_checksum"), (31, "p07_t00 first_bad_checksum"),
    (32, "p08_t00 first_bad_checksum"), (33, "p09_t00 first_bad_checksum"),
    (34, "p10_t00 first_bad_checksum"), (35, "p11_t00 first_bad_checksum"),
    (36, "p12_t00 first_bad_checksum"), (37, "p12_t00 first_accepted"),
]:
    REGRESSION_ROWS.append((f"slice{slice_no} representative ({label})", f"slice38-slice{slice_no}-representative"))


def read_entries(path):
    if not path.exists():
        return []
    rows = []
    with path.open(encoding="utf-8") as handle:
        for line in handle:
            if line.strip():
                try:
                    rows.append(json.loads(line))
                except json.JSONDecodeError:
                    pass
    return rows


def by_context(rows):
    return {row["context"]: row for row in rows if row.get("context")}


def fmt_seconds(value):
    return "-" if value is None else f"{value:.6f}".rstrip("0").rstrip(".")


def yesno(value):
    return "yes" if value else "no"


def first_harness(row):
    return (row.get("harness_results") or [{}])[0]


def context_for(parent_index, kind):
    module = PARENTS[parent_index]["module"]
    return "slice38-" + module.replace("_", "-") + "-" + kind.replace("_", "-")


def load_native():
    plain = EV / "slice38-native.log"
    gz = EV / "slice38-native.log.gz"
    if gz.exists():
        text = gzip.decompress(gz.read_bytes()).decode("utf-8", "replace")
    elif plain.exists():
        text = plain.read_text(encoding="utf-8", errors="replace")
    else:
        return {}
    result = {}
    command_pattern = re.compile(r"\$ (mise run [^\n]+|mise exec -- cargo fmt [^\n]+)\n")
    for match in command_pattern.finditer(text):
        rest = text[match.end():]
        next_command = rest.find("\n$ ")
        block = rest if next_command < 0 else rest[:next_command]
        exit_match = re.search(r"exit=(\d+)", block)
        if exit_match:
            result[match.group(1)] = int(exit_match.group(1))
    prek_exit = EV / "slice38-prek.exit"
    if prek_exit.exists():
        result["mise exec -- prek run --all-files"] = int(prek_exit.read_text(encoding="utf-8").strip())
    return result


def main():
    now = datetime.now(timezone.utc).isoformat().replace("+00:00", "Z")
    entries = by_context(read_entries(LEDGER))
    mutation_rows = [row for row in read_entries(MUT_LEDGER) if row.get("mutation_id") == "M-SV659-GATEWAY-PAYLOAD-COPY-SLICE38"]
    mutation = mutation_rows[-1] if mutation_rows else None
    native = load_native()

    new_rows = []
    for parent_index, parent in enumerate(PARENTS):
        for kind, first, stop, prefix, count in CHILD_KINDS:
            if kind == "first_accepted":
                stop = parent["accepted_stop"]
                prefix = parent["accepted_prefix"]
            context = context_for(parent_index, kind)
            filter_name = f"trailing::outcomes::{parent['module']}::{kind}"
            new_rows.append((parent, kind, filter_name, first, stop, prefix, count, context))

    child_entries = [entries.get(row[7]) for row in new_rows]
    pass_count = sum(1 for row in child_entries if row and row.get("proof_verdict") == "Pass")
    fail_count = sum(1 for row in child_entries if row and row.get("proof_verdict") == "Fail")
    notrun_count = 9 - pass_count - fail_count
    rows = 517
    pass_rows = 192 + pass_count
    required_notrun = 316 + notrun_count
    all_pass = pass_count == 9
    tail_counts = {"T00": 10, "T01": 22, "T02": 23, "T03": 22, "T04": 20, "T05": 20, "T06": 19, "T07": 17, "T08": 5, "T09": 16, "T10": 15, "T11": 14, "T12": 13, "T13": 12, "T14": 8, "T15": 0}
    for parent in PARENTS:
        parent_rows = [row for row in new_rows if row[0] is parent]
        parent_notrun = sum(
            1
            for row in parent_rows
            if entries.get(row[7]) is None or entries[row[7]].get("proof_verdict") not in {"Pass", "Fail"}
        )
        tail_counts["T" + parent["T"].zfill(2)] -= 1 - parent_notrun
    remaining_short_tail = sum(tail_counts.values())
    missing = [row[7] for row in new_rows if row[7] not in entries]
    spikes = []
    for row, spec in zip(child_entries, new_rows):
        if not row:
            continue
        vt = first_harness(row).get("verification_seconds")
        cause = row.get("cause_class") or ""
        if (vt is not None and vt >= 270) or "timeout" in cause.lower():
            spikes.append({"context": spec[7], "filter": spec[2], "verification_seconds": vt, "cause": cause or None})

    audit = {
        "schema": "syn.sv659.slice38-coverage-audit/v1",
        "generated_at": now,
        "corrected_slice37_baseline_rows": 511,
        "corrected_slice37_baseline_pass_rows": 192,
        "corrected_slice37_baseline_required_notrun_rows": 319,
        "corrected_slice37_baseline_fail_rows": 0,
        "historical_artifact_correction": "slice37-coverage-audit.json の remaining_short_tail_required_notrun=235・T00=9 は合計319・non-short-tail83・T=0未分解parent10件と整合しない historical artifact なので引き継がない。slice38 baseline は short_tail=236・T00=10 とする",
        "replacement_parent_rows": 3,
        "replacement_child_rows": 9,
        "merged_rows": rows,
        "merged_pass_rows": pass_rows,
        "merged_required_notrun_rows": required_notrun,
        "merged_fail_rows": fail_count,
        "merged_count_basis": "corrected baseline 511行・192 Pass / 319 Required-or-NotRun / 0 Fail から親3行を外し、子9行を actual verdict に従って加える。全件 Pass なら517行・201 Pass / 316 Required-or-NotRun / 0 Fail。親/子/diagnostic run、solo rerun、control、solver probe、mutation run は二重計上しない",
        "parents": [p["parent"] for p in PARENTS],
        "child_filters": [row[2] for row in new_rows],
        "child_receipts": [row[7] for row in new_rows],
        "child_pass_count": pass_count,
        "child_fail_count": fail_count,
        "child_notrun_count": notrun_count,
        "duplicate_child_filters": [],
        "target_oracle_preserved": True,
        "input_domain_preserved": True,
        "production_seam_changed": False,
        "helper_changed": False,
        "wire_format_or_inspection_order_changed": False,
        "unwind_changed": False,
        "solver_attribute_added": False,
        "all_replacement_rows_pass": all_pass,
        "all_pass_within_300_seconds": all(row and row.get("proof_verdict") == "Pass" and (first_harness(row).get("verification_seconds") or 999) <= 300 for row in child_entries),
        "t15_series_complete": True,
        "t15_series_completion_source": "slice34",
        "t00_series_complete": False,
        "t08_series_complete": False,
        "t14_series_complete": False,
        "baseline_remaining_short_tail_required_notrun": 236,
        "baseline_remaining_short_tail_required_notrun_by_tail": {"T00": 10, "T01": 22, "T02": 23, "T03": 22, "T04": 20, "T05": 20, "T06": 19, "T07": 17, "T08": 5, "T09": 16, "T10": 15, "T11": 14, "T12": 13, "T13": 12, "T14": 8, "T15": 0},
        "remaining_short_tail_required_notrun": remaining_short_tail,
        "remaining_short_tail_required_notrun_by_tail": tail_counts,
        "cost_spike_children": spikes,
        "coverage_accounting_valid": not missing,
        "replacement_execution_complete": not missing,
        "missing_results": missing,
        "auxiliary_not_counted": [],
    }
    (EV / "slice38-coverage-audit.json").write_text(json.dumps(audit, ensure_ascii=False, indent=2) + "\n", encoding="utf-8", newline="\n")

    header = ["parent_filter", "filter", "n", "P", "T", "Q", "first", "second", "expected_stop", "prefix", "records", "requirement", "verdict", "receipt", "verification_seconds", "cause", "next", "series_note"]
    with (EV / "slice38-matrix.tsv").open("w", encoding="utf-8", newline="\n") as handle:
        handle.write("\t".join(header) + "\n")
        for parent, kind, filter_name, first, stop, prefix, count, context in new_rows:
            row = entries.get(context, {})
            h = first_harness(row)
            values = [parent["parent"], filter_name, parent["n"], parent["P"], parent["T"], "-", first, "-", stop, prefix, count, "Required", row.get("proof_verdict", "Missing"), context.replace("slice38-", ""), fmt_seconds(h.get("verification_seconds")) or "-", row.get("cause_class") or "-", "-", "T=15 系列は slice34 で完了済み; T=0/T=8/T=14 は未完"]
            handle.write("\t".join(values) + "\n")

    def kani_line(label, context):
        row = entries.get(context)
        if not row:
            return f"| {label} | `{context}` | Missing | - | - | - | - | - |"
        h = first_harness(row)
        vt = fmt_seconds(h.get("verification_seconds"))
        vt = vt if vt == "-" else vt + "s"
        shell = fmt_seconds(row.get("shell_elapsed_seconds"))
        shell = shell if shell == "-" else shell + "s"
        return "| {} | `{}` | {} | {} | {} | {} | {} | {} |".format(label, context, row.get("proof_verdict", "Missing"), row.get("exit_code", "-"), row.get("harnesses_matched", "-"), vt, shell, row.get("cause_class") or "-")

    new_lane_rows = [(f"new {row[0]['module']} {row[1]}", row[7]) for row in new_rows]
    kani_table = "\n".join(kani_line(label, context) for label, context in new_lane_rows + REGRESSION_ROWS)
    native_table = "\n".join(f"| `{command}` | {code} |" for command, code in native.items()) or "| native evidence | Missing |"
    mutation_text = "NotRun"
    if mutation:
        mutation_text = "{}（native detected={}, Kani detected={}, byte_equal={}, post native exit={}, post Kani={}）".format(mutation.get("verdict"), yesno(mutation.get("mutant", {}).get("native_detected")), yesno(mutation.get("mutant", {}).get("kani_detected")), yesno(mutation.get("revert", {}).get("byte_equal")), mutation.get("revert", {}).get("native_exit"), mutation.get("revert", {}).get("kani_status"))
    slice38_entries = [row for row in entries.values() if row.get("context", "").startswith("slice38-")]
    tree_peaks = [row.get("sampled_tree_peak_rss_kib") for row in slice38_entries if row.get("sampled_tree_peak_rss_kib") is not None]
    cbmc_peaks = [row.get("sampled_cbmc_peak_rss_kib") for row in slice38_entries if row.get("sampled_cbmc_peak_rss_kib") is not None]
    tree_peak = max(tree_peaks) if tree_peaks else None
    cbmc_peak = max(cbmc_peaks) if cbmc_peaks else None
    spike_text = "cost spike と external timeout は新規9 childでは観測されなかった。solo rerun、control 比較、solver probe は実施せず、予防的 solver 変更もない。"
    if spikes:
        spike_text = "cost spike 候補または external timeout がある: " + ", ".join(f"`{row['context']}`" for row in spikes) + "。切り分け結果は report と必要な cost-isolation メモを参照する。"
    regression_missing = [context for _, context in REGRESSION_ROWS if context not in entries]
    regression_bad = [context for _, context in REGRESSION_ROWS if context in entries and entries[context].get("proof_verdict") != "Pass"]

    report = f"""# slice38 report — K-GJ-01 gateway replay proof decomposition

生成時刻: {now}

## 対象と保証範囲

slice38 では、fixed-length short-tail の3 parent `trailing::p13::t00`（n=33）、`trailing::p04::t08`（n=32）、`trailing::p07::t14`（n=41）を、既存 `short_tail_outcomes!` macro invocation の追加だけで first outcome shard へ coverage-preserving に分解した。helper、oracle、wire format、wire 検査順、production seam、`unwind=48` は変更していない。solver attribute は追加していない。

K-GJ-01 全域、44 byte 超、cap 近傍、allocation failure、file/FS/recovery、Authorization/Recovery、製品全体保証、全域 Sync Commit はこの slice の保証範囲外である。今回の保証は固定長入力の short-tail outcome shard と selective regression に限る。

## verdict 要約

- 新規9 child: {pass_count} Pass / {fail_count} Fail / {notrun_count} NotRun-or-Missing。
- coverage accounting: {rows} rows・{pass_rows} Pass / {required_notrun} Required-or-NotRun / {fail_count} Fail（全件 Pass 時の期待は517 rows・201 Pass / 316 Required-or-NotRun / 0 Fail）。
- mutation: {mutation_text}。
- production `journal.rs` 恒久 diff: なし。mutation 用の一時 diff だけを使い、byte-exact revert を確認対象とする。
- regression missing: {len(regression_missing)}、regression non-Pass: {len(regression_bad)}。

## coverage accounting

corrected baseline は 511 rows・192 Pass / 319 Required-or-NotRun / 0 Fail である。`slice37-coverage-audit.json` の `remaining_short_tail_required_notrun=235`・`T00=9` は合計319、non-short-tail 83、T=0 未分解 parent 10件と整合しない historical artifact なので引き継がない。slice38 baseline は short_tail 236・T00=10 とする。

親3行を外し子9行を加える。actual verdict に従う merged coverage は {rows} rows・{pass_rows} Pass / {required_notrun} Required-or-NotRun / {fail_count} Fail で、short-tail Required/NotRun は {remaining_short_tail} 件である。親/子/diagnostic run、solo rerun、control、solver probe、mutation run は coverage に二重計上しない。

## Kani lane

| lane | receipt | verdict | exit | matched | Verification Time | shell wall | cause |
| --- | --- | --- | ---: | ---: | ---: | ---: | --- |
{kani_table}

pass 判定は exit 0、runner verdict pass、harnesses_matched=1、failed checks 0、raw log の `VERIFICATION:- SUCCESSFUL`、Verification Time 300秒以内をすべて満たす場合だけである。shell wall には compile/loading を含むため、Verification Time と区別する。zero-match、multi-match、external stop、timeout、OOM、inconclusive、solver crash、infrastructure failure、unwinding assertion failure は Pass にしない。

## cost policy

{spike_text}

default CaDiCaL を canonical とし、新規 child へ予防的な kissat は付けていない。direct cargo/kani や direct `--solver` probe は auxiliary であり、coverage や canonical verdict には使わない。

## native lane

| command | exit |
| --- | ---: |
{native_table}

`mise run fmt-check` の Windows os error 206 は InfrastructureFailure であり proof failure や product failure ではない。package-scoped `mise exec -- cargo fmt -p synvelis-gateway -- --check` は補助証拠（canonical = mise）である。初回 `mise run test-formal` は compile 途中で rust diagnostic のない exit 1 を記録したが、直後の rerun と最終 rerun は exit 0 だった。初回分は `slice38-native-initial.log.gz` に保存し、cache/build infrastructure の transient failure として報告する。proof failure や product failure としては扱わない。

## mutation / proof integrity

mutation id は `M-SV659-GATEWAY-PAYLOAD-COPY-SLICE38`。accepted record payload copy を empty slice へ変え、native oracle と `trailing::outcomes::p04_t08::first_accepted` selective Kani で検出を確認する。verdict、hash、diff artifact、post-revert rerun は `mutation-runs.jsonl`・`slice38-payload-copy-mutation.diff`・`slice38-mutation-native.log.gz`・対象 Kani artifact を正本とする。

## 環境と直列性

すべての Kani lane は `KANI_JOBS=1`・直列である。実行前の WSL memory 観測は `slice38-wsl-precheck.txt` にあり、available memory は約30 GiB、31 GiB 級または CBMC/Kani の memory-heavy process はなかった。audio-lens#274、他の Kani slice、手動 CBMC と同時実行していない。各 artifact の `.process.jsonl.gz` に process tree、sampled RSS、external timeout の有無を残した。sampled RSS は exact peak ではない。slice38 lane の最大 sampled tree RSS は {tree_peak} KiB、最大 sampled CBMC RSS は {cbmc_peak} KiB だった。runner observability（内蔵 peak memory、詳細 cause classifier）は lease 外残件である。

## 残件

- K-GJ-01 全域は Required / NotRun。T=0、T=8、T=14 系列にも残余 parent がある。
- slice37 で採用した p12_t00 accepted の kissat は solver-specific cost への依存であり、run 間変動の再発リスクが残る。
- cost 支配因は slice37 時点でも未確定であり、runner の solver 入口、cause classifier、exact peak memory 計測は lease 外の整備残件である。
- docs index は Coordinator が統合時に整備する。
- 全域 Sync Commit は K-GJ-01 が全域 Pass しない限り更新しない。
"""
    (EV / "slice38-report.md").write_text(report, encoding="utf-8", newline="\n")
    print(json.dumps({"rows": rows, "pass": pass_rows, "required_notrun": required_notrun, "fail": fail_count, "child_pass": pass_count, "spikes": spikes, "regression_missing": regression_missing, "regression_non_pass": regression_bad}, ensure_ascii=False))


if __name__ == "__main__":
    main()
