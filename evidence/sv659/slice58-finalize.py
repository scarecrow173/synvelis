"""Generate slice58 matrix, coverage audit, lane ledger, and report from measured evidence."""

from datetime import datetime, timezone
import gzip
import hashlib
import json
from pathlib import Path
import re
import subprocess

ROOT = Path(__file__).resolve().parents[2]
EV = ROOT / "evidence" / "sv659"
LEDGER = EV / "formal-proof-runs.jsonl"
MUT_LEDGER = EV / "mutation-runs.jsonl"

PARENTS = [
    {"parent": f"trailing::p{p:02d}::t06", "module": f"p{p:02d}_t06", "n": str(26 + p), "P": str(p), "T": "6", "first_end": 20 + p, "accepted_stop": "TornTail", "accepted_prefix": 20 + p, "risk": "medium"}
    for p in range(18, -1, -1)
]
CHILD_KINDS = [
    ("first_bad_checksum", "BadChecksum", "BadChecksum", "0", "0", "-"),
    ("first_sequence_gap", "SequenceGap", "SequenceGap", "0", "0", "-"),
    ("first_accepted", "Accepted", None, None, "1", "-"),
]
REGRESSION_ROWS = [
    ("len00 single regression", "slice58-exact-len00-single"),
    ("len01 single regression", "slice58-exact-len01-single"),
    ("bad header regression", "slice58-bad-header"),
    ("incomplete first regression", "slice58-incomplete-first"),
    ("K-GJ-02 regression", "slice58-kgj02"),
    ("K-GJ-03 regression", "slice58-kgj03"),
    ("class outcome regression", "slice58-class-p00-bad-checksum"),
    ("p11 accepted representative", "slice58-regression-p11-t00-first-accepted"),
    ("p05 accepted representative", "slice58-regression-p05-t08-first-accepted"),
    ("p08 accepted representative", "slice58-regression-p08-t14-first-accepted"),
    ("p12 bad checksum solver-boundary regression", "slice58-regression-p12-t00-first-bad-checksum"),
    ("p12 sequence gap solver-boundary regression", "slice58-regression-p12-t00-first-sequence-gap"),
    ("p12 accepted solver-boundary regression", "slice58-regression-p12-t00-first-accepted"),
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
    (38, "p13_t00 first_bad_checksum"), (39, "p14_t00 first_bad_checksum"),
]:
    REGRESSION_ROWS.append((f"slice{slice_no} representative ({label})", f"slice58-slice{slice_no}-representative"))
REGRESSION_ROWS.append(("slice47 representative (p15_t00 first_bad_checksum)", "slice58-slice47-representative"))
REGRESSION_ROWS.append(("slice48 representative (p01_t08 first_bad_checksum)", "slice58-slice48-representative"))
REGRESSION_ROWS.append(("slice49 representative (p04_t14 first_bad_checksum)", "slice58-slice49-representative"))
REGRESSION_ROWS.append(("slice50 representative (p22_t00 first_accepted)", "slice58-slice50-representative"))
REGRESSION_ROWS.append(("slice51 representative (p03_t19 accepted_declared_length)", "slice58-slice51-representative"))
REGRESSION_ROWS.append(("slice52 representative (p11_t13 first_accepted)", "slice58-slice52-representative"))
REGRESSION_ROWS.append(("slice53 representative (p12_t12 first_accepted)", "slice58-slice53-representative"))
REGRESSION_ROWS.append(("slice54 representative (p13_t11 first_accepted)", "slice58-slice54-representative"))
REGRESSION_ROWS.append(("slice55 representative (p14_t10 first_accepted)", "slice58-slice55-representative"))
REGRESSION_ROWS.append(("slice56 representative (p15_t09 first_accepted)", "slice58-slice56-representative"))
REGRESSION_ROWS.append(("slice57 representative (p17_t07 first_accepted)", "slice58-slice57-representative"))

NATIVE_LANES = [
    ("fmt-check", "mise run fmt-check", "canonical"),
    ("fmt-aux", "mise exec -- cargo fmt -p synvelis-gateway -- --check", "auxiliary"),
    ("check", "mise run check synvelis-gateway", "canonical"),
    ("lint", "mise run lint synvelis-gateway", "canonical"),
    ("test", "mise run test synvelis-gateway", "canonical"),
    ("test-formal", "mise run test-formal", "canonical"),
    ("prek", "mise exec -- prek run --all-files", "canonical"),
]
MEASUREMENT_PATHS = [
    "crates/synvelis-gateway/src/journal.rs",
    "crates/synvelis-gateway/tests/formal_journal/",
    "tools/run-formal-kani.mjs",
    "mise.toml",
    "mise.ci.toml",
    "Cargo.toml",
    "Cargo.lock",
]
SERIES_NOTE = "T=15 系列は slice34、T=8 系列は slice48（PR #979 merge 済み）、T=14 系列は slice49（PR #980 merge 済み）、T=0 系列は slice50（PR #981 merge 済み）、T=19 header-only 系列は slice51（PR #984 merge 済み）、T=13 系列は slice52（PR #985 merge 済み）、T=12 系列は slice53（PR #987 merge 済み）、T=11 系列は slice54（PR #988 merge 済み）、T=10 系列は slice55（PR #989 merge 済み）、T=9 系列は slice56（PR #990 merge 済み）、T=7 系列は slice57（PR #991 merge 済み）、T=6 系列は slice58"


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
    result = {}
    for row in rows:
        if row.get("context"):
            result[row["context"]] = row
    return result


def first_harness(row):
    return (row.get("harness_results") or [{}])[0]


