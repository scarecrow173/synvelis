"""Render the slice 20 replacement matrix and coverage audit from proof ledger rows."""
import csv
import json
from datetime import datetime, timezone
from pathlib import Path

root = Path(__file__).resolve().parent
ledger = root / "formal-proof-runs.jsonl"
rows = [
    ("trailing::p20::t04", "trailing::outcomes::p20_t04::first_bad_checksum", 44, 20, 4, "-", "BadChecksum", "-", "BadChecksum", 0, 0),
    ("trailing::p20::t04", "trailing::outcomes::p20_t04::first_sequence_gap", 44, 20, 4, "-", "SequenceGap", "-", "SequenceGap", 0, 0),
    ("trailing::p20::t04", "trailing::outcomes::p20_t04::first_accepted", 44, 20, 4, "-", "Accepted", "-", "TornTail", 40, 1),
    ("trailing::p00::t21::q00", "trailing::outcomes::p00_t21_q00::first_bad_checksum", 41, 0, 21, 0, "BadChecksum", "Any", "BadChecksum", 0, 0),
    ("trailing::p00::t21::q00", "trailing::outcomes::p00_t21_q00::first_sequence_gap", 41, 0, 21, 0, "SequenceGap", "Any", "SequenceGap", 0, 0),
    ("trailing::p00::t21::q00", "trailing::outcomes::p00_t21_q00::second_bad_checksum", 41, 0, 21, 0, "Accepted", "BadChecksum", "BadChecksum", 20, 1),
    ("trailing::p00::t21::q00", "trailing::outcomes::p00_t21_q00::second_sequence_gap", 41, 0, 21, 0, "Accepted", "SequenceGap", "SequenceGap", 20, 1),
    ("trailing::p00::t21::q00", "trailing::outcomes::p00_t21_q00::second_accepted", 41, 0, 21, 0, "Accepted", "Accepted", "TornTail", 40, 2),
]
entries = []
for line in ledger.read_text(encoding="utf-8").splitlines():
    if line.strip():
        entries.append(json.loads(line))
results = {}
for entry in entries:
    context = entry.get("context", "")
    if not context.startswith("slice20-") or "mutant" in context or "postrevert" in context:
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
        receipt = entry.get("context", "").removeprefix("slice20-")
    else:
        verdict, vt_text, cause, receipt = "NotRun", "-", "NotRun", "-"
        missing.append(harness)
    next_step = "-" if verdict == "Pass" else "外側300秒で停止した場合は outcome 内をさらに分割する"
    lines.append("\t".join(map(str, [parent, harness, n, p, t, q, first, second, stop, prefix, count, "Required", verdict, receipt, vt_text, cause, next_step])))
(root / "slice20-matrix.tsv").write_text("\n".join(lines) + "\n", encoding="utf-8", newline="\n")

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
expected_shapes = {
    "trailing::p20::t04": [
        ("BadChecksum", "-"),
        ("SequenceGap", "-"),
        ("Accepted", "-"),
    ],
    "trailing::p00::t21::q00": [
        ("BadChecksum", "Any"),
        ("SequenceGap", "Any"),
        ("Accepted", "BadChecksum"),
        ("Accepted", "SequenceGap"),
        ("Accepted", "Accepted"),
    ],
}
partition_shape = {}
for parent in parents:
    actual = [(row[6], row[7]) for row in rows if row[0] == parent]
    shape_matches = sorted(actual) == sorted(expected_shapes[parent])
    source = slice18_by_filter.get(parent, {})
    dimensions_match = all(
        str(row[index]) == source[key]
        for row in rows
        if row[0] == parent
        for index, key in [(2, "n"), (3, "P"), (4, "T"), (5, "Q")]
    )
    partition_shape[parent] = shape_matches and dimensions_match
passes = []
for row in rows:
    found = results.get(row[1])
    passes.append(bool(found and found[1].get("verdict") == "Pass" and (found[1].get("verification_seconds") or 999) <= 300))
with (root / "slice19-matrix.tsv").open(encoding="utf-8", newline="") as handle:
    slice19_child_rows = list(csv.DictReader(handle, delimiter="\t"))
row_accounting_valid = (
    len(slice18_rows) == 397
    and len(slice19_child_rows) == 8
    and len(rows) == 8
    and len(slice18_rows) - 2 + len(slice19_child_rows) - 2 + len(rows) == 409
)
audit = {
    "schema": "syn.sv659.slice20-coverage-audit/v1",
    "generated_at": datetime.now(timezone.utc).isoformat().replace("+00:00", "Z"),
    "slice19_merged_rows": 403,
    "replacement_parent_rows": 2,
    "retained_slice19_rows": 401,
    "replacement_child_rows": 8,
    "merged_rows": 409,
    "parents": ["trailing::p00::t21::q00", "trailing::p20::t04"],
    "parent_rows_required_notrun": parent_rows_required_notrun,
    "duplicate_child_filters": duplicate_child_filters,
    "partition_shape": partition_shape,
    "all_replacement_rows_pass": all(passes),
    "all_pass_within_300_seconds": all(passes),
    "coverage_accounting_valid": row_accounting_valid and not missing and not duplicate_child_filters and parent_rows_required_notrun and all(partition_shape.values()),
    "missing_results": missing,
}
(root / "slice20-coverage-audit.json").write_text(json.dumps(audit, ensure_ascii=False, indent=2) + "\n", encoding="utf-8", newline="\n")
print(json.dumps({"rows": len(rows), "passed": sum(passes), "missing": len(missing)}))
