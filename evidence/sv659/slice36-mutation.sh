#!/usr/bin/env bash
set -u
file=crates/synvelis-gateway/src/journal.rs
log=evidence/sv659/slice36-mutation-native.log
: > "$log"
sha() { sha256sum "$file" | awk '{print toupper($1)}'; }
run_native() {
  printf '\n$ mise run test-formal # %s\n' "$1" | tee -a "$log"
  mise run test-formal 2>&1 | tee -a "$log"
  code=${PIPESTATUS[0]}
  printf '%s exit=%s\n' "$1" "$code" | tee -a "$log"
  return "$code"
}
replace_code() {
python - "$1" <<'PY'
import sys
p='crates/synvelis-gateway/src/journal.rs'
s=open(p,encoding='utf8').read()
original='''            if crc32(&bytes[pos + 2..pos + HEADER_LEN + plen]) != crc_stored {
                break 'scan StopReason::BadChecksum;
            }
            if seq != next_seq {
                break 'scan StopReason::SequenceGap;
            }
'''
mutant='''            if seq != next_seq {
                break 'scan StopReason::SequenceGap;
            }
            if crc32(&bytes[pos + 2..pos + HEADER_LEN + plen]) != crc_stored {
                break 'scan StopReason::BadChecksum;
            }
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
replace_code mutant
mutant_sha="$(sha)"
printf 'mutant_sha=%s\n' "$mutant_sha" | tee -a "$log"
git diff -- "$file" > evidence/sv659/slice36-crc-priority-mutation.diff
mutant_native=0
run_native mutant || mutant_native=$?
python evidence/sv659/slice36_kani.py mutant-p12-t00-first-crc trailing::outcomes::p12_t00::first_bad_checksum --record
mutant_kani=$?
replace_code revert
printf 'revert_sha=%s\n' "$(sha)" | tee -a "$log"
if [ "$(sha)" = "$baseline" ]; then echo byte_equal=true | tee -a "$log"; else echo byte_equal=false | tee -a "$log"; fi
git diff --quiet -- "$file"; echo revert_diff_exit=$? | tee -a "$log"
post_native=0
run_native postrevert || post_native=$?
python evidence/sv659/slice36_kani.py postrevert-p12-t00-first-crc trailing::outcomes::p12_t00::first_bad_checksum --record
post_kani=$?
revert_sha="$(sha)"
python - "$baseline" "$mutant_sha" "$revert_sha" "$mutant_native" "$mutant_kani" "$post_native" "$post_kani" <<'PY'
import json, subprocess, sys
from datetime import datetime, timezone
baseline, mutant_sha, revert_sha = sys.argv[1:4]
mutant_native, mutant_kani, post_native, post_kani = map(int, sys.argv[4:8])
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

mutant_kani_status = kani_status("evidence/sv659/slice36-mutant-p12-t00-first-crc.log.gz", mutant_kani)
post_kani_status = kani_status("evidence/sv659/slice36-postrevert-p12-t00-first-crc.log.gz", post_kani)
killed = mutant_native != 0 and mutant_kani_status == "failed" and byte_equal and post_native == 0 and post_kani_status == "passed"
entry = {
  "schema": "syn.sv659.mutation-run/v1",
  "type": "mutation_run",
  "recorded_at": datetime.now(timezone.utc).isoformat().replace("+00:00", "Z"),
  "mutation_id": "M-SV659-GATEWAY-CRC-PRIORITY-SLICE36",
  "property_ids": ["GJ-P01"],
  "head": subprocess.check_output(["git", "rev-parse", "HEAD"], text=True).strip(),
  "branch": subprocess.check_output(["git", "branch", "--show-current"], text=True).strip(),
  "environment": {
    "kani": "WSL2 Ubuntu x86_64 / Kani 0.68.0 / CBMC 6.11.0",
    "native": "Windows x64",
  },
  "target_tests": [
    "payload00_classification_and_nonempty_prefix",
    "trailing::outcomes::p12_t00::first_bad_checksum",
  ],
  "commands": {
    "native_mutant": "mise run test-formal",
    "native_postrevert": "mise run test-formal",
    "kani": "KANI_PACKAGE=synvelis-gateway KANI_HARNESS=trailing::outcomes::p12_t00::first_bad_checksum KANI_JOBS=1 mise run test-formal-kani",
  },
  "target_file": "crates/synvelis-gateway/src/journal.rs",
  "mutation_summary": "The first-frame wire inspection order is reversed so a sequence gap is reported before a checksum mismatch.",
  "mutation_diff_artifact": "evidence/sv659/slice36-crc-priority-mutation.diff",
  "mutant": {
    "kani_artifact": "evidence/sv659/slice36-mutant-p12-t00-first-crc.log.gz",
    "native_artifact": "evidence/sv659/slice36-mutation-native.log.gz",
    "native_detected": mutant_native != 0,
    "native_exit": mutant_native,
    "kani_detected": mutant_kani_status == "failed",
    "kani_exit": mutant_kani,
    "kani_status": mutant_kani_status,
    "sha256": mutant_sha,
  },
  "revert": {
    "native_artifact": "evidence/sv659/slice36-mutation-native.log.gz",
    "sha256": revert_sha,
    "byte_equal": byte_equal,
    "native_exit": post_native,
    "kani_exit": post_kani,
    "kani_status": post_kani_status,
    "kani_artifact": "evidence/sv659/slice36-postrevert-p12-t00-first-crc.log.gz",
  },
  "verdict": "killed" if killed else "not-killed-or-incomplete",
  "verdict_reason": (
    "The native oracle and the first_bad_checksum child shard detected the inspection-order mutation; the source hash matched after byte-exact revert and both repeated runs passed."
    if killed else
    "At least one detection, byte-exact revert, or post-revert rerun criterion was not satisfied; inspect the recorded exits before interpreting this mutation."
  ),
}
with open("evidence/sv659/mutation-runs.jsonl", "a", encoding="utf8", newline="\n") as f:
    f.write(json.dumps(entry, ensure_ascii=False, separators=(",", ":")) + "\n")
PY
gzip -f "$log"
printf 'mutation summary mutant_native=%s mutant_kani=%s post_native=%s post_kani=%s\n' "$mutant_native" "$mutant_kani" "$post_native" "$post_kani"
