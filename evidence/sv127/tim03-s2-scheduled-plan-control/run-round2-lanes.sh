#!/usr/bin/env bash
set -u

runner="bash evidence/sv127/tim03-s2-scheduled-plan-control/run-lane.sh"

run() {
  lane="$1"
  shift
  $runner "$lane" "$@"
  code=$?
  printf '%s\t%s\n' "$lane" "$code"
  return 0
}

run lane02-check-synvelis-player mise run check synvelis-player
run lane03-check-synvelis-app mise run check synvelis-app
run lane04-lint-synvelis-player mise run lint synvelis-player
run lane05-lint-synvelis-app mise run lint synvelis-app
run lane06-test-synvelis-player mise run test synvelis-player
run lane07-test-synvelis-app mise run test synvelis-app
run lane08-test-rt mise run test-rt
run lane09-test-msrv mise run test-msrv
run lane10-check-headless-deps mise run check-headless-deps
run lane11-check-ruviform-rev mise run check-ruviform-rev
run lane12-build-runner mise run build synvelis-plugin-test-l1-runner
run lane13-test-tim03-l1 mise run test-tim03-l1
run lane14-test-tim03-transport mise run test-tim03-transport
run lane15-test-tim03-stateful-boundary mise run test-tim03-stateful-boundary
run lane16-test-tim03-fault-isolation mise run test-tim03-fault-isolation
run lane17-test-tim03-automation-frame-matrix mise run test-tim03-automation-frame-matrix
run lane18-test-tim03-capability-matrix mise run test-tim03-capability-matrix
run lane19-test-tim03-loop-automation-coexistence mise run test-tim03-loop-automation-coexistence
run lane20-test-tim03-instrument-transport mise run test-tim03-instrument-transport
run lane21-test-tim03-production-transport mise run test-tim03-production-transport
run lane22-test-tim03-dynamic-musical-transport mise run test-tim03-dynamic-musical-transport
run lane23-test-tim03-frame-boundary-matrix mise run test-tim03-frame-boundary-matrix
run lane24-test-pc-c4-l1 mise run test-pc-c4-l1

run lane25-canonical-s1-arbitrary mise run test synvelis-app --test tim03_l1_arbitrary_interior_scheduling -- --ignored --test-threads=1 --nocapture
lane25_canonical_code="$(cat evidence/sv127/tim03-s2-scheduled-plan-control/lane-logs/lane25-canonical-s1-arbitrary.exit 2>/dev/null || printf 'missing')"
if [ "$lane25_canonical_code" != "0" ]; then
  run lane25-doubled-separator-s1-arbitrary mise run test synvelis-app --test tim03_l1_arbitrary_interior_scheduling -- -- --ignored --test-threads=1 --nocapture
  lane25_doubled_code="$(cat evidence/sv127/tim03-s2-scheduled-plan-control/lane-logs/lane25-doubled-separator-s1-arbitrary.exit 2>/dev/null || printf 'missing')"
  if [ "$lane25_doubled_code" != "0" ]; then
    run lane25-direct-cargo-s1-arbitrary cargo test --locked -p synvelis-app --test tim03_l1_arbitrary_interior_scheduling -- --ignored --test-threads=1 --nocapture
  fi
fi

run lane26-canonical-s2-scheduled-plan-install mise run test synvelis-app --test tim03_l1_scheduled_plan_install -- --ignored --test-threads=1 --nocapture
lane26_canonical_code="$(cat evidence/sv127/tim03-s2-scheduled-plan-control/lane-logs/lane26-canonical-s2-scheduled-plan-install.exit 2>/dev/null || printf 'missing')"
if [ "$lane26_canonical_code" != "0" ]; then
  run lane26-doubled-separator-s2-scheduled-plan-install mise run test synvelis-app --test tim03_l1_scheduled_plan_install -- -- --ignored --test-threads=1 --nocapture
  lane26_doubled_code="$(cat evidence/sv127/tim03-s2-scheduled-plan-control/lane-logs/lane26-doubled-separator-s2-scheduled-plan-install.exit 2>/dev/null || printf 'missing')"
  if [ "$lane26_doubled_code" != "0" ]; then
    run lane26-direct-cargo-s2-scheduled-plan-install cargo test --locked -p synvelis-app --test tim03_l1_scheduled_plan_install -- --ignored --test-threads=1 --nocapture
  fi
fi
