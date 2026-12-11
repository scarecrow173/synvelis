#!/usr/bin/env bash
set -u
fail=0
run() {
  python evidence/sv659/slice48_kani.py "$1" "$2" --record || fail=1
}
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
run slice47-representative trailing::outcomes::p15_t00::first_bad_checksum
printf 'slice48 regression lane part-c fail=%s\n' "$fail"
exit "$fail"
