"""Sample only this worktree's Kani process tree; enforce a per-CBMC budget.

Run under WSL beside the canonical Windows mise invocation. RSS is sampled,
not an exact peak. No target directory or verifier options are changed.
"""
import json
import os
from pathlib import Path
import signal
import sys
import time

repo, output, done = map(Path, sys.argv[1:4])
harness = sys.argv[4] if len(sys.argv) > 4 else None
started = time.monotonic()
seen = False
peak = 0
solver_started = {}
with output.open("w") as log:
    while not done.exists() and time.monotonic() - started < 1800:
        rows = {}
        roots = []
        for entry in Path("/proc").iterdir():
            if not entry.name.isdigit():
                continue
            try:
                status = dict(
                    line.split(":", 1) for line in (entry / "status").read_text().splitlines()
                )
                stat = (entry / "stat").read_text().split()
                pid = int(entry.name)
                rows[pid] = {
                    "ppid": int(status["PPid"]),
                    "name": status["Name"].strip(),
                    "rss_kib": int(status.get("VmRSS", "0 kB").split()[0]),
                    "cpu_ticks": sum(map(int, stat[13:15])),
                    "start_ticks": int(stat[21]),
                }
                if rows[pid]["name"] == "cargo-kani" and (entry / "cwd").resolve() == repo.resolve():
                    args = (entry / "cmdline").read_bytes().split(b"\0")
                    if harness is None or harness.encode() in args:
                        roots.append(pid)
            except (OSError, ValueError, KeyError):
                continue
        owned = set(roots)
        while True:
            more = {pid for pid, row in rows.items() if row["ppid"] in owned}
            if more <= owned:
                break
            owned |= more
        if owned:
            seen = True
            peak = max(peak, sum(rows[pid]["rss_kib"] for pid in owned))
            sample = {str(pid): rows[pid] for pid in sorted(owned)}
            log.write(json.dumps({"elapsed_s": round(time.monotonic() - started, 3), "processes": sample}) + "\n")
            log.flush()
            for pid in owned:
                if rows[pid]["name"] == "cbmc":
                    solver_started.setdefault(pid, time.monotonic())
                    if time.monotonic() - solver_started[pid] >= 300:
                        log.write(json.dumps({"event": "external_timeout", "cause": "cbmc_process_budget", "pid": pid, "seconds": 300}) + "\n")
                        log.flush()
                        # Only descendants of the worktree-scoped cargo-kani roots.
                        for victim in sorted(owned, reverse=True):
                            try:
                                os.kill(victim, signal.SIGTERM)
                            except ProcessLookupError:
                                pass
                        time.sleep(2)
                        for victim in owned:
                            try:
                                stat_now = (Path("/proc") / str(victim) / "stat").read_text().split()
                                if int(stat_now[21]) == rows[victim]["start_ticks"]:
                                    os.kill(victim, signal.SIGKILL)
                            except (OSError, ProcessLookupError):
                                pass
                        break
        elif seen:
            break
        time.sleep(1)
    log.write(json.dumps({"event": "summary", "sampled_tree_peak_rss_kib": peak, "sampling_interval_seconds": 1, "exact_peak": False}) + "\n")
