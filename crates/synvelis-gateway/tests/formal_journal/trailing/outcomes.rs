//! Outcome partitions for selected fixed-length parents in slice 18.

use super::{StopReason, VALID_HEADER, assert_expected, complete_first_frame, reference_crc};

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

mod p24_t00 {
    use super::*;

    fn check(first: FrameOutcome, stop: StopReason, count: usize) {
        let mut bytes = complete_first_frame::<44, 44>();
        constrain_complete_frame(&mut bytes, 0, first);
        assert_expected::<44, 44>(&bytes, stop, 44 * count, count);
    }

    #[kani::proof]
    #[kani::unwind(48)]
    fn first_bad_checksum() {
        check(FrameOutcome::BadChecksum, StopReason::BadChecksum, 0);
    }

    #[kani::proof]
    #[kani::unwind(48)]
    fn first_sequence_gap() {
        check(FrameOutcome::SequenceGap, StopReason::SequenceGap, 0);
    }

    #[kani::proof]
    #[kani::unwind(48)]
    fn first_accepted() {
        check(FrameOutcome::Accepted, StopReason::CleanEnd, 1);
    }
}

mod p01_t23_q03 {
    use super::*;

    const FIRST_END: usize = 21;
    const SECOND_END: usize = 44;

    fn bytes_with_complete_frames() -> [u8; SECOND_END] {
        let mut bytes = complete_first_frame::<SECOND_END, FIRST_END>();
        bytes[FIRST_END..FIRST_END + 4].copy_from_slice(&VALID_HEADER);
        bytes[FIRST_END + 12..FIRST_END + 16].copy_from_slice(&3u32.to_le_bytes());
        bytes
    }

    fn check_first_rejection(first: FrameOutcome, stop: StopReason) {
        let mut bytes = bytes_with_complete_frames();
        constrain_complete_frame(&mut bytes[..FIRST_END], 0, first);
        assert_expected::<FIRST_END, SECOND_END>(&bytes, stop, 0, 0);
    }

    fn check_second(second: FrameOutcome, stop: StopReason, prefix: usize, count: usize) {
        let mut bytes = bytes_with_complete_frames();
        constrain_complete_frame(&mut bytes[..FIRST_END], 0, FrameOutcome::Accepted);
        constrain_complete_frame(&mut bytes[FIRST_END..], 1, second);
        assert_expected::<FIRST_END, SECOND_END>(&bytes, stop, prefix, count);
    }

    #[kani::proof]
    #[kani::unwind(48)]
    fn first_bad_checksum() {
        check_first_rejection(FrameOutcome::BadChecksum, StopReason::BadChecksum);
    }

    #[kani::proof]
    #[kani::unwind(48)]
    fn first_sequence_gap() {
        check_first_rejection(FrameOutcome::SequenceGap, StopReason::SequenceGap);
    }

    #[kani::proof]
    #[kani::unwind(48)]
    fn second_bad_checksum() {
        check_second(
            FrameOutcome::BadChecksum,
            StopReason::BadChecksum,
            FIRST_END,
            1,
        );
    }

    #[kani::proof]
    #[kani::unwind(48)]
    fn second_sequence_gap() {
        check_second(
            FrameOutcome::SequenceGap,
            StopReason::SequenceGap,
            FIRST_END,
            1,
        );
    }

    #[kani::proof]
    #[kani::unwind(48)]
    fn second_accepted() {
        check_second(FrameOutcome::Accepted, StopReason::CleanEnd, SECOND_END, 2);
    }
}
