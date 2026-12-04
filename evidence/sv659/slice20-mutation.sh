#!/usr/bin/env bash
set -u
file=crates/synvelis-gateway/src/journal.rs
log=evidence/sv659/slice20-mutation-native.log
: > "$log"
expected=199FED50FEC4AD41B92D9246F4C04ECF95F35AD3F66FDE260C54F0A34D1EF0AC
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
printf 'baseline_sha=%s\n' "$(sha)" | tee -a "$log"
replace_code mutant
printf 'mutant_sha=%s\n' "$(sha)" | tee -a "$log"
git diff -- "$file" > evidence/sv659/slice20-crc-priority-mutation.diff
mutant_native=0
run_native mutant || mutant_native=$?
python evidence/sv659/slice20_kani.py mutant-p00-first-crc outcomes::p00_t21_q00::first_bad_checksum --record
mutant_kani=$?
replace_code revert
printf 'revert_sha=%s\n' "$(sha)" | tee -a "$log"
if [ "$(sha)" = "$expected" ]; then echo byte_equal=true | tee -a "$log"; else echo byte_equal=false | tee -a "$log"; fi
git diff --quiet -- "$file"; echo revert_diff_exit=$? | tee -a "$log"
post_native=0
run_native postrevert || post_native=$?
python evidence/sv659/slice20_kani.py postrevert-p00-first-crc outcomes::p00_t21_q00::first_bad_checksum --record
post_kani=$?
gzip -f "$log"
printf 'mutation summary mutant_native=%s mutant_kani=%s post_native=%s post_kani=%s\n' "$mutant_native" "$mutant_kani" "$post_native" "$post_kani"
