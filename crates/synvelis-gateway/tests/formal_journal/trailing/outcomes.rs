//! Reusable outcome partitions for selected fixed-length parents in slice 18.

use super::{StopReason, VALID_HEADER, assert_expected, complete_first_frame, short_tail_stop};
use crate::frame_outcome::{FrameOutcome, constrain_complete_frame};

#[derive(Clone, Copy)]
enum HeaderTerminal {
    BadMagic,
    BadVersion,
    BadReserved,
    DeclaredLength,
    TruncatedPayloadOrCrc,
}

#[derive(Clone, Copy)]
enum HeaderWithoutCrcOutcome {
    FirstBadChecksum,
    FirstSequenceGap,
    AcceptedTerminal(HeaderTerminal),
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

fn constrain_terminal_header(header: &mut [u8], terminal: HeaderTerminal) {
    match terminal {
        HeaderTerminal::BadMagic => {
            kani::assume(header[0] != VALID_HEADER[0] || header[1] != VALID_HEADER[1]);
        }
        HeaderTerminal::BadVersion => {
            header[..2].copy_from_slice(&VALID_HEADER[..2]);
            kani::assume(header[2] != VALID_HEADER[2]);
        }
        HeaderTerminal::BadReserved => {
            header[..3].copy_from_slice(&VALID_HEADER[..3]);
            kani::assume(header[3] != VALID_HEADER[3]);
        }
        HeaderTerminal::DeclaredLength | HeaderTerminal::TruncatedPayloadOrCrc => {
            header[..4].copy_from_slice(&VALID_HEADER);
            let declared = u32::from_le_bytes(header[12..16].try_into().unwrap());
            if matches!(terminal, HeaderTerminal::DeclaredLength) {
                kani::assume(declared > 1 << 24);
            } else {
                kani::assume(declared <= 1 << 24);
            }
        }
    }
}

fn terminal_stop(terminal: HeaderTerminal) -> StopReason {
    match terminal {
        HeaderTerminal::BadMagic => StopReason::BadMagic,
        HeaderTerminal::BadVersion => StopReason::BadVersion,
        HeaderTerminal::BadReserved => StopReason::BadReserved,
        HeaderTerminal::DeclaredLength => StopReason::BadLength,
        HeaderTerminal::TruncatedPayloadOrCrc => StopReason::TornTail,
    }
}

fn check_header_without_crc<const N: usize, const FIRST_END: usize>(
    outcome: HeaderWithoutCrcOutcome,
) {
    let mut bytes = complete_first_frame::<N, FIRST_END>();
    let first = match outcome {
        HeaderWithoutCrcOutcome::FirstBadChecksum => FrameOutcome::BadChecksum,
        HeaderWithoutCrcOutcome::FirstSequenceGap => FrameOutcome::SequenceGap,
        HeaderWithoutCrcOutcome::AcceptedTerminal(_) => FrameOutcome::Accepted,
    };
    constrain_complete_frame(&mut bytes[..FIRST_END], 0, first);
    let (stop, prefix, count) = match outcome {
        HeaderWithoutCrcOutcome::FirstBadChecksum => (StopReason::BadChecksum, 0, 0),
        HeaderWithoutCrcOutcome::FirstSequenceGap => (StopReason::SequenceGap, 0, 0),
        HeaderWithoutCrcOutcome::AcceptedTerminal(terminal) => {
            constrain_terminal_header(&mut bytes[FIRST_END..], terminal);
            (terminal_stop(terminal), FIRST_END, 1)
        }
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
        short_tail_outcomes!(@build $module, $first, $tail);
    };
    ($module:ident, $first:literal, $tail:literal, kissat $(,)?) => {
        short_tail_outcomes!(@build $module, $first, $tail #[kani::solver(kissat)]);
    };
    (@build $module:ident, $first:literal, $tail:literal $(#[$attr:meta])*) => {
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
            $(#[$attr])*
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

const fn valid_header_without_crc_shape(first: usize, tail: usize) -> bool {
    tail >= 16 && tail <= 19 && first + tail <= 24
}

macro_rules! header_without_crc_outcomes {
    ($module:ident, $first:literal, $tail:literal $(,)?) => {
        mod $module {
            use super::*;

            const _: () = assert!(
                valid_header_without_crc_shape($first, $tail),
                "header-without-crc outcome partition requires 16 <= T <= 19 and P + T <= 24"
            );

            #[kani::proof]
            #[kani::unwind(48)]
            fn first_bad_checksum() {
                check_header_without_crc::<{ 20 + $first + $tail }, { 20 + $first }>(
                    HeaderWithoutCrcOutcome::FirstBadChecksum,
                );
            }

            #[kani::proof]
            #[kani::unwind(48)]
            fn first_sequence_gap() {
                check_header_without_crc::<{ 20 + $first + $tail }, { 20 + $first }>(
                    HeaderWithoutCrcOutcome::FirstSequenceGap,
                );
            }

            #[kani::proof]
            #[kani::unwind(48)]
            fn accepted_bad_magic() {
                check_header_without_crc::<{ 20 + $first + $tail }, { 20 + $first }>(
                    HeaderWithoutCrcOutcome::AcceptedTerminal(HeaderTerminal::BadMagic),
                );
            }

            #[kani::proof]
            #[kani::unwind(48)]
            fn accepted_bad_version() {
                check_header_without_crc::<{ 20 + $first + $tail }, { 20 + $first }>(
                    HeaderWithoutCrcOutcome::AcceptedTerminal(HeaderTerminal::BadVersion),
                );
            }

            #[kani::proof]
            #[kani::unwind(48)]
            fn accepted_bad_reserved() {
                check_header_without_crc::<{ 20 + $first + $tail }, { 20 + $first }>(
                    HeaderWithoutCrcOutcome::AcceptedTerminal(HeaderTerminal::BadReserved),
                );
            }

            #[kani::proof]
            #[kani::unwind(48)]
            fn accepted_declared_length() {
                check_header_without_crc::<{ 20 + $first + $tail }, { 20 + $first }>(
                    HeaderWithoutCrcOutcome::AcceptedTerminal(HeaderTerminal::DeclaredLength),
                );
            }

            #[kani::proof]
            #[kani::unwind(48)]
            fn accepted_truncated_payload_or_crc() {
                check_header_without_crc::<{ 20 + $first + $tail }, { 20 + $first }>(
                    HeaderWithoutCrcOutcome::AcceptedTerminal(
                        HeaderTerminal::TruncatedPayloadOrCrc,
                    ),
                );
            }
        }
    };
}

short_tail_outcomes!(p24_t00, 24, 0);
second_complete_outcomes!(p01_t23_q03, 1, 23, 3);
short_tail_outcomes!(p20_t04, 20, 4);
second_complete_outcomes!(p00_t21_q00, 0, 21, 0);
header_without_crc_outcomes!(p00_t16, 0, 16);
header_without_crc_outcomes!(p04_t19, 4, 19);
header_without_crc_outcomes!(p01_t17, 1, 17);
header_without_crc_outcomes!(p02_t18, 2, 18);
short_tail_outcomes!(p00_t00, 0, 0);
short_tail_outcomes!(p05_t07, 5, 7);
short_tail_outcomes!(p09_t15, 9, 15);
short_tail_outcomes!(p01_t00, 1, 0);
short_tail_outcomes!(p06_t08, 6, 8);
short_tail_outcomes!(p10_t14, 10, 14);
short_tail_outcomes!(p02_t00, 2, 0);
short_tail_outcomes!(p07_t08, 7, 8);
short_tail_outcomes!(p08_t15, 8, 15);
short_tail_outcomes!(p03_t00, 3, 0);
short_tail_outcomes!(p08_t08, 8, 8);
short_tail_outcomes!(p07_t15, 7, 15);
short_tail_outcomes!(p04_t00, 4, 0);
short_tail_outcomes!(p09_t08, 9, 8);
short_tail_outcomes!(p06_t15, 6, 15);
short_tail_outcomes!(p05_t00, 5, 0);
short_tail_outcomes!(p10_t08, 10, 8);
short_tail_outcomes!(p05_t15, 5, 15);
short_tail_outcomes!(p06_t00, 6, 0);
short_tail_outcomes!(p11_t08, 11, 8);
short_tail_outcomes!(p04_t15, 4, 15);
short_tail_outcomes!(p07_t00, 7, 0);
short_tail_outcomes!(p12_t08, 12, 8);
short_tail_outcomes!(p03_t15, 3, 15);
short_tail_outcomes!(p08_t00, 8, 0);
short_tail_outcomes!(p13_t08, 13, 8);
short_tail_outcomes!(p02_t15, 2, 15);
short_tail_outcomes!(p09_t00, 9, 0);
short_tail_outcomes!(p14_t08, 14, 8);
short_tail_outcomes!(p01_t15, 1, 15);
short_tail_outcomes!(p10_t00, 10, 0);
short_tail_outcomes!(p15_t08, 15, 8);
short_tail_outcomes!(p00_t15, 0, 15);
short_tail_outcomes!(p11_t00, 11, 0);
short_tail_outcomes!(p16_t08, 16, 8);
short_tail_outcomes!(p09_t14, 9, 14);
short_tail_outcomes!(p12_t00, 12, 0, kissat);
short_tail_outcomes!(p05_t08, 5, 8);
short_tail_outcomes!(p08_t14, 8, 14);
short_tail_outcomes!(p13_t00, 13, 0);
short_tail_outcomes!(p04_t08, 4, 8);
short_tail_outcomes!(p07_t14, 7, 14);
short_tail_outcomes!(p14_t00, 14, 0);
short_tail_outcomes!(p03_t08, 3, 8);
short_tail_outcomes!(p06_t14, 6, 14);
short_tail_outcomes!(p15_t00, 15, 0);
short_tail_outcomes!(p02_t08, 2, 8);
short_tail_outcomes!(p05_t14, 5, 14);
short_tail_outcomes!(p01_t08, 1, 8);
short_tail_outcomes!(p00_t08, 0, 8);
short_tail_outcomes!(p04_t14, 4, 14);
short_tail_outcomes!(p03_t14, 3, 14);
short_tail_outcomes!(p02_t14, 2, 14);
short_tail_outcomes!(p01_t14, 1, 14);
short_tail_outcomes!(p00_t14, 0, 14);
short_tail_outcomes!(p22_t00, 22, 0);
short_tail_outcomes!(p21_t00, 21, 0);
short_tail_outcomes!(p20_t00, 20, 0);
short_tail_outcomes!(p19_t00, 19, 0);
short_tail_outcomes!(p18_t00, 18, 0);
short_tail_outcomes!(p17_t00, 17, 0);
short_tail_outcomes!(p16_t00, 16, 0);
header_without_crc_outcomes!(p00_t19, 0, 19);
header_without_crc_outcomes!(p01_t19, 1, 19);
header_without_crc_outcomes!(p02_t19, 2, 19);
header_without_crc_outcomes!(p03_t19, 3, 19);
short_tail_outcomes!(p11_t13, 11, 13);
short_tail_outcomes!(p10_t13, 10, 13);
short_tail_outcomes!(p09_t13, 9, 13);
short_tail_outcomes!(p08_t13, 8, 13);
short_tail_outcomes!(p07_t13, 7, 13);
short_tail_outcomes!(p06_t13, 6, 13);
short_tail_outcomes!(p05_t13, 5, 13);
short_tail_outcomes!(p04_t13, 4, 13);
short_tail_outcomes!(p03_t13, 3, 13);
short_tail_outcomes!(p02_t13, 2, 13);
short_tail_outcomes!(p01_t13, 1, 13);
short_tail_outcomes!(p00_t13, 0, 13);
short_tail_outcomes!(p12_t12, 12, 12);
short_tail_outcomes!(p11_t12, 11, 12);
short_tail_outcomes!(p10_t12, 10, 12);
short_tail_outcomes!(p09_t12, 9, 12);
short_tail_outcomes!(p08_t12, 8, 12);
short_tail_outcomes!(p07_t12, 7, 12);
short_tail_outcomes!(p06_t12, 6, 12);
short_tail_outcomes!(p05_t12, 5, 12);
short_tail_outcomes!(p04_t12, 4, 12);
short_tail_outcomes!(p03_t12, 3, 12);
short_tail_outcomes!(p02_t12, 2, 12);
short_tail_outcomes!(p01_t12, 1, 12);
short_tail_outcomes!(p00_t12, 0, 12);
short_tail_outcomes!(p13_t11, 13, 11);
short_tail_outcomes!(p12_t11, 12, 11);
short_tail_outcomes!(p11_t11, 11, 11);
short_tail_outcomes!(p10_t11, 10, 11);
short_tail_outcomes!(p09_t11, 9, 11);
short_tail_outcomes!(p08_t11, 8, 11);
short_tail_outcomes!(p07_t11, 7, 11);
short_tail_outcomes!(p06_t11, 6, 11);
short_tail_outcomes!(p05_t11, 5, 11);
short_tail_outcomes!(p04_t11, 4, 11);
short_tail_outcomes!(p03_t11, 3, 11);
short_tail_outcomes!(p02_t11, 2, 11);
short_tail_outcomes!(p01_t11, 1, 11);
short_tail_outcomes!(p00_t11, 0, 11);
short_tail_outcomes!(p14_t10, 14, 10);
short_tail_outcomes!(p13_t10, 13, 10);
short_tail_outcomes!(p12_t10, 12, 10);
short_tail_outcomes!(p11_t10, 11, 10);
short_tail_outcomes!(p10_t10, 10, 10);
short_tail_outcomes!(p09_t10, 9, 10);
short_tail_outcomes!(p08_t10, 8, 10);
short_tail_outcomes!(p07_t10, 7, 10);
short_tail_outcomes!(p06_t10, 6, 10);
short_tail_outcomes!(p05_t10, 5, 10);
short_tail_outcomes!(p04_t10, 4, 10);
short_tail_outcomes!(p03_t10, 3, 10);
short_tail_outcomes!(p02_t10, 2, 10);
short_tail_outcomes!(p01_t10, 1, 10);
short_tail_outcomes!(p00_t10, 0, 10);
short_tail_outcomes!(p15_t09, 15, 9);
short_tail_outcomes!(p14_t09, 14, 9);
short_tail_outcomes!(p13_t09, 13, 9);
short_tail_outcomes!(p12_t09, 12, 9);
short_tail_outcomes!(p11_t09, 11, 9);
short_tail_outcomes!(p10_t09, 10, 9);
short_tail_outcomes!(p09_t09, 9, 9);
short_tail_outcomes!(p08_t09, 8, 9);
short_tail_outcomes!(p07_t09, 7, 9);
short_tail_outcomes!(p06_t09, 6, 9);
short_tail_outcomes!(p05_t09, 5, 9);
short_tail_outcomes!(p04_t09, 4, 9);
short_tail_outcomes!(p03_t09, 3, 9);
short_tail_outcomes!(p02_t09, 2, 9);
short_tail_outcomes!(p01_t09, 1, 9);
short_tail_outcomes!(p00_t09, 0, 9);
short_tail_outcomes!(p17_t07, 17, 7);
short_tail_outcomes!(p16_t07, 16, 7);
short_tail_outcomes!(p15_t07, 15, 7);
short_tail_outcomes!(p14_t07, 14, 7);
short_tail_outcomes!(p13_t07, 13, 7);
short_tail_outcomes!(p12_t07, 12, 7);
short_tail_outcomes!(p11_t07, 11, 7);
short_tail_outcomes!(p10_t07, 10, 7);
short_tail_outcomes!(p09_t07, 9, 7);
short_tail_outcomes!(p08_t07, 8, 7);
short_tail_outcomes!(p07_t07, 7, 7);
short_tail_outcomes!(p06_t07, 6, 7);
short_tail_outcomes!(p04_t07, 4, 7);
short_tail_outcomes!(p03_t07, 3, 7);
short_tail_outcomes!(p02_t07, 2, 7);
short_tail_outcomes!(p01_t07, 1, 7);
short_tail_outcomes!(p00_t07, 0, 7);
short_tail_outcomes!(p18_t06, 18, 6);
short_tail_outcomes!(p17_t06, 17, 6);
short_tail_outcomes!(p16_t06, 16, 6);
short_tail_outcomes!(p15_t06, 15, 6);
short_tail_outcomes!(p14_t06, 14, 6);
short_tail_outcomes!(p13_t06, 13, 6);
short_tail_outcomes!(p12_t06, 12, 6);
short_tail_outcomes!(p11_t06, 11, 6);
short_tail_outcomes!(p10_t06, 10, 6);
short_tail_outcomes!(p09_t06, 9, 6);
short_tail_outcomes!(p08_t06, 8, 6);
short_tail_outcomes!(p07_t06, 7, 6);
short_tail_outcomes!(p06_t06, 6, 6);
short_tail_outcomes!(p05_t06, 5, 6);
short_tail_outcomes!(p04_t06, 4, 6);
short_tail_outcomes!(p03_t06, 3, 6);
short_tail_outcomes!(p02_t06, 2, 6);
short_tail_outcomes!(p01_t06, 1, 6);
short_tail_outcomes!(p00_t06, 0, 6);
short_tail_outcomes!(p19_t05, 19, 5);
short_tail_outcomes!(p18_t05, 18, 5);
short_tail_outcomes!(p17_t05, 17, 5);
short_tail_outcomes!(p16_t05, 16, 5);
short_tail_outcomes!(p15_t05, 15, 5);
short_tail_outcomes!(p14_t05, 14, 5);
short_tail_outcomes!(p13_t05, 13, 5);
short_tail_outcomes!(p12_t05, 12, 5);
short_tail_outcomes!(p11_t05, 11, 5);
short_tail_outcomes!(p10_t05, 10, 5);
short_tail_outcomes!(p09_t05, 9, 5);
short_tail_outcomes!(p08_t05, 8, 5);
short_tail_outcomes!(p07_t05, 7, 5);
short_tail_outcomes!(p06_t05, 6, 5);
short_tail_outcomes!(p05_t05, 5, 5);
short_tail_outcomes!(p04_t05, 4, 5);
short_tail_outcomes!(p03_t05, 3, 5);
short_tail_outcomes!(p02_t05, 2, 5);
short_tail_outcomes!(p01_t05, 1, 5);
short_tail_outcomes!(p00_t05, 0, 5);
