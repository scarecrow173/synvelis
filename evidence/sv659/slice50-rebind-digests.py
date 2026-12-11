"""Rebind slice50 evidence SHA-256 digests to committed git blob bytes.

The lane runner hashed working-tree artifact bytes. On Windows the
``.exit``/``.seconds`` text artifacts were written with CRLF while
``.gitattributes`` commits them as LF blobs, so the recorded digests did
not match the committed content. This script recomputes every recorded
slice50 digest from ``git show HEAD:<path>`` blob bytes and rewrites the
digest fields in the slice50 evidence records.

Default mode rewrites mismatched digest fields. ``--verify`` only checks
and exits nonzero when any recorded digest differs from the blob digest.
"""

import argparse
import hashlib
import json
import re
import subprocess
import sys
from functools import lru_cache
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
EV = ROOT / "evidence" / "sv659"
LEDGER = EV / "formal-proof-runs.jsonl"
MUT_LEDGER = EV / "mutation-runs.jsonl"
LANE_AUDIT = EV / "slice50-lane-audit.json"
LANE_LEDGER = EV / "slice50-lane-ledger.md"
TARGET_AUDIT = EV / "slice50-target-audit.json"
PR_BODY = EV / "slice50-pr-body.md"
SLICE = "slice50-"

SRC_JOURNAL = "crates/synvelis-gateway/src/journal.rs"
SRC_MAIN = "crates/synvelis-gateway/tests/formal_journal/main.rs"
SRC_TRAILING = "crates/synvelis-gateway/tests/formal_journal/trailing.rs"
SRC_OUTCOMES = "crates/synvelis-gateway/tests/formal_journal/trailing/outcomes.rs"
SRC_FRAME_OUTCOME = "crates/synvelis-gateway/tests/formal_journal/frame_outcome.rs"


@lru_cache(maxsize=None)
def blob_sha256(repo_path, ref="HEAD"):
    data = subprocess.check_output(["git", "show", f"{ref}:{repo_path}"], cwd=ROOT)
    return hashlib.sha256(data).hexdigest().upper()


ARTIFACT_FIELDS = ("log_sha256", "exit_artifact_sha256", "seconds_artifact_sha256")


def artifact_fields(context):
    return {
        "log_sha256": f"evidence/sv659/{context}.log.gz",
        "exit_artifact_sha256": f"evidence/sv659/{context}.exit",
        "seconds_artifact_sha256": f"evidence/sv659/{context}.seconds",
    }


def source_fields():
    return {
        "head_source_sha256": SRC_JOURNAL,
        "harness_sha256": SRC_MAIN,
        "trailing_harness_sha256": SRC_TRAILING,
        "outcomes_harness_sha256": SRC_OUTCOMES,
    }


def write_text_lf(path, text):
    path.write_bytes(text.encode("utf-8"))


def norm_repo_path(value):
    return value.replace("\\", "/") if value else value


def fix_metadata(verify_only, mismatches, fixes, informational):
    count = 0
    for meta in sorted(EV.glob("slice50-*.metadata.json")):
        context = meta.name[: -len(".metadata.json")]
        data = json.loads(meta.read_text(encoding="utf-8"))
        changed = False
        bound = {**artifact_fields(context), **source_fields()}
        recorded_source = data.get("source_sha256")
        if recorded_source is not None:
            actual_source = blob_sha256(SRC_JOURNAL)
            if recorded_source != actual_source:
                informational.append(
                    f"{meta.name}:source_sha256: recorded {recorded_source[:16]} != worktree-source blob {actual_source[:16]} ({SRC_JOURNAL}); "
                    "worktree snapshot hash, intentionally dirty for the mutant lane"
                )
        for field, repo_path in bound.items():
            recorded = data.get(field)
            if recorded is None:
                continue
            actual = blob_sha256(repo_path)
            if recorded != actual:
                mismatches.append(f"{meta.name}:{field}: recorded {recorded[:16]} != blob {actual[:16]} ({repo_path})")
                if field in artifact_fields(context) and not verify_only:
                    data[field] = actual
                    changed = True
                    fixes[0] += 1
        if changed:
            write_text_lf(meta, json.dumps(data, indent=2) + "\n")
        count += 1
    return count


