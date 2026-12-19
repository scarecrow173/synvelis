#!/usr/bin/env bash
set -euo pipefail
head_sha=$(git rev-parse HEAD)
event_sha=${GITHUB_SHA:-}
expected_sha=${CI_EXPECTED_SHA:-}
if [[ ! $head_sha =~ ^[0-9a-f]{40}$ || "$head_sha" != "$event_sha" ]]; then
  printf 'Actual checkout %s does not match event SHA %s\n' "$head_sha" "$event_sha" >&2
  exit 1
fi
if [[ -n "$expected_sha" ]]; then
  expected_sha=$(printf '%s' "$expected_sha" | tr 'A-F' 'a-f')
  if [[ "$head_sha" != "$expected_sha" ]]; then
    printf 'Actual checkout %s does not match expected SHA %s\n' "$head_sha" "$expected_sha" >&2
    exit 1
  fi
fi
printf 'Verified actual checkout SHA: %s\n' "$head_sha"
if [[ -n ${GITHUB_OUTPUT:-} ]]; then
  printf 'resolved_head=%s\n' "$head_sha" >> "$GITHUB_OUTPUT"
fi
