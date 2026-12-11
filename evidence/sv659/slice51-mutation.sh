#!/usr/bin/env bash
set -u
file=crates/synvelis-gateway/src/journal.rs
log=evidence/sv659/slice51-mutation-native.log
: > "$log"
sha() { sha256sum "$file" | awk '{print toupper($1)}'; }
run_native() {
  lane_log="evidence/sv659/slice51-mutation-native-$1.log"
  lane_exit="evidence/sv659/slice51-mutation-native-$1.exit"
  : > "$lane_log"
  printf '\n$ mise run test-formal # %s\n' "$1" | tee -a "$log" "$lane_log"
  mise run test-formal 2>&1 | tee -a "$log" "$lane_log"
  code=${PIPESTATUS[0]}
  printf '%s\n' "$code" > "$lane_exit"
  printf '%s exit=%s\n' "$1" "$code" | tee -a "$log" "$lane_log"
  gzip -f "$lane_log"
  return "$code"
}
replace_code() {
python - "$1" <<'PY'
import sys
p='crates/synvelis-gateway/src/journal.rs'
s=open(p,encoding='utf8').read()
original='''            records.push(JournalRecord {
                seq,
                payload: bytes[pos + HEADER_LEN..pos + HEADER_LEN + plen].to_vec(),
            });
'''
mutant='''            records.push(JournalRecord {
                seq,
                payload: bytes[pos + HEADER_LEN..pos + HEADER_LEN].to_vec(),
            });
'''
if sys.argv[1]=='mutant':
    old,new=original,mutant
else:
    old,new=mutant,original
assert old in s, sys.argv[1]
open(p,'w',encoding='utf8',newline='\n').write(s.replace(old,new,1))
PY
}
baseline="$(sha)"
printf 'baseline_sha=%s\n' "$baseline" | tee -a "$log"
baseline_native=0
run_native baseline || baseline_native=$?
replace_code mutant
mutant_sha="$(sha)"
printf 'mutant_sha=%s\n' "$mutant_sha" | tee -a "$log"
git diff -- "$file" > evidence/sv659/slice51-payload-copy-mutation.diff
mutant_native=0
run_native mutant || mutant_native=$?
python evidence/sv659/slice51_kani.py mutant-p03-t19-accepted-declared-length trailing::outcomes::p03_t19::accepted_declared_length --record
mutant_kani=$?
replace_code revert
printf 'revert_sha=%s\n' "$(sha)" | tee -a "$log"
if [ "$(sha)" = "$baseline" ]; then echo byte_equal=true | tee -a "$log"; else echo byte_equal=false | tee -a "$log"; fi
git diff --quiet -- "$file"; echo revert_diff_exit=$? | tee -a "$log"
post_native=0
run_native postrevert || post_native=$?
python evidence/sv659/slice51_kani.py postrevert-p03-t19-accepted-declared-length trailing::outcomes::p03_t19::accepted_declared_length --record
post_kani=$?
revert_sha="$(sha)"
python - "$baseline" "$mutant_sha" "$revert_sha" "$baseline_native" "$mutant_native" "$mutant_kani" "$post_native" "$post_kani" <<'PY'
import json, subprocess, sys
from datetime import datetime, timezone
baseline, mutant_sha, revert_sha = sys.argv[1:4]
baseline_native, mutant_native, mutant_kani, post_native, post_kani = map(int, sys.argv[4:9])
byte_equal = baseline == revert_sha

def kani_status(path, exit_code):
    import gzip
    import re
    try:
        text = gzip.decompress(open(path, "rb").read()).decode("utf-8", "replace")
    except OSError:
        return "missing-artifact"
    failed_checks = re.search(r"\*\* ([1-9]\d*) of \d+ failed", text)
    if "VERIFICATION:- FAILED" in text or failed_checks:
        return "failed"
    if exit_code == 0 and "VERIFICATION:- SUCCESSFUL" in text:
        return "passed"
    return "incomplete"

