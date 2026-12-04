"""Render the slice 26 class-outcome replacement matrix and coverage audit."""

import json
from datetime import datetime, timezone
from pathlib import Path

root = Path(__file__).resolve().parent
repo = root.parents[1]
ledger = root / "formal-proof-runs.jsonl"

single = [
    ("replay_class_payload00_bounded", "replay_class_payload00_outcomes", 20, 0),
    ("replay_class_payload24_bounded", "replay_class_payload24_outcomes", 44, 24),
]
outcomes = [
    ("bad_checksum", "BadChecksum", 0, 0),
    ("sequence_gap", "SequenceGap", 0, 0),
    ("accepted", "CleanEnd", None, 1),
]
rows = []
for parent, module, n, payload in single:
    for suffix, stop, prefix, count in outcomes:
        rows.append({
            "parent_filter": parent,
            "filter": f"proofs::{module}::{suffix}",
            "input_len": n,
            "shape": f"payload{payload:02d}",
            "outcome": suffix,
            "expected_stop": stop,
            "prefix": n if prefix is None else prefix,
            "records": count,
        })
two_outcomes = [
    ("first_bad_checksum", "BadChecksum", 0, 0),
    ("second_bad_checksum", "BadChecksum", 20, 1),
    ("accepted_short_tail", "TornTail", 40, 2),
]
for suffix, stop, prefix, count in two_outcomes:
    rows.append({
        "parent_filter": "replay_class_two_minimum_frames_bounded",
        "filter": f"proofs::replay_class_two_minimum_frames_outcomes::{suffix}",
        "input_len": 44,
        "shape": "two_empty_frames_tail04",
        "outcome": suffix,
        "expected_stop": stop,
        "prefix": prefix,
        "records": count,
    })

entries = [json.loads(line) for line in ledger.read_text(encoding="utf-8").splitlines() if line.strip()]
results = {}
for entry in entries:
    context = entry.get("context", "")
    if not context.startswith("slice26-class-") or "mutant" in context or "postrevert" in context:
        continue
    for harness in entry.get("harness_results") or []:
        results[harness["harness"]] = (entry, harness)

header = "parent_filter\tfilter\tinput_len\tshape\toutcome\texpected_stop\tprefix\trecords\trequirement\tverdict\treceipt\tverification_seconds\tcause\tnext"
lines = [header]
missing = []
passes = []
for row in rows:
    found = results.get(row["filter"])
    if found:
        entry, result = found
        verdict = result.get("verdict") or "NotRun"
        seconds = result.get("verification_seconds")
        vt = "-" if seconds is None else str(seconds)
        cause = result.get("cause") or entry.get("cause_class") or "-"
        receipt = entry.get("context", "").removeprefix("slice26-")
    else:
        verdict, vt, cause, receipt = "NotRun", "-", "NotRun", "-"
        missing.append(row["filter"])
    passed = verdict == "Pass" and seconds is not None and seconds <= 300
    passes.append(passed)
    next_step = "-" if passed else "外側300秒または失敗の原因を分類し、次の shape/outcome 境界へ分解する"
    lines.append("\t".join(map(str, [
        row["parent_filter"], row["filter"], row["input_len"], row["shape"], row["outcome"],
        row["expected_stop"], row["prefix"], row["records"], "Required", verdict, receipt, vt, cause, next_step,
    ])))
(root / "slice26-matrix.tsv").write_text("\n".join(lines) + "\n", encoding="utf-8", newline="\n")

main = (repo / "crates/synvelis-gateway/tests/formal_journal/main.rs").read_text(encoding="utf-8")
frame = (repo / "crates/synvelis-gateway/tests/formal_journal/frame_outcome.rs").read_text(encoding="utf-8")
required_snippets = {
    "shared_difference_reparameterization": "kani::assume(difference != 0);\n        crc ^ difference" in frame,
    "correct_crc_for_non_mismatch": "constrain_checksum(frame, matches!(outcome, FrameOutcome::BadChecksum));" in frame,
    "single_frame_helper_uses_shared_constraint": "constrain_complete_frame(&mut bytes, 0, outcome);" in main,
    "single_frame_generic_oracle": "assert_single_replay_contract(&bytes);" in main,
    "single_frame_prefix_replay": "assert_prefix_at::<FIRST_END>(&bytes, &out);" in main,
    "two_frame_first_bad_shard": "TwoMinimumFramesOutcome::FirstBadChecksum" in main,
    "two_frame_second_bad_shard": "TwoMinimumFramesOutcome::SecondBadChecksum" in main,
    "two_frame_accepted_shard": "TwoMinimumFramesOutcome::AcceptedShortTail" in main,
}
parents_absent = {
    parent: f"fn {parent}()" not in main
    for parent in [row[0] for row in single] + ["replay_class_two_minimum_frames_bounded"]
}
modules_present = {
    module: module in main
    for _, module, _, _ in single
}
modules_present["replay_class_two_minimum_frames_outcomes"] = "mod replay_class_two_minimum_frames_outcomes" in main
coverage_rule = {
    "single_frame": "stored checksum S と独立 CRC C、wire seq s について S != C、S = C ∧ s != 0、S = C ∧ s = 0 の3領域。非零差分 d による S = C xor d は不一致領域への全射",
    "two_minimum_frames": "第1 CRC 不一致、第1 CRC 一致かつ第2 CRC 不一致、両方一致の3領域。seq は親と同じく 0,1 に固定し、末尾4 byte は任意",
}
audit = {
    "schema": "syn.sv659.slice26-class-coverage-audit/v1",
    "generated_at": datetime.now(timezone.utc).isoformat().replace("+00:00", "Z"),
    "replacement_child_rows": len(rows),
    "parents_replaced_not_double_counted": all(parents_absent.values()),
    "parents_absent": parents_absent,
    "child_modules_present": modules_present,
    "required_snippets": required_snippets,
    "coverage_rule": coverage_rule,
    "oracle_preserved": required_snippets["single_frame_generic_oracle"] and required_snippets["single_frame_prefix_replay"],
    "all_replacement_rows_pass": all(passes),
    "all_pass_within_300_seconds": all(passes),
    "replacement_execution_complete": not missing,
    "missing_results": missing,
}
audit["coverage_accounting_valid"] = (
    audit["parents_replaced_not_double_counted"]
    and all(modules_present.values())
    and all(required_snippets.values())
)
(root / "slice26-coverage-audit.json").write_text(json.dumps(audit, ensure_ascii=False, indent=2) + "\n", encoding="utf-8", newline="\n")
print(json.dumps({"rows": len(rows), "passed": sum(passes), "missing": len(missing), "audit": audit["coverage_accounting_valid"]}))
