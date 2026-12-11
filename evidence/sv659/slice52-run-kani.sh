#!/usr/bin/env bash
# slice52 serial selective-Kani driver: 36 new children + 38 regression filters.
# Each leg records via slice52_kani.py --record (formal-proof-runs.jsonl + artifacts).
set -u
cd "$(dirname "$0")/../.."

run() { # name harness
  echo "=== slice52-$1 :: $2 ==="
  python evidence/sv659/slice52_kani.py "$1" "$2" --record
}

# --- new children: p00..p11 t13 short-tail, 3 outcomes each ---
for spec in \
  "p11-t13 p11_t13" "p10-t13 p10_t13" "p09-t13 p09_t13" "p08-t13 p08_t13" \
  "p07-t13 p07_t13" "p06-t13 p06_t13" "p05-t13 p05_t13" "p04-t13 p04_t13" \
  "p03-t13 p03_t13" "p02-t13 p02_t13" "p01-t13 p01_t13" "p00-t13 p00_t13"; do
  set -- $spec
  name=$1; mod=$2
  run "$name-first-bad-checksum" "trailing::outcomes::${mod}::first_bad_checksum"
  run "$name-first-sequence-gap" "trailing::outcomes::${mod}::first_sequence_gap"
  run "$name-first-accepted" "trailing::outcomes::${mod}::first_accepted"
done

# --- regression filters (same set as slice51 + slice51 representative) ---
run exact-len00-single            proofs::replay_exact_len00_bounded
run exact-len01-single            proofs::replay_exact_len01_bounded
run bad-header                    replay_partition_bad_header_bounded
run incomplete-first              replay_partition_incomplete_first_frame_bounded
run kgj02                         encode_replay_roundtrip_bounded
run kgj03                         nonzero_seq_is_gap_bounded
run class-p00-bad-checksum        proofs::replay_class_payload00_outcomes::bad_checksum
run regression-p11-t00-first-accepted trailing::outcomes::p11_t00::first_accepted
run regression-p05-t08-first-accepted trailing::outcomes::p05_t08::first_accepted
run regression-p08-t14-first-accepted trailing::outcomes::p08_t14::first_accepted
run regression-p12-t00-first-bad-checksum trailing::outcomes::p12_t00::first_bad_checksum
run regression-p12-t00-first-sequence-gap trailing::outcomes::p12_t00::first_sequence_gap
run regression-p12-t00-first-accepted trailing::outcomes::p12_t00::first_accepted
run slice20-representative        trailing::outcomes::p20_t04::first_bad_checksum
run slice21-representative        trailing::outcomes::p00_t16::accepted_declared_length
run slice22-representative        trailing::outcomes::p01_t17::accepted_bad_version
run slice23-representative        trailing::outcomes::p05_t07::first_sequence_gap
run slice24-representative        trailing::outcomes::p01_t00::first_bad_checksum
run slice25-representative        trailing::outcomes::p02_t00::first_accepted
run slice26-representative        proofs::replay_class_payload24_outcomes::accepted
run slice27-representative        trailing::outcomes::p03_t00::first_accepted
run slice28-representative        trailing::outcomes::p04_t00::first_bad_checksum
run slice29-representative        trailing::outcomes::p05_t00::first_bad_checksum
run slice30-representative        trailing::outcomes::p06_t00::first_bad_checksum
run slice31-representative        trailing::outcomes::p07_t00::first_bad_checksum
run slice32-representative        trailing::outcomes::p08_t00::first_bad_checksum
run slice33-representative        trailing::outcomes::p09_t00::first_bad_checksum
run slice34-representative        trailing::outcomes::p10_t00::first_bad_checksum
run slice35-representative        trailing::outcomes::p11_t00::first_bad_checksum
run slice36-representative        trailing::outcomes::p12_t00::first_bad_checksum
run slice37-representative        trailing::outcomes::p12_t00::first_accepted
run slice38-representative        trailing::outcomes::p13_t00::first_bad_checksum
run slice39-representative        trailing::outcomes::p14_t00::first_bad_checksum
run slice47-representative        trailing::outcomes::p15_t00::first_bad_checksum
run slice48-representative        trailing::outcomes::p01_t08::first_bad_checksum
run slice49-representative        trailing::outcomes::p04_t14::first_bad_checksum
run slice50-representative        trailing::outcomes::p22_t00::first_accepted
run slice51-representative        trailing::outcomes::p03_t19::accepted_declared_length
