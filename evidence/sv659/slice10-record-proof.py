"""Record one selective Kani invocation from its captured output."""

import argparse
import gzip
import json
from pathlib import Path
import re


BASE = "87c30d8fab4dbcb927c26e299bf0abdd5762b226"
BRANCH = "feature/659-grant-policy-proof"
PREFIX = "policy::proofs::"
BOUNDARY = "evidence/sv659/slice10-grant-policy-boundary.md"
TARGETS = {
    "descriptor_gate_bounded": ("descriptor_gate", ["GP-P02", "GP-P03"]),
    "task_permit_activation_bounded": ("activation_matches", ["GP-P01"]),
    "grant_binding_bounded": ("grant_binding_matches", ["GP-P01"]),
    "unbound_agent_uniform_no_auth_bounded": ("resolve_agent_binding", ["GP-P01"]),
    "unbound_agent_task_no_auth_bounded": ("resolve_agent_binding", ["GP-P01"]),
    "unbound_agent_permit_no_auth_bounded": ("resolve_agent_binding", ["GP-P01"]),
    "unbound_agent_grant_no_auth_bounded": ("resolve_agent_binding", ["GP-P01"]),
    "grant_dimension_denial_bounded": ("grant_dimension_denial", ["GP-P12"]),
}


def parse(path, code_head, context, base=BASE):
    with gzip.open(path, "rt", encoding="utf-8", errors="replace") as artifact:
        raw = artifact.read()

    def capture(pattern):
        match = re.search(pattern, raw, re.MULTILINE)
        return match[1] if match else None

    runner_text = capture(r'^(\{"lane":"test-formal-kani".*\})$')
    runner = json.loads(runner_text) if runner_text else {}
    harness = capture(r"KANI_HARNESS=(\S+) KANI_JOBS=1")
    name = harness.removeprefix(PREFIX)
    target, property_ids = TARGETS[name]
    exit_code = int(capture(r"^exit=(\d+)"))
    wall = int(capture(r"shell_seconds=(\d+)"))
    verification = capture(r"^Verification Time: ([\d.]+)s")
    verification = float(verification) if verification else None
    check_summary = capture(r"^\s*\*\* (\d+ of \d+ failed.*)$")
    covers = capture(r"^\s*\*\* (\d+ of \d+ cover properties satisfied)$")
    successful = "VERIFICATION:- SUCCESSFUL" in raw
    failure = "VERIFICATION:- FAILED" in raw
    matched = runner.get("harnesses") == [harness]
    cause = None
    if exit_code == 124 and matched:
        verdict, cause = "NotRun", "solver"
    elif verification is not None and verification > 300:
        verdict, cause = "NotRun", "solver"
    elif matched and failure:
        verdict, cause = "Fail", "product_oracle_failure"
    elif (
        exit_code == 0
        and runner.get("verdict") == "pass"
        and matched
        and successful
        and check_summary is not None
        and check_summary.startswith("0 of ")
        and covers is not None
        and covers.split()[0] == covers.split()[2]
        and verification is not None
    ):
        verdict = "Pass"
    else:
        verdict, cause = "NotRun", "infrastructure"

    return {
        "schema": "syn.sv659.formal-proof-run/v1",
        "type": "formal_proof_run",
        "recorded_at": capture(r"finish=(\S+)"),
        "sync_sha": code_head,
        "base_sha": base,
        "head_sha": code_head,
        "branch": BRANCH,
        "context": context,
        "os": {
            "host": "Windows x64 (10.0.26300.9974)",
            "arch": "x86_64",
            "logical_cpus": 16,
            "environment_kind": "wsl2",
            "wsl_distro": "Ubuntu",
            "wsl_version": "24.04.4 LTS / WSL2 6.6.87.2",
        },
        "toolchain": {
            "cargo": "cargo 1.99.0 (5f94df478 2026-08-27)",
            "kani": "Kani Rust Verifier 0.68.0 (cargo plugin)",
            "cbmc": "CBMC 6.11.0",
        },
        "command": capture(r"^(KANI_PACKAGE=.*)$"),
        "env": {"KANI_PACKAGE": "synvelis-gateway", "KANI_HARNESS": harness, "KANI_JOBS": "1"},
        "package": "synvelis-gateway",
        "harness": name,
        "kani_harness": harness,
        "assurance_kind": "Bounded Exhaustive",
        "target": f"synvelis-gateway policy::{target}",
        "property_ids": property_ids,
        "bounds_assumptions": BOUNDARY,
        "proof_verdict": verdict,
        "cause_class": cause,
        "peak_memory": "unmeasured",
        "budget_evaluation": "Kani Verification Time 300s; shell watchdog 360s",
        "exit_code": {"mise": exit_code, "runner_observed_cargo_kani": runner.get("exit_code")},
        "runner_verdict": runner.get("verdict"),
        "wall_clock": {
            "shell_elapsed_seconds": wall,
            "runner_elapsed_seconds": runner.get("elapsed_seconds"),
            "kani_verification_seconds": verification,
        },
        "raw_output_artifact": f"evidence/sv659/{path.name}",
        "output_evidence": {
            "checking_harness": capture(r"^(Checking harness .*)$"),
            "verification_result": check_summary,
            "cover_result": covers,
            "summary": capture(r"^(Complete - .*)$"),
            "runner_json": runner_text,
        },
    }


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("code_head")
    parser.add_argument("context")
    parser.add_argument("artifact", type=Path, nargs="+")
    parser.add_argument("--base", default=BASE)
    args = parser.parse_args()
    for path in args.artifact:
        print(json.dumps(parse(path, args.code_head, args.context, args.base), ensure_ascii=True, separators=(",", ":")))


if __name__ == "__main__":
    main()
