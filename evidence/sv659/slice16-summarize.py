"""Extract slice 16 receipts; never infer a proof pass from process exit alone."""
import gzip
import json
from pathlib import Path
import re

root = Path(__file__).resolve().parent


def read(path):
    if path.exists():
        return path.read_text(encoding="utf-8-sig")
    return gzip.decompress(Path(str(path) + ".gz").read_bytes()).decode("utf-8-sig")


runs = []
for receipt in sorted(root.glob("slice16-*.exit")):
    prefix = receipt.with_suffix("")
    raw_path = prefix.with_suffix(".txt")
    try:
        raw = read(raw_path)
    except FileNotFoundError:
        continue
    if '"lane":"test-formal-kani"' not in raw:
        continue
    metadata_path = prefix.with_suffix(".metadata.json")
    metadata = json.loads(read(metadata_path)) if metadata_path.exists() else {
        "head": "96b5eede8a31d76d1d4340734b62ebe868b7518e",
        "note": "initial uncommitted probe; source excerpt in slice16-probe-exact44-source.rs",
    }
    runner = next(json.loads(line) for line in raw.splitlines() if line.startswith('{"lane":"test-formal-kani"'))
    parts = re.split(r"Checking harness\s+(\S+?)\.\.\.", raw)
    harnesses = []
    for index in range(1, len(parts), 2):
        name, block = parts[index:index + 2]
        elapsed = re.search(r"Verification Time:\s*([\d.]+)s", block)
        checks = re.search(r"\*\* (\d+) of (\d+) failed", block)
        successful = "VERIFICATION:- SUCCESSFUL" in block
        verdict = "Pass" if successful and checks and checks[1] == "0" and elapsed and float(elapsed[1]) <= 300 else "NotRun"
        if "VERIFICATION:- FAILED" in block:
            verdict = "Fail"
        harnesses.append({
            "harness": name, "verdict": verdict,
            "verification_seconds": float(elapsed[1]) if elapsed else None,
            "checks_failed": int(checks[1]) if checks else None,
            "checks_total": int(checks[2]) if checks else None,
        })
    samples = []
    try:
        samples = [json.loads(line) for line in read(prefix.with_suffix(".process.jsonl")).splitlines()]
    except FileNotFoundError:
        pass
    timed_out = any(sample.get("event") == "external_timeout" for sample in samples)
    summary = next((sample for sample in samples if sample.get("event") == "summary"), {})
    code = int(read(receipt).strip())
    completed = bool(harnesses) and all(h["verdict"] == "Pass" for h in harnesses)
    verdict = "Pass" if code == 0 and runner["verdict"] == "pass" and completed and runner["harnesses_matched"] == len(harnesses) else "NotRun"
    if any(h["verdict"] == "Fail" for h in harnesses):
        verdict = "Fail"
    runs.append({
        "name": prefix.name, "verdict": verdict, "exit_code": code,
        "runner": runner, "metadata": metadata, "harnesses": harnesses,
        "artifact": str(raw_path.relative_to(root.parent.parent)).replace("\\", "/"),
        "shell_elapsed_seconds": float(read(prefix.with_suffix(".seconds")).strip()),
        "cause_class": "Resource Limit / external CBMC timeout" if timed_out else None,
        "cbmc_internal_phase": "unknown with terse output" if timed_out else None,
        "oom": "not observed; termination requested by monitor" if timed_out else None,
        "sampled_tree_peak_rss_kib": summary.get("sampled_tree_peak_rss_kib"),
        "sampled_cbmc_peak_rss_kib": max((process["rss_kib"] for sample in samples for process in sample.get("processes", {}).values() if process["name"] == "cbmc"), default=None),
        "exact_peak_memory": False,
    })

runs.sort(key=lambda run: run["metadata"].get("started_utc", ""))
matrix = [{"length_bytes": length, "harness": f"proofs::replay_exact_len{length:02}_bounded", "verdict": "NotRun", "receipt": None} for length in range(45)]
for run in runs:
    if not run["name"].startswith("slice16-final-"):
        continue
    for harness in run["harnesses"]:
        for row in matrix:
            if row["harness"] == harness["harness"]:
                row.update({"verdict": harness["verdict"], "receipt": run["name"], "verification_seconds": harness["verification_seconds"]})

report = {
    "schema": "syn.sv659.slice16-gateway-replay/v1",
    "property": "K-GJ-01 / GJ-P01",
    "requirement": "Required",
    "assurance_kind": "Bounded Exhaustive (only completed subdomains)",
    "target": "production implementation; no parser/CRC/allocation stubs",
    "verdict": "Pass" if all(row["verdict"] == "Pass" for row in matrix) else "NotRun",
    "global_sync_commit": None,
    "sync_note": "Do not advance global K-GJ-01 Sync Commit while any required length shard is NotRun.",
    "matrix": matrix,
    "runs": runs,
    "total_kani_shell_elapsed_seconds": sum(run["shell_elapsed_seconds"] for run in runs),
    "measurement_note": "Single runs; wall-clock includes compilation, runner and process sampling. RSS is a sampled tree sum, not exact peak or unique physical memory. No causal performance comparison.",
}
native_checks = []
native_prefix = "final8" if (root / "slice16-final8-test-formal.exit").exists() else "code-ready"
commands = {
    "fmt-check": "mise run fmt-check",
    "check": "mise run check synvelis-gateway",
    "lint": "mise run lint synvelis-gateway",
    "test": "mise run test synvelis-gateway",
    "test-formal": "mise run test-formal",
    "package-fmt": "mise exec -- cargo fmt -p synvelis-gateway -- --check",
}
for suffix, command in commands.items():
    receipt = root / f"slice16-{native_prefix}-{suffix}.exit"
    if not receipt.exists():
        continue
    code = int(read(receipt).strip())
    raw = read(root / f"slice16-{native_prefix}-{suffix}.txt")
    environment_blocked = "os error 206" in raw
    native_checks.append({
        "command": command, "os": "Windows x64", "exit_code": code,
        "verdict": "NotRun" if environment_blocked else "Pass" if code == 0 else "Fail",
        "execution_status": "succeeded" if code == 0 else "failed",
        "cause_class": "Environment / Windows argument length (os error 206)" if environment_blocked else None,
        "canonical": suffix != "package-fmt",
        "head": read(root / f"slice16-{native_prefix}-head.txt").strip(),
        "artifact": f"evidence/sv659/slice16-{native_prefix}-{suffix}.txt",
    })
report["native_checks"] = native_checks
kani_names = {run["name"] for run in runs}
report["total_other_measured_shell_elapsed_seconds"] = sum(
    float(read(path).strip()) for path in root.glob("slice16-*.seconds")
    if path.with_suffix("").name not in kani_names
)
mutation_path = root / "slice16-mutation.json"
report["mutation"] = json.loads(read(mutation_path)) if mutation_path.exists() else {"verdict": "NotRun"}
(root / "slice16-cost-mutation-matrix.json").write_text(json.dumps(report, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
print(json.dumps({"overall": report["verdict"], "lengths_passed": sum(row["verdict"] == "Pass" for row in matrix), "runs": len(runs)}))