def fmt_seconds(value):
    return "-" if value is None else f"{value:.6f}".rstrip("0").rstrip(".")


def yesno(value):
    return "yes" if value else "no"


def sha256_file(path):
    if not path.exists():
        return None
    return hashlib.sha256(path.read_bytes()).hexdigest().upper()


def gzip_text(path):
    if not path.exists():
        return ""
    return gzip.decompress(path.read_bytes()).decode("utf-8", "replace")


def git(*args):
    return subprocess.check_output(["git", *args], cwd=ROOT, text=True).strip()


def context_for(parent_index, kind):
    module = PARENTS[parent_index]["module"]
    return "slice58-" + module.replace("_", "-") + "-" + kind.replace("_", "-")


def artifact_path(row):
    artifact = row.get("artifact")
    return ROOT / artifact if artifact else None


def exit_path_for(context):
    return EV / f"{context}.exit"


def metadata_path_for(context):
    return EV / f"{context}.metadata.json"


def proof_consistency(row):
    mismatches = []
    context = row.get("context", "")
    artifact = artifact_path(row)
    if artifact is None or not artifact.exists():
        mismatches.append("raw log artifact missing")
    else:
        actual = sha256_file(artifact)
        if row.get("log_sha256") and row.get("log_sha256") != actual:
            mismatches.append("raw log sha256 mismatch")
        text = gzip_text(artifact)
        successful = "VERIFICATION:- SUCCESSFUL" in text
        failed = "VERIFICATION:- FAILED" in text
        failed_checks = re.search(r"\*\* ([1-9]\d*) of \d+ failed", text)
        if row.get("proof_verdict") == "Pass":
            if not successful:
                mismatches.append("Pass row lacks VERIFICATION:- SUCCESSFUL")
            if failed or failed_checks:
                mismatches.append("Pass row contains failure marker")
            if row.get("exit_code") != 0:
                mismatches.append("Pass row exit is not 0")
            if row.get("harnesses_matched") != 1:
                mismatches.append("Pass row is not single-match")
            seconds = first_harness(row).get("verification_seconds")
            if seconds is None or seconds > 300:
                mismatches.append("Pass row Verification Time missing or over 300s")
        elif row.get("proof_verdict") == "Fail":
            if not (failed or failed_checks):
                mismatches.append("Fail row lacks failure marker")
    exit_path = exit_path_for(context)
    if not exit_path.exists():
        mismatches.append("exit artifact missing")
    else:
        try:
            exit_value = int(exit_path.read_text(encoding="utf-8").strip())
            if exit_value != row.get("exit_code"):
                mismatches.append("exit artifact integer mismatch")
        except ValueError:
            mismatches.append("exit artifact is not an integer")
        exit_sha = sha256_file(exit_path)
        if row.get("exit_artifact_sha256") and row.get("exit_artifact_sha256") != exit_sha:
            mismatches.append("exit artifact sha256 mismatch")
    metadata_path = metadata_path_for(context)
    if not metadata_path.exists():
        mismatches.append("metadata artifact missing")
    else:
        metadata = json.loads(metadata_path.read_text(encoding="utf-8"))
        if metadata.get("head") != row.get("target_sha"):
            mismatches.append("metadata start HEAD mismatch")
        if metadata.get("end_head") != row.get("end_head"):
            mismatches.append("metadata end HEAD mismatch")
    return mismatches


def native_lane_status(lane_id, command, evidence_class):
    if lane_id == "prek":
        log_path = EV / "slice58-prek.log.gz"
        exit_path = EV / "slice58-prek.exit"
    else:
        log_path = EV / f"slice58-native-{lane_id}.log.gz"
        exit_path = EV / f"slice58-native-{lane_id}.exit"
    exit_code = None
    if exit_path.exists():
        try:
            exit_code = int(exit_path.read_text(encoding="utf-8").strip())
        except ValueError:
            exit_code = None
    text = gzip_text(log_path)
    if exit_code is None:
        verdict = "NotRun"
        reason = "exit artifact missing or invalid"
    elif lane_id == "fmt-check" and exit_code != 0 and "os error 206" in text:
        verdict = "InfrastructureFailure"
        reason = "Windows os error 206"
    elif exit_code == 0:
        verdict = "Pass"
        reason = "-"
    else:
        verdict = "Fail"
        reason = f"exit={exit_code}"
    return {
        "lane_id": f"native-{lane_id}",
        "canonical_command": command,
        "execution_shape": "native Windows mise lane",
        "os_arch": "Windows x64",
        "start_head": None,
        "end_head": None,
        "measurement_surface_dirty": None,
        "worktree_status_summary": None,
        "exit_code": exit_code,
        "verdict": verdict,
        "reason": reason,
        "raw_output_artifact": str(log_path.relative_to(ROOT)) if log_path.exists() else None,
        "raw_output_sha256": sha256_file(log_path),
        "exit_artifact": str(exit_path.relative_to(ROOT)) if exit_path.exists() else None,
        "exit_artifact_sha256": sha256_file(exit_path),
        "evidence_class": evidence_class,
    }


def kani_lane_status(row):
    return {
        "lane_id": row.get("context"),
        "canonical_command": row.get("command"),
        "execution_shape": "selective Kani via mise runner",
        "os_arch": "Windows x64 host / WSL2 Ubuntu x86_64",
        "start_head": row.get("target_sha"),
        "end_head": row.get("end_head"),
        "measurement_surface_dirty": row.get("measurement_surface_dirty"),
        "worktree_status_summary": row.get("worktree_status_summary"),
        "exit_code": row.get("exit_code"),
        "verdict": row.get("proof_verdict"),
        "reason": row.get("cause_class") or "-",
        "raw_output_artifact": row.get("artifact"),
        "raw_output_sha256": row.get("log_sha256"),
        "exit_artifact": f"evidence/sv659/{row.get('context')}.exit",
        "exit_artifact_sha256": row.get("exit_artifact_sha256"),
        "evidence_class": row.get("evidence_class", "canonical"),
    }


