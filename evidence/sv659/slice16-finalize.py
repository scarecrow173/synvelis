"""Append immutable slice 16 receipts to the existing ledgers once."""
import json
from datetime import datetime, timezone
from pathlib import Path

root = Path(__file__).resolve().parent
data = json.loads((root / "slice16-cost-mutation-matrix.json").read_text(encoding="utf-8"))
ledger = root / "formal-proof-runs.jsonl"
existing = [json.loads(line) for line in ledger.read_text(encoding="utf-8-sig").splitlines() if line.strip()]
known = {row.get("context") for row in existing}
with ledger.open("a", encoding="utf-8") as stream:
    for run in data["runs"]:
        if "mutant" in run["name"]:
            continue
        context = "slice16_" + run["name"]
        if context in known:
            continue
        prop = "GJ-P03" if "kgj02" in run["name"] else "GJ-P04" if "kgj03" in run["name"] else "GJ-P01"
        frozen = run["name"].startswith(("slice16-final-bounded-", "slice16-final-frozen-", "slice16-postrevert-")) or "kgj02" in run["name"] or "kgj03" in run["name"]
        row = {
            "schema": "syn.sv659.formal-proof-run/v1", "type": "formal_proof_run",
            "recorded_at": datetime.now(timezone.utc).isoformat(),
            "context": context, "property_ids": [prop],
            "harness": run["runner"]["harness"], "proof_verdict": run["verdict"],
            "command": run["metadata"].get("command", "KANI_PACKAGE=synvelis-gateway KANI_HARNESS=replay_exact_len44_bounded KANI_JOBS=1 mise run test-formal-kani"),
            "artifact": run["artifact"], "target_sha": run["metadata"]["head"],
            "source_sha256": run["metadata"].get("source_sha256"),
            "harness_sha256": run["metadata"].get("harness_sha256"),
            "sync_sha": run["metadata"]["head"] if run["verdict"] == "Pass" and frozen else None,
            "sync_note": "Frozen committed source or unchanged regression closure" if frozen else "Historical candidate snapshot; start HEAD is a reference, not a verified Sync Commit",
            "global_property_verdict": data["verdict"] if prop == "GJ-P01" else run["verdict"],
            "proof_group_complete": data["verdict"] == "Pass" if prop == "GJ-P01" else run["verdict"] == "Pass",
            "coverage_subdomain": "harness-specific input domain; not a whole-property pass" if prop == "GJ-P01" else "existing fixed-length single-frame regression",
            "exit_code": {"mise": run["exit_code"], "runner_observed_cargo_kani": run["runner"]["exit_code"]},
            "harnesses_matched": run["runner"]["harnesses_matched"],
            "harness_results": run["harnesses"], "runner_elapsed_seconds": run["runner"]["elapsed_seconds"],
            "shell_elapsed_seconds": run["shell_elapsed_seconds"], "cause_class": run["cause_class"],
            "cbmc_internal_phase": run["cbmc_internal_phase"], "oom": run["oom"],
            "sampled_tree_peak_rss_kib": run["sampled_tree_peak_rss_kib"], "exact_peak_memory": False,
            "environment": {"host": "Windows x64", "lane": "WSL2 Ubuntu", "arch": "x86_64", "kani": "0.68.0", "cbmc": "6.11.0"},
            "branch": "proof/659-gateway-replay-decomposition",
            "scope_note": "No recording/Authorization/Recovery change. No >44-byte, valid cap-sized payload, FS recovery or product-wide guarantee.",
        }
        stream.write(json.dumps(row, ensure_ascii=False, separators=(",", ":")) + "\n")
mutation_path = root / "slice16-mutation.json"
if mutation_path.exists():
    mutation = json.loads(mutation_path.read_text(encoding="utf-8-sig"))
    target = root / "mutation-runs.jsonl"
    prior = [json.loads(line) for line in target.read_text(encoding="utf-8-sig").splitlines() if line.strip()]
    if not any(row.get("mutation_id") == mutation["mutation_id"] for row in prior):
        with target.open("a", encoding="utf-8") as stream:
            stream.write(json.dumps(mutation, ensure_ascii=False, separators=(",", ":")) + "\n")
matrix_path = root / "cost-mutation-matrix.json"
historical = json.loads(matrix_path.read_text(encoding="utf-8-sig"))
historical["slice16_gateway_replay"] = {"artifact": "evidence/sv659/slice16-cost-mutation-matrix.json", "kgj01_verdict": data["verdict"], "kgj01_global_sync_commit": data["global_sync_commit"], "note": "Historical rows and sync_sha above are retained; slice16 local receipts are separate."}
matrix_path.write_text(json.dumps(historical, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
