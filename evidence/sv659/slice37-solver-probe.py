"""Run one direct cargo/kani solver probe and preserve auxiliary-only evidence."""

import argparse
from datetime import datetime, timezone
import gzip
import hashlib
import json
from pathlib import Path
import re
import subprocess
import sys
import time

ROOT = Path(__file__).resolve().parents[2]
EVIDENCE = ROOT / "evidence" / "sv659"
LEDGER = EVIDENCE / "formal-proof-runs.jsonl"


def sha256(path):
    return hashlib.sha256(path.read_bytes()).hexdigest().upper()


def wsl_path(path):
    value = str(path).replace("\\", "/")
    out = subprocess.check_output(["wsl.exe", "-d", "Ubuntu", "--", "wslpath", "-a", value])
    try:
        return out.decode("utf-8").strip()
    except UnicodeDecodeError:
        return out.decode("utf-16").strip()


def write_gzip(path, data):
    with gzip.open(path, "wb") as handle:
        handle.write(data)


def parse_harnesses(text):
    rows = []
    parts = re.split(r"Checking harness\s+(\S+?)\.\.\.", text)
    for index in range(1, len(parts), 2):
        name, block = parts[index : index + 2]
        elapsed = re.search(r"Verification Time:\s*([\d.]+)s", block)
        checks = re.search(r"\*\* (\d+) of (\d+) failed", block)
        failed = int(checks.group(1)) if checks else None
        seconds = float(elapsed.group(1)) if elapsed else None
        if "VERIFICATION:- SUCCESSFUL" in block and failed == 0 and seconds is not None:
            verdict, cause = "Pass", None
        elif "VERIFICATION:- FAILED" in block or (failed or 0) > 0:
            verdict = "Fail"
            cause = "Unwinding assertion" if "unwinding assertion" in block else "Counterexample"
        else:
            verdict, cause = "NotRun", None
        rows.append({
            "harness": name,
            "verdict": verdict,
            "verification_seconds": seconds,
            "checks_failed": failed,
            "checks_total": int(checks.group(2)) if checks else None,
            "cause": cause,
        })
    return rows


