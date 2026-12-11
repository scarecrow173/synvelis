#!/usr/bin/env bash
set -u
lane=${1:-}
fail=0
run() {
  python evidence/sv659/slice49_kani.py "$1" "$2" --record || fail=1
}
case "$lane" in
  new-children)
    run p00-t14-first-bad-checksum trailing::outcomes::p00_t14::first_bad_checksum
    run p00-t14-first-sequence-gap trailing::outcomes::p00_t14::first_sequence_gap
    run p00-t14-first-accepted trailing::outcomes::p00_t14::first_accepted
    run p01-t14-first-bad-checksum trailing::outcomes::p01_t14::first_bad_checksum
    run p01-t14-first-sequence-gap trailing::outcomes::p01_t14::first_sequence_gap
    run p01-t14-first-accepted trailing::outcomes::p01_t14::first_accepted
    run p02-t14-first-bad-checksum trailing::outcomes::p02_t14::first_bad_checksum
    run p02-t14-first-sequence-gap trailing::outcomes::p02_t14::first_sequence_gap
    run p02-t14-first-accepted trailing::outcomes::p02_t14::first_accepted
    run p03-t14-first-bad-checksum trailing::outcomes::p03_t14::first_bad_checksum
    run p03-t14-first-sequence-gap trailing::outcomes::p03_t14::first_sequence_gap
    run p03-t14-first-accepted trailing::outcomes::p03_t14::first_accepted
    run p04-t14-first-bad-checksum trailing::outcomes::p04_t14::first_bad_checksum
    run p04-t14-first-sequence-gap trailing::outcomes::p04_t14::first_sequence_gap
    run p04-t14-first-accepted trailing::outcomes::p04_t14::first_accepted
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
  p12-solver-boundary)
    run regression-p12-t00-first-bad-checksum trailing::outcomes::p12_t00::first_bad_checksum
    run regression-p12-t00-first-sequence-gap trailing::outcomes::p12_t00::first_sequence_gap
    run regression-p12-t00-first-accepted trailing::outcomes::p12_t00::first_accepted
    ;;
  slice20-39-representatives)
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
    run slice36-representative trailing::outcomes::p12_t00::first_bad_checksum
    run slice37-representative trailing::outcomes::p12_t00::first_accepted
    run slice38-representative trailing::outcomes::p13_t00::first_bad_checksum
    run slice39-representative trailing::outcomes::p14_t00::first_bad_checksum
    ;;
  slice47-representative)
    run slice47-representative trailing::outcomes::p15_t00::first_bad_checksum
    ;;
  all-regressions)
    "$0" exact-length-singles || fail=1
    "$0" boundary-kgj || fail=1
    "$0" class-outcome || fail=1
    "$0" accepted-representatives || fail=1
    "$0" p12-solver-boundary || fail=1
    "$0" slice20-39-representatives || fail=1
    "$0" slice47-representative || fail=1
    ;;
  *)
    echo "usage: $0 {new-children|exact-length-singles|boundary-kgj|class-outcome|accepted-representatives|p12-solver-boundary|slice20-39-representatives|slice47-representative|all-regressions}" >&2
    exit 64
    ;;
esac
printf 'slice49 regression lane %s fail=%s\n' "$lane" "$fail"
exit "$fail"
