#!/usr/bin/env bash
set -u
lane=${1:-}
fail=0
run() {
  python evidence/sv659/slice25_kani.py "$1" "$2" --record || fail=1
}
case "$lane" in
  classes)
    run class replay_class_
    ;;
  representatives)
    run short00 replay_exact_len0
    run short10 replay_exact_len1
    run bad-header replay_partition_bad_header_bounded
    run incomplete replay_partition_incomplete_first_frame_bounded
    run kgj02 encode_replay_roundtrip_bounded
    run kgj03 nonzero_seq_is_gap_bounded
    run slice20-short outcomes::p20_t04::first_bad_checksum
    run slice21-terminal outcomes::p00_t16::accepted_declared_length
    run slice22-terminal outcomes::p01_t17::accepted_bad_version
    run slice23-short outcomes::p05_t07::first_sequence_gap
    ;;
  *)
    echo "usage: $0 {classes|representatives}" >&2
    exit 64
    ;;
esac
printf 'slice25 regression lane %s fail=%s\n' "$lane" "$fail"
exit "$fail"
