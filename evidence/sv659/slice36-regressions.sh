#!/usr/bin/env bash
set -u
lane=${1:-}
fail=0
run() {
  python evidence/sv659/slice36_kani.py "$1" "$2" --record || fail=1
}
case "$lane" in
  exact-lengths)
    run exact-len00-09 replay_exact_len0
    run exact-len10-19 replay_exact_len1
    ;;
  boundary-kgj)
    run bad-header replay_partition_bad_header_bounded
    run incomplete-first replay_partition_incomplete_first_frame_bounded
    run kgj02 encode_replay_roundtrip_bounded
    run kgj03 nonzero_seq_is_gap_bounded
    ;;
  class-outcome)
    run class-p00-bad-checksum proofs::replay_class_payload00_outcomes::bad_checksum
    ;;
  outcome-representatives)
    run slice20-representative trailing::outcomes::p20_t04::first_bad_checksum
    run slice21-representative trailing::outcomes::p00_t16::accepted_declared_length
    run slice22-representative trailing::outcomes::p01_t17::accepted_bad_version
    run slice23-representative trailing::outcomes::p05_t07::first_sequence_gap
    run slice24-representative trailing::outcomes::p01_t00::first_bad_checksum
    run slice25-representative trailing::outcomes::p02_t00::first_accepted
    run slice26-representative proofs::replay_class_payload24_outcomes::accepted
    run slice27-representative trailing::outcomes::p03_t00::first_accepted
    run slice28-representative trailing::outcomes::p04_t00::first_bad_checksum
    run slice29-representative trailing::outcomes::p05_t00::first_bad_checksum
    run slice30-representative trailing::outcomes::p06_t00::first_bad_checksum
    run slice31-representative trailing::outcomes::p07_t00::first_bad_checksum
    run slice32-representative trailing::outcomes::p08_t00::first_bad_checksum
    run slice33-representative trailing::outcomes::p09_t00::first_bad_checksum
    run slice34-representative trailing::outcomes::p10_t00::first_bad_checksum
    run slice35-representative trailing::outcomes::p11_t00::first_bad_checksum
    ;;
  *)
    echo "usage: $0 {exact-lengths|boundary-kgj|class-outcome|outcome-representatives}" >&2
    exit 64
    ;;
esac
printf 'slice36 regression lane %s fail=%s\n' "$lane" "$fail"
exit "$fail"
