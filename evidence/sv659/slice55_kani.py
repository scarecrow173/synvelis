"""Run one canonical selective Kani invocation and preserve slice 55 evidence."""

import argparse
from datetime import datetime, timezone
import gzip
import hashlib
import json
import os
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
    out = subprocess.check_output(
        ["wsl.exe", "-d", "Ubuntu", "--", "wslpath", "-a", value]
    )
    try:
        return out.decode("utf-8").strip()
    except UnicodeDecodeError:
        return out.decode("utf-16").strip()


def write_gzip(path, data):
    with gzip.open(path, "wb") as handle:
        handle.write(data)


def write_text_lf(path, text):
    path.write_bytes(text.encode("utf-8"))


def read_gzip_or_plain(path):
    if path.suffix == ".gz":
        return gzip.decompress(path.read_bytes())
    return path.read_bytes()


def parse_harnesses(text):
    rows = []
    parts = re.split(r"Checking harness\s+(\S+?)\.\.\.", text)
    for index in range(1, len(parts), 2):
        name, block = parts[index : index + 2]
        elapsed = re.search(r"Verification Time:\s*([\d.]+)s", block)
        checks = re.search(r"\*\* (\d+) of (\d+) failed", block)
        failed = int(checks.group(1)) if checks else None
        seconds = float(elapsed.group(1)) if elapsed else None
        successful = "VERIFICATION:- SUCCESSFUL" in block
        if successful and failed == 0 and seconds is not None and seconds <= 300:
            verdict = "Pass"
            cause = None
        elif "VERIFICATION:- FAILED" in block or (failed or 0) > 0:
            verdict = "Fail"
            cause = "Unwinding assertion" if "unwinding assertion" in block else "Counterexample"
        else:
            verdict = "NotRun"
            cause = None
        rows.append(
            {
                "harness": name,
                "verdict": verdict,
                "verification_seconds": seconds,
                "checks_failed": failed,
                "checks_total": int(checks.group(2)) if checks else None,
                "cause": cause,
            }
        )
    return rows


def configured_solver(harness):
    if not harness.endswith("::first_accepted"):
        return "cadical"
    module = harness.split("::")[-2]
    text = (ROOT / "crates/synvelis-gateway/tests/formal_journal/trailing/outcomes.rs").read_text(
        encoding="utf-8"
    )
    invocation = re.search(
        rf"(?:short_tail_outcomes|header_without_crc_outcomes|second_complete_outcomes)!\({re.escape(module)},\s*\d+(?:,\s*\d+)?(?:,\s*(\w+))?\)",
        text,
    )
    return invocation.group(1) if invocation and invocation.group(1) else "cadical"


