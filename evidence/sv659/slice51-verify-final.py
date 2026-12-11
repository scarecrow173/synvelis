"""Machine-check final slice51 coverage, mutation, ledger, scope, and fixed-point evidence."""

import json
from pathlib import Path
import re
import subprocess

ROOT = Path(__file__).resolve().parents[2]
EV = ROOT / "evidence" / "sv659"
PARENTS = {
    "p00_t19": (0, 19),
    "p01_t19": (1, 19),
    "p02_t19": (2, 19),
    "p03_t19": (3, 19),
}
KINDS = [
    "first-bad-checksum",
    "first-sequence-gap",
    "accepted-bad-magic",
    "accepted-bad-version",
    "accepted-bad-reserved",
    "accepted-declared-length",
    "accepted-truncated-payload-or-crc",
]
NEW_CONTEXTS = [
    "slice51-" + module.replace("_", "-") + "-" + kind
    for module in PARENTS
    for kind in KINDS
]


def git(*args):
    return subprocess.check_output(["git", *args], cwd=ROOT, text=True).strip()


def load_json(name):
    return json.loads((EV / name).read_text(encoding="utf-8"))


def load_rows(path):
    rows = []
    with (EV / path).open(encoding="utf-8") as handle:
        for line in handle:
            if line.strip():
                rows.append(json.loads(line))
    return rows


def main():
    failures = []
    audit = load_json("slice51-coverage-audit.json")
    lane_audit = load_json("slice51-lane-audit.json")
    outcomes = (ROOT / "crates/synvelis-gateway/tests/formal_journal/trailing/outcomes.rs").read_text(encoding="utf-8")
    for module, (payload, trailing) in PARENTS.items():
        pattern = rf"^header_without_crc_outcomes!\({module},\s*{payload},\s*{trailing}\);$"
        if len(re.findall(pattern, outcomes, re.M)) != 1:
            failures.append(f"missing or duplicate macro invocation: {module}")
    if re.search(r"header_without_crc_outcomes!\((?:p00_t19|p01_t19|p02_t19|p03_t19),[^\n]*,\s*(?:kissat|cadical)\)", outcomes):
        failures.append("new slice51 invocation carries a solver argument")

    proof_rows = {}
    for row in load_rows("formal-proof-runs.jsonl"):
        if row.get("context"):
            proof_rows[row["context"]] = row
    for context in NEW_CONTEXTS:
        row = proof_rows.get(context)
        if not row or row.get("proof_verdict") != "Pass":
            failures.append(f"new child not Pass: {context}")
        elif row.get("solver") != "cadical":
            failures.append(f"new child solver is not cadical: {context}")
    import importlib.util
    spec = importlib.util.spec_from_file_location("slice51_finalize", EV / "slice51-finalize.py")
    finalize = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(finalize)
    regression_contexts = [context for _, context in finalize.REGRESSION_ROWS]
    if len(regression_contexts) != 37:
        failures.append(f"regression filter count is {len(regression_contexts)}, not 37")
    regression_bad = []
    for context in regression_contexts:
        row = proof_rows.get(context)
        if not row or row.get("proof_verdict") != "Pass":
            regression_bad.append(context)
    if regression_bad:
        failures.append("regression missing-or-non-Pass: " + ",".join(regression_bad))

    mutation_rows = [row for row in load_rows("mutation-runs.jsonl") if row.get("mutation_id") == "M-SV659-GATEWAY-PAYLOAD-COPY-SLICE51"]
    mutation = mutation_rows[-1] if mutation_rows else {}
    if mutation.get("verdict") != "killed":
        failures.append("mutation verdict is not killed")
    if subprocess.run(["git", "diff", "--quiet", "--", "crates/synvelis-gateway/src/journal.rs"], cwd=ROOT).returncode != 0:
        failures.append("journal.rs has a persistent diff")

    expected = {
        "merged_rows": 581,
        "merged_pass_rows": 289,
        "merged_required_notrun_rows": 292,
        "merged_fail_rows": 0,
        "child_pass_count": 28,
        "child_fail_count": 0,
        "child_notrun_count": 0,
    }
    for key, value in expected.items():
        if audit.get(key) != value:
            failures.append(f"coverage {key}: expected {value}, got {audit.get(key)}")
    if lane_audit.get("mismatch_count") != 0:
        failures.append(f"lane mismatch_count={lane_audit.get('mismatch_count')}")

    docs = [
        "docs/specs/formal-verification.md",
        "docs/designs/issue-659-verification-redesign.md",
        "docs/test-specs/issue-659-verification-redesign.md",
    ]
    for rel in docs:
        if "slice 51" not in (ROOT / rel).read_text(encoding="utf-8"):
            failures.append(f"slice51 docs section missing: {rel}")
    merge_base = subprocess.run(["git", "merge-base", "origin/main", "HEAD"], cwd=ROOT, text=True, stdout=subprocess.PIPE).stdout.strip()
    if subprocess.run(["git", "diff", "--name-only", merge_base, "--", "docs/**/README.md"], cwd=ROOT, text=True, stdout=subprocess.PIPE).stdout.strip():
        failures.append("docs index modified")

    result = {
        "schema": "syn.sv659.slice51-final-verify/v1",
        "verdict": "Pass" if not failures else "Fail",
        "failures": failures,
        "coverage": {key: audit.get(key) for key in expected},
        "lane_mismatch_count": lane_audit.get("mismatch_count"),
        "mutation_verdict": mutation.get("verdict"),
        "head": git("rev-parse", "HEAD"),
    }
    (EV / "slice51-final-verify.json").write_text(json.dumps(result, ensure_ascii=False, indent=2) + "\n", encoding="utf-8", newline="\n")
    print(json.dumps(result, ensure_ascii=False))
    return 0 if not failures else 1


if __name__ == "__main__":
    raise SystemExit(main())