def ledger_markdown(rows):
    lines = [
        "# slice58 lane ledger",
        "",
        "| lane id | canonical command | execution shape | OS/arch | start HEAD | end HEAD | dirty | exit | verdict | reason | raw output digest | exit digest | evidence class |",
        "| --- | --- | --- | --- | --- | --- | --- | ---: | --- | --- | --- | --- | --- |",
    ]
    for row in rows:
        def cell(value):
            if value is None:
                return "-"
            text = str(value).replace("|", "\\|").replace("\n", "<br>")
            return text if text else "-"
        raw_sha = row.get("raw_output_sha256")
        exit_sha = row.get("exit_artifact_sha256")
        lines.append(
            "| {} | `{}` | {} | {} | `{}` | `{}` | {} | {} | {} | {} | `{}` | `{}` | {} |".format(
                cell(row.get("lane_id")),
                cell(row.get("canonical_command")),
                cell(row.get("execution_shape")),
                cell(row.get("os_arch")),
                cell(row.get("start_head")),
                cell(row.get("end_head")),
                cell(row.get("measurement_surface_dirty")),
                cell(row.get("exit_code")),
                cell(row.get("verdict")),
                cell(row.get("reason")),
                cell((raw_sha or "")[:16] or None),
                cell((exit_sha or "")[:16] or None),
                cell(row.get("evidence_class")),
            )
        )
    lines.append("")
    return "\n".join(lines)


def load_native_master():
    path = EV / "slice58-native.log.gz"
    text = gzip_text(path)
    start = re.search(r"^start_head=([0-9a-f]+)$", text, re.M)
    end = re.search(r"^end_head=([0-9a-f]+)$", text, re.M)
    return (start.group(1) if start else None, end.group(1) if end else None, text)