def process_stats(samples):
    summary = next((row for row in samples if row.get("event") == "summary"), {})
    spans = {}
    ticks = {}
    cbmc_peak = None
    for row in samples:
        elapsed = row.get("elapsed_s")
        for pid, process in row.get("processes", {}).items():
            if process.get("name") != "cbmc":
                continue
            rss = process.get("rss_kib")
            cbmc_peak = rss if cbmc_peak is None else max(cbmc_peak, rss)
            first_span, last_span = spans.get(pid, (elapsed, elapsed))
            first_tick, last_tick = ticks.get(
                pid, (process.get("cpu_ticks"), process.get("cpu_ticks"))
            )
            spans[pid] = (first_span if first_span is not None else elapsed, elapsed)
            ticks[pid] = (
                first_tick if first_tick is not None else process.get("cpu_ticks"),
                process.get("cpu_ticks"),
            )
    return {
        "tree_peak": summary.get("sampled_tree_peak_rss_kib"),
        "cbmc_peak": cbmc_peak,
        "spans": {
            pid: round(last - first, 3)
            for pid, (first, last) in spans.items()
            if first is not None and last is not None
        },
        "ticks": {
            pid: last - first
            for pid, (first, last) in ticks.items()
            if first is not None and last is not None
        },
        "external_timeout": any(row.get("event") == "external_timeout" for row in samples),
    }


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("name")
    parser.add_argument("harness")
    parser.add_argument("--record", action="store_true")
    args = parser.parse_args()

    prefix = f"slice55-{args.name}"
    log_gz = EVIDENCE / f"{prefix}.log.gz"
    process_plain = EVIDENCE / f"{prefix}.process.jsonl"
    process_gz = EVIDENCE / f"{prefix}.process.jsonl.gz"
    exit_file = EVIDENCE / f"{prefix}.exit"
    seconds_file = EVIDENCE / f"{prefix}.seconds"
    metadata_file = EVIDENCE / f"{prefix}.metadata.json"
    for path in [log_gz, process_gz, exit_file, seconds_file, metadata_file]:
        if path.exists():
            raise SystemExit(f"evidence already exists: {path}")
    for path in [process_plain]:
        if path.exists():
            path.unlink()

    started = datetime.now(timezone.utc)
    head = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=ROOT, text=True).strip()
    branch = subprocess.check_output(
        ["git", "branch", "--show-current"], cwd=ROOT, text=True
    ).strip()
    metadata = {
        "command": (
            f"KANI_PACKAGE=synvelis-gateway KANI_HARNESS={args.harness} "
            "KANI_JOBS=1 mise run test-formal-kani"
        ),
        "started_utc": started.isoformat().replace("+00:00", "Z"),
        "head": head,
        "branch": branch,
        "source_sha256": sha256(ROOT / "crates/synvelis-gateway/src/journal.rs"),
        "harness_sha256": sha256(ROOT / "crates/synvelis-gateway/tests/formal_journal/main.rs"),
        "trailing_harness_sha256": sha256(
            ROOT / "crates/synvelis-gateway/tests/formal_journal/trailing.rs"
        ),
        "outcomes_harness_sha256": sha256(
            ROOT / "crates/synvelis-gateway/tests/formal_journal/trailing/outcomes.rs"
        ),
    }
    head_source_bytes = subprocess.check_output(
        ["git", "show", "HEAD:crates/synvelis-gateway/src/journal.rs"], cwd=ROOT
    )
    metadata["head_source_sha256"] = hashlib.sha256(head_source_bytes).hexdigest().upper()
    metadata["source_snapshot_matches_head"] = (
        metadata["source_sha256"] == metadata["head_source_sha256"]
    )
    write_text_lf(metadata_file, json.dumps(metadata, indent=2) + "\n")

    repo_wsl = wsl_path(ROOT)
    evidence_wsl = wsl_path(EVIDENCE)
    watcher = subprocess.Popen(
        [
            "wsl.exe",
            "-d",
            "Ubuntu",
            "--",
            "python3",
            f"{repo_wsl}/evidence/sv659/slice16-watch.py",
            repo_wsl,
            f"{evidence_wsl}/{prefix}.process.jsonl",
            f"{evidence_wsl}/{prefix}.exit",
            args.harness,
        ],
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
    )

    env = os.environ.copy()
    env.update(
        {
            "KANI_PACKAGE": "synvelis-gateway",
            "KANI_HARNESS": args.harness,
            "KANI_JOBS": "1",
        }
    )
    timer = time.monotonic()
    result = subprocess.run(
        ["mise", "run", "test-formal-kani"],
        cwd=ROOT,
        env=env,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
    )
    shell_seconds = time.monotonic() - timer
    write_text_lf(exit_file, f"{result.returncode}\n")
    write_text_lf(seconds_file, f"{shell_seconds:.7f}\n")
    write_gzip(log_gz, result.stdout)
    try:
        watcher.wait(timeout=20)
    except subprocess.TimeoutExpired:
        watcher.terminate()
        watcher.wait(timeout=5)

    finished = datetime.now(timezone.utc)
    end_head = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=ROOT, text=True).strip()
    worktree_status = subprocess.check_output(
        ["git", "status", "--porcelain=v1"], cwd=ROOT, text=True
    )
    measurement_surface_dirty = any(
        line[3:].startswith(("crates/", "Cargo.toml", "Cargo.lock", "mise", "tools/", ".github/"))
        for line in worktree_status.splitlines()
    )
    metadata.update(
        {
            "finished_utc": finished.isoformat().replace("+00:00", "Z"),
            "end_head": end_head,
            "worktree_status_summary": worktree_status.strip(),
            "measurement_surface_dirty": measurement_surface_dirty,
            "log_sha256": sha256(log_gz),
            "exit_artifact_sha256": sha256(exit_file),
            "seconds_artifact_sha256": sha256(seconds_file),
        }
    )
    write_text_lf(metadata_file, json.dumps(metadata, indent=2) + "\n")

    samples = []
    if process_plain.exists():
        raw_process = process_plain.read_bytes()
        write_gzip(process_gz, raw_process)
        samples = [
            json.loads(line)
            for line in raw_process.decode("utf-8", "replace").splitlines()
            if line.strip()
        ]
        process_plain.unlink()

    text = result.stdout.decode("utf-8", "replace")
    print("\n".join(text.splitlines()[-12:]))
    harnesses = parse_harnesses(text)
    runner_lines = [
        line for line in text.splitlines() if line.startswith('{"lane":"test-formal-kani"')
    ]
    runner = json.loads(runner_lines[-1]) if runner_lines else {}
    stats = process_stats(samples)
    completed = bool(harnesses) and all(row["verdict"] == "Pass" for row in harnesses)
    single_match = runner.get("harnesses_matched") == 1 and len(harnesses) == 1
    proof_verdict = (
        "Fail"
        if any(row["verdict"] == "Fail" for row in harnesses)
        else "Pass"
        if result.returncode == 0
        and runner.get("verdict") == "pass"
        and single_match
        and completed
        else "NotRun"
    )
    cause_class = None
    if stats["external_timeout"]:
        cause_class = "Resource Limit / external CBMC timeout"
    elif proof_verdict == "Fail":
        cause_class = next((row["cause"] for row in harnesses if row["verdict"] == "Fail"), None)
    elif proof_verdict == "NotRun" and runner.get("harnesses_matched") != 1:
        cause_class = f"filter resolved to {runner.get('harnesses_matched')} harnesses; not a canonical single-harness Pass"
    elif proof_verdict == "NotRun" and result.returncode != 0:
        cause_class = "infrastructure or compile failure; inspect raw log"

    if args.record:
        entry = {
            "schema": "syn.sv659.formal-proof-run/v1",
            "type": "formal_proof_run",
            "recorded_at": datetime.now(timezone.utc).isoformat().replace("+00:00", "Z"),
            "started_utc": metadata["started_utc"],
            "finished_utc": metadata["finished_utc"],
            "context": prefix,
            "property_ids": ["GJ-P01"],
            "harness": args.harness,
            "proof_verdict": proof_verdict,
            "command": metadata["command"],
            "artifact": f"evidence/sv659/{prefix}.log.gz",
            "target_sha": head,
            "end_head": end_head,
            "measurement_surface_dirty": measurement_surface_dirty,
            "worktree_status_summary": worktree_status.strip(),
            "log_sha256": metadata["log_sha256"],
            "exit_artifact_sha256": metadata["exit_artifact_sha256"],
            "seconds_artifact_sha256": metadata["seconds_artifact_sha256"],
            "source_sha256": metadata["source_sha256"],
            "harness_sha256": metadata["harness_sha256"],
            "trailing_harness_sha256": metadata["trailing_harness_sha256"],
            "outcomes_harness_sha256": metadata["outcomes_harness_sha256"],
            "source_snapshot_matches_head": metadata["source_snapshot_matches_head"],
            "head_source_sha256": metadata["head_source_sha256"],
            "sync_sha": None,
            "sync_note": "Local run for the selected subdomain. Existing whole-property Sync Commit unchanged.",
            "global_property_verdict": "NotRun",
            "proof_group_complete": False,
            "coverage_subdomain": "Harness-specific domain",
            "exit_code": result.returncode,
            "harnesses_matched": runner.get("harnesses_matched"),
            "harness_results": harnesses,
            "runner_elapsed_seconds": runner.get("elapsed_seconds"),
            "shell_elapsed_seconds": round(shell_seconds, 7),
            "cause_class": cause_class,
            "solver": configured_solver(args.harness),
            "evidence_class": "canonical",
            "canonical_verdict_eligible": single_match,
            "canonical_reason": "mise runner selective Kani; solver is the runner default unless fixed by a harness attribute",
            "cbmc_internal_phase": "unknown with terse output" if stats["external_timeout"] else None,
            "sampled_tree_peak_rss_kib": stats["tree_peak"],
            "sampled_cbmc_peak_rss_kib": stats["cbmc_peak"],
            "cbmc_process_budget_seconds": 300,
            "cbmc_sample_span_seconds_by_pid": stats["spans"],
            "cbmc_cpu_ticks_delta_by_pid": stats["ticks"],
            "process_artifact": f"evidence/sv659/{prefix}.process.jsonl.gz" if process_gz.exists() else None,
            "exact_peak_memory": False,
            "environment": {
                "host": "Windows x64",
                "lane": "WSL2 Ubuntu",
                "arch": "x86_64",
                "kani": "0.68.0",
                "cbmc": "6.11.0",
            },
            "branch": branch,
            "scope_note": "Bounded replay evidence. Integration acceptance is separate.",
        }
        with LEDGER.open("a", encoding="utf-8", newline="\n") as handle:
            handle.write(json.dumps(entry, ensure_ascii=False, separators=(",", ":")) + "\n")

    print(
        json.dumps(
            {
                "name": prefix,
                "exit": result.returncode,
                "proof_verdict": proof_verdict,
                "harnesses": len(harnesses),
                "shell_seconds": round(shell_seconds, 3),
            }
        )
    )
    return result.returncode


if __name__ == "__main__":
    sys.exit(main())