def process_stats(samples):
    summary = next((row for row in samples if row.get("event") == "summary"), {})
    cbmc_peak = None
    external_timeout = any(row.get("event") == "external_timeout" for row in samples)
    for row in samples:
        for process in row.get("processes", {}).values():
            if process.get("name") == "cbmc":
                rss = process.get("rss_kib")
                cbmc_peak = rss if cbmc_peak is None else max(cbmc_peak, rss)
    return summary.get("sampled_tree_peak_rss_kib"), cbmc_peak, external_timeout


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("name")
    parser.add_argument("harness")
    parser.add_argument("solver")
    args = parser.parse_args()

    prefix = f"slice37-{args.name}"
    log_gz = EVIDENCE / f"{prefix}.log.gz"
    process_plain = EVIDENCE / f"{prefix}.process.jsonl"
    process_gz = EVIDENCE / f"{prefix}.process.jsonl.gz"
    exit_file = EVIDENCE / f"{prefix}.exit"
    seconds_file = EVIDENCE / f"{prefix}.seconds"
    metadata_file = EVIDENCE / f"{prefix}.metadata.json"
    for path in [log_gz, process_gz, exit_file, seconds_file, metadata_file]:
        if path.exists():
            raise SystemExit(f"evidence already exists: {path}")
    if process_plain.exists():
        process_plain.unlink()

    started = datetime.now(timezone.utc)
    head = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=ROOT, text=True).strip()
    branch = subprocess.check_output(["git", "branch", "--show-current"], cwd=ROOT, text=True).strip()
    repo_wsl = wsl_path(ROOT)
    evidence_wsl = wsl_path(EVIDENCE)
    remote = (
        f"cd '{repo_wsl}' && "
        "CARGO_TARGET_DIR=\"$HOME/.cache/synvelis-kani/target\" "
        "cargo kani --tests -j1 --output-format terse "
        f"--harness '{args.harness}' -p synvelis-gateway --solver {args.solver}"
    )
    metadata = {
        "command": f"wsl.exe -d Ubuntu -- bash -lc {remote!r}",
        "canonical_equivalent": (
            f"KANI_PACKAGE=synvelis-gateway KANI_HARNESS={args.harness} "
            "KANI_JOBS=1 mise run test-formal-kani"
        ),
        "started_utc": started.isoformat().replace("+00:00", "Z"),
        "head": head,
        "branch": branch,
        "solver": args.solver,
        "evidence_class": "auxiliary",
        "serial_lock_precheck": "no cargo-kani/cbmc process for this worktree at launch; see process artifact",
        "source_sha256": sha256(ROOT / "crates/synvelis-gateway/src/journal.rs"),
        "harness_sha256": sha256(ROOT / "crates/synvelis-gateway/tests/formal_journal/main.rs"),
        "trailing_harness_sha256": sha256(ROOT / "crates/synvelis-gateway/tests/formal_journal/trailing.rs"),
        "outcomes_harness_sha256": sha256(ROOT / "crates/synvelis-gateway/tests/formal_journal/trailing/outcomes.rs"),
    }
    metadata_file.write_text(json.dumps(metadata, indent=2) + "\n", encoding="utf-8")

    watcher = subprocess.Popen(
        [
            "wsl.exe", "-d", "Ubuntu", "--", "python3",
            f"{repo_wsl}/evidence/sv659/slice16-watch.py",
            repo_wsl,
            f"{evidence_wsl}/{prefix}.process.jsonl",
            f"{evidence_wsl}/{prefix}.exit",
            args.harness,
        ],
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
    )
    timer = time.monotonic()
    result = subprocess.run(
        ["wsl.exe", "-d", "Ubuntu", "--", "bash", "-lc", remote],
        cwd=ROOT,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
    )
    shell_seconds = time.monotonic() - timer
    exit_file.write_text(f"{result.returncode}\n", encoding="utf-8")
    seconds_file.write_text(f"{shell_seconds:.7f}\n", encoding="utf-8")
    write_gzip(log_gz, result.stdout)
    try:
        watcher.wait(timeout=20)
    except subprocess.TimeoutExpired:
        watcher.terminate()
        watcher.wait(timeout=5)

    samples = []
    if process_plain.exists():
        raw_process = process_plain.read_bytes()
        write_gzip(process_gz, raw_process)
        samples = [json.loads(line) for line in raw_process.decode("utf-8", "replace").splitlines() if line.strip()]
        process_plain.unlink()

    text = result.stdout.decode("utf-8", "replace")
    print("\n".join(text.splitlines()[-12:]))
    harnesses = parse_harnesses(text)
    tree_peak, cbmc_peak, external_timeout = process_stats(samples)
    completed = bool(harnesses) and all(row["verdict"] == "Pass" for row in harnesses)
    proof_verdict = "Pass" if result.returncode == 0 and completed else "Fail" if any(row["verdict"] == "Fail" for row in harnesses) else "NotRun"
    cause_class = None
    if external_timeout:
        cause_class = "Resource Limit / external CBMC timeout"
    elif proof_verdict == "NotRun" and result.returncode != 0:
        cause_class = "infrastructure, solver crash, or compile failure; inspect raw log"

    entry = {
        "schema": "syn.sv659.formal-proof-run/v1",
        "type": "formal_proof_run",
        "recorded_at": datetime.now(timezone.utc).isoformat().replace("+00:00", "Z"),
        "started_utc": metadata["started_utc"],
        "context": prefix,
        "property_ids": ["GJ-P01"],
        "harness": args.harness,
        "proof_verdict": proof_verdict,
        "command": metadata["command"],
        "artifact": f"evidence/sv659/{prefix}.log.gz",
        "target_sha": head,
        "source_sha256": metadata["source_sha256"],
        "harness_sha256": metadata["harness_sha256"],
        "trailing_harness_sha256": metadata["trailing_harness_sha256"],
        "outcomes_harness_sha256": metadata["outcomes_harness_sha256"],
        "sync_sha": None,
        "sync_note": "Auxiliary solver probe only; not coverage and not a canonical verdict.",
        "global_property_verdict": "NotRun",
        "proof_group_complete": False,
        "coverage_subdomain": "Harness-specific domain",
        "exit_code": result.returncode,
        "harnesses_matched": len(harnesses) if harnesses else None,
        "harness_results": harnesses,
        "runner_elapsed_seconds": None,
        "shell_elapsed_seconds": round(shell_seconds, 7),
        "cause_class": cause_class,
        "solver": args.solver,
        "evidence_class": "auxiliary",
        "canonical_verdict_eligible": False,
        "canonical_reason": "direct cargo/kani probe outside mise runner; runner has no --solver entry point",
        "sampled_tree_peak_rss_kib": tree_peak,
        "sampled_cbmc_peak_rss_kib": cbmc_peak,
        "process_artifact": f"evidence/sv659/{prefix}.process.jsonl.gz" if process_gz.exists() else None,
        "exact_peak_memory": False,
        "environment": {"host": "Windows x64", "lane": "WSL2 Ubuntu", "arch": "x86_64", "kani": "0.68.0", "cbmc": "6.11.0"},
        "branch": branch,
        "scope_note": "Solver comparison only. Coverage accounting remains tied to canonical mise runner evidence.",
    }
    with LEDGER.open("a", encoding="utf-8", newline="\n") as handle:
        handle.write(json.dumps(entry, ensure_ascii=False, separators=(",", ":")) + "\n")

    print(json.dumps({"name": prefix, "exit": result.returncode, "proof_verdict": proof_verdict, "harnesses": len(harnesses), "shell_seconds": round(shell_seconds, 3), "solver": args.solver, "evidence_class": "auxiliary"}))
    return result.returncode


if __name__ == "__main__":
    sys.exit(main())
