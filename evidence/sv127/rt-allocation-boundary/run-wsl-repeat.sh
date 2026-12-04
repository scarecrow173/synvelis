#!/usr/bin/env bash
set -u
script_dir=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
repo_root=$(cd -- "$script_dir/../../.." && pwd)
cd "$repo_root"
bin="${1:-}"
if [ -z "$bin" ]; then
  for candidate in $(ls -t target/debug/deps/tim03_process_boundary_rt-* 2>/dev/null); do
    case "$candidate" in
      *.d|*.exe|*.pdb) continue ;;
      *) bin="$candidate"; break ;;
    esac
  done
fi
if [ -z "$bin" ] || [ ! -x "$bin" ]; then
  echo "no executable Linux tim03_process_boundary_rt binary found" >&2
  exit 2
fi
echo "binary=$bin"
pass=0
fail=0
out=evidence/sv127/rt-allocation-boundary/verification/wsl-repeat-combined.log
: > "$out"
for i in $(seq 1 100); do
  "$bin" >> "$out" 2>&1
  code=$?
  echo "run=$i exit=$code" >> "$out"
  if [ "$code" -eq 0 ]; then
    pass=$((pass+1))
  else
    fail=$((fail+1))
  fi
done
echo "pass=$pass fail=$fail"
