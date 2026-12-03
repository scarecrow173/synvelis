//! K-GJ-01 fixed-length continuation shards for complete first frames.

use super::proofs::{assert_records_within_bounds, assert_single_replay_contract};
use super::{StopReason, reference_crc, replay};

const VALID_HEADER: [u8; 4] = [0x4a, 0x4a, 1, 0];

fn complete_first_frame<const N: usize, const FIRST_END: usize>() -> [u8; N] {
    let mut bytes: [u8; N] = kani::any();
    bytes[..4].copy_from_slice(&VALID_HEADER);
    bytes[12..16].copy_from_slice(&((FIRST_END - 20) as u32).to_le_bytes());
    bytes
}

fn short_tail_stop(len: usize) -> StopReason {
    if len == 0 {
        StopReason::CleanEnd
    } else {
        StopReason::TornTail
    }
}

fn header_rejection(header: &[u8]) -> Option<StopReason> {
    if header[..2] != [0x4a, 0x4a] {
        Some(StopReason::BadMagic)
    } else if header[2] != 1 {
        Some(StopReason::BadVersion)
    } else if header[3] != 0 {
        Some(StopReason::BadReserved)
    } else {
        None
    }
}

fn declared_payload_len(header: &[u8]) -> u32 {
    u32::from_le_bytes(header[12..16].try_into().unwrap())
}

fn incomplete_stop(declared: u32) -> StopReason {
    if declared > 1 << 24 {
        StopReason::BadLength
    } else {
        StopReason::TornTail
    }
}

// Only complete frame spans reach this oracle. Sequence, stored checksum and
// payload bytes stay symbolic, including in the second-frame partitions.
fn complete_frame_rejection(frame: &[u8], expected_seq: u64) -> Option<StopReason> {
    let crc_start = frame.len() - 4;
    let checksum = u32::from_le_bytes(frame[crc_start..].try_into().unwrap());
    let seq = u64::from_le_bytes(frame[4..12].try_into().unwrap());
    if checksum != reference_crc(&frame[2..crc_start]) {
        Some(StopReason::BadChecksum)
    } else if seq != expected_seq {
        Some(StopReason::SequenceGap)
    } else {
        None
    }
}

mod outcomes;

fn assert_outcome<const FIRST_END: usize, const SECOND_END: usize>(
    bytes: &[u8],
    second_stop: StopReason,
    second_accepted: bool,
) {
    let (stop, prefix, count) =
        if let Some(rejection) = complete_frame_rejection(&bytes[..FIRST_END], 0) {
            (rejection, 0, 0)
        } else if second_accepted {
            (second_stop, SECOND_END, 2)
        } else {
            (second_stop, FIRST_END, 1)
        };

    assert_expected::<FIRST_END, SECOND_END>(bytes, stop, prefix, count);
}

fn assert_expected<const FIRST_END: usize, const SECOND_END: usize>(
    bytes: &[u8],
    stop: StopReason,
    prefix: usize,
    count: usize,
) {
    let out = assert_single_replay_contract(bytes);
    assert!(out.stop == stop);
    assert!(out.prefix_len == prefix as u64);
    assert!(out.records.len() == count);
    if count >= 1 {
        assert!(out.records[0].payload == bytes[16..FIRST_END - 4]);
    }
    if count == 2 {
        assert!(out.records[1].payload == bytes[FIRST_END + 16..SECOND_END - 4]);
    }

    let again = match count {
        0 => replay(&[]),
        1 => replay(&bytes[..FIRST_END]),
        2 => replay(&bytes[..SECOND_END]),
        _ => unreachable!(),
    };
    assert!(again.stop == StopReason::CleanEnd);
    let second_payload = SECOND_END.saturating_sub(FIRST_END + 20);
    assert_records_within_bounds(
        bytes.len() / 20,
        (FIRST_END - 20).max(second_payload),
        &out,
        &again,
    );
}

fn short_or_partial_header<const N: usize, const FIRST_END: usize>() {
    let bytes = complete_first_frame::<N, FIRST_END>();
    let tail = &bytes[FIRST_END..];
    let stop = if N - FIRST_END < 16 {
        short_tail_stop(tail.len())
    } else {
        header_rejection(tail).unwrap_or_else(|| incomplete_stop(declared_payload_len(tail)))
    };
    assert_outcome::<FIRST_END, FIRST_END>(&bytes, stop, false);
}

fn second_bad_header<const N: usize, const FIRST_END: usize>() {
    let bytes = complete_first_frame::<N, FIRST_END>();
    let rejection = header_rejection(&bytes[FIRST_END..]);
    kani::assume(rejection.is_some());
    assert_outcome::<FIRST_END, FIRST_END>(&bytes, rejection.unwrap(), false);
}

fn second_incomplete<const N: usize, const FIRST_END: usize>() {
    let mut bytes = complete_first_frame::<N, FIRST_END>();
    bytes[FIRST_END..FIRST_END + 4].copy_from_slice(&VALID_HEADER);
    let declared = declared_payload_len(&bytes[FIRST_END..]);
    kani::assume(declared > (N - FIRST_END - 20) as u32);
    assert_outcome::<FIRST_END, FIRST_END>(&bytes, incomplete_stop(declared), false);
}

