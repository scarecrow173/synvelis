#!/usr/bin/env bash
set -u
master=evidence/sv659/slice56-native.log
: > "$master"
printf 'start_head=%s\n' "$(git rev-parse HEAD)" | tee -a "$master"
printf 'start_branch=%s\n' "$(git branch --show-current)" | tee -a "$master"
printf 'start_status_begin\n' | tee -a "$master"
git status --porcelain=v1 | tee -a "$master"
printf 'start_status_end\n' | tee -a "$master"
{
  echo "toolchain_note=ambient rustup default drifted to 1.100.1 (rustfmt 1.11.0) which flags pre-existing src/id.rs formatting; lanes pinned to CI toolchain via untracked .mise.toml rust=1.99.0 (mise.ci.toml pin)"
  mise current rust
  cargo --version
  rustc --version
  rustfmt --version
} | tee -a "$master"

run_lane() {
  id=$1
  shift
  log="evidence/sv659/slice56-native-${id}.log"
  exit_file="evidence/sv659/slice56-native-${id}.exit"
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