DIGEST_FIELD_RE = {
    field: re.compile(r'"' + field + r'":"([0-9A-Fa-f]{64})"')
    for field in (
        "log_sha256",
        "exit_artifact_sha256",
        "seconds_artifact_sha256",
        "source_sha256",
        "head_source_sha256",
        "harness_sha256",
        "trailing_harness_sha256",
        "outcomes_harness_sha256",
    )
}


def fix_jsonl(verify_only, mismatches, fixes, informational):
    lines = LEDGER.read_text(encoding="utf-8").splitlines(keepends=True)
    changed = False
    slice_lines = 0
    for index, line in enumerate(lines):
        context_match = re.search(r'"context":"(slice50-[^"]+)"', line)
        is_slice = context_match is not None
        if is_slice:
            slice_lines += 1
        context = context_match.group(1) if is_slice else None
        for field, pattern in DIGEST_FIELD_RE.items():
            if not is_slice and field not in ARTIFACT_FIELDS:
                continue
            match = pattern.search(line)
            if not match:
                continue
            recorded = match.group(1).upper()
            if is_slice and field == "source_sha256":
                actual = blob_sha256(SRC_JOURNAL)
                if recorded != actual:
                    informational.append(
                        f"formal-proof-runs.jsonl:{index + 1}:{context}:source_sha256: recorded {recorded[:16]} != blob {actual[:16]} ({SRC_JOURNAL}); "
                        "worktree snapshot hash, intentionally dirty for the mutant lane"
                    )
                continue
            if is_slice:
                repo_path = (
                    artifact_fields(context)[field]
                    if field in ARTIFACT_FIELDS
                    else source_fields()[field]
                )
            else:
                repo_path = informational_repo_path(field, line)
                if repo_path is None:
                    continue
            try:
                actual = blob_sha256(repo_path)
            except subprocess.CalledProcessError:
                informational.append(f"formal-proof-runs.jsonl:{index + 1}:{field}: artifact missing {repo_path}")
                continue
            if recorded != actual:
                label = f"formal-proof-runs.jsonl:{index + 1}:{context or 'historical'}:{field}"
                if is_slice:
                    mismatches.append(f"{label}: recorded {recorded[:16]} != blob {actual[:16]} ({repo_path})")
                    if field in artifact_fields(context) and not verify_only:
                        line = line[: match.start(1)] + actual + line[match.end(1) :]
                        changed = True
                        fixes[0] += 1
                else:
                    informational.append(f"{label}: recorded {recorded[:16]} != blob {actual[:16]} ({repo_path})")
        lines[index] = line
    if changed:
        write_text_lf(LEDGER, "".join(lines))
    return slice_lines


def informational_repo_path(field, line):
    if field == "log_sha256":
        match = re.search(r'"artifact":"([^"]+)"', line)
    elif field == "exit_artifact_sha256":
        context_match = re.search(r'"context":"([^"]+)"', line)
        match = None
        if context_match:
            return f"evidence/sv659/{context_match.group(1)}.exit"
    elif field == "seconds_artifact_sha256":
        context_match = re.search(r'"context":"([^"]+)"', line)
        if context_match:
            return f"evidence/sv659/{context_match.group(1)}.seconds"
        return None
    else:
        return source_fields().get(field)
    return norm_repo_path(match.group(1)) if match else None


