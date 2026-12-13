#!/usr/bin/env bash
set -u
master=evidence/sv659/slice58-native.log
: > "$master"
printf 'start_head=%s\n' "$(git rev-parse HEAD)" | tee -a "$master"
printf 'start_branch=%s\n' "$(git branch --show-current)" | tee -a "$master"
printf 'start_status_begin\n' | tee -a "$master"
git status --porcelain=v1 | tee -a "$master"
printf 'start_status_end\n' | tee -a "$master"
{
  echo "toolchain_note=RUSTUP_TOOLCHAIN=1.99.0 env override is active in this worker shell and mise.toml pins rust=1.99.0 shared by dev and CI (PR #993); recorded versions below are the resolved lane toolchain"
  mise current rust
  cargo --version
  rustc --version
  rustfmt --version
} | tee -a "$master"

run_lane() {
  id=$1
  shift
  log="evidence/sv659/slice58-native-${id}.log"
  exit_file="evidence/sv659/slice58-native-${id}.exit"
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
run_lane test-formal mise run test-formal

printf 'end_head=%s\n' "$(git rev-parse HEAD)" | tee -a "$master"
printf 'end_status_begin\n' | tee -a "$master"
git status --porcelain=v1 | tee -a "$master"
printf 'end_status_end\n' | tee -a "$master"
gzip -f "$master"
exit 0
