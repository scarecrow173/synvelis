#!/usr/bin/env bash
set -u
log=evidence/sv659/slice28-native.log
: > "$log"
run() {
  printf '\n$ %s\n' "$*" | tee -a "$log"
  "$@" 2>&1 | tee -a "$log"
  code=${PIPESTATUS[0]}
  printf 'exit=%s\n' "$code" | tee -a "$log"
}
run mise run fmt-check
run mise exec -- cargo fmt -p synvelis-gateway -- --check
run mise run check synvelis-gateway
run mise run lint synvelis-gateway
run mise run test synvelis-gateway
run mise run test-formal
gzip -f "$log"
