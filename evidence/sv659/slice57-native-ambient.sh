#!/usr/bin/env bash
# slice57 ambient-toolchain native lanes: documents the rustup 1.100.1 /
# rustfmt 1.11.0 drift on the pre-existing tree (auxiliary evidence, not
# canonical). Run BEFORE creating the untracked .mise.toml rust=1.99.0 pin.
set -u
cd "$(dirname "$0")/../.."
master=evidence/sv659/slice57-native-ambient.log
: > "$master"
printf 'start_head=%s\n' "$(git rev-parse HEAD)" | tee -a "$master"
{
  echo "toolchain_note=ambient rustup default is 1.100.1 (rustfmt 1.11.0); canonical lanes are pinned to CI toolchain rust=1.99.0 via untracked .mise.toml (mise.ci.toml pin)"
  cargo --version
  rustc --version
  rustfmt --version
} | tee -a "$master"

run_lane() {
  id=$1
  shift
  log="evidence/sv659/slice57-native-ambient-${id}.log"
  exit_file="evidence/sv659/slice57-native-ambient-${id}.exit"
  printf '\n$' | tee -a "$master"
  printf ' %s' "$@" | tee -a "$master"
  printf '\n' | tee -a "$master"
  "$@" > "$log" 2>&1
  code=$?
  printf '%s\n' "$code" > "$exit_file"
  cat "$log" | tee -a "$master"
  printf 'exit=%s\n' "$code" | tee -a "$master"
  gzip -f "$log"
}

run_lane fmt-check mise run fmt-check
run_lane fmt-aux mise exec -- cargo fmt -p synvelis-gateway -- --check
run_lane check mise run check synvelis-gateway
run_lane lint mise run lint synvelis-gateway
run_lane test mise run test synvelis-gateway

printf 'end_head=%s\n' "$(git rev-parse HEAD)" | tee -a "$master"
gzip -f "$master"
exit 0
