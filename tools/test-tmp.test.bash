#!/usr/bin/env bash
# Direct regression tests for the shared --test-tmp parser in
# tools/test-tmp.bash. Run by `mise run test-test-tmp-parser` (and as part of
# verify-full). Each case runs in a subshell because the parser exits the
# shell on usage errors. Expected absolute paths go through the same
# cygpath/PWD normalization as the parser — /tmp is a symlinked location
# under Git Bash on Windows, so hard-coded POSIX expectations are wrong there.
set -euo pipefail
cd "$(dirname "$0")/.."
# The lane may itself be invoked with SYNVELIS_TEST_TMP exported (verify-full
# forwards it to every child). The parser contract under test is about what
# the parser does to a given incoming environment, so start from a scrubbed
# baseline; inheritance cases set the variable explicitly per probe.
unset SYNVELIS_TEST_TMP

failures=0
check() {
  local name="$1" expected="$2" actual="$3"
  if [ "$expected" = "$actual" ]; then
    echo "ok: $name"
  else
    echo "FAIL: $name — expected [$expected], got [$actual]" >&2
    failures=$((failures + 1))
  fi
}

normalize() {
  if command -v cygpath >/dev/null 2>&1; then
    cygpath -w -a "$1"
  else
    case "$1" in
      /*) printf '%s\n' "$1" ;;
      *) printf '%s/%s\n' "$PWD" "$1" ;;
    esac
  fi
}

probe() {
  # args... → prints "count;args-joined-by-|;env" after parsing. The subshell
  # inherits this function's positional parameters.
  (
    set -euo pipefail
    . tools/test-tmp.bash
    test_tmp_parse ${1+"$@"}
    joined=""
    for arg in ${TEST_TMP_ARGS[@]+"${TEST_TMP_ARGS[@]}"}; do
      joined="${joined}${joined:+|}${arg}"
    done
    printf '%s;%s;%s\n' "$TEST_TMP_COUNT" "$joined" "${SYNVELIS_TEST_TMP-unset}"
  )
}

# 1. zero args: no error, empty result, no export
check "zero-args" "0;;unset" "$(probe)"

# 2. flag only: stripped entirely, env exported as the normalized absolute path
check "flag-only" "0;;$(normalize /tmp/sv-probe)" "$(probe --test-tmp /tmp/sv-probe)"

# 3. spaces and glob characters survive verbatim
check "spaces-globs" '2;plain arg|*.rs;unset' "$(probe 'plain arg' '*.rs')"

# 4. pre-separator flag is consumed; the separator and post-separator
#    --test-tmp pair are preserved verbatim and in position
check "separator-passthrough" "4;pkg|--|--test-tmp|evil-dir;$(normalize /tmp/sv-probe)" \
  "$(probe --test-tmp /tmp/sv-probe pkg -- --test-tmp evil-dir)"

# 5. post-separator --test-tmp=dir form is also preserved verbatim
check "separator-equals-form" '3;pkg|--|--test-tmp=evil-dir;unset' \
  "$(probe pkg -- --test-tmp=evil-dir)"

# 6. inherited env is unchanged without the flag and overridden by the flag
check "inherited-env-kept" "1;pkg;/tmp/inherited" \
  "$(SYNVELIS_TEST_TMP=/tmp/inherited probe pkg)"
check "flag-overrides-env" "1;pkg;$(normalize /tmp/flag-wins)" \
  "$(SYNVELIS_TEST_TMP=/tmp/inherited probe --test-tmp /tmp/flag-wins pkg)"

# 7. relative values normalize to an absolute path
check "relative-normalized" "1;pkg;$(normalize rel-probe)" \
  "$(probe --test-tmp rel-probe pkg)"

# 8. missing value and empty value are usage errors (exit 2)
if (set -euo pipefail; . tools/test-tmp.bash; test_tmp_parse pkg --test-tmp) 2>/dev/null; then
  check "missing-value-rejected" "exit2" "no-error"
else
  check "missing-value-rejected" "exit2" "exit2"
fi
if (set -euo pipefail; . tools/test-tmp.bash; test_tmp_parse --test-tmp= pkg) 2>/dev/null; then
  check "empty-value-rejected" "exit2" "no-error"
else
  check "empty-value-rejected" "exit2" "exit2"
fi

# 9. zero-positional reconstituted expansion is safe under set -u
out="$(
  set -euo pipefail
  . tools/test-tmp.bash
  test_tmp_parse --test-tmp /tmp/sv-probe
  set -- ${TEST_TMP_ARGS[@]+"${TEST_TMP_ARGS[@]}"}
  printf 'forwarded:%s\n' "$#"
)"
check "zero-positional-reconstitute" "forwarded:0" "$out"

if [ "$failures" -gt 0 ]; then
  echo "test-tmp parser regressions: $failures FAILED" >&2
  exit 1
fi
echo "test-tmp parser regressions: all passed"
