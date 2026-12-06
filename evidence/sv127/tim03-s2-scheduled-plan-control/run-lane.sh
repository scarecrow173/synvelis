#!/usr/bin/env bash
set -u

if [ "$#" -lt 2 ]; then
  echo "usage: run-lane.sh <lane-id> <command> [args...]" >&2
  exit 2
fi

lane_id="$1"
shift
outdir="${LANE_LOG_DIR:-evidence/sv127/tim03-s2-scheduled-plan-control/lane-logs}"
mkdir -p "$outdir"
log="$outdir/$lane_id.log"
exit_file="$outdir/$lane_id.exit"
meta="$outdir/$lane_id.meta"

start_head="$(git rev-parse HEAD 2>&1)"
start_status="$(git status --short --branch 2>&1)"
start_time="$(date -u +%Y-%m-%dT%H:%M:%SZ)"
host_os="$(uname -s)"
host_arch="$(uname -m)"
workdir="$(pwd)"

{
  printf 'lane_id: %s\n' "$lane_id"
  printf 'execution_command:'
  printf ' %q' "$@"
  printf '\n'
  printf 'pwd: %s\n' "$workdir"
  printf 'os: %s\n' "$host_os"
  printf 'arch: %s\n' "$host_arch"
  printf 'started_utc: %s\n' "$start_time"
  printf 'start_head: %s\n' "$start_head"
  printf 'start_status_begin\n%s\nstart_status_end\n' "$start_status"
  printf '%s\n' '--- command output begin ---'
} >"$log"

"$@" >>"$log" 2>&1
code=$?

end_head="$(git rev-parse HEAD 2>&1)"
end_status="$(git status --short --branch 2>&1)"
end_time="$(date -u +%Y-%m-%dT%H:%M:%SZ)"

{
  printf '%s\n' '--- command output end ---'
  printf 'exit_code: %s\n' "$code"
  printf 'finished_utc: %s\n' "$end_time"
  printf 'end_head: %s\n' "$end_head"
  printf 'end_status_begin\n%s\nend_status_end\n' "$end_status"
} >>"$log"

printf '%s\n' "$code" >"$exit_file"
{
  printf 'lane_id=%s\n' "$lane_id"
  printf 'start_head=%s\n' "$start_head"
  printf 'end_head=%s\n' "$end_head"
  printf 'os=%s\n' "$host_os"
  printf 'arch=%s\n' "$host_arch"
  printf 'started_utc=%s\n' "$start_time"
  printf 'finished_utc=%s\n' "$end_time"
  printf 'exit_code=%s\n' "$code"
} >"$meta"

exit "$code"