fn second_complete<const N: usize, const FIRST_END: usize, const SECOND_END: usize>() {
    let mut bytes = complete_first_frame::<N, FIRST_END>();
    bytes[FIRST_END..FIRST_END + 4].copy_from_slice(&VALID_HEADER);
    let payload_len = (SECOND_END - FIRST_END - 20) as u32;
    bytes[FIRST_END + 12..FIRST_END + 16].copy_from_slice(&payload_len.to_le_bytes());
    let rejection = complete_frame_rejection(&bytes[FIRST_END..SECOND_END], 1);
    let stop = rejection.unwrap_or_else(|| short_tail_stop(N - SECOND_END));
    assert_outcome::<FIRST_END, SECOND_END>(&bytes, stop, rejection.is_none());
}

macro_rules! fixed_lengths {
    ($first:literal; $($tail:ident: $t:literal),+ $(,)?) => {
        $(
            #[kani::proof]
            #[kani::unwind(48)]
            fn $tail() {
                short_or_partial_header::<{20 + $first + $t}, {20 + $first}>();
            }
        )+
    };
}

macro_rules! second_frame {
    ($first:literal, $tail:literal, $module:ident; $($payload:ident: $q:literal),+ $(,)?) => {
        mod $module {
            use super::*;

            #[kani::proof]
            #[kani::unwind(48)]
            fn bad_header() {
                second_bad_header::<{20 + $first + $tail}, {20 + $first}>();
            }

            #[kani::proof]
            #[kani::unwind(48)]
            fn incomplete() {
                second_incomplete::<{20 + $first + $tail}, {20 + $first}>();
            }

            $(
                #[kani::proof]
                #[kani::unwind(48)]
                fn $payload() {
                    second_complete::<{20 + $first + $tail}, {20 + $first}, {40 + $first + $q}>();
                }
            )+
        }
    };
}

// pXX fixes the first payload length. tYY fixes the remaining byte count,
// distinguishing 0..15, 16..19 and 20..24 by the next possible wire field.
mod p00 {
    use super::*;

    fixed_lengths! {0;
        t00: 0, t01: 1, t02: 2, t03: 3, t04: 4,
        t05: 5, t06: 6, t07: 7, t08: 8, t09: 9,
        t10: 10, t11: 11, t12: 12, t13: 13, t14: 14,
        t15: 15, t16: 16, t17: 17, t18: 18, t19: 19,
    }
    second_frame! {0, 20, t20; q00: 0}
    second_frame! {0, 21, t21; q00: 0, q01: 1}
    second_frame! {0, 22, t22; q00: 0, q01: 1, q02: 2}
    second_frame! {0, 23, t23; q00: 0, q01: 1, q02: 2, q03: 3}
    second_frame! {0, 24, t24; q00: 0, q01: 1, q02: 2, q03: 3, q04: 4}
}
mod p01 {
    use super::*;

    fixed_lengths! {1;
        t00: 0, t01: 1, t02: 2, t03: 3, t04: 4,
        t05: 5, t06: 6, t07: 7, t08: 8, t09: 9,
        t10: 10, t11: 11, t12: 12, t13: 13, t14: 14,
        t15: 15, t16: 16, t17: 17, t18: 18, t19: 19,
    }
    second_frame! {1, 20, t20; q00: 0}
    second_frame! {1, 21, t21; q00: 0, q01: 1}
    second_frame! {1, 22, t22; q00: 0, q01: 1, q02: 2}
    second_frame! {1, 23, t23; q00: 0, q01: 1, q02: 2, q03: 3}
}
mod p02 {
    use super::*;

    fixed_lengths! {2;
        t00: 0, t01: 1, t02: 2, t03: 3, t04: 4,
        t05: 5, t06: 6, t07: 7, t08: 8, t09: 9,
        t10: 10, t11: 11, t12: 12, t13: 13, t14: 14,
        t15: 15, t16: 16, t17: 17, t18: 18, t19: 19,
    }
    second_frame! {2, 20, t20; q00: 0}
    second_frame! {2, 21, t21; q00: 0, q01: 1}
    second_frame! {2, 22, t22; q00: 0, q01: 1, q02: 2}
}
mod p03 {
    use super::*;

    fixed_lengths! {3;
        t00: 0, t01: 1, t02: 2, t03: 3, t04: 4,
        t05: 5, t06: 6, t07: 7, t08: 8, t09: 9,
        t10: 10, t11: 11, t12: 12, t13: 13, t14: 14,
        t15: 15, t16: 16, t17: 17, t18: 18, t19: 19,
    }
    second_frame! {3, 20, t20; q00: 0}
    second_frame! {3, 21, t21; q00: 0, q01: 1}
}
mod p04 {
    use super::*;

    fixed_lengths! {4;
        t00: 0, t01: 1, t02: 2, t03: 3, t04: 4,
        t05: 5, t06: 6, t07: 7, t08: 8, t09: 9,
        t10: 10, t11: 11, t12: 12, t13: 13, t14: 14,
        t15: 15, t16: 16, t17: 17, t18: 18, t19: 19,
    }
    second_frame! {4, 20, t20; q00: 0}
}
mod p05 {
    use super::*;

