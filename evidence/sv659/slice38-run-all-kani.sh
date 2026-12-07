#!/usr/bin/env bash
set -u
fail=0
bash evidence/sv659/slice38-regressions.sh new-children || fail=1
bash evidence/sv659/slice38-regressions.sh all-regressions || fail=1
printf 'slice38 all canonical kani fail=%s
' "$fail"
exit "$fail"
