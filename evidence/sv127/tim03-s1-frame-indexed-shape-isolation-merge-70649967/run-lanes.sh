#!/usr/bin/env bash
# TIM-03 S1 merge-main revalidation lane runner (origin/main @ 70649967 merged).
# Runs each canonical lane, captures stdout+stderr to lane-logs/<name>.log
# and the exit code to lane-logs/<name>.exit. Sequential: cargo lanes share
# the target dir lock anyway and the real-ABI lanes are resource-sensitive.
set -uo pipefail

ED="evidence/sv127/tim03-s1-frame-indexed-shape-isolation-merge-70649967"
cd "$(git rev-parse --show-toplevel)"

run_lane() {
  local name="$1"; shift
  echo "[$(date +%H:%M:%S)] lane $name: $*"
  "$@" > "$ED/lane-logs/$name.log" 2>&1
  local rc=$?
  echo "$rc" > "$ED/lane-logs/$name.exit"
  echo "[$(date +%H:%M:%S)] lane $name exit=$rc"
}

run_lane sync-ui-deps mise run sync-ui-deps
run_lane check-ruviform-rev mise run check-ruviform-rev
run_lane fmt-check mise run fmt-check
run_lane check-headless-deps mise run check-headless-deps
run_lane prek-all-files mise exec -- prek run --all-files
run_lane build-synvelis-plugin-test-l1-runner mise run build synvelis-plugin-test-l1-runner
run_lane check-synvelis-player mise run check synvelis-player
run_lane check-synvelis-app mise run check synvelis-app
run_lane check-synvelis-gateway mise run check synvelis-gateway
run_lane lint-synvelis-player mise run lint synvelis-player
run_lane lint-synvelis-app mise run lint synvelis-app
run_lane lint-synvelis-gateway mise run lint synvelis-gateway
run_lane test-synvelis-player mise run test synvelis-player
run_lane test-synvelis-app mise run test synvelis-app
run_lane test-synvelis-gateway mise run test synvelis-gateway
run_lane test-tim03-l1 mise run test-tim03-l1
run_lane test-tim03-s1-vst3 mise run test-tim03-s1-vst3
run_lane test-tim03-s1-clap mise run test-tim03-s1-clap
run_lane test-tim03-frame-indexed-shape-probe-vst3 env TIM03_S1_SHAPE_PROBE_DIR=$ED mise run test-tim03-frame-indexed-shape-probe-vst3
run_lane test-tim03-frame-indexed-shape-probe-clap env TIM03_S1_SHAPE_PROBE_DIR=$ED mise run test-tim03-frame-indexed-shape-probe-clap
run_lane test-tim03-transport mise run test-tim03-transport
run_lane test-tim03-production-transport mise run test-tim03-production-transport
run_lane test-tim03-dynamic-musical-transport mise run test-tim03-dynamic-musical-transport
run_lane test-tim03-frame-boundary-matrix mise run test-tim03-frame-boundary-matrix
run_lane test-rt mise run test-rt

echo "[$(date +%H:%M:%S)] all lanes done"