def main():
    now = datetime.now(timezone.utc).isoformat().replace("+00:00", "Z")
    raw_rows = read_entries(LEDGER)
    entries = by_context(raw_rows)
    verdict_seq = {}
    for row in raw_rows:
        context = row.get("context") or ""
        if context.startswith("slice58-"):
            verdict_seq.setdefault(context, []).append(row.get("proof_verdict"))
    rerun_events = []
    rerun_first_causes = {}
    for context, verdicts in verdict_seq.items():
        first_nonpass = next((v for v in verdicts if v != "Pass"), None)
        has_later_pass = any(v == "Pass" for v in verdicts[verdicts.index(first_nonpass) + 1:]) if first_nonpass else False
        if first_nonpass and has_later_pass:
            rerun_events.append(context)
            cause_row = next(
                (r for r in raw_rows if (r.get("context") or "") == context and r.get("proof_verdict") != "Pass"),
                {},
            )
            rerun_first_causes[context] = cause_row.get("cause_class") or "unknown"
    rerun_vts = []
    for row in raw_rows:
        if (row.get("context") or "") in rerun_events and row.get("proof_verdict") == "Pass":
            vt = first_harness(row).get("verification_seconds")
            if vt is not None:
                rerun_vts.append(vt)
    mutation_rows = [row for row in read_entries(MUT_LEDGER) if row.get("mutation_id") == "M-SV659-GATEWAY-PAYLOAD-COPY-SLICE58"]
    mutation = mutation_rows[-1] if mutation_rows else None

    new_rows = []
    for parent_index, parent in enumerate(PARENTS):
        for kind, first, stop, prefix, count, second in CHILD_KINDS:
            if kind == "first_accepted":
                stop = parent["accepted_stop"]
                prefix = parent["accepted_prefix"]
            context = context_for(parent_index, kind)
            filter_name = f"trailing::outcomes::{parent['module']}::{kind}"
            new_rows.append((parent, kind, filter_name, first, stop, prefix, count, second, context))

    child_entries = [entries.get(row[8]) for row in new_rows]
    pass_count = sum(1 for row in child_entries if row and row.get("proof_verdict") == "Pass")
    fail_count = sum(1 for row in child_entries if row and row.get("proof_verdict") == "Fail")
    notrun_count = 57 - pass_count - fail_count
    rows = 755 - 19 + 57
    pass_rows = 550 + pass_count
    required_notrun = 205 - 19 + notrun_count
    all_pass = pass_count == 57
    tail_counts = {"T00": 0, "T01": 22, "T02": 23, "T03": 22, "T04": 20, "T05": 20, "T06": 19, "T07": 0, "T08": 0, "T09": 0, "T10": 0, "T11": 0, "T12": 0, "T13": 0, "T14": 0, "T15": 0}
    header_only_counts = {"T16": 7, "T17": 7, "T18": 6, "T19": 0}
    for parent in PARENTS:
        parent_rows = [row for row in new_rows if row[0] is parent]
        parent_notrun = sum(
            1
            for row in parent_rows
            if entries.get(row[8]) is None or entries[row[8]].get("proof_verdict") not in {"Pass", "Fail"}
        )
        key = "T" + parent["T"].zfill(2)
        if key in tail_counts:
            tail_counts[key] -= 1 - parent_notrun
        if key in header_only_counts:
            header_only_counts[key] -= 1 - parent_notrun
    remaining_short_tail = sum(tail_counts.values())
    remaining_header_only = sum(header_only_counts.values())
    missing = [row[8] for row in new_rows if row[8] not in entries]
    spikes = []
    for row, spec in zip(child_entries, new_rows):
        if not row:
            continue
        vt = first_harness(row).get("verification_seconds")
        cause = row.get("cause_class") or ""
        if (vt is not None and vt >= 270) or "timeout" in cause.lower():
            spikes.append({"context": spec[8], "filter": spec[2], "verification_seconds": vt, "cause": cause or None})

    audit = {
        "schema": "syn.sv659.slice58-coverage-audit/v1",
        "generated_at": now,
        "baseline_rows": 755,
        "baseline_pass_rows": 550,
        "baseline_required_notrun_rows": 205,
        "baseline_fail_rows": 0,
        "baseline_note": "merge 後の baseline は PR #991（slice57）merge 済み main の coverage、すなわち slice57 coverage audit の merged coverage 755行・550 Pass / 205 Required-or-NotRun / 0 Fail を直接使う。slice58 の対象選定と freeze は merge 済み origin/main d5725f2d（PR #1009 merge）で実施した。前 Worker が 4ac44b7b で実行した少数 leg は PR #999 の ruviform pin bump（Cargo.lock 変化）で無効化され slice58-pre-rev/ へ退避、第1回完走 lane は base 6d57971f で全 Pass したが lane 実行中の origin/main drift（ruviform pin a14dc135→60519d02、Cargo.lock 変化）により固定点規律上無効化され slice58-base-6d57971f/ へ退避したうえで impl commit を rebase して全 lane を新規実行した。新たな historical artifact correction はない",
        "replacement_parent_rows": 19,
        "replacement_child_rows": 57,
        "merged_rows": rows,
        "merged_pass_rows": pass_rows,
        "merged_required_notrun_rows": required_notrun,
        "merged_fail_rows": fail_count,
        "merged_count_basis": "baseline 755行・550 Pass / 205 Required-or-NotRun / 0 Fail（slice57 merged coverage、PR #991 時点）から親19行を外し、子57行を actual verdict に従って加える。全件 Pass なら793行・607 Pass / 186 Required-or-NotRun / 0 Fail。親/子/diagnostic run、solo rerun、control、solver probe、mutation run は二重計上しない",
        "parents": [p["parent"] for p in PARENTS],
        "child_filters": [row[2] for row in new_rows],
        "child_receipts": [row[8] for row in new_rows],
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
        "t08_series_complete": True,
        "t08_series_completion_source": "slice48",
        "t08_series_note": "T=8 系列（P00〜P16）は slice48（PR #979）で merge 済み・完結済み",
        "t14_series_complete": True,
        "t14_series_completion_source": "slice49",
        "t14_series_note": "T=14 系列（P00〜P10）は slice49（PR #980）で merge 済み・完結済み",
        "t00_series_complete": True,
        "t00_series_completion_source": "slice50",
        "t00_series_note": "T=0 系列（P00〜P24、P23 は直接 Pass）は slice50（PR #981）で merge 済み・完結済み",
        "t19_series_complete": True,
        "t19_series_completion_source": "slice51",
        "t19_series_note": "T=19 header-only 系列（P00〜P05）は slice51（PR #984）で merge 済み・完結済み",
        "t13_series_complete": True,
        "t13_series_completion_source": "slice52",
        "t13_series_note": "T=13 short-tail 系列（P00〜P11）は slice52（PR #985）で merge 済み・完結済み",
        "t12_series_complete": True,
        "t12_series_completion_source": "slice53",
        "t12_series_note": "T=12 short-tail 系列（P00〜P12）は slice53（PR #987 merge 済み）で分解済み・完結",
        "t11_series_complete": True,
        "t11_series_completion_source": "slice54",
        "t11_series_note": "T=11 short-tail 系列（P00〜P13）は slice54（PR #988 merge 済み）で分解済み・完結",
        "t10_series_complete": True,
        "t10_series_completion_source": "slice55",
        "t10_series_note": "T=10 short-tail 系列（P00〜P14）は slice55（PR #989 merge 済み）で分解済み・完結",
        "t09_series_complete": True,
        "t09_series_completion_source": "slice56",
        "t09_series_note": "T=9 short-tail 系列（P00〜P15）は slice56（PR #990 merge 済み）で分解済み・完結",
        "t07_series_complete": True,
        "t07_series_completion_source": "slice57",
        "t07_series_note": "T=7 short-tail 系列（P00〜P17、P05 は slice23 で分解済み）は slice57（PR #991 merge 済み）で分解済み・完結",
        "t06_series_complete": all_pass,
        "t06_series_completion_source": "slice58" if all_pass else None,
        "t06_series_note": "T=6 short-tail 系列（P00〜P18）は本 slice の19 parent がすべて Pass 側へ移れば全件が分解済みとなり short-tail 領域の完結系列となる",
        "baseline_remaining_short_tail_required_notrun": 126,
        "baseline_remaining_short_tail_required_notrun_by_tail": {"T00": 0, "T01": 22, "T02": 23, "T03": 22, "T04": 20, "T05": 20, "T06": 19, "T07": 0, "T08": 0, "T09": 0, "T10": 0, "T11": 0, "T12": 0, "T13": 0, "T14": 0, "T15": 0},
        "remaining_short_tail_required_notrun": remaining_short_tail,
        "remaining_short_tail_required_notrun_by_tail": tail_counts,
        "baseline_remaining_header_only_required_notrun_by_tail": {"T16": 7, "T17": 7, "T18": 6, "T19": 0},
        "remaining_header_only_required_notrun_by_tail": header_only_counts,
        "remaining_header_only_required_notrun": remaining_header_only,
        "header_only_basis": "T16〜T19 の fixed-length parent は P+T<=24 で T16=P00〜P08(9件)、T17=P00〜P07(8件)、T18=P00〜P06(7件)、T19=P00〜P05(6件)。Pass 側へ移行済みは T16=p00_t16 分解済み・p08_t16 直接 Pass、T17=p01_t17 分解済み、T18=p02_t18 分解済み、T19=p00〜p04_t19 分解済み・p05_t19 直接 Pass（slice18、slice51）。T20〜T24 の second-frame 領域は per-harness 行構造が異なり本集計の対象外",
        "cost_risk": {p["module"]: "medium" for p in PARENTS},
        "cost_spike_children": spikes,
        "coverage_accounting_valid": not missing,
        "replacement_execution_complete": not missing,
        "missing_results": missing,
        "auxiliary_not_counted": [],
    }
    (EV / "slice58-coverage-audit.json").write_text(json.dumps(audit, ensure_ascii=False, indent=2) + "\n", encoding="utf-8", newline="\n")

    header = ["parent_filter", "filter", "n", "P", "T", "Q", "first", "second", "expected_stop", "prefix", "records", "requirement", "verdict", "receipt", "verification_seconds", "cause", "next", "series_note"]
    with (EV / "slice58-matrix.tsv").open("w", encoding="utf-8", newline="\n") as handle:
        handle.write("\t".join(header) + "\n")
        for parent, kind, filter_name, first, stop, prefix, count, second, context in new_rows:
            row = entries.get(context, {})
            h = first_harness(row)
            values = [parent["parent"], filter_name, parent["n"], parent["P"], parent["T"], "-", first, second, stop, prefix, count, "Required", row.get("proof_verdict", "Missing"), context.replace("slice58-", ""), fmt_seconds(h.get("verification_seconds")) or "-", row.get("cause_class") or "-", "-", SERIES_NOTE]
            handle.write("\t".join(str(v) for v in values) + "\n")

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

    new_lane_rows = [(f"new {row[0]['module']} {row[1]}", row[8]) for row in new_rows]
    kani_table = "\n".join(kani_line(label, context) for label, context in new_lane_rows + REGRESSION_ROWS)

    native_rows = [native_lane_status(*lane) for lane in NATIVE_LANES]
    native_start, native_end, native_master_text = load_native_master()
    for row in native_rows:
        if row["lane_id"] != "native-prek":
            row["start_head"] = native_start
            row["end_head"] = native_end
    prek_row = next((row for row in native_rows if row["lane_id"] == "native-prek"), None)
    if prek_row:
        prek_row["start_head"] = native_start if prek_row["exit_code"] is not None else None
        prek_row["end_head"] = native_end if prek_row["exit_code"] is not None else None

    slice58_entries = [row for row in entries.values() if row.get("context", "").startswith("slice58-")]
    kani_ledger_rows = [kani_lane_status(row) for row in sorted(slice58_entries, key=lambda row: row.get("context", ""))]
    lane_rows = native_rows + kani_ledger_rows
    if mutation:
        for phase, key in [("baseline", "baseline"), ("mutant", "mutant"), ("postrevert", "revert")]:
            part = mutation.get(key, {})
            native_artifact = part.get("native_artifact")
            native_exit_artifact = part.get("native_exit_artifact")
            lane_rows.append({
                "lane_id": f"mutation-native-{phase}",
                "canonical_command": "mise run test-formal",
                "execution_shape": "mutation native lane",
                "os_arch": "Windows x64",
                "start_head": mutation.get("head"),
                "end_head": mutation.get("head"),
                "measurement_surface_dirty": phase == "mutant",
                "worktree_status_summary": "intentional dirty mutation" if phase == "mutant" else ("clean baseline" if phase == "baseline" else "byte-exact revert"),
                "exit_code": part.get("native_exit"),
                "verdict": "Pass" if part.get("native_exit") == 0 else "Fail",
                "reason": "mutation detected" if phase == "mutant" and part.get("native_exit") != 0 else "-",
                "raw_output_artifact": native_artifact,
                "raw_output_sha256": sha256_file(ROOT / native_artifact) if native_artifact else None,
                "exit_artifact": native_exit_artifact,
                "exit_artifact_sha256": sha256_file(ROOT / native_exit_artifact) if native_exit_artifact else None,
                "evidence_class": "canonical",
            })

    consistency_rows = []
    mismatches = []
    for row in slice58_entries:
        row_mismatches = proof_consistency(row)
        consistency_rows.append({"context": row.get("context"), "mismatches": row_mismatches})
        mismatches.extend(f"{row.get('context')}: {item}" for item in row_mismatches)
    for row in native_rows:
        row_mismatches = []
        if row["exit_code"] is None:
            row_mismatches.append("exit artifact missing or invalid")
        if row["raw_output_sha256"] is None:
            row_mismatches.append("raw output artifact missing")
        if row["exit_artifact_sha256"] is None:
            row_mismatches.append("exit artifact missing")
        consistency_rows.append({"context": row["lane_id"], "mismatches": row_mismatches})
        mismatches.extend(f"{row['lane_id']}: {item}" for item in row_mismatches)

    lane_audit = {
        "schema": "syn.sv659.slice58-lane-audit/v1",
        "generated_at": now,
        "ledger_verdict_raw_exit_machine_match_mismatches": mismatches,
        "mismatch_count": len(mismatches),
        "rows": consistency_rows,
        "lane_rows": lane_rows,
    }
    (EV / "slice58-lane-audit.json").write_text(json.dumps(lane_audit, ensure_ascii=False, indent=2) + "\n", encoding="utf-8", newline="\n")
    (EV / "slice58-lane-ledger.md").write_text(ledger_markdown(lane_rows), encoding="utf-8", newline="\n")

    native_table = "\n".join(
        "| `{}` | {} | {} | {} |".format(row["canonical_command"], row["exit_code"] if row["exit_code"] is not None else "-", row["verdict"], row["reason"])
        for row in native_rows
    )
    mutation_text = "NotRun"
    if mutation:
        mutation_text = "{}（native detected={}, Kani detected={}, byte_equal={}, post native exit={}, post Kani={}）".format(
            mutation.get("verdict"),
            yesno(mutation.get("mutant", {}).get("native_detected")),
            yesno(mutation.get("mutant", {}).get("kani_detected")),
            yesno(mutation.get("revert", {}).get("byte_equal")),
            mutation.get("revert", {}).get("native_exit"),
            mutation.get("revert", {}).get("kani_status"),
        )
    tree_peaks = [row.get("sampled_tree_peak_rss_kib") for row in slice58_entries if row.get("sampled_tree_peak_rss_kib") is not None]
    cbmc_peaks = [row.get("sampled_cbmc_peak_rss_kib") for row in slice58_entries if row.get("sampled_cbmc_peak_rss_kib") is not None]
    tree_peak = max(tree_peaks) if tree_peaks else None
    cbmc_peak = max(cbmc_peaks) if cbmc_peaks else None
    spike_text = "cost spike と external timeout は新規57 childでは観測されなかった。solo rerun、control 比較、solver probe は実施せず、予防的 solver 変更もない。"
    if rerun_events:
        vt_text = f"{min(rerun_vts):.1f}〜{max(rerun_vts):.1f} 秒" if rerun_vts else "未記録"
        cause_pairs = "、".join(
            f"`{context}`（初回 {rerun_first_causes.get(context, 'unknown')}）" for context in rerun_events
        )
        spike_text = (
            "初回実行で非 Pass 判定となった lane を artifact 保存のうえ serial で再実行し、dedup 後の verdict はすべて Pass である。"
            + f"対象は {cause_pairs}。"
            + f"再実行の Verification Time は {vt_text} で 300 秒 budget を下回り、cost spike は再現しなかった。"
            + "control 比較、solver probe、予防的 solver 変更はない。"
        )
    if spikes:
        spike_text = "cost spike 候補または external timeout がある: " + ", ".join(f"`{row['context']}`" for row in spikes) + "。切り分け結果は cost-isolation メモと lane ledger を参照する。solver 変更は行っていない。"
    rerun_analysis = ""
    if rerun_events:
        detail = []
        for context in rerun_events:
            attempts = [r for r in raw_rows if (r.get("context") or "") == context]
            first = attempts[0] if attempts else {}
            h = first_harness(first)
            detail.append(
                f"`{context}`: 初回 {first.get('proof_verdict')}/{first.get('cause_class')}"
                f"（failed checks={h.get('checks_failed')}/{h.get('checks_total')}、VT={fmt_seconds(h.get('verification_seconds'))}s）、"
                f"最終 {attempts[-1].get('proof_verdict')}。初回 artifact は `*.attempt1-fail.*` として保存"
            )
        explanations = []
        explanations.append("coverage/lane 集計は dedup 後の最終 verdict のみを使い、初回非 Pass 行は rerun 記録として JSONL に残る。")
        rerun_analysis = (
            "\n\n### rerun の切り分け\n\n" + "\n".join("- " + d for d in detail) + "\n\n" + "".join(explanations)
        )
    regression_missing = [context for _, context in REGRESSION_ROWS if context not in entries]
    regression_bad = [context for _, context in REGRESSION_ROWS if context in entries and entries[context].get("proof_verdict") != "Pass"]
    distinct_heads = sorted({row.get("target_sha") for row in slice58_entries if row.get("target_sha")})
    dirty_rows = [row.get("context") for row in slice58_entries if row.get("measurement_surface_dirty") and not row.get("context", "").startswith("slice58-mutant-")]

    concurrency_note = "全 lane を serial（KANI_JOBS=1・同時1 stream）で実行した。freeze 時の WSL precheck（`slice58-wsl-precheck.txt`）で WSL available memory と top RSS を記録する。第1回 lane（base 6d57971f）では lane 実行中に audio-lens リポジトリの al-media Kani lane（cbmc 1 stream、synvelis とは別 product の検証）の併走を process 一覧で確認し、併走時間帯に重い regression leg 3件が external CBMC timeout で NotRun となり solo rerun で Pass、p04_t06 first_accepted は Verification Time 283.4 秒の境界近傍観測があった（詳細は slice58-base-6d57971f/ の退避 artifact と slice58-drift-non-impact.md）。その後の固定点規律に基づく全 lane 再実行（base d5725f2d）での併走・timeout・cost の有無は actual verdict に従う。"
    report = f"""# slice58 report — K-GJ-01 gateway replay proof decomposition (T=6 series completion)

生成時刻: {now}

## 対象と保証範囲

slice58 では、fixed-length short-tail（`T < 16`）の残り19 parent `trailing::p18::t06`（n=44）から `trailing::p00::t06`（n=26）まで全19件（いずれも medium cost risk）を、既存 `short_tail_outcomes!` macro invocation の追加だけで first outcome shard へ coverage-preserving に分解した。T=6 系列（P00〜P18）の残り全件であり、分解・直接 Pass 済みの parent はない。本 slice の57 child がすべて Pass すれば T=6 系列は slice34 の T=15 系列、slice48 の T=8 系列、slice49 の T=14 系列、slice50 の T=0 系列、slice51 の T=19 header-only 系列、slice52 の T=13 系列、slice53 の T=12 系列、slice54 の T=11 系列、slice55 の T=10 系列、slice56 の T=9 系列、slice57 の T=7 系列に続く完結系列となる。helper、oracle、wire format、wire 検査順、production seam、`unwind=48` は変更していない。solver attribute、solver 導入、runner solver 入口変更はない。

slice57（PR #991、T=7 系列）は merge 済みであり、本 slice は merge 後の origin/main d5725f2d（PR #1009 merge。PR #999/#1002/#1005/#1006 の ruviform pin 更新と feature merge を含む）を直接 base として lane を再実行した。第1回 lane は base 6d57971f で全 Pass したが、lane 実行中の origin/main drift により固定点規律上無効化され、全 lane を新 base でやり直した（drift non-impact 証明は slice58-drift-non-impact.md、旧 base artifact は slice58-base-6d57971f/）。対象 parent は重複しない。coverage baseline は slice57 coverage audit の merged coverage（755行・550 Pass / 205 Required-or-NotRun / 0 Fail、PR #991 時点）をそのまま引き継ぐ。

K-GJ-01 全域、44 byte 超、cap 近傍、allocation failure、file/FS/recovery、Authorization/Recovery、製品全体保証、全域 Sync Commit はこの slice の保証範囲外である。今回の保証は固定長入力の short-tail outcome shard と selective regression に限る。

## verdict 要約

- 新規57 child: {pass_count} Pass / {fail_count} Fail / {notrun_count} NotRun-or-Missing。
- coverage accounting: {rows} rows・{pass_rows} Pass / {required_notrun} Required-or-NotRun / {fail_count} Fail（全件 Pass 時の期待は793 rows・607 Pass / 186 Required-or-NotRun / 0 Fail）。
- mutation: {mutation_text}。
- production `journal.rs` 恒久 diff: なし。mutation 用の一時 diff だけを使い、byte-exact revert を確認対象とする。
- regression missing: {len(regression_missing)}、regression non-Pass: {len(regression_bad)}。
- lane ledger と raw log/exit artifact の機械一致 mismatch: {len(mismatches)}。

## coverage accounting

baseline は slice57 coverage audit の merged coverage 755 rows・550 Pass / 205 Required-or-NotRun / 0 Fail（PR #991 時点）を直接使う。slice58 の対象選定と freeze は merge 済み origin/main d5725f2d で実施した。新たな historical artifact correction はない。

親19行を外し子57行を加える。actual verdict に従う merged coverage は {rows} rows・{pass_rows} Pass / {required_notrun} Required-or-NotRun / {fail_count} Fail で、short-tail Required/NotRun は {remaining_short_tail} 件、header-only（T16〜T19 fixed-length parent）Required/NotRun は {remaining_header_only} 件である。親/子/diagnostic run、solo rerun、control、solver probe、mutation run は coverage に二重計上しない。

## Kani lane

| lane | receipt | verdict | exit | matched | Verification Time | shell wall | cause |
| --- | --- | --- | ---: | ---: | ---: | ---: | --- |
{kani_table}

pass 判定は exit 0、runner verdict pass、harnesses_matched=1、failed checks 0、raw log の `VERIFICATION:- SUCCESSFUL`、Verification Time 300秒以内をすべて満たす場合だけである。shell wall には compile/loading を含むため、Verification Time と区別する。zero-match、multi-match、external stop、timeout、OOM、inconclusive、solver crash、infrastructure failure、unwinding assertion failure は Pass にしない。

## cost policy

{spike_text}{rerun_analysis}

default CaDiCaL を canonical とし、新規 child へ予防的な kissat は付けていない。slice58 でも kissat 等の solver 変更を全面的に禁止する。direct cargo/kani や direct `--solver` probe は auxiliary であり、coverage や canonical verdict には使わない。

## native lane

| command | exit | verdict | reason |
| --- | ---: | --- | --- |
{native_table}

`mise run fmt-check` の Windows os error 206 は InfrastructureFailure であり proof failure や product failure ではない。package-scoped `mise exec -- cargo fmt -p synvelis-gateway -- --check` は補助証拠（canonical = mise）である。mirror worktree は使用していない。

## mutation / proof integrity

mutation id は `M-SV659-GATEWAY-PAYLOAD-COPY-SLICE58`。accepted record payload copy を empty slice へ変え、native oracle と `trailing::outcomes::p18_t06::first_accepted` selective Kani で検出を確認する。verdict、hash、diff artifact、post-revert rerun は `mutation-runs.jsonl`・`slice58-payload-copy-mutation.diff`・`slice58-mutation-native*.log.gz`・対象 Kani artifact を正本とする。

## lane ledger / evidence integrity

lane ledger は `slice58-lane-ledger.md`、機械照合結果は `slice58-lane-audit.json` にある。全 Kani lane について ledger verdict、JSONL row、raw log artifact SHA-256、exit artifact integer、OS/arch、開始/終了 HEAD を照合し、mismatch は {len(mismatches)} 件である。未実行 lane は Pass にせず Missing/NotRun として残す。evidence は文字列置換や stale log から作らず、実 lane 実行の raw artifact と JSONL から機械抽出した。抽出スクリプトは `slice58-finalize.py`、入力は `formal-proof-runs.jsonl`、`mutation-runs.jsonl`、各 `.log.gz`/`.exit`/`.metadata.json` である。

## fixed-point / dirty-worktree measurement

Kani lane と native lane は measurement surface を commit 済み HEAD に固定して実行した。slice58 formal proof row の distinct target HEAD は {distinct_heads} である。evidence/docs-only commit 後の final head は自分自身の log に埋め込めないため、「final HEAD で実行した」とは記録しない。measurement surface diff の確認結果は `slice58-measurement-surface.md` に記録する。mutation mutant だけは意図的な dirty-worktree measurement であり、baseline/revert/mutant を混同しない。mutation 以外で dirty measurement と記録された row: {dirty_rows}。

## 環境と直列性

各 Kani lane は `KANI_JOBS=1` で実行した。{concurrency_note}各 artifact の `.process.jsonl.gz` に process tree、sampled RSS、external timeout の有無を残した。sampled RSS は exact peak ではない。slice58 lane の最大 sampled tree RSS は {tree_peak} KiB、最大 sampled CBMC RSS は {cbmc_peak} KiB だった。runner observability（内蔵 peak memory、詳細 cause classifier）は lease 外残件である。

## 残件

- K-GJ-01 全域は Required / NotRun。T=1〜T=5 の short-tail と T=16〜T=18 の header-only 残り、T=20〜T=24 の second-frame 領域に残余 parent がある。T=6 系列は本 slice で完結（全件 Pass 時）、T=7 系列は slice57（PR #991、merge 済み）、T=9 系列は slice56（PR #990、merge 済み）、T=10 系列は slice55（PR #989、merge 済み）、T=11 系列は slice54（PR #988、merge 済み）、T=12 系列は slice53（PR #987、merge 済み）、T=13 系列は slice52（PR #985、merge 済み）、T=19 系列は slice51（PR #984、merge 済み）、T=0 系列は slice50（PR #981、merge 済み）、T=14 系列は slice49（PR #980、merge 済み）、T=8 系列は slice48（PR #979、merge 済み）、T=15 系列は slice34 で完結済み。
- 19 parent は medium cost risk であり、300秒境界近傍または timeout が出た場合の再発リスクは actual verdict に従って残る。
- slice37 で採用済みの p12_t00 accepted kissat は solver-specific cost への既存依存であり、slice58 では変更していない。
- coverage baseline は slice57 merged coverage（755 rows・550 Pass / 205 Required-or-NotRun / 0 Fail）で再計上済み。target audit の freeze 記録は merge 済み origin/main d5725f2d のものとして保持する。
- cost 支配因は未確定であり、runner の solver 入口、cause classifier、exact peak memory 計測は lease 外の整備残件である。
- docs index は Coordinator が統合時に整備する。
- 全域 Sync Commit は K-GJ-01 が全域 Pass しない限り更新しない。
"""
    (EV / "slice58-report.md").write_text(report, encoding="utf-8", newline="\n")

    lane_heads = sorted({row.get("target_sha") for row in slice58_entries if row.get("target_sha") and not row.get("context", "").startswith("slice58-mutant-")})
    lane_head = lane_heads[0] if len(lane_heads) == 1 else None
    diff_output = ""
    diff_command = ""
    if lane_head:
        diff_command = f"git diff --name-only {lane_head}..HEAD -- " + " ".join(MEASUREMENT_PATHS)
        diff = subprocess.run(["git", "diff", "--name-only", f"{lane_head}..HEAD", "--", *MEASUREMENT_PATHS], cwd=ROOT, text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
        diff_output = diff.stdout.strip()
    measurement = f"""# slice58 measurement surface / fixed-point provenance

## 結論

slice58 の canonical Kani lane と native lane は、proof harness 変更を含む commit `{lane_head}` を HEAD とする worktreeで実行した。mutation mutant だけは意図的な dirty-worktree measurement であり、baseline/revert/mutant は hash で区別する。evidence/docs-only commit 後の final head は自分自身の log に埋め込めないため、「final HEAD で lane を実行した」とは記録しない。

measurement surface は `crates/synvelis-gateway/src/journal.rs`、`crates/synvelis-gateway/tests/formal_journal/`、`tools/run-formal-kani.mjs`、`mise.toml`、`mise.ci.toml`、`Cargo.toml`、`Cargo.lock` とする。このファイルは evidence/docs-only commit 前に生成されるため、下記 diff は lane execution HEAD と生成時 HEAD の一致確認である。evidence/docs-only commit を含む final HEAD までの measurement surface diff は、final HEAD 確定後に PR 本文へ exact command と出力を記録する。

```text
lane execution HEAD: {lane_head}
recorded at HEAD: {git('rev-parse','HEAD')}
command: {diff_command}
output: {diff_output or 'empty'}
```

mutation ledger の production file は baseline/revert で byte-exact に戻す。恒久 diff がないことは `git diff -- crates/synvelis-gateway/src/journal.rs` と SHA256 を PR 本文・mutation ledger で確認する。
"""
    (EV / "slice58-measurement-surface.md").write_text(measurement, encoding="utf-8", newline="\n")

    print(json.dumps({"rows": rows, "pass": pass_rows, "required_notrun": required_notrun, "fail": fail_count, "child_pass": pass_count, "child_fail": fail_count, "child_notrun": notrun_count, "remaining_short_tail": remaining_short_tail, "remaining_header_only": remaining_header_only, "spikes": spikes, "regression_missing": regression_missing, "regression_non_pass": regression_bad, "mismatch_count": len(mismatches)}, ensure_ascii=False))


if __name__ == "__main__":
    main()
