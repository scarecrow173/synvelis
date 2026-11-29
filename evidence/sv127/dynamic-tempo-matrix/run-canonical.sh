#!/usr/bin/env bash
set -u
cd "$(dirname "$0")/../../.."
out="evidence/sv127/dynamic-tempo-matrix"
printf 'lane\texit\tlog\n' > "$out/canonical-results.tsv"
run_lane() {
  name="$1"
  shift
  log="$out/${name}.log"
  "$@" > "$log" 2>&1
  code=$?
  printf '%s\t%s\t%s\n' "$name" "$code" "$log" >> "$out/canonical-results.tsv"
}
run_lane fmt-check mise run fmt-check
run_lane check-player mise run check synvelis-player
run_lane lint-player mise run lint synvelis-player
run_lane test-player mise run test synvelis-player
run_lane test-rt mise run test-rt
run_lane check-headless-deps mise run check-headless-deps
run_lane prek mise exec -- prek run --all-files
