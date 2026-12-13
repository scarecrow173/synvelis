#!/usr/bin/env bash
# slice59 serial selective-Kani driver: 60 new children + 45 regression filters.
# Each leg records via slice59_kani.py --record (formal-proof-runs.jsonl + artifacts).
set -u
cd "$(dirname "$0")/../.."

run() { # name harness
  if [ -f "evidence/sv659/slice59-$1.exit" ]; then
    echo "=== slice59-$1 :: $2 :: skip (exit artifact exists) ==="
    return 0
  fi
  echo "=== slice59-$1 :: $2 ==="
  python evidence/sv659/slice59_kani.py "$1" "$2" --record
}

# --- new children: p00..p19 t05 short-tail, 3 outcomes each ---
for spec in \
  "p19-t05 p19_t05" "p18-t05 p18_t05" "p17-t05 p17_t05" "p16-t05 p16_t05" \
  "p15-t05 p15_t05" "p14-t05 p14_t05" "p13-t05 p13_t05" "p12-t05 p12_t05" \
  "p11-t05 p11_t05" "p10-t05 p10_t05" "p09-t05 p09_t05" "p08-t05 p08_t05" \
  "p07-t05 p07_t05" "p06-t05 p06_t05" "p05-t05 p05_t05" "p04-t05 p04_t05" \
  "p03-t05 p03_t05" "p02-t05 p02_t05" "p01-t05 p01_t05" "p00-t05 p00_t05"; do
  set -- $spec
  name=$1; mod=$2
  run "$name-first-bad-checksum" "trailing::outcomes::${mod}::first_bad_checksum"
  run "$name-first-sequence-gap" "trailing::outcomes::${mod}::first_sequence_gap"
  run "$name-first-accepted" "trailing::outcomes::${mod}::first_accepted"
done

# --- regression filters (same set as slice58 + slice58 representative) ---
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
run slice57-representative        trailing::outcomes::p17_t07::first_accepted
run slice58-representative        trailing::outcomes::p18_t06::first_accepted

touch evidence/sv659/slice59-run-kani.done
