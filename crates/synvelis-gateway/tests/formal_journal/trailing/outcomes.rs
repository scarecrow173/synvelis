//! Reusable outcome partitions for selected fixed-length parents in slice 18.

use super::{
    StopReason, VALID_HEADER, assert_expected, complete_first_frame, reference_crc, short_tail_stop,
};

#[derive(Clone, Copy)]
enum FrameOutcome {
    BadChecksum,
    SequenceGap,
    Accepted,
}

fn constrain_complete_frame(frame: &mut [u8], expected_seq: u64, outcome: FrameOutcome) {
    match outcome {
        FrameOutcome::BadChecksum => {}
        FrameOutcome::SequenceGap => {
            let seq = u64::from_le_bytes(frame[4..12].try_into().unwrap());
            kani::assume(seq != expected_seq);
        }
        FrameOutcome::Accepted => frame[4..12].copy_from_slice(&expected_seq.to_le_bytes()),
    }

    let crc_start = frame.len() - 4;
    let crc = reference_crc(&frame[2..crc_start]);
    let stored = match outcome {
        FrameOutcome::BadChecksum => {
            let difference: u32 = kani::any();
            kani::assume(difference != 0);
            crc ^ difference
        }
        FrameOutcome::SequenceGap | FrameOutcome::Accepted => crc,
    };
    frame[crc_start..].copy_from_slice(&stored.to_le_bytes());
}

fn check_short_tail<const N: usize, const FIRST_END: usize>(first: FrameOutcome) {
    let mut bytes = complete_first_frame::<N, FIRST_END>();
    constrain_complete_frame(&mut bytes[..FIRST_END], 0, first);
    let (stop, prefix, count) = match first {
        FrameOutcome::BadChecksum => (StopReason::BadChecksum, 0, 0),
        FrameOutcome::SequenceGap => (StopReason::SequenceGap, 0, 0),
        FrameOutcome::Accepted => (short_tail_stop(N - FIRST_END), FIRST_END, 1),
    };
    assert_expected::<FIRST_END, FIRST_END>(&bytes, stop, prefix, count);
}

fn complete_two_frames<const N: usize, const FIRST_END: usize, const SECOND_END: usize>() -> [u8; N]
{
    let mut bytes = complete_first_frame::<N, FIRST_END>();
    bytes[FIRST_END..FIRST_END + 4].copy_from_slice(&VALID_HEADER);
    let payload_len = (SECOND_END - FIRST_END - 20) as u32;
    bytes[FIRST_END + 12..FIRST_END + 16].copy_from_slice(&payload_len.to_le_bytes());
    bytes
}

fn check_second_complete_first<const N: usize, const FIRST_END: usize, const SECOND_END: usize>(
    first: FrameOutcome,
    stop: StopReason,
) {
    let mut bytes = complete_two_frames::<N, FIRST_END, SECOND_END>();
    constrain_complete_frame(&mut bytes[..FIRST_END], 0, first);
    assert_expected::<FIRST_END, SECOND_END>(&bytes, stop, 0, 0);
}

fn check_second_complete_second<const N: usize, const FIRST_END: usize, const SECOND_END: usize>(
    second: FrameOutcome,
) {
    let mut bytes = complete_two_frames::<N, FIRST_END, SECOND_END>();
    constrain_complete_frame(&mut bytes[..FIRST_END], 0, FrameOutcome::Accepted);
    constrain_complete_frame(&mut bytes[FIRST_END..SECOND_END], 1, second);
    let (stop, prefix, count) = match second {
        FrameOutcome::BadChecksum => (StopReason::BadChecksum, FIRST_END, 1),
        FrameOutcome::SequenceGap => (StopReason::SequenceGap, FIRST_END, 1),
        FrameOutcome::Accepted => (short_tail_stop(N - SECOND_END), SECOND_END, 2),
    };
    assert_expected::<FIRST_END, SECOND_END>(&bytes, stop, prefix, count);
}

macro_rules! short_tail_outcomes {
    ($module:ident, $first:literal, $tail:literal $(,)?) => {
        mod $module {
            use super::*;

            const _: () = assert!($tail < 16, "short-tail outcome partition requires T < 16");

            #[kani::proof]
            #[kani::unwind(48)]
            fn first_bad_checksum() {
                check_short_tail::<{ 20 + $first + $tail }, { 20 + $first }>(
                    FrameOutcome::BadChecksum,
                );
            }

            #[kani::proof]
            #[kani::unwind(48)]
            fn first_sequence_gap() {
                check_short_tail::<{ 20 + $first + $tail }, { 20 + $first }>(
                    FrameOutcome::SequenceGap,
                );
            }

            #[kani::proof]
            #[kani::unwind(48)]
            fn first_accepted() {
                check_short_tail::<{ 20 + $first + $tail }, { 20 + $first }>(
                    FrameOutcome::Accepted,
                );
            }
        }
    };
}

macro_rules! second_complete_outcomes {
    ($module:ident, $first:literal, $tail:literal, $second:literal $(,)?) => {
        mod $module {
            use super::*;

            const _: () = {
                assert!(
                    $tail >= 20 && $tail <= 24,
                    "second-complete outcome partition requires 20 <= T <= 24"
                );
                assert!(
                    $second <= $tail - 20,
                    "second payload must fit in the fixed tail"
                );
            };

            #[kani::proof]
            #[kani::unwind(48)]
            fn first_bad_checksum() {
                check_second_complete_first::<
                    { 20 + $first + $tail },
                    { 20 + $first },
                    { 40 + $first + $second },
                >(FrameOutcome::BadChecksum, StopReason::BadChecksum);
            }

            #[kani::proof]
            #[kani::unwind(48)]
            fn first_sequence_gap() {
                check_second_complete_first::<
                    { 20 + $first + $tail },
                    { 20 + $first },
                    { 40 + $first + $second },
                >(FrameOutcome::SequenceGap, StopReason::SequenceGap);
            }

            #[kani::proof]
            #[kani::unwind(48)]
            fn second_bad_checksum() {
                check_second_complete_second::<
                    { 20 + $first + $tail },
                    { 20 + $first },
                    { 40 + $first + $second },
                >(FrameOutcome::BadChecksum);
            }

            #[kani::proof]
            #[kani::unwind(48)]
            fn second_sequence_gap() {
                check_second_complete_second::<
                    { 20 + $first + $tail },
                    { 20 + $first },
                    { 40 + $first + $second },
                >(FrameOutcome::SequenceGap);
            }

            #[kani::proof]
            #[kani::unwind(48)]
            fn second_accepted() {
                check_second_complete_second::<
                    { 20 + $first + $tail },
                    { 20 + $first },
                    { 40 + $first + $second },
                >(FrameOutcome::Accepted);
            }
        }
    };
}

short_tail_outcomes!(p24_t00, 24, 0);
second_complete_outcomes!(p01_t23_q03, 1, 23, 3);
short_tail_outcomes!(p20_t04, 20, 4);
second_complete_outcomes!(p00_t21_q00, 0, 21, 0);
