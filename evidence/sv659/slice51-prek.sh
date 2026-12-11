#!/usr/bin/env bash
set -u
log=evidence/sv659/slice51-prek.log
exit_file=evidence/sv659/slice51-prek.exit
mise exec -- prek run --all-files > "$log" 2>&1
code=$?
printf '%s\n' "$code" > "$exit_file"
gzip -f "$log"
printf 'prek exit=%s\n' "$code"
exit 0
