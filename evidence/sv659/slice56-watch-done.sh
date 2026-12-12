#!/usr/bin/env bash
# Wait until all 90 slice56 Kani lanes have .exit files, or a failure appears.
cd "$(dirname "$0")/../.."
while true; do
  n=$(ls evidence/sv659/ | grep -c '^slice56-.*\.exit$' || true)
  fails=$(grep -l '"exit": [^0]' evidence/sv659/slice56-run-kani.driver.log 2>/dev/null | wc -l)
  if [ "$n" -ge 90 ] || [ "$fails" -gt 0 ]; then
    echo "DONE n=$n fails=$fails"
    break
  fi
  sleep 120
done
