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

run r3lane02-check-synvelis-player mise run check synvelis-player
run r3lane03-check-synvelis-app mise run check synvelis-app
run r3lane04-lint-synvelis-player mise run lint synvelis-player
run r3lane05-lint-synvelis-app mise run lint synvelis-app
run r3aux-check-app-webview mise run check-app-webview
run r3aux-lint-app-webview mise run lint-app-webview
run r3aux-check-app-native mise run check-app-native
run r3aux-lint-app-native mise run lint-app-native
run r3lane07-test-synvelis-app mise run test synvelis-app
run r3lane12-build-runner mise run build synvelis-plugin-test-l1-runner
run r3lane13-test-tim03-l1 mise run test-tim03-l1
run r3lane14-test-tim03-transport mise run test-tim03-transport
run r3lane15-test-tim03-stateful-boundary mise run test-tim03-stateful-boundary
run r3lane16-test-tim03-fault-isolation mise run test-tim03-fault-isolation
run r3lane17-test-tim03-automation-frame-matrix mise run test-tim03-automation-frame-matrix
run r3lane18-test-tim03-capability-matrix mise run test-tim03-capability-matrix
run r3lane19-test-tim03-loop-automation-coexistence mise run test-tim03-loop-automation-coexistence
run r3lane20-test-tim03-instrument-transport mise run test-tim03-instrument-transport
run r3lane21-test-tim03-production-transport mise run test-tim03-production-transport
run r3lane22-test-tim03-dynamic-musical-transport mise run test-tim03-dynamic-musical-transport
run r3lane23-test-tim03-frame-boundary-matrix mise run test-tim03-frame-boundary-matrix
run r3lane24-test-pc-c4-l1 mise run test-pc-c4-l1

run r3lane25-canonical-s1-arbitrary mise run test synvelis-app --test tim03_l1_arbitrary_interior_scheduling -- --ignored --test-threads=1 --nocapture
run r3lane25-doubled-separator-s1-arbitrary mise run test synvelis-app --test tim03_l1_arbitrary_interior_scheduling -- -- --ignored --test-threads=1 --nocapture

run r3lane26-canonical-s2-scheduled-plan-install mise run test synvelis-app --test tim03_l1_scheduled_plan_install -- --ignored --test-threads=1 --nocapture
run r3lane26-doubled-separator-s2-scheduled-plan-install mise run test synvelis-app --test tim03_l1_scheduled_plan_install -- -- --ignored --test-threads=1 --nocapture
