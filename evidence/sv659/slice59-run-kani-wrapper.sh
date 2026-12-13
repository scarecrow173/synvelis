#!/usr/bin/env bash
# slice59 selective-Kani driver wrapper: restarts the serial driver if it dies.
# The inner driver skips legs whose .exit artifact already exists, so restarts
# resume where the previous attempt stopped. A .done marker ends the loop.
set -u
cd "$(dirname "$0")/../.."
rm -f evidence/sv659/slice59-run-kani.done
for attempt in $(seq 1 30); do
  echo "=== wrapper attempt $attempt $(date -u +%FT%TZ) ===" >> evidence/sv659/slice59-run-kani.driver.log
  bash evidence/sv659/slice59-run-kani.sh >> evidence/sv659/slice59-run-kani.driver.log 2>&1
  if [ -f evidence/sv659/slice59-run-kani.done ]; then
    echo "=== wrapper complete after attempt $attempt ===" >> evidence/sv659/slice59-run-kani.driver.log
    exit 0
  fi
  echo "=== wrapper restarting after attempt $attempt exit=$? ===" >> evidence/sv659/slice59-run-kani.driver.log
  sleep 10
done
echo "=== wrapper gave up after 30 attempts ===" >> evidence/sv659/slice59-run-kani.driver.log
exit 1
