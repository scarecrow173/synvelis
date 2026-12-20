# tools/test-tmp.bash — shared --test-tmp parse+export for fixture-producing
# mise test lanes. Source it from a bash task script and call test_tmp_parse
# with the task arguments:
#
#   . tools/test-tmp.bash
#   test_tmp_parse "$@"
#   set -- ${TEST_TMP_ARGS[@]+"${TEST_TMP_ARGS[@]}"}
#
# test_tmp_parse strips every `--test-tmp <dir>` / `--test-tmp=<dir>` token,
# exports SYNVELIS_TEST_TMP as an absolute native path when the flag is
# present (the flag overrides an inherited SYNVELIS_TEST_TMP for that run;
# with neither, tests keep the historical OS temp fallback), and leaves the
# remaining arguments in the TEST_TMP_ARGS array. The
# ${arr[@]+"${arr[@]}"} form is required for bash 3.2: a plain "${arr[@]}"
# expansion of an empty array is an unbound-variable error under set -u.
#
# Lanes where this translation cannot apply (test-formal-kani crosses into
# WSL, where a native Windows path means nothing) are exempt; see README.md.

test_tmp_parse() {
  TEST_TMP_ARGS=()
  TEST_TMP_COUNT=0
  local test_tmp=""
  while [ "$#" -gt 0 ]; do
    case "$1" in
      --test-tmp)
        shift
        if [ "$#" -eq 0 ] || [ -z "${1:-}" ]; then
          echo "error: --test-tmp requires a non-empty directory" >&2
          exit 2
        fi
        test_tmp="$1"
        ;;
      --test-tmp=*)
        test_tmp="${1#--test-tmp=}"
        if [ -z "$test_tmp" ]; then
          echo "error: --test-tmp requires a non-empty directory" >&2
          exit 2
        fi
        ;;
      *)
        TEST_TMP_ARGS+=("$1")
        ;;
    esac
    shift
  done
  TEST_TMP_COUNT=${#TEST_TMP_ARGS[@]}
  if [ -n "$test_tmp" ]; then
    if command -v cygpath >/dev/null 2>&1; then
      test_tmp="$(cygpath -w -a "$test_tmp")"
    else
      case "$test_tmp" in
        /*) ;;
        *) test_tmp="$PWD/$test_tmp" ;;
      esac
    fi
    export SYNVELIS_TEST_TMP="$test_tmp"
  fi
}