    fixed_lengths! {5;
        t00: 0, t01: 1, t02: 2, t03: 3, t04: 4,
        t05: 5, t06: 6, t07: 7, t08: 8, t09: 9,
        t10: 10, t11: 11, t12: 12, t13: 13, t14: 14,
        t15: 15, t16: 16, t17: 17, t18: 18, t19: 19,
    }
}
mod p06 {
    use super::*;

    fixed_lengths! {6;
        t00: 0, t01: 1, t02: 2, t03: 3, t04: 4,
        t05: 5, t06: 6, t07: 7, t08: 8, t09: 9,
        t10: 10, t11: 11, t12: 12, t13: 13, t14: 14,
        t15: 15, t16: 16, t17: 17, t18: 18,
    }
}
mod p07 {
    use super::*;

    fixed_lengths! {7;
        t00: 0, t01: 1, t02: 2, t03: 3, t04: 4,
        t05: 5, t06: 6, t07: 7, t08: 8, t09: 9,
        t10: 10, t11: 11, t12: 12, t13: 13, t14: 14,
        t15: 15, t16: 16, t17: 17,
    }
}
mod p08 {
    use super::*;

    fixed_lengths! {8;
        t00: 0, t01: 1, t02: 2, t03: 3, t04: 4,
        t05: 5, t06: 6, t07: 7, t08: 8, t09: 9,
        t10: 10, t11: 11, t12: 12, t13: 13, t14: 14,
        t15: 15, t16: 16,
    }
}
mod p09 {
    use super::*;

    fixed_lengths! {9;
        t00: 0, t01: 1, t02: 2, t03: 3, t04: 4,
        t05: 5, t06: 6, t07: 7, t08: 8, t09: 9,
        t10: 10, t11: 11, t12: 12, t13: 13, t14: 14,
        t15: 15,
    }
}
mod p10 {
    use super::*;

    fixed_lengths! {10;
        t00: 0, t01: 1, t02: 2, t03: 3, t04: 4,
        t05: 5, t06: 6, t07: 7, t08: 8, t09: 9,
        t10: 10, t11: 11, t12: 12, t13: 13, t14: 14,
    }
}
mod p11 {
    use super::*;

    fixed_lengths! {11;
        t00: 0, t01: 1, t02: 2, t03: 3, t04: 4,
        t05: 5, t06: 6, t07: 7, t08: 8, t09: 9,
        t10: 10, t11: 11, t12: 12, t13: 13,
    }
}
mod p12 {
    use super::*;

    fixed_lengths! {12;
        t00: 0, t01: 1, t02: 2, t03: 3, t04: 4,
        t05: 5, t06: 6, t07: 7, t08: 8, t09: 9,
        t10: 10, t11: 11, t12: 12,
    }
}
mod p13 {
    use super::*;

    fixed_lengths! {13;
        t00: 0, t01: 1, t02: 2, t03: 3, t04: 4,
        t05: 5, t06: 6, t07: 7, t08: 8, t09: 9,
        t10: 10, t11: 11,
    }
}
mod p14 {
    use super::*;

    fixed_lengths! {14;
        t00: 0, t01: 1, t02: 2, t03: 3, t04: 4,
        t05: 5, t06: 6, t07: 7, t08: 8, t09: 9,
        t10: 10,
    }
}
mod p15 {
    use super::*;

    fixed_lengths! {15;
        t00: 0, t01: 1, t02: 2, t03: 3, t04: 4,
        t05: 5, t06: 6, t07: 7, t08: 8, t09: 9,
    }
}
mod p16 {
    use super::*;

    fixed_lengths! {16;
        t00: 0, t01: 1, t02: 2, t03: 3, t04: 4,
        t05: 5, t06: 6, t07: 7, t08: 8,
    }
}
mod p17 {
    use super::*;

    fixed_lengths! {17;
        t00: 0, t01: 1, t02: 2, t03: 3, t04: 4,
        t05: 5, t06: 6, t07: 7,
    }
}
mod p18 {
    use super::*;

    fixed_lengths! {18;
        t00: 0, t01: 1, t02: 2, t03: 3, t04: 4,
        t05: 5, t06: 6,
    }
}
mod p19 {
    use super::*;

    fixed_lengths! {19;
        t00: 0, t01: 1, t02: 2, t03: 3, t04: 4,
        t05: 5,
    }
}
mod p20 {
    use super::*;

    fixed_lengths! {20;
        t00: 0, t01: 1, t02: 2, t03: 3, t04: 4,
    }
}
mod p21 {
    use super::*;

    fixed_lengths! {21;
        t00: 0, t01: 1, t02: 2, t03: 3,
    }
}
mod p22 {
    use super::*;

    fixed_lengths! {22;
        t00: 0, t01: 1, t02: 2,
    }
}
mod p23 {
    use super::*;

    fixed_lengths! {23;
        t00: 0, t01: 1,
    }
}
mod p24 {
    use super::*;

    fixed_lengths! {24;
        t00: 0,
    }
}
