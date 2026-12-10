//! Issue #601 (D-layer formal verification) — test-target root for
//! the gateway property suites. Slice 1 landed the commit journal
//! wire codec suite plus `#[cfg(kani)]` bounded proof harnesses in
//! this file; slice 2 adds the authorization-boundary suites as
//! sibling submodules (`wire`, `policy`) on the same
//! `--test formal_journal` target, with the `arb_*` generators shared
//! through `strategies`.
//!
//! Journal target contracts (product source of truth:
//! `crates/synvelis-gateway/src/journal.rs` for the frame codec,
//! `src/commit.rs` for `JournalPayload` serde, `src/id.rs` for the
//! u128 tagged-id wire form):
//!
//! - `replay(&[u8]) -> ReplayOutcome` never panics; `stop` stays in
//!   the closed `StopReason` set (compile-time exhaustive); `prefix_len`
//!   never exceeds the input length; `CleanEnd` iff every byte verified;
//!   verified record seqs are contiguous from 0; the verified prefix
//!   itself always replays to `CleanEnd`.
//! - `encode_frame(seq, payload)` emits the documented layout
//!   (magic/version/reserved/seq/len/payload/crc32), is `Some` for
//!   `payload_len <= MAX_PAYLOAD` and `None` above it, and an encoded
//!   stream replays to `CleanEnd` with identical payloads only when
//!   seqs are contiguous from 0.
//! - Every byte of a frame is covered by either a direct field check
//!   or the trailing CRC, so a single-byte corruption inside record
//!   k can never replay as intact past record k.
//! - `JournalPayload` (`#[serde(deny_unknown_fields)]` inner records)
//!   round-trips through `serde_json` losslessly and rejects injected
//!   unknown fields.
//! - u128 tagged ids serialize as `"<kind>-<32 lowercase hex>"` and
//!   re-validate the tag on decode.
//!
//! The `#[cfg(kani)]` module at the bottom carries the same contracts
//! as bounded proofs (run via `mise run test-formal-kani`); the
//! bounds and assumptions are documented in
//! `docs/specs/formal-verification.md`.

mod bind_args;
mod conformance;
#[cfg(kani)]
mod frame_outcome;
mod policy;
mod strategies;
#[cfg(kani)]
mod trailing;
mod wire;

use proptest::prelude::*;
use serde_json::Value;
use strategies::*;
use synvelis_gateway::commit::{JournalPayload, SaveRecord};
use synvelis_gateway::id::{AdapterId, CommitId, OperationId};
use synvelis_gateway::journal::{
    HEADER_LEN, MAGIC, MAX_PAYLOAD, StopReason, VERSION, crc32, encode_frame, replay,
};
use synvelis_project::{ProjectId, ProjectRevision};

/// Walks externally-tagged enum layers (`{"<tag>": <inner>}`) down to
/// the first multi-key object — a serde struct — and inserts an
/// unknown field. Returns `false` when the payload's innermost form is
/// a unit/leaf variant (no struct object to inject into).
fn inject_unknown_field(value: &mut Value) -> bool {
    let Value::Object(map) = value else {
        return false;
    };
    if map.len() == 1 {
        let Some(inner) = map.values_mut().next() else {
            return false;
        };
        return inject_unknown_field(inner);
    }
    map.insert("zz-unknown-field".to_owned(), Value::Null);
    true
}

/// Asserts the `"<kind>-<32 lowercase hex>"` wire contract for one
/// u128 tagged id value.
fn check_tagged_id<T>(id: &T, kind: &str)
where
    T: serde::Serialize + serde::de::DeserializeOwned + PartialEq + std::fmt::Debug,
{
    let value = serde_json::to_value(id).expect("id must serialize");
    let text = value.as_str().expect("id serializes as a string");
    let prefix = format!("{kind}-");
    assert!(text.starts_with(&prefix), "{text} missing {kind} tag");
    let hex = text[prefix.len()..].to_owned();
    assert_eq!(hex.len(), 32, "{text} hex payload must be 32 chars");
    assert!(
        hex.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit()),
        "{text} hex must be lowercase"
    );
    let back: T = serde_json::from_value(value).expect("id must round-trip");
    assert_eq!(&back, id);

    // wrong kind tag → rejection (a stored value can never mint an id
    // of the wrong kind)
    let wrong = Value::String(format!("wrong-kind-{hex}"));
    assert!(serde_json::from_value::<T>(wrong).is_err());
    // malformed hex payloads → rejection
    for bad_hex in [
        "zz".repeat(16),   // non-hex chars
        "f".repeat(31),    // short
        format!("{hex}0"), // long
    ] {
        let bad = Value::String(format!("{prefix}{bad_hex}"));
        assert!(
            serde_json::from_value::<T>(bad).is_err(),
            "{kind} accepted malformed hex {bad_hex}"
        );
    }
}

