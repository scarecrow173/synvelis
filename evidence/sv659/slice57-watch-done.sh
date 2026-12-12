#!/usr/bin/env bash
# Wait until all 94 slice57 driver Kani lanes have .exit files, or a failure appears.
cd "$(dirname "$0")/../.."
while true; do
  n=$(ls evidence/sv659/ | grep -c '^slice57-.*\.exit$' || true)
  fails=$(grep -l '"exit": [^0]' evidence/sv659/slice57-run-kani.driver.log 2>/dev/null | wc -l)
  if [ "$n" -ge 94 ] || [ "$fails" -gt 0 ]; then
    echo "DONE n=$n fails=$fails"
    break
  fi
  sleep 120
done