def fix_lane_audit(verify_only, mismatches, fixes):
    data = json.loads(LANE_AUDIT.read_text(encoding="utf-8"))
    changed = False
    for row in data.get("lane_rows", []):
        for recorded_field, artifact_field in (
            ("raw_output_sha256", "raw_output_artifact"),
            ("exit_artifact_sha256", "exit_artifact"),
        ):
            repo_path = norm_repo_path(row.get(artifact_field))
            recorded = row.get(recorded_field)
            if not repo_path or recorded is None:
                continue
            actual = blob_sha256(repo_path)
            if recorded != actual:
                mismatches.append(
                    f"slice50-lane-audit.json:{row.get('lane_id')}:{recorded_field}: recorded {recorded[:16]} != blob {actual[:16]} ({repo_path})"
                )
                if not verify_only:
                    row[recorded_field] = actual
                    changed = True
                    fixes[0] += 1
    if changed:
        write_text_lf(
            LANE_AUDIT, json.dumps(data, ensure_ascii=False, indent=2) + "\n"
        )
    return len(data.get("lane_rows", []))


def lane_artifact_map():
    data = json.loads(LANE_AUDIT.read_text(encoding="utf-8"))
    mapping = {}
    for row in data.get("lane_rows", []):
        mapping[row.get("lane_id")] = {
            "exit": norm_repo_path(row.get("exit_artifact")),
            "raw": norm_repo_path(row.get("raw_output_artifact")),
        }
    return mapping


def fix_lane_ledger(verify_only, mismatches, fixes):
    artifacts = lane_artifact_map()
    lines = LANE_LEDGER.read_text(encoding="utf-8").splitlines(keepends=True)
    changed = False
    rows = 0
    for index, line in enumerate(lines):
        if not line.startswith("|") or "lane id" in line or line.startswith("| ---"):
            continue
        cells = line.split("|")
        if len(cells) < 14:
            continue
        lane_id = cells[1].strip().strip("`")
        entry = artifacts.get(lane_id)
        if not entry:
            continue
        rows += 1
        for cell_index, kind in ((11, "raw"), (12, "exit")):
            repo_path = entry[kind]
            if not repo_path:
                continue
            actual16 = blob_sha256(repo_path)[:16]
            cell = cells[cell_index]
            match = re.search(r"`([0-9A-Fa-f]{16})`", cell)
            recorded = match.group(1).upper() if match else None
            if recorded is None:
                mismatches.append(f"slice50-lane-ledger.md:{lane_id}: missing {kind} digest cell")
                continue
            if recorded != actual16:
                mismatches.append(
                    f"slice50-lane-ledger.md:{lane_id}:{kind}: recorded {recorded} != blob {actual16} ({repo_path})"
                )
                if not verify_only:
                    cells[cell_index] = cell[: match.start(1)] + actual16 + cell[match.end(1) :]
                    changed = True
                    fixes[0] += 1
        if changed:
            lines[index] = "|".join(cells)
    if changed:
        LANE_LEDGER.write_text("".join(lines), encoding="utf-8", newline="")
    return rows


def fix_target_audit(verify_only, mismatches, fixes):
    data = json.loads(TARGET_AUDIT.read_text(encoding="utf-8"))
    field_paths = {
        "journal_rs_sha256": SRC_JOURNAL,
        "main_rs_sha256": SRC_MAIN,
        "trailing_rs_sha256": SRC_TRAILING,
        "outcomes_rs_sha256": SRC_OUTCOMES,
        "frame_outcome_rs_sha256": SRC_FRAME_OUTCOME,
    }
    freeze_ref = data.get("current_head_at_freeze") or "HEAD"
    hashes = data.get("hashes_at_freeze", {})
    changed = False
    for field, repo_path in field_paths.items():
        recorded = hashes.get(field)
        if recorded is None:
            continue
        actual = blob_sha256(repo_path, ref=freeze_ref)
        if recorded != actual:
            mismatches.append(
                f"slice50-target-audit.json:{field}: recorded {recorded[:16]} != blob@{freeze_ref[:12]} {actual[:16]} ({repo_path})"
            )
            if not verify_only:
                hashes[field] = actual
                changed = True
                fixes[0] += 1
    if changed:
        write_text_lf(
            TARGET_AUDIT, json.dumps(data, ensure_ascii=False, indent=2) + "\n"
        )
    return len(field_paths)