proptest! {
    /// For any byte input `replay` terminates without panic, `stop`
    /// stays in the closed `StopReason` set, `prefix_len` never exceeds
    /// the input length, `CleanEnd` holds iff every byte verified, and
    /// verified record seqs are contiguous from 0. The verified prefix
    /// alone always replays to `CleanEnd` with the same records.
    #[test]
    fn replay_arbitrary_bytes_contract(bytes in prop::collection::vec(any::<u8>(), 0..=512)) {
        let out = replay(&bytes);
        let len = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
        prop_assert!(
            out.prefix_len <= len,
            "prefix_len {} > input len {len}",
            out.prefix_len,
        );
        prop_assert_eq!(out.stop == StopReason::CleanEnd, out.prefix_len == len);
        for (i, rec) in out.records.iter().enumerate() {
            prop_assert_eq!(rec.seq, u64::try_from(i).unwrap_or(u64::MAX));
        }
        let prefix_len = usize::try_from(out.prefix_len).unwrap_or(usize::MAX);
        let again = replay(&bytes[..prefix_len]);
        prop_assert_eq!(again.stop, StopReason::CleanEnd);
        prop_assert_eq!(again.records, out.records);
    }

    /// `encode_frame` emits the documented wire layout: LE magic, the
    /// current version, zeroed reserved byte, LE seq and payload_len,
    /// the payload verbatim, and a CRC32 over `frame[2..]` excluding
    /// the crc field itself.
    #[test]
    fn encode_frame_layout(seq in any::<u64>(), payload in arb_payload()) {
        let frame = encode_frame(seq, &payload).expect("in-cap payload must encode");
        prop_assert_eq!(frame.len(), HEADER_LEN + payload.len() + 4);
        prop_assert_eq!(&frame[0..2], &MAGIC.to_le_bytes());
        prop_assert_eq!(frame[2], VERSION);
        prop_assert_eq!(frame[3], 0);
        prop_assert_eq!(&frame[4..12], &seq.to_le_bytes());
        prop_assert_eq!(
            &frame[12..16],
            &u32::try_from(payload.len()).unwrap_or(u32::MAX).to_le_bytes(),
        );
        prop_assert_eq!(&frame[16..16 + payload.len()], payload.as_slice());
        let stored = u32::from_le_bytes(frame[frame.len() - 4..].try_into().unwrap_or_default());
        prop_assert_eq!(stored, crc32(&frame[2..frame.len() - 4]));
    }

    /// A frame carrying seq 0 replays to `CleanEnd` returning the
    /// identical payload.
    #[test]
    fn encode_seq0_replays_clean(payload in arb_payload()) {
        let frame = encode_frame(0, &payload).expect("in-cap payload must encode");
        let out = replay(&frame);
        prop_assert_eq!(out.stop, StopReason::CleanEnd);
        prop_assert_eq!(out.records.len(), 1);
        prop_assert_eq!(&out.records[0].payload, &payload);
    }

    /// A single frame with a non-zero seq is a `SequenceGap` — replay
    /// only accepts streams that start at seq 0.
    #[test]
    fn encode_nonzero_seq_is_gap(seq in 1u64..=u64::MAX, payload in arb_payload()) {
        let frame = encode_frame(seq, &payload).expect("in-cap payload must encode");
        let out = replay(&frame);
        prop_assert_eq!(out.stop, StopReason::SequenceGap);
        prop_assert!(out.records.is_empty());
        prop_assert_eq!(out.prefix_len, 0);
    }

    /// Any contiguous-seq encoded stream replays to `CleanEnd` with
    /// every payload identical and in order.
    #[test]
    fn encode_stream_roundtrip(payloads in prop::collection::vec(arb_payload(), 0..=8)) {
        let (stream, _) = encode_stream(&payloads);
        let out = replay(&stream);
        prop_assert_eq!(out.stop, StopReason::CleanEnd);
        prop_assert_eq!(out.prefix_len, u64::try_from(stream.len()).unwrap_or(u64::MAX));
        prop_assert_eq!(out.records.len(), payloads.len());
        for (i, rec) in out.records.iter().enumerate() {
            prop_assert_eq!(&rec.payload, &payloads[i]);
        }
    }

    /// Every byte of a frame is covered by a direct field check or
    /// the trailing CRC, so a single-byte corruption inside record k
    /// can never be verified as intact: replay must stop exactly at
    /// record k with only the earlier records verified.
    #[test]
    fn single_byte_corruption_never_verifies_past_it(
        payloads in prop::collection::vec(arb_payload(), 1..=4),
        rec_pick in any::<prop::sample::Index>(),
        ofs_pick in any::<prop::sample::Index>(),
        xor in 1u8..=255,
    ) {
        let (mut stream, starts) = encode_stream(&payloads);
        let k = rec_pick.index(payloads.len());
        let rec_len = encode_frame(0, &payloads[k]).expect("in-cap").len();
        let ofs = ofs_pick.index(rec_len);
        stream[starts[k] + ofs] ^= xor;
        let out = replay(&stream);
        prop_assert_eq!(out.records.len(), k, "corrupted record must not verify");
        prop_assert_eq!(
            out.prefix_len,
            u64::try_from(starts[k]).unwrap_or(u64::MAX),
            "prefix must end exactly at the corrupted record",
        );
        prop_assert_ne!(out.stop, StopReason::CleanEnd);
    }

    /// Truncating an encoded stream mid-record yields `TornTail`
    /// (the torn tail can only be an incomplete record); truncating at
    /// a record boundary keeps `CleanEnd`. Verified records are exactly
    /// the frames fully inside the kept prefix.
    #[test]
    fn truncation_is_torn_tail_or_boundary_clean(
        payloads in prop::collection::vec(arb_payload(), 1..=4),
        cut_pick in any::<prop::sample::Index>(),
    ) {
        let (stream, starts) = encode_stream(&payloads);
        let ends: Vec<usize> = starts
            .iter()
            .enumerate()
            .map(|(i, _)| {
                if i + 1 < starts.len() {
                    starts[i + 1]
                } else {
                    stream.len()
                }
            })
            .collect();
        let cut = cut_pick.index(stream.len() + 1);
        let out = replay(&stream[..cut]);
        let complete = ends.iter().filter(|&&e| e <= cut).count();
        let expected_prefix = complete.checked_sub(1).map_or(0, |i| ends[i]);
        let on_boundary = cut == stream.len() || starts.contains(&cut);
        prop_assert_eq!(out.records.len(), complete);
        prop_assert_eq!(
            out.prefix_len,
            u64::try_from(expected_prefix).unwrap_or(u64::MAX),
        );
        if on_boundary {
            prop_assert_eq!(out.stop, StopReason::CleanEnd);
        } else {
            prop_assert_eq!(out.stop, StopReason::TornTail);
        }
    }

    /// A valid stream followed by bytes that cannot start a frame
    /// stops exactly at the frame boundary — trailing garbage is never
    /// absorbed into the verified prefix. Fewer than `HEADER_LEN`
    /// trailing bytes is `TornTail` (the header itself can't be read);
    /// ≥ `HEADER_LEN` with a non-magic first byte is `BadMagic`.
    #[test]
    fn trailing_garbage_stops_at_boundary(
        payloads in prop::collection::vec(arb_payload(), 0..=4),
        first in any::<u8>(),
        tail in prop::collection::vec(any::<u8>(), 0..=48),
    ) {
        let (mut stream, _) = encode_stream(&payloads);
        let frames_len = stream.len();
        // force the tail's first byte off the magic value so the stop
        // reason is deterministic
        let first = if first == 0x4A { 0x4B } else { first };
        stream.push(first);
        stream.extend_from_slice(&tail);
        let out = replay(&stream);
        let tail_len = 1 + tail.len();
        let expected = if tail_len < HEADER_LEN {
            StopReason::TornTail
        } else {
            StopReason::BadMagic
        };
        prop_assert_eq!(out.stop, expected);
        prop_assert_eq!(out.records.len(), payloads.len());
        prop_assert_eq!(out.prefix_len, u64::try_from(frames_len).unwrap_or(u64::MAX));
    }

    /// `JournalPayload` round-trips through `serde_json` with every
    /// field preserved, across all six payload variants.
    #[test]
    fn journal_payload_serde_roundtrip(payload in arb_journal_payload()) {
        let bytes = serde_json::to_vec(&payload).expect("payload must serialize");
        let back: JournalPayload =
            serde_json::from_slice(&bytes).expect("generated payload must deserialize");
        prop_assert_eq!(back, payload);
    }

    /// `deny_unknown_fields` on the inner record types: an injected
    /// unknown field at any struct level makes the payload unparseable.
    /// Payloads whose innermost form is a leaf variant carry no struct
    /// object and are skipped (nothing exists to reject the field).
    #[test]
    fn journal_payload_rejects_unknown_fields(payload in arb_journal_payload()) {
        let mut value = serde_json::to_value(&payload).expect("payload must serialize");
        if inject_unknown_field(&mut value) {
            prop_assert!(
                serde_json::from_value::<JournalPayload>(value).is_err(),
                "payload accepted an unknown field",
            );
        }
    }

    /// u128 tagged ids serialize as `"<kind>-<32 lowercase hex>"`,
    /// round-trip losslessly, and reject wrong tags and malformed hex.
    #[test]
    fn u128_tagged_id_serde_contract(raw in any::<u128>()) {
        check_tagged_id(&OperationId::new(raw), "operation");
        check_tagged_id(&AdapterId::new(raw), "adapter");
        check_tagged_id(&CommitId::new(raw), "commit");
    }
}

