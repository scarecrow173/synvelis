#!/usr/bin/env bash
# slice57 serial selective-Kani driver: 51 new children + 43 regression filters.
# Each leg records via slice57_kani.py --record (formal-proof-runs.jsonl + artifacts).
set -u
cd "$(dirname "$0")/../.."

run() { # name harness
  echo "=== slice57-$1 :: $2 ==="
  python evidence/sv659/slice57_kani.py "$1" "$2" --record
}

# --- new children: p00..p17 t07 short-tail (p05 already decomposed in slice23), 3 outcomes each ---
for spec in \
  "p17-t07 p17_t07" "p16-t07 p16_t07" "p15-t07 p15_t07" "p14-t07 p14_t07" \
  "p13-t07 p13_t07" "p12-t07 p12_t07" "p11-t07 p11_t07" "p10-t07 p10_t07" \
  "p09-t07 p09_t07" "p08-t07 p08_t07" "p07-t07 p07_t07" "p06-t07 p06_t07" \
  "p04-t07 p04_t07" "p03-t07 p03_t07" "p02-t07 p02_t07" "p01-t07 p01_t07" \
  "p00-t07 p00_t07"; do
  set -- $spec
  name=$1; mod=$2
  run "$name-first-bad-checksum" "trailing::outcomes::${mod}::first_bad_checksum"
  run "$name-first-sequence-gap" "trailing::outcomes::${mod}::first_sequence_gap"
  run "$name-first-accepted" "trailing::outcomes::${mod}::first_accepted"
done

# --- regression filters (same set as slice56 + slice56 representative) ---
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
run slice52-representative        trailing::outcomes::p11_t13::first_accepted
run slice53-representative        trailing::outcomes::p12_t12::first_accepted
run slice54-representative        trailing::outcomes::p13_t11::first_accepted
run slice55-representative        trailing::outcomes::p14_t10::first_accepted
run slice56-representative        trailing::outcomes::p15_t09::first_accepted
