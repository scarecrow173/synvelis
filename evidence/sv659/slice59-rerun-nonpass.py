"""Serialize solo reruns for slice59 lanes whose first attempt hit the external CBMC timeout."""

import importlib.util
import json
from pathlib import Path
import subprocess
import sys
from datetime import datetime, timezone

ROOT = Path(__file__).resolve().parents[2]
EV = ROOT / "evidence" / "sv659"
LEDGER = EV / "formal-proof-runs.jsonl"
ARTIFACT_EXTS = ["exit", "log.gz", "metadata.json", "process.jsonl.gz", "seconds"]


def load_rows():
    rows = []
    if not LEDGER.exists():
        return rows
    with LEDGER.open(encoding="utf-8") as handle:
        for line in handle:
            if line.strip():
                rows.append(json.loads(line))
    return rows


def canonical_contexts():
    spec = importlib.util.spec_from_file_location("slice59_finalize", EV / "slice59-finalize.py")
    finalize = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(finalize)
    new_contexts = [
        finalize.context_for(parent_index, kind)
        for parent_index in range(len(finalize.PARENTS))
        for kind, *_ in finalize.CHILD_KINDS
    ]
    return new_contexts + [context for _, context in finalize.REGRESSION_ROWS]


def artifact_stem(context):
    return EV / context


def move_failed_attempt_artifacts(context, attempt_number):
    stem = artifact_stem(context)
    moved = []
    for ext in ARTIFACT_EXTS:
        source = Path(f"{stem}.{ext}")
        target = Path(f"{stem}.attempt{attempt_number}-fail.{ext}")
        if source.exists():
            if target.exists():
                raise SystemExit(f"attempt artifact already exists: {target}")
            source.rename(target)
            moved.append(str(target.relative_to(ROOT)))
    return moved


def main():
    if not (EV / "slice59-run-kani.done").exists():
        raise SystemExit("initial slice59 Kani driver is not complete; refusing concurrent rerun")
    rows = load_rows()
    grouped = {}
    for row in rows:
        context = row.get("context") or ""
        if not context.startswith("slice59-") or context.startswith(("slice59-mutant-", "slice59-postrevert-")):
            continue
        grouped.setdefault(context, []).append(row)

    results = []
    for context in canonical_contexts():
        attempts = grouped.get(context, [])
        if not attempts or any(row.get("proof_verdict") == "Pass" for row in attempts):
            continue
        latest = attempts[-1]
        cause = (latest.get("cause_class") or "").lower()
        if latest.get("proof_verdict") != "NotRun" or "timeout" not in cause:
            results.append({
                "context": context,
                "action": "skipped",
                "reason": "latest row is not an external-timeout NotRun",
                "proof_verdict": latest.get("proof_verdict"),
                "cause_class": latest.get("cause_class"),
            })
            continue
        attempt_number = len(attempts)
        moved = move_failed_attempt_artifacts(context, attempt_number)
        name = context.removeprefix("slice59-")
        harness = latest.get("harness")
        if not harness:
            raise SystemExit(f"missing harness in ledger row: {context}")
        print(json.dumps({"context": context, "attempt": attempt_number + 1, "harness": harness, "moved": moved}, ensure_ascii=False), flush=True)
        completed = subprocess.run(
            [sys.executable, str(EV / "slice59_kani.py"), name, harness, "--record"],
            cwd=ROOT,
        )
        results.append({
            "context": context,
            "action": "rerun",
            "attempt": attempt_number + 1,
            "harness": harness,
            "moved_attempt_artifacts": moved,
            "exit_code": completed.returncode,
        })

    report = {
        "schema": "syn.sv659.slice59-solo-rerun/v1",
        "generated_at": datetime.now(timezone.utc).isoformat().replace("+00:00", "Z"),
        "results": results,
    }
    out = EV / "slice59-solo-rerun-report.json"
    out.write_text(json.dumps(report, ensure_ascii=False, indent=2) + "\n", encoding="utf-8", newline="\n")
    print(json.dumps(report, ensure_ascii=False), flush=True)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