proptest! {
    // ~16 MiB of payload per case — keep the case count small.
    #![proptest_config(ProptestConfig::with_cases(4))]

    /// `payload_len > MAX_PAYLOAD` is refused — the encoder never
    /// emits a frame the decoder's `BadLength` gate would reject.
    #[test]
    fn encode_frame_over_cap_refused(over in 1usize..=64) {
        let payload = vec![b'x'; usize::try_from(MAX_PAYLOAD).unwrap_or(usize::MAX) + over];
        prop_assert!(encode_frame(0, &payload).is_none());
    }
}

/// The exact `MAX_PAYLOAD` boundary still encodes and round-trips —
/// the cap rejects lengths *above* it, not at it.
#[test]
fn encode_frame_at_cap_roundtrips() {
    let payload = vec![b'y'; usize::try_from(MAX_PAYLOAD).unwrap_or(usize::MAX)];
    let frame = encode_frame(0, &payload).expect("at-cap payload must encode");
    let out = replay(&frame);
    assert_eq!(out.stop, StopReason::CleanEnd);
    assert_eq!(out.records.len(), 1);
    assert_eq!(
        out.records[0].payload.len(),
        usize::try_from(MAX_PAYLOAD).unwrap_or(usize::MAX),
    );
}

/// `deny_unknown_fields` on a hand-built record: the property suite
/// generalizes this, the example pins it.
#[test]
fn saved_record_rejects_unknown_field() {
    let saved = SaveRecord {
        project: ProjectId::new(7),
        revision: ProjectRevision(3),
        head: "main".to_owned(),
    };
    let payload = JournalPayload::Saved(saved);
    let mut value = serde_json::to_value(&payload).expect("serialize");
    value["saved"]["injected"] = Value::Bool(true);
    assert!(serde_json::from_value::<JournalPayload>(value).is_err());
    // and the untouched form still parses
    let bytes = serde_json::to_vec(&payload).expect("serialize");
    assert_eq!(
        serde_json::from_slice::<JournalPayload>(&bytes).unwrap(),
        payload,
    );
}

// Test-local wire oracle: no product encoder or product CRC is used.
fn reference_crc(bytes: &[u8]) -> u32 {
    let mut value = u32::MAX;
    for byte in bytes {
        value ^= u32::from(*byte);
        for _ in 0..8 {
            value = if value & 1 == 0 {
                value >> 1
            } else {
                (value >> 1) ^ 0xedb8_8320
            };
        }
    }
    !value
}

fn empty_payload_frame(seq: u64) -> Vec<u8> {
    let mut bytes = vec![0x4a, 0x4a, 1, 0];
    bytes.extend_from_slice(&seq.to_le_bytes());
    bytes.extend_from_slice(&0u32.to_le_bytes());
    let checksum = reference_crc(&bytes[2..]);
    bytes.extend_from_slice(&checksum.to_le_bytes());
    bytes
}

