#!/usr/bin/env bash
set -u
fail=0
python evidence/sv659/slice38_kani.py cost-solo-p13-t00-first-accepted trailing::outcomes::p13_t00::first_accepted --record || fail=1
python evidence/sv659/slice38-cost-memo.py || fail=1
bash evidence/sv659/slice38-mutation.sh || fail=1
bash evidence/sv659/slice38-native.sh || fail=1
python evidence/sv659/slice38-finalize.py || fail=1
python evidence/sv659/slice38-update-docs.py || fail=1
prek_log=evidence/sv659/slice38-prek.log
: > "$prek_log"
mise exec -- prek run --all-files > "$prek_log" 2>&1
prek_code=$?
printf '%s\n' "$prek_code" > evidence/sv659/slice38-prek.exit
gzip -f "$prek_log"
python evidence/sv659/slice38-finalize.py || fail=1
printf 'post-regression fail=%s prek=%s\n' "$fail" "$prek_code"
exit "$fail"
