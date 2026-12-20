#!/usr/bin/env bash
set -euo pipefail

tool="${1:-}"
case "$tool" in
  node|sccache) ;;
  *) printf 'Unsupported Mise archive-cache tool: %s\n' "$tool" >&2; exit 2 ;;
esac
: "${MISE_CACHE_DIR:?expected dedicated Mise cache directory}"
export MISE_ENABLE_TOOLS="$tool"
export MISE_DOWNLOAD_CACHE=1

installed="$(mise where "$tool" 2>/dev/null || true)"
if [[ "${MISE_ARCHIVE_CACHE_HIT:-false}" == true && ( -z "$installed" || ! -d "$installed" ) ]]; then
  if MISE_OFFLINE=1 mise install --locked "$tool"; then
    printf 'Used a restored checksum-verified Mise archive for %s\n' "$tool"
    exit 0
  fi
  printf 'Restored archive unavailable for %s; proceeding with locked network install.\n' "$tool"
fi
mise install --locked "$tool"
