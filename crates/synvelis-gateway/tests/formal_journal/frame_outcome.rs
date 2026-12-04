//! Shared input-domain constructors for complete-frame outcome partitions.

use super::reference_crc;

#[derive(Clone, Copy)]
pub(crate) enum FrameOutcome {
    BadChecksum,
    SequenceGap,
    Accepted,
}

pub(crate) fn constrain_checksum(frame: &mut [u8], mismatch: bool) {
    let crc_start = frame.len() - 4;
    let crc = reference_crc(&frame[2..crc_start]);
    let stored = if mismatch {
        let difference: u32 = kani::any();
        kani::assume(difference != 0);
        crc ^ difference
    } else {
        crc
    };
    frame[crc_start..].copy_from_slice(&stored.to_le_bytes());
}

pub(crate) fn constrain_complete_frame(frame: &mut [u8], expected_seq: u64, outcome: FrameOutcome) {
    match outcome {
        FrameOutcome::BadChecksum => {}
        FrameOutcome::SequenceGap => {
            let seq = u64::from_le_bytes(frame[4..12].try_into().unwrap());
            kani::assume(seq != expected_seq);
        }
        FrameOutcome::Accepted => frame[4..12].copy_from_slice(&expected_seq.to_le_bytes()),
    }
    constrain_checksum(frame, matches!(outcome, FrameOutcome::BadChecksum));
}
