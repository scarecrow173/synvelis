"""Render the slice 36 short-tail replacement matrix and coverage audit."""

import csv
import json
from datetime import datetime, timezone
from pathlib import Path

root = Path(__file__).resolve().parent
ledger = root / "formal-proof-runs.jsonl"
parents_spec = [
    ("trailing::p12::t00", 12, 0),
    ("trailing::p05::t08", 5, 8),
    ("trailing::p08::t14", 8, 14),
]
outcomes = [
    ("first_bad_checksum", "BadChecksum", "BadChecksum", 0, 0),
    ("first_sequence_gap", "SequenceGap", "SequenceGap", 0, 0),
    ("first_accepted", "Accepted", None, None, 1),
]
rows = []
for parent, p, t in parents_spec:
    n = 20 + p + t
    first_end = 20 + p
    module = f"p{p:02d}_t{t:02d}"
    for suffix, first, _terminal, _stop, count in outcomes:
        if suffix == "first_accepted":
            stop = "CleanEnd" if t == 0 else "TornTail"
            prefix = first_end
        else:
            stop = first
            prefix = 0
        rows.append(
            (
                parent,
                f"trailing::outcomes::{module}::{suffix}",
                n,
                p,
                t,
                "-",
                first,
                "-",
                stop,
                prefix,
                count,
            )
        )

entries = []
for line in ledger.read_text(encoding="utf-8").splitlines():
    if line.strip():
        entries.append(json.loads(line))
results = {}
for entry in entries:
    context = entry.get("context", "")
    if not context.startswith("slice36-") or "mutant" in context or "postrevert" in context:
        continue
    for harness in entry.get("harness_results") or []:
        results[harness["harness"]] = (entry, harness)

header = "parent_filter\tfilter\tn\tP\tT\tQ\tfirst\tsecond\texpected_stop\tprefix\trecords\trequirement\tverdict\treceipt\tverification_seconds\tcause\tnext\tseries_note"
lines = [header]
missing = []
for row in rows:
    parent, harness, n, p, t, q, first, second, stop, prefix, count = row
    found = results.get(harness)
    if found:
        entry, result = found
        verdict = result.get("verdict") or "NotRun"
        vt = result.get("verification_seconds")
        vt_text = "-" if vt is None else str(vt)
        cause = result.get("cause") or entry.get("cause_class") or "-"
        receipt = entry.get("context", "").removeprefix("slice36-")
    else:
        verdict, vt_text, cause, receipt = "NotRun", "-", "NotRun", "-"
        missing.append(harness)
    if verdict == "Pass":
        next_step = "-"
    elif cause in {"Unwinding assertion", "Counterexample"}:
        next_step = "反例または unwinding failure の原因を製品欠陥と harness 構成誤りへ分類する"
    else:
        next_step = "外側300秒で停止した場合は CRC 差分・seq 差分・受理 payload byte をさらに分割する"
    lines.append("\t".join(map(str, [parent, harness, n, p, t, q, first, second, stop, prefix, count, "Required", verdict, receipt, vt_text, cause, next_step, "-"])))
(root / "slice36-matrix.tsv").write_text("\n".join(lines) + "\n", encoding="utf-8", newline="\n")

with (root / "slice18-matrix.tsv").open(encoding="utf-8", newline="") as handle:
    slice18_rows = list(csv.DictReader(handle, delimiter="\t"))
slice18_by_filter = {row["filter"]: row for row in slice18_rows}
parents = sorted({row[0] for row in rows})
parent_rows_required_notrun = all(
    slice18_by_filter.get(parent, {}).get("requirement") == "Required"
    and slice18_by_filter.get(parent, {}).get("verdict") == "NotRun"
    for parent in parents
)
filters = [row[1] for row in rows]
duplicate_child_filters = sorted({name for name in filters if filters.count(name) != 1})
partition_shape = {}
for parent in parents:
    actual = [(row[6], row[8]) for row in rows if row[0] == parent]
    t = int(next(row[4] for row in rows if row[0] == parent))
    expected_tail_stop = "CleanEnd" if t == 0 else "TornTail"
    expected = sorted([
        ("BadChecksum", "BadChecksum"),
        ("SequenceGap", "SequenceGap"),
        ("Accepted", expected_tail_stop),
    ])
    source = slice18_by_filter.get(parent, {})
    dimensions_match = all(
        str(row[index]) == source[key]
        for row in rows
        if row[0] == parent
        for index, key in [(2, "n"), (3, "P"), (4, "T"), (5, "Q")]
    )
    partition_shape[parent] = sorted(actual) == expected and dimensions_match

passes = []
replacement_verdicts = []
for row in rows:
    found = results.get(row[1])
    verdict = found[1].get("verdict") if found else "NotRun"
    replacement_verdicts.append(verdict)
    passes.append(bool(found and found[1].get("verdict") == "Pass" and (found[1].get("verification_seconds") or 999) <= 300))
