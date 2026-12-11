#!/usr/bin/env bash
set -u
fail=0
run() {
  python evidence/sv659/slice48_kani.py "$1" "$2" --record || fail=1
}
run regression-p11-t00-first-accepted trailing::outcomes::p11_t00::first_accepted
run regression-p05-t08-first-accepted trailing::outcomes::p05_t08::first_accepted
run regression-p08-t14-first-accepted trailing::outcomes::p08_t14::first_accepted
run regression-p12-t00-first-bad-checksum trailing::outcomes::p12_t00::first_bad_checksum
run regression-p12-t00-first-sequence-gap trailing::outcomes::p12_t00::first_sequence_gap
run regression-p12-t00-first-accepted trailing::outcomes::p12_t00::first_accepted
run slice20-representative trailing::outcomes::p20_t04::first_bad_checksum
run slice21-representative trailing::outcomes::p00_t16::accepted_declared_length
run slice22-representative trailing::outcomes::p01_t17::accepted_bad_version
run slice23-representative trailing::outcomes::p05_t07::first_sequence_gap
run slice24-representative trailing::outcomes::p01_t00::first_bad_checksum
run slice25-representative trailing::outcomes::p02_t00::first_accepted
run slice26-representative proofs::replay_class_payload24_outcomes::accepted
printf 'slice48 regression lane part-b2 fail=%s\n' "$fail"
exit "$fail"