#[test]
fn payload00_classification_and_nonempty_prefix() {
    assert_eq!(reference_crc(b"123456789"), 0xcbf4_3926);
    for (seq, expected) in [(0, StopReason::CleanEnd), (1, StopReason::SequenceGap)] {
        let mut bytes = empty_payload_frame(seq);
        let out = replay(&bytes);
        assert_eq!(out.stop, expected);
        assert_eq!(out.records.len(), usize::from(seq == 0));
        assert_eq!(out.prefix_len, if seq == 0 { 20 } else { 0 });
        bytes[16] ^= 1;
        assert_eq!(replay(&bytes).stop, StopReason::BadChecksum);
    }
    let mut bytes = empty_payload_frame(0);
    bytes.extend_from_slice(&empty_payload_frame(1));
    bytes.extend_from_slice(&[0; 4]);
    let out = replay(&bytes);
    assert_eq!(out.stop, StopReason::TornTail);
    assert_eq!(out.prefix_len, 40);
    assert_eq!(out.records.len(), 2);
    assert_eq!(replay(&bytes[..40]).records, out.records);
    assert_eq!(replay(&bytes[..40]).stop, StopReason::CleanEnd);
}

#[test]
fn minimum_frames_leave_a_terminal_classification_attempt() {
    for count in [0, 1, 2, 3, 32] {
        let mut bytes = Vec::new();
        for seq in 0..count {
            bytes.extend_from_slice(&empty_payload_frame(seq));
        }
        let clean = replay(&bytes);
        assert_eq!(clean.stop, StopReason::CleanEnd);
        assert_eq!(clean.records.len(), usize::try_from(count).unwrap());
        assert_eq!(clean.prefix_len, 20 * count);
        for tail_len in [1, 15, 16] {
            let mut torn = bytes.clone();
            torn.resize(bytes.len() + tail_len, 0);
            let out = replay(&torn);
            assert_eq!(out.records, clean.records);
            assert_eq!(out.prefix_len, clean.prefix_len);
            assert_eq!(
                out.stop,
                if tail_len < 16 {
                    StopReason::TornTail
                } else {
                    StopReason::BadMagic
                }
            );
        }
    }
}