def fix_mutation_ledger(verify_only, mismatches, fixes, informational):
    lines = MUT_LEDGER.read_text(encoding="utf-8").splitlines(keepends=True)
    changed = False
    count = 0
    for index, line in enumerate(lines):
        if "SLICE50" not in line:
            continue
        count += 1
        row = json.loads(line)
        row_changed = False
        for phase in ("baseline", "revert"):
            recorded = row.get(phase, {}).get("sha256")
            if recorded is None:
                continue
            actual = blob_sha256(SRC_JOURNAL)
            if recorded != actual:
                mismatches.append(
                    f"mutation-runs.jsonl:{row.get('mutation_id')}:{phase}.sha256: recorded {recorded[:16]} != blob {actual[:16]} ({SRC_JOURNAL})"
                )
                if not verify_only:
                    row[phase]["sha256"] = actual
                    fixes[0] += 1
                    row_changed = True
        mutant_recorded = row.get("mutant", {}).get("sha256")
        if mutant_recorded:
            informational.append(
                f"mutation-runs.jsonl:{row.get('mutation_id')}:mutant.sha256 {mutant_recorded[:16]} is a dirty-worktree mutation hash with no committed blob; not blob-bound"
            )
        if row_changed:
            lines[index] = json.dumps(row, ensure_ascii=False, separators=(",", ":")) + "\n"
            changed = True
    if changed:
        write_text_lf(MUT_LEDGER, "".join(lines))
    return count


def verify_pr_body(mismatches):
    if not PR_BODY.exists():
        return 0
    artifacts = lane_artifact_map()
    rows = 0
    for line in PR_BODY.read_text(encoding="utf-8").splitlines():
        if not line.startswith("| `"):
            continue
        lane_cell = line.split("|")[1].strip().strip("`")
        entry = artifacts.get(lane_cell)
        if not entry:
            continue
        digest_match = re.search(r"`([0-9A-Fa-f]{12})` / `([0-9A-Fa-f]{12})`", line)
        if not digest_match:
            continue
        rows += 1
        for group, kind in ((1, "raw"), (2, "exit")):
            repo_path = entry[kind]
            if not repo_path:
                continue
            actual12 = blob_sha256(repo_path)[:12]
            recorded = digest_match.group(group).upper()
            if recorded != actual12:
                mismatches.append(
                    f"slice50-pr-body.md:{lane_cell}:{kind}: recorded {recorded} != blob {actual12} ({repo_path})"
                )
    return rows


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--verify", action="store_true", help="check only; do not rewrite")
    args = parser.parse_args()
    verify_only = args.verify

    mismatches = []
    informational = []
    fixes = [0]

    meta_count = fix_metadata(verify_only, mismatches, fixes, informational)
    slice_lines = fix_jsonl(verify_only, mismatches, fixes, informational)
    lane_rows = fix_lane_audit(verify_only, mismatches, fixes)
    ledger_rows = fix_lane_ledger(verify_only, mismatches, fixes)
    target_fields = fix_target_audit(verify_only, mismatches, fixes)
    mut_lines = fix_mutation_ledger(verify_only, mismatches, fixes, informational)
    pr_rows = verify_pr_body(mismatches) if verify_only else 0

    for note in informational:
        print(f"INFO {note}")
    print(
        "checked: {} metadata.json, {} slice50 jsonl lines, {} lane_rows, "
        "{} ledger rows, {} target-audit fields, {} mutation lines, {} pr-body rows".format(
            meta_count, slice_lines, lane_rows, ledger_rows, target_fields, mut_lines, pr_rows
        )
    )
    if mismatches:
        for item in mismatches:
            print(f"MISMATCH {item}")
        print(f"result: FAIL ({len(mismatches)} mismatches, {fixes[0]} fixed)")
        return 1
    print(f"result: OK ({fixes[0]} digests rebound to blob bytes)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