pass_count = replacement_verdicts.count("Pass")
notrun_count = replacement_verdicts.count("NotRun")
fail_count = replacement_verdicts.count("Fail")
row_counts = []
for slice_no in range(19, 36):
    with (root / f"slice{slice_no}-matrix.tsv").open(encoding="utf-8", newline="") as handle:
        row_counts.append((slice_no, len(list(csv.DictReader(handle, delimiter="\t")))))
expected_row_counts = [(19, 8), (20, 8), (21, 14), (22, 14)] + [(slice_no, 9) for slice_no in range(23, 36)]
merged_rows = 502 + len(rows)
merged_pass_rows = 183 + pass_count
merged_required_notrun_rows = 319 + notrun_count
merged_fail_rows = fail_count
row_accounting_valid = (
    row_counts == expected_row_counts
    and len(rows) == 9
    and merged_rows == 511
    and merged_rows == merged_pass_rows + merged_required_notrun_rows + merged_fail_rows
)
series_note = "T=15 系列は slice34 で完了済み; T=0/T=8/T=14 は未完"
lines = [
    line[:-1] + series_note if line.startswith("trailing::p") and line.endswith("\t-") else line
    for line in lines
]
(root / "slice36-matrix.tsv").write_text("\n".join(lines) + "\n", encoding="utf-8", newline="\n")
t15_series_complete = True
audit = {
    "schema": "syn.sv659.slice36-coverage-audit/v1",
    "generated_at": datetime.now(timezone.utc).isoformat().replace("+00:00", "Z"),
    "slice35_merged_rows": 505,
    "replacement_parent_rows": 3,
    "retained_slice35_rows": 502,
    "replacement_child_rows": len(rows),
    "merged_rows": merged_rows,
    "merged_pass_rows": merged_pass_rows,
    "merged_required_notrun_rows": merged_required_notrun_rows,
    "merged_fail_rows": merged_fail_rows,
    "merged_count_basis": "slice35 report の183 Pass / 322 Required・NotRun / 505行に対し、NotRun親3行を除いた502行へ子9行を加える。実際に Pass した子行数だけ Pass へ移す。全9件 Pass なら511行・192 Pass / 319 Required・NotRun / 0 Fail。親行と diagnostic run は二重計上しない",
    "parents": parents,
    "parent_rows_required_notrun": parent_rows_required_notrun,
    "duplicate_child_filters": duplicate_child_filters,
    "partition_shape": partition_shape,
    "all_replacement_rows_pass": all(passes),
    "all_pass_within_300_seconds": all(passes),
    "t15_series_complete": t15_series_complete,
    "t15_series_completion_source": "slice34",
    "t00_series_complete": False,
    "t08_series_complete": False,
    "t14_series_complete": False,
    "remaining_short_tail_required_notrun_if_all_pass": 236,
    "remaining_short_tail_required_notrun_by_tail_if_all_pass": {"T00": 10, "T01": 22, "T02": 23, "T03": 22, "T04": 20, "T05": 20, "T06": 19, "T07": 17, "T08": 5, "T09": 16, "T10": 15, "T11": 14, "T12": 13, "T13": 12, "T14": 8, "T15": 0},
    "coverage_accounting_valid": row_accounting_valid and not duplicate_child_filters and parent_rows_required_notrun and all(partition_shape.values()),
    "replacement_execution_complete": not missing,
    "missing_results": missing,
}
(root / "slice36-coverage-audit.json").write_text(json.dumps(audit, ensure_ascii=False, indent=2) + "\n", encoding="utf-8", newline="\n")

series_completion = {
    "series": "trailing short-tail T=15 P00..P09",
    "status": "complete",
    "source_slice": "slice34",
    "basis": "slice34 で trailing::outcomes::p00_t15 の3 child が Pass し、trailing::p01::t15 から trailing::p09::t15 までは slice23〜33 の matrix で3 childずつ Pass済み",
    "global_property_verdict": "NotRun",
    "note": "slice36 はこの完了済み系列を引き継ぐだけであり、T=15 完結を slice36 の成果として再計上しない",
}
ledger_lines = []
series_note_written = False
for line in ledger.read_text(encoding="utf-8").splitlines():
    if not line.strip():
        continue
    entry = json.loads(line)
    if entry.get("context") == "slice36-p12-t00" and "series_completion" not in entry:
        entry["series_completion"] = series_completion
        series_note_written = True
        line = json.dumps(entry, ensure_ascii=False, separators=(",", ":"))
    elif entry.get("context") == "slice36-p12-t00":
        series_note_written = True
    ledger_lines.append(line)
if series_note_written:
    ledger.write_text("\n".join(ledger_lines) + "\n", encoding="utf-8", newline="\n")
print(json.dumps({"rows": len(rows), "passed": sum(passes), "missing": len(missing), "series_note_written": series_note_written}))