#[test]
fn header_without_crc_terminal_classification_branches() {
    let mut declared_length_header = vec![0x4a, 0x4a, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    declared_length_header.extend_from_slice(&(MAX_PAYLOAD + 1).to_le_bytes());
    let mut truncated_header = vec![0x4a, 0x4a, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    truncated_header.extend_from_slice(&0u32.to_le_bytes());
    let cases: [(Vec<u8>, StopReason); 5] = [
        (
            vec![0x4b, 0x4a, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
            StopReason::BadMagic,
        ),
        (
            vec![0x4a, 0x4a, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
            StopReason::BadVersion,
        ),
        (
            vec![0x4a, 0x4a, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
            StopReason::BadReserved,
        ),
        (declared_length_header, StopReason::BadLength),
        (truncated_header, StopReason::TornTail),
    ];
    for extra in [0, 3] {
        for (header, expected) in &cases {
            let mut bytes = empty_payload_frame(0);
            bytes.extend_from_slice(header);
            bytes.resize(bytes.len() + extra, 0xaa);
            let out = replay(&bytes);
            assert_eq!(out.stop, *expected);
            assert_eq!(out.prefix_len, 20);
            assert_eq!(out.records.len(), 1);
            assert_eq!(out.records[0].payload.len(), 0);
        }
    }
}

/// Bounded proofs of the same contracts, verified exhaustively over
/// symbolic input by Kani (`cargo kani --tests`; run via
/// `mise run test-formal-kani`). Bounds and assumptions:
/// `docs/specs/formal-verification.md`.
#[cfg(kani)]
mod proofs {
    use super::*;
    use crate::frame_outcome::{FrameOutcome, constrain_checksum, constrain_complete_frame};
    use synvelis_gateway::journal::{JournalRecord, ReplayOutcome};

    #[kani::proof]
    #[kani::unwind(64)]
    fn replay_exact_len44_bounded() {
        let bytes: [u8; 44] = kani::any();
        assert_replay_contract(&bytes);
    }

    pub(super) fn assert_single_replay_contract(bytes: &[u8]) -> ReplayOutcome {
        let out = replay(bytes);
        assert!(out.prefix_len <= bytes.len() as u64);
        assert!((out.stop == StopReason::CleanEnd) == (out.prefix_len == bytes.len() as u64));
        assert!(out.records.len() <= bytes.len() / 20);
        for index in 0..bytes.len() / 20 {
            if index < out.records.len() {
                assert!(out.records[index].seq == index as u64);
            }
        }
        out
    }

    fn assert_same_records(bound: usize, expected: &ReplayOutcome, actual: &ReplayOutcome) {
        assert_records_within_bounds(bound / 20, bound, expected, actual);
    }

    pub(super) fn assert_records_within_bounds(
        max_records: usize,
        max_payload: usize,
        expected: &ReplayOutcome,
        actual: &ReplayOutcome,
    ) {
        assert!(expected.records.len() <= max_records);
        assert!(actual.records.len() == expected.records.len());
        for index in 0..max_records {
            if index < expected.records.len() {
                let JournalRecord { seq, payload } = &expected.records[index];
                let JournalRecord {
                    seq: actual_seq,
                    payload: actual_payload,
                } = &actual.records[index];
                assert!(actual_seq == seq);
                assert!(payload.len() <= max_payload);
                assert!(actual_payload.len() == payload.len());
                for offset in 0..max_payload {
                    if offset < payload.len() {
                        assert!(actual_payload[offset] == payload[offset]);
                    }
                }
            }
        }
    }

    fn assert_replay_contract(bytes: &[u8]) -> ReplayOutcome {
        let out = assert_single_replay_contract(bytes);
        let again = replay(&bytes[..out.prefix_len as usize]);
        assert!(again.stop == StopReason::CleanEnd);
        assert_same_records(bytes.len(), &out, &again);
        out
    }

    fn assert_prefix_at<const PREFIX: usize>(bytes: &[u8], out: &ReplayOutcome) {
        assert!(out.prefix_len == PREFIX as u64);
        let again = replay(&bytes[..PREFIX]);
        assert!(again.stop == StopReason::CleanEnd);
        assert_same_records(PREFIX, out, &again);
    }

    fn check_single_frame_class<const FIRST_END: usize>(outcome: FrameOutcome) {
        let payload_len = FIRST_END - 20;
        let mut bytes: [u8; FIRST_END] = kani::any();
        bytes[..4].copy_from_slice(&[0x4a, 0x4a, 1, 0]);
        bytes[12..16].copy_from_slice(&(payload_len as u32).to_le_bytes());
        constrain_complete_frame(&mut bytes, 0, outcome);
        let (expected, prefix, count) = match outcome {
            FrameOutcome::BadChecksum => (StopReason::BadChecksum, 0, 0),
            FrameOutcome::SequenceGap => (StopReason::SequenceGap, 0, 0),
            FrameOutcome::Accepted => (StopReason::CleanEnd, FIRST_END, 1),
        };
        let out = assert_single_replay_contract(&bytes);
        assert!(out.stop == expected);
        assert!(out.prefix_len == prefix as u64);
        assert!(out.records.len() == count);
        if count == 1 {
            assert!(out.records[0].payload == bytes[16..FIRST_END - 4]);
            assert_prefix_at::<FIRST_END>(&bytes, &out);
        } else {
            assert_prefix_at::<0>(&bytes, &out);
        }
    }

    macro_rules! single_frame_class_outcomes {
        ($module:ident, $first_end:literal $(,)?) => {
            mod $module {
                use super::*;

                #[kani::proof]
                #[kani::unwind(64)]
                fn bad_checksum() {
                    check_single_frame_class::<$first_end>(FrameOutcome::BadChecksum);
                }

                #[kani::proof]
                #[kani::unwind(64)]
                fn sequence_gap() {
                    check_single_frame_class::<$first_end>(FrameOutcome::SequenceGap);
                }

                #[kani::proof]
                #[kani::unwind(64)]
                fn accepted() {
                    check_single_frame_class::<$first_end>(FrameOutcome::Accepted);
                }
            }
        };
    }

    #[derive(Clone, Copy)]
    enum TwoMinimumFramesOutcome {
        FirstBadChecksum,
        SecondBadChecksum,
        AcceptedShortTail,
    }

    fn check_two_minimum_frames(outcome: TwoMinimumFramesOutcome) {
        let mut bytes: [u8; 44] = kani::any();
        bytes[..16].copy_from_slice(&[0x4a, 0x4a, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        bytes[20..36].copy_from_slice(&[0x4a, 0x4a, 1, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        match outcome {
            TwoMinimumFramesOutcome::FirstBadChecksum => {
                constrain_checksum(&mut bytes[..20], true);
            }
            TwoMinimumFramesOutcome::SecondBadChecksum => {
                constrain_checksum(&mut bytes[..20], false);
                constrain_checksum(&mut bytes[20..40], true);
            }
            TwoMinimumFramesOutcome::AcceptedShortTail => {
                constrain_checksum(&mut bytes[..20], false);
                constrain_checksum(&mut bytes[20..40], false);
            }
        }
        let (expected, prefix, count) = match outcome {
            TwoMinimumFramesOutcome::FirstBadChecksum => (StopReason::BadChecksum, 0, 0),
            TwoMinimumFramesOutcome::SecondBadChecksum => (StopReason::BadChecksum, 20, 1),
            TwoMinimumFramesOutcome::AcceptedShortTail => (StopReason::TornTail, 40, 2),
        };
        let out = assert_single_replay_contract(&bytes);
        assert!(out.stop == expected);
        assert!(out.prefix_len == prefix as u64);
        assert!(out.records.len() == count);
        for rec in &out.records {
            assert!(rec.payload.is_empty());
        }
        match prefix {
            0 => assert_prefix_at::<0>(&bytes, &out),
            20 => assert_prefix_at::<20>(&bytes, &out),
            40 => assert_prefix_at::<40>(&bytes, &out),
            _ => unreachable!(),
        }
    }

    fn assert_empty_stop(bytes: &[u8], expected: StopReason) {
        let out = assert_single_replay_contract(bytes);
        assert!(out.stop == expected);
        assert!(out.records.is_empty());
        assert!(out.prefix_len == 0);
        assert_prefix_at::<0>(bytes, &out);
    }

    // The first four wire bytes and the first payload length partition all
    // streams of 20..=44 bytes. Sequence, checksum, payload and trailing
    // bytes remain unconstrained, including when another frame fits.
    fn stream_len_at_least(minimum: usize) -> usize {
        let len = usize::from(kani::any::<u8>());
        kani::assume((minimum..=44).contains(&len));
        len
    }

    #[kani::proof]
    // No frame can be accepted. The oracle iterates over at most two slots.
    #[kani::unwind(4)]
    fn replay_partition_bad_header_bounded() {
        let bytes: [u8; 44] = kani::any();
        let len = stream_len_at_least(20);
        let expected = if bytes[..2] != [0x4a, 0x4a] {
            StopReason::BadMagic
        } else if bytes[2] != 1 {
            StopReason::BadVersion
        } else {
            kani::assume(bytes[3] != 0);
            StopReason::BadReserved
        };
        assert_empty_stop(&bytes[..len], expected);
    }

    #[kani::proof]
    #[kani::unwind(4)]
    fn replay_partition_incomplete_first_frame_bounded() {
        let mut bytes: [u8; 44] = kani::any();
        bytes[..4].copy_from_slice(&[0x4a, 0x4a, 1, 0]);
        let len = stream_len_at_least(20);
        let payload_len = u32::from_le_bytes(bytes[12..16].try_into().unwrap());
        kani::assume(payload_len > (len - 20) as u32);
        let expected = if payload_len > 1 << 24 {
            StopReason::BadLength
        } else {
            StopReason::TornTail
        };
        assert_empty_stop(&bytes[..len], expected);
    }

    fn assert_complete_first_frame<const FIRST_END: usize>() {
        let payload_len = FIRST_END - 20;
        let mut bytes: [u8; 44] = kani::any();
        bytes[..4].copy_from_slice(&[0x4a, 0x4a, 1, 0]);
        bytes[12..16].copy_from_slice(&(payload_len as u32).to_le_bytes());
        let len = stream_len_at_least(FIRST_END);
        let bytes = &bytes[..len];
        let out = assert_single_replay_contract(bytes);
        let again = match out.prefix_len {
            0 => replay(&[]),
            prefix if prefix == FIRST_END as u64 => replay(&bytes[..FIRST_END]),
            prefix => {
                assert!(FIRST_END + 20 <= 44);
                assert!(prefix >= (FIRST_END + 20) as u64);
                replay(&bytes[..prefix as usize])
            }
        };
        assert!(again.stop == StopReason::CleanEnd);
        let max_payload = payload_len.max(4usize.saturating_sub(payload_len));
        assert_records_within_bounds(bytes.len() / 20, max_payload, &out, &again);
    }

    macro_rules! complete_first_frame_partitions {
        ($unwind:literal; $($name:ident: $payload:literal),+ $(,)?) => {
            $(
                #[kani::proof]
                #[kani::unwind($unwind)]
                fn $name() {
                    assert_complete_first_frame::<{ $payload + 20 }>();
                }
            )+
        };
    }

    // CRC covers 14 bytes of header plus payload. The second frame can
    // only fit when both payloads total at most four bytes.
    complete_first_frame_partitions! {
        20;
        replay_partition_payload00_bounded: 0,
        replay_partition_payload01_bounded: 1,
        replay_partition_payload02_bounded: 2,
        replay_partition_payload03_bounded: 3,
        replay_partition_payload04_bounded: 4,
    }
    complete_first_frame_partitions! {
        27;
        replay_partition_payload05_bounded: 5,
        replay_partition_payload06_bounded: 6,
        replay_partition_payload07_bounded: 7,
        replay_partition_payload08_bounded: 8,
        replay_partition_payload09_bounded: 9,
        replay_partition_payload10_bounded: 10,
        replay_partition_payload11_bounded: 11,
    }
    complete_first_frame_partitions! {
        34;
        replay_partition_payload12_bounded: 12,
        replay_partition_payload13_bounded: 13,
        replay_partition_payload14_bounded: 14,
        replay_partition_payload15_bounded: 15,
        replay_partition_payload16_bounded: 16,
        replay_partition_payload17_bounded: 17,
        replay_partition_payload18_bounded: 18,
    }
    complete_first_frame_partitions! {
        40;
        replay_partition_payload19_bounded: 19,
        replay_partition_payload20_bounded: 20,
        replay_partition_payload21_bounded: 21,
        replay_partition_payload22_bounded: 22,
        replay_partition_payload23_bounded: 23,
        replay_partition_payload24_bounded: 24,
    }

    #[kani::proof]
    #[kani::unwind(48)]
    fn replay_len43_payload23_bounded() {
        let mut bytes: [u8; 43] = kani::any();
        bytes[..4].copy_from_slice(&[0x4a, 0x4a, 1, 0]);
        bytes[12..16].copy_from_slice(&23u32.to_le_bytes());
        let out = assert_single_replay_contract(&bytes);
        match out.prefix_len {
            0 => assert_prefix_at::<0>(&bytes, &out),
            43 => assert_prefix_at::<43>(&bytes, &out),
            _ => panic!("a complete 43-byte frame consumes the entire input"),
        }
    }

    #[kani::proof]
    #[kani::unwind(48)]
    fn replay_len44_payload23_bounded() {
        let mut bytes: [u8; 44] = kani::any();
        bytes[..4].copy_from_slice(&[0x4a, 0x4a, 1, 0]);
        bytes[12..16].copy_from_slice(&23u32.to_le_bytes());
        let out = assert_single_replay_contract(&bytes);
        match out.prefix_len {
            0 => assert_prefix_at::<0>(&bytes, &out),
            43 => {
                assert!(out.stop == StopReason::TornTail);
                assert_prefix_at::<43>(&bytes, &out);
            }
            _ => panic!("a one-byte suffix cannot contain a frame"),
        }
    }

    #[kani::proof]
    #[kani::unwind(64)]
    fn replay_class_bad_magic_bounded() {
        let bytes: [u8; 44] = kani::any();
        kani::assume(bytes[0] != 0x4a || bytes[1] != 0x4a);
        assert_empty_stop(&bytes, StopReason::BadMagic);
    }

    #[kani::proof]
    #[kani::unwind(64)]
    fn replay_class_bad_version_bounded() {
        let bytes: [u8; 44] = kani::any();
        kani::assume(bytes[0] == 0x4a && bytes[1] == 0x4a && bytes[2] != 1);
        assert_empty_stop(&bytes, StopReason::BadVersion);
    }

    #[kani::proof]
    #[kani::unwind(64)]
    fn replay_class_bad_reserved_bounded() {
        let bytes: [u8; 44] = kani::any();
        kani::assume(bytes[0] == 0x4a && bytes[1] == 0x4a && bytes[2] == 1 && bytes[3] != 0);
        assert_empty_stop(&bytes, StopReason::BadReserved);
    }

    #[kani::proof]
    #[kani::unwind(64)]
    fn replay_class_cap_bounded() {
        let mut bytes: [u8; 44] = kani::any();
        bytes[..4].copy_from_slice(&[0x4a, 0x4a, 1, 0]);
        let payload_len = u32::from_le_bytes(bytes[12..16].try_into().unwrap());
        kani::assume(payload_len > 1 << 24);
        assert_empty_stop(&bytes, StopReason::BadLength);
    }

    #[kani::proof]
    #[kani::unwind(64)]
    fn replay_class_torn_payload_bounded() {
        let mut bytes: [u8; 44] = kani::any();
        bytes[..4].copy_from_slice(&[0x4a, 0x4a, 1, 0]);
        let payload_len = u32::from_le_bytes(bytes[12..16].try_into().unwrap());
        kani::assume(payload_len > 24 && payload_len <= 1 << 24);
        assert_empty_stop(&bytes, StopReason::TornTail);
    }

    single_frame_class_outcomes!(replay_class_payload00_outcomes, 20);

    single_frame_class_outcomes!(replay_class_payload24_outcomes, 44);

    mod replay_class_two_minimum_frames_outcomes {
        use super::*;

        #[kani::proof]
        #[kani::unwind(64)]
        fn first_bad_checksum() {
            check_two_minimum_frames(TwoMinimumFramesOutcome::FirstBadChecksum);
        }

        #[kani::proof]
        #[kani::unwind(64)]
        fn second_bad_checksum() {
            check_two_minimum_frames(TwoMinimumFramesOutcome::SecondBadChecksum);
        }

        #[kani::proof]
        #[kani::unwind(64)]
        fn accepted_short_tail() {
            check_two_minimum_frames(TwoMinimumFramesOutcome::AcceptedShortTail);
        }
    }

    #[kani::proof]
    #[kani::unwind(64)]
    fn replay_exact_len00_bounded() {
        let bytes: [u8; 0] = kani::any();
        assert_replay_contract(&bytes);
    }

    #[kani::proof]
    #[kani::unwind(64)]
    fn replay_exact_len01_bounded() {
        let bytes: [u8; 1] = kani::any();
        assert_replay_contract(&bytes);
    }

    #[kani::proof]
    #[kani::unwind(64)]
    fn replay_exact_len02_bounded() {
        let bytes: [u8; 2] = kani::any();
        assert_replay_contract(&bytes);
    }

    #[kani::proof]
    #[kani::unwind(64)]
    fn replay_exact_len03_bounded() {
        let bytes: [u8; 3] = kani::any();
        assert_replay_contract(&bytes);
    }

    #[kani::proof]
    #[kani::unwind(64)]
    fn replay_exact_len04_bounded() {
        let bytes: [u8; 4] = kani::any();
        assert_replay_contract(&bytes);
    }

    #[kani::proof]
    #[kani::unwind(64)]
    fn replay_exact_len05_bounded() {
        let bytes: [u8; 5] = kani::any();
        assert_replay_contract(&bytes);
    }

    #[kani::proof]
    #[kani::unwind(64)]
    fn replay_exact_len06_bounded() {
        let bytes: [u8; 6] = kani::any();
        assert_replay_contract(&bytes);
    }

    #[kani::proof]
    #[kani::unwind(64)]
    fn replay_exact_len07_bounded() {
        let bytes: [u8; 7] = kani::any();
        assert_replay_contract(&bytes);
    }

    #[kani::proof]
    #[kani::unwind(64)]
    fn replay_exact_len08_bounded() {
        let bytes: [u8; 8] = kani::any();
        assert_replay_contract(&bytes);
    }

    #[kani::proof]
    #[kani::unwind(64)]
    fn replay_exact_len09_bounded() {
        let bytes: [u8; 9] = kani::any();
        assert_replay_contract(&bytes);
    }

    #[kani::proof]
    #[kani::unwind(64)]
    fn replay_exact_len10_bounded() {
        let bytes: [u8; 10] = kani::any();
        assert_replay_contract(&bytes);
    }

    #[kani::proof]
    #[kani::unwind(64)]
    fn replay_exact_len11_bounded() {
        let bytes: [u8; 11] = kani::any();
        assert_replay_contract(&bytes);
    }

    #[kani::proof]
    #[kani::unwind(64)]
    fn replay_exact_len12_bounded() {
        let bytes: [u8; 12] = kani::any();
        assert_replay_contract(&bytes);
    }

    #[kani::proof]
    #[kani::unwind(64)]
    fn replay_exact_len13_bounded() {
        let bytes: [u8; 13] = kani::any();
        assert_replay_contract(&bytes);
    }

    #[kani::proof]
    #[kani::unwind(64)]
    fn replay_exact_len14_bounded() {
        let bytes: [u8; 14] = kani::any();
        assert_replay_contract(&bytes);
    }

    #[kani::proof]
    #[kani::unwind(64)]
    fn replay_exact_len15_bounded() {
        let bytes: [u8; 15] = kani::any();
        assert_replay_contract(&bytes);
    }

    #[kani::proof]
    #[kani::unwind(64)]
    fn replay_exact_len16_bounded() {
        let bytes: [u8; 16] = kani::any();
        assert_replay_contract(&bytes);
    }

    #[kani::proof]
    #[kani::unwind(64)]
    fn replay_exact_len17_bounded() {
        let bytes: [u8; 17] = kani::any();
        assert_replay_contract(&bytes);
    }

    #[kani::proof]
    #[kani::unwind(64)]
    fn replay_exact_len18_bounded() {
        let bytes: [u8; 18] = kani::any();
        assert_replay_contract(&bytes);
    }

    #[kani::proof]
    #[kani::unwind(64)]
    fn replay_exact_len19_bounded() {
        let bytes: [u8; 19] = kani::any();
        assert_replay_contract(&bytes);
    }

    #[kani::proof]
    #[kani::unwind(64)]
    fn replay_exact_len20_bounded() {
        let bytes: [u8; 20] = kani::any();
        let out = assert_single_replay_contract(&bytes);
        match out.prefix_len {
            0 => assert_prefix_at::<0>(&bytes, &out),
            20 => assert_prefix_at::<20>(&bytes, &out),
            _ => unreachable!(),
        }
    }

    #[kani::proof]
    #[kani::unwind(64)]
    fn replay_exact_len21_bounded() {
        let bytes: [u8; 21] = kani::any();
        assert_replay_contract(&bytes);
    }

    #[kani::proof]
    #[kani::unwind(64)]
    fn replay_exact_len22_bounded() {
        let bytes: [u8; 22] = kani::any();
        assert_replay_contract(&bytes);
    }

    #[kani::proof]
    #[kani::unwind(64)]
    fn replay_exact_len23_bounded() {
        let bytes: [u8; 23] = kani::any();
        assert_replay_contract(&bytes);
    }

    #[kani::proof]
    #[kani::unwind(64)]
    fn replay_exact_len24_bounded() {
        let bytes: [u8; 24] = kani::any();
        assert_replay_contract(&bytes);
    }

    #[kani::proof]
    #[kani::unwind(64)]
    fn replay_exact_len25_bounded() {
        let bytes: [u8; 25] = kani::any();
        assert_replay_contract(&bytes);
    }

    #[kani::proof]
    #[kani::unwind(64)]
    fn replay_exact_len26_bounded() {
        let bytes: [u8; 26] = kani::any();
        assert_replay_contract(&bytes);
    }

    #[kani::proof]
    #[kani::unwind(64)]
    fn replay_exact_len27_bounded() {
        let bytes: [u8; 27] = kani::any();
        assert_replay_contract(&bytes);
    }

    #[kani::proof]
    #[kani::unwind(64)]
    fn replay_exact_len28_bounded() {
        let bytes: [u8; 28] = kani::any();
        assert_replay_contract(&bytes);
    }

    #[kani::proof]
    #[kani::unwind(64)]
    fn replay_exact_len29_bounded() {
        let bytes: [u8; 29] = kani::any();
        assert_replay_contract(&bytes);
    }

    #[kani::proof]
    #[kani::unwind(64)]
    fn replay_exact_len30_bounded() {
        let bytes: [u8; 30] = kani::any();
        assert_replay_contract(&bytes);
    }

    #[kani::proof]
    #[kani::unwind(64)]
    fn replay_exact_len31_bounded() {
        let bytes: [u8; 31] = kani::any();
        assert_replay_contract(&bytes);
    }

    #[kani::proof]
    #[kani::unwind(64)]
    fn replay_exact_len32_bounded() {
        let bytes: [u8; 32] = kani::any();
        assert_replay_contract(&bytes);
    }

    #[kani::proof]
    #[kani::unwind(64)]
    fn replay_exact_len33_bounded() {
        let bytes: [u8; 33] = kani::any();
        assert_replay_contract(&bytes);
    }

    #[kani::proof]
    #[kani::unwind(64)]
    fn replay_exact_len34_bounded() {
        let bytes: [u8; 34] = kani::any();
        assert_replay_contract(&bytes);
    }

    #[kani::proof]
    #[kani::unwind(64)]
    fn replay_exact_len35_bounded() {
        let bytes: [u8; 35] = kani::any();
        assert_replay_contract(&bytes);
    }

    #[kani::proof]
    #[kani::unwind(64)]
    fn replay_exact_len36_bounded() {
        let bytes: [u8; 36] = kani::any();
        assert_replay_contract(&bytes);
    }

    #[kani::proof]
    #[kani::unwind(64)]
    fn replay_exact_len37_bounded() {
        let bytes: [u8; 37] = kani::any();
        assert_replay_contract(&bytes);
    }

    #[kani::proof]
    #[kani::unwind(64)]
    fn replay_exact_len38_bounded() {
        let bytes: [u8; 38] = kani::any();
        assert_replay_contract(&bytes);
    }

    #[kani::proof]
    #[kani::unwind(64)]
    fn replay_exact_len39_bounded() {
        let bytes: [u8; 39] = kani::any();
        assert_replay_contract(&bytes);
    }

    #[kani::proof]
    #[kani::unwind(64)]
    fn replay_exact_len40_bounded() {
        let bytes: [u8; 40] = kani::any();
        assert_replay_contract(&bytes);
    }

    #[kani::proof]
    #[kani::unwind(64)]
    fn replay_exact_len41_bounded() {
        let bytes: [u8; 41] = kani::any();
        assert_replay_contract(&bytes);
    }

    #[kani::proof]
    #[kani::unwind(64)]
    fn replay_exact_len42_bounded() {
        let bytes: [u8; 42] = kani::any();
        assert_replay_contract(&bytes);
    }

    #[kani::proof]
    #[kani::unwind(64)]
    fn replay_exact_len43_bounded() {
        let bytes: [u8; 43] = kani::any();
        assert_replay_contract(&bytes);
    }

    /// `encode_frame` → `replay` is the identity for a bounded
    /// symbolic seq-0 payload. Fixed 12-byte payload — a symbolic
    /// length would force CBMC to unwind `Vec` allocation and memcpy
    /// loops over a symbolic bound.
    #[kani::proof]
    #[kani::unwind(48)]
    fn encode_replay_roundtrip_bounded() {
        let payload: [u8; 12] = kani::any();
        let Some(frame) = encode_frame(0, &payload) else {
            unreachable!("in-cap payload must encode")
        };
        let out = replay(&frame);
        assert!(out.stop == StopReason::CleanEnd);
        assert!(out.records.len() == 1);
        assert!(out.records[0].seq == 0);
        assert!(out.records[0].payload[..] == payload[..]);
    }

    /// A non-zero seq frame is always a `SequenceGap` — shown
    /// exhaustively for the smallest payload.
    #[kani::proof]
    #[kani::unwind(48)]
    fn nonzero_seq_is_gap_bounded() {
        let payload: [u8; 8] = kani::any();
        let seq: u64 = kani::any();
        kani::assume(seq != 0);
        let Some(frame) = encode_frame(seq, &payload) else {
            unreachable!("in-cap payload must encode")
        };
        let out = replay(&frame);
        assert!(out.stop == StopReason::SequenceGap);
        assert!(out.records.is_empty());
        assert!(out.prefix_len == 0);
    }
}
