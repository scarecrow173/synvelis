#!/usr/bin/env bash
set -u
lane=${1:-}
fail=0
run() {
  python evidence/sv659/slice20_kani.py "$1" "$2" --record || fail=1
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
    run slice19-short outcomes::p24_t00::first_bad_checksum
    run slice19-second outcomes::p01_t23_q03::second_bad_checksum
    ;;
  *)
    echo "usage: $0 {classes|representatives}" >&2
    exit 64
    ;;
esac
printf 'slice20 regression lane %s fail=%s\n' "$lane" "$fail"
exit "$fail"
