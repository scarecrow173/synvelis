#!/usr/bin/env bash
# Supplemental canonical lanes: check/lint/test for workspace members not
# covered by the player/app lanes, at measurement head 1d61199d.
set -uo pipefail

ED="evidence/sv127/tim03-s1-frame-indexed-shape-isolation-rf1263"
cd "$(git rev-parse --show-toplevel)"

CRATES="synvelis-theme synvelis-project synvelis-library synvelis-recording recording-poc synvelis-render synvelis-workspace synvelis-gateway synvelis-automation synvelis-script synvelis-script-luau synvelis-cli mcp-poc synvelis-plugin-test-l1-runner"

run_lane() {
  local name="$1"; shift
  echo "[$(date +%H:%M:%S)] lane $name: $*"
  "$@" > "$ED/lane-logs/$name.log" 2>&1
  local rc=$?
  echo "$rc" > "$ED/lane-logs/$name.exit"
  echo "[$(date +%H:%M:%S)] lane $name exit=$rc"
}

for c in $CRATES; do
  run_lane "check-$c" mise run check "$c"
  run_lane "lint-$c" mise run lint "$c"
  run_lane "test-$c" mise run test "$c"
done

echo "[$(date +%H:%M:%S)] all supplemental lanes done"