mutant_kani_status = kani_status("evidence/sv659/slice51-mutant-p03-t19-accepted-declared-length.log.gz", mutant_kani)
post_kani_status = kani_status("evidence/sv659/slice51-postrevert-p03-t19-accepted-declared-length.log.gz", post_kani)
killed = baseline_native == 0 and mutant_native != 0 and mutant_kani_status == "failed" and byte_equal and post_native == 0 and post_kani_status == "passed"
entry = {
  "schema": "syn.sv659.mutation-run/v1",
  "type": "mutation_run",
  "recorded_at": datetime.now(timezone.utc).isoformat().replace("+00:00", "Z"),
  "mutation_id": "M-SV659-GATEWAY-PAYLOAD-COPY-SLICE51",
  "property_ids": ["GJ-P01"],
  "head": subprocess.check_output(["git", "rev-parse", "HEAD"], text=True).strip(),
  "branch": subprocess.check_output(["git", "branch", "--show-current"], text=True).strip(),
  "environment": {"kani": "WSL2 Ubuntu x86_64 / Kani 0.68.0 / CBMC 6.11.0", "native": "Windows x64"},
  "target_tests": ["encode_frame_at_cap_roundtrips", "trailing::outcomes::p03_t19::accepted_declared_length"],
  "commands": {
    "native_baseline": "mise run test-formal",
    "native_mutant": "mise run test-formal",
    "native_postrevert": "mise run test-formal",
    "kani": "KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p03_t19::accepted_declared_length KANI_JOBS=1 mise run test-formal-kani",
  },
  "target_file": "crates/synvelis-gateway/src/journal.rs",
  "solver": "cadical",
  "mutation_summary": "The accepted-record payload copy is replaced by an empty slice so the payload equality oracle must detect the defect.",
  "mutation_diff_artifact": "evidence/sv659/slice51-payload-copy-mutation.diff",
  "baseline": {
    "native_artifact": "evidence/sv659/slice51-mutation-native-baseline.log.gz",
    "native_exit_artifact": "evidence/sv659/slice51-mutation-native-baseline.exit",
    "native_exit": baseline_native,
    "sha256": baseline,
  },
  "mutant": {
    "kani_artifact": "evidence/sv659/slice51-mutant-p03-t19-accepted-declared-length.log.gz",
    "native_artifact": "evidence/sv659/slice51-mutation-native-mutant.log.gz",
    "native_exit_artifact": "evidence/sv659/slice51-mutation-native-mutant.exit",
    "native_detected": mutant_native != 0,
    "native_exit": mutant_native,
    "kani_detected": mutant_kani_status == "failed",
    "kani_exit": mutant_kani,
    "kani_status": mutant_kani_status,
    "sha256": mutant_sha,
  },
  "revert": {
    "native_artifact": "evidence/sv659/slice51-mutation-native-postrevert.log.gz",
    "native_exit_artifact": "evidence/sv659/slice51-mutation-native-postrevert.exit",
    "sha256": revert_sha,
    "byte_equal": byte_equal,
    "native_exit": post_native,
    "kani_exit": post_kani,
    "kani_status": post_kani_status,
    "kani_artifact": "evidence/sv659/slice51-postrevert-p03-t19-accepted-declared-length.log.gz",
  },
  "verdict": "killed" if killed else "not-killed-or-incomplete",
  "verdict_reason": (
    "The native oracle and the accepted child shard detected the payload-copy mutation; the source hash matched after byte-exact revert and both repeated runs passed."
    if killed else
    "At least one detection, byte-exact revert, or post-revert rerun criterion was not satisfied; inspect the recorded exits before interpreting this mutation."
  ),
}
with open("evidence/sv659/mutation-runs.jsonl", "a", encoding="utf8", newline="\n") as f:
    f.write(json.dumps(entry, ensure_ascii=False, separators=(",", ":")) + "\n")
PY
gzip -f "$log"
printf 'mutation summary mutant_native=%s mutant_kani=%s post_native=%s post_kani=%s\n' "$mutant_native" "$mutant_kani" "$post_native" "$post_kani"
