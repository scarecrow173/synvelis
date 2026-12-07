#!/usr/bin/env bash
set -u
lane=${1:-}
fail=0
run() {
  python evidence/sv659/slice37_kani.py "$1" "$2" --record || fail=1
}
case "$lane" in
  exact-lengths)
    run exact-len00-09 replay_exact_len0
    run exact-len10-19 replay_exact_len1
    run exact-len00-single proofs::replay_exact_len00_bounded
    run exact-len01-single proofs::replay_exact_len01_bounded
    ;;
  exact-length-singles)
    run exact-len00-single proofs::replay_exact_len00_bounded
    run exact-len01-single proofs::replay_exact_len01_bounded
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
  accepted-representatives)
    run regression-p11-t00-first-accepted trailing::outcomes::p11_t00::first_accepted
    run regression-p05-t08-first-accepted trailing::outcomes::p05_t08::first_accepted
    run regression-p08-t14-first-accepted trailing::outcomes::p08_t14::first_accepted
    ;;
  p12-outcomes)
    run regression-p12-t00-first-accepted trailing::outcomes::p12_t00::first_accepted
    run regression-p12-t00-first-bad-checksum trailing::outcomes::p12_t00::first_bad_checksum
    run regression-p12-t00-first-sequence-gap trailing::outcomes::p12_t00::first_sequence_gap
    ;;
  *)
    echo "usage: $0 {exact-lengths|exact-length-singles|boundary-kgj|class-outcome|accepted-representatives|p12-outcomes}" >&2
    exit 64
    ;;
esac
printf 'slice37 regression lane %s fail=%s\n' "$lane" "$fail"
exit "$fail"
