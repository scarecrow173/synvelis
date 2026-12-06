"""Render the slice 33 short-tail replacement matrix and coverage audit."""

import csv
import json
from datetime import datetime, timezone
from pathlib import Path

root = Path(__file__).resolve().parent
ledger = root / "formal-proof-runs.jsonl"
parents_spec = [
    ("trailing::p09::t00", 9, 0),
    ("trailing::p14::t08", 14, 8),
    ("trailing::p01::t15", 1, 15),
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
    if not context.startswith("slice33-") or "mutant" in context or "postrevert" in context:
        continue
    for harness in entry.get("harness_results") or []:
        results[harness["harness"]] = (entry, harness)

header = "parent_filter\tfilter\tn\tP\tT\tQ\tfirst\tsecond\texpected_stop\tprefix\trecords\trequirement\tverdict\treceipt\tverification_seconds\tcause\tnext"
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
        receipt = entry.get("context", "").removeprefix("slice33-")
    else:
        verdict, vt_text, cause, receipt = "NotRun", "-", "NotRun", "-"
        missing.append(harness)
    if verdict == "Pass":
        next_step = "-"
    elif cause in {"Unwinding assertion", "Counterexample"}:
        next_step = "反例または unwinding failure の原因を製品欠陥と harness 構成誤りへ分類する"
    else:
        next_step = "外側300秒で停止した場合は CRC 差分・seq 差分・受理 payload byte をさらに分割する"
    lines.append("\t".join(map(str, [parent, harness, n, p, t, q, first, second, stop, prefix, count, "Required", verdict, receipt, vt_text, cause, next_step])))
(root / "slice33-matrix.tsv").write_text("\n".join(lines) + "\n", encoding="utf-8", newline="\n")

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
for slice_no in range(19, 33):
    with (root / f"slice{slice_no}-matrix.tsv").open(encoding="utf-8", newline="") as handle:
        row_counts.append((slice_no, len(list(csv.DictReader(handle, delimiter="\t")))))
expected_row_counts = [(19, 8), (20, 8), (21, 14), (22, 14)] + [(slice_no, 9) for slice_no in range(23, 33)]
merged_rows = 484 + len(rows)
merged_pass_rows = 156 + pass_count
merged_required_notrun_rows = 328 + notrun_count
merged_fail_rows = fail_count
row_accounting_valid = (
    row_counts == expected_row_counts
    and len(rows) == 9
    and merged_rows == 493
    and merged_rows == merged_pass_rows + merged_required_notrun_rows + merged_fail_rows
)
audit = {
    "schema": "syn.sv659.slice33-coverage-audit/v1",
    "generated_at": datetime.now(timezone.utc).isoformat().replace("+00:00", "Z"),
    "slice32_merged_rows": 487,
    "replacement_parent_rows": 3,
    "retained_slice32_rows": 484,
    "replacement_child_rows": len(rows),
    "merged_rows": merged_rows,
    "merged_pass_rows": merged_pass_rows,
    "merged_required_notrun_rows": merged_required_notrun_rows,
    "merged_fail_rows": merged_fail_rows,
    "merged_count_basis": "slice32 report の156 Pass / 331 Required・NotRun / 487行に対し、NotRun親3行を除いた484行へ子9行を加える。実際に Pass した子行数だけ Pass へ移す。全9件 Pass なら493行・165 Pass / 328 Required・NotRun / 0 Fail。親行と diagnostic run は二重計上しない",
    "parents": parents,
    "parent_rows_required_notrun": parent_rows_required_notrun,
    "duplicate_child_filters": duplicate_child_filters,
    "partition_shape": partition_shape,
    "all_replacement_rows_pass": all(passes),
    "all_pass_within_300_seconds": all(passes),
    "coverage_accounting_valid": row_accounting_valid and not duplicate_child_filters and parent_rows_required_notrun and all(partition_shape.values()),
    "replacement_execution_complete": not missing,
    "missing_results": missing,
}
(root / "slice33-coverage-audit.json").write_text(json.dumps(audit, ensure_ascii=False, indent=2) + "\n", encoding="utf-8", newline="\n")
print(json.dumps({"rows": len(rows), "passed": sum(passes), "missing": len(missing)}))
