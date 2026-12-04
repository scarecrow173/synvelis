"""Render the slice 22 terminal-header replacement matrix and coverage audit."""

import csv
import json
from datetime import datetime, timezone
from pathlib import Path

root = Path(__file__).resolve().parent
ledger = root / "formal-proof-runs.jsonl"
terminals = [
    ("accepted_bad_magic", "BadMagic", "BadMagic"),
    ("accepted_bad_version", "BadVersion", "BadVersion"),
    ("accepted_bad_reserved", "BadReserved", "BadReserved"),
    ("accepted_declared_length", "DeclaredLength", "BadLength"),
    ("accepted_truncated_payload_or_crc", "TruncatedPayloadOrCrc", "TornTail"),
]
rows = []
for parent, p, t in [("trailing::p01::t17", 1, 17), ("trailing::p02::t18", 2, 18)]:
    n = 20 + p + t
    first_end = 20 + p
    module = f"p{p:02d}_t{t:02d}"
    rows.extend(
        [
            (parent, f"trailing::outcomes::{module}::first_bad_checksum", n, p, t, "-", "BadChecksum", "Any", "BadChecksum", 0, 0),
            (parent, f"trailing::outcomes::{module}::first_sequence_gap", n, p, t, "-", "SequenceGap", "Any", "SequenceGap", 0, 0),
            *[
                (
                    parent,
                    f"trailing::outcomes::{module}::{suffix}",
                    n,
                    p,
                    t,
                    "-",
                    "Accepted",
                    terminal,
                    stop,
                    first_end,
                    1,
                )
                for suffix, terminal, stop in terminals
            ],
        ]
    )
entries = []
for line in ledger.read_text(encoding="utf-8").splitlines():
    if line.strip():
        entries.append(json.loads(line))
results = {}
for entry in entries:
    context = entry.get("context", "")
    if not context.startswith("slice22-") or "mutant" in context or "postrevert" in context:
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
        receipt = entry.get("context", "").removeprefix("slice22-")
    else:
        verdict, vt_text, cause, receipt = "NotRun", "-", "NotRun", "-"
        missing.append(harness)
    if verdict == "Pass":
        next_step = "-"
    elif cause in {"Unwinding assertion", "Counterexample"}:
        next_step = "反例または unwinding failure の原因を製品欠陥と harness 構成誤りへ分類する"
    else:
        next_step = "外側300秒で停止した場合は terminal 種別内の未使用 byte をさらに固定するか処理境界を分解する"
    lines.append("\t".join(map(str, [parent, harness, n, p, t, q, first, second, stop, prefix, count, "Required", verdict, receipt, vt_text, cause, next_step])))
(root / "slice22-matrix.tsv").write_text("\n".join(lines) + "\n", encoding="utf-8", newline="\n")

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
expected_shapes = {}
for parent in parents:
    expected_shapes[parent] = [
        ("BadChecksum", "Any"),
        ("SequenceGap", "Any"),
        ("Accepted", "BadMagic"),
        ("Accepted", "BadVersion"),
        ("Accepted", "BadReserved"),
        ("Accepted", "DeclaredLength"),
        ("Accepted", "TruncatedPayloadOrCrc"),
    ]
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
with (root / "slice20-matrix.tsv").open(encoding="utf-8", newline="") as handle:
    slice20_child_rows = list(csv.DictReader(handle, delimiter="\t"))
with (root / "slice21-matrix.tsv").open(encoding="utf-8", newline="") as handle:
    slice21_child_rows = list(csv.DictReader(handle, delimiter="\t"))
row_accounting_valid = (
    len(slice18_rows) == 397
    and len(slice19_child_rows) == 8
    and len(slice20_child_rows) == 8
    and len(slice21_child_rows) == 14
    and len(rows) == 14
    and len(slice18_rows) - 2 + len(slice19_child_rows) - 2 + len(slice20_child_rows) - 2 + len(slice21_child_rows) - 2 + len(rows) == 433
)
audit = {
    "schema": "syn.sv659.slice22-coverage-audit/v1",
    "generated_at": datetime.now(timezone.utc).isoformat().replace("+00:00", "Z"),
    "slice21_merged_rows": 421,
    "replacement_parent_rows": 2,
    "retained_slice21_rows": 419,
    "replacement_child_rows": len(rows),
    "merged_rows": 433,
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
(root / "slice22-coverage-audit.json").write_text(json.dumps(audit, ensure_ascii=False, indent=2) + "\n", encoding="utf-8", newline="\n")
print(json.dumps({"rows": len(rows), "passed": sum(passes), "missing": len(missing)}))
