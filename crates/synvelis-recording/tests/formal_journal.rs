//! Issue #601 slice 1 (D-layer formal verification) — staging journal
//! wire codec + crc32/digest fold + session state-machine property
//! suite, plus `#[cfg(kani)]` bounded proof harnesses.
//!
//! Target contracts (product source of truth:
//! `crates/synvelis-recording/src/journal.rs` for the frame codec,
//! `src/crc32.rs` for crc/digest, `src/session.rs` for the lifecycle
//! state machine):
//!
//! - `replay_journal(&[u8]) -> ReplayOutcome` never panics; `stop`
//!   stays in the closed `StopReason` set (compile-time exhaustive);
//!   `prefix_len` never exceeds the input length; `CleanEnd` iff every
//!   byte verified; verified record seqs are contiguous from 0 and
//!   `last_seq` is the last verified record's seq; the verified prefix
//!   itself always replays to `CleanEnd`.
//! - `encode_record` emits the documented layout (magic/version/kind/
//!   seq/len/payload/crc32), is `Some` for `payload_len <= MAX_PAYLOAD`
//!   and `None` above it; `JournalAppender::encode_next` owns seq
//!   discipline and a contiguous stream replays to `CleanEnd` with
//!   identical `RecordPayload`s.
//! - Every byte of a frame is covered by either a direct field check
//!   or the trailing CRC, so a single-byte corruption inside record k
//!   can never replay as intact past record k.
//! - `crc32` (one-shot) and `Crc32::{new,update,finish}` (incremental)
//!   agree over arbitrary splits; `digest_fold`/`IntegrityDigest` folds
//!   are deterministic and render as fixed-width lowercase hex.
//! - `legal_transition`/`require_transition` agree on the 4×4 pair
//!   space; `accepts_registration` holds exactly in `Open` and
//!   `accepts_take_verification` exactly in `Open | Closed`.
//!
//! The `#[cfg(kani)]` module at the bottom carries the same contracts
//! as bounded proofs (run via `mise run test-formal-kani`); the
//! bounds and assumptions are documented in
//! `docs/specs/formal-verification.md`.

#[cfg(not(kani))]
use proptest::prelude::*;
use synvelis_project::SessionState;
use synvelis_recording::journal::{
    CheckpointRecord, ChunkRecord, FinalizeOutcome, FinalizeRecord, HEADER_LEN, JournalAppender,
    JournalSpan, MAGIC, RecordPayload, StopReason, VERSION, encode_record, replay_journal,
};
use synvelis_recording::{
    Crc32, IntegrityDigest, accepts_registration, accepts_take_verification, crc32, digest_fold,
    legal_transition, require_transition,
};

// ---- record payload strategies ----

/// Arbitrary `JournalSpan`. Bounded structurally by the encoder
/// contract — span counts stay far below the `u16` count-field cap,
/// whose overflow path gets its own dedicated `#[test]`.
#[cfg(not(kani))]
fn arb_journal_span() -> impl Strategy<Value = JournalSpan> {
    (
        any::<u32>(),
        any::<i64>(),
        any::<u32>(),
        any::<i64>(),
        any::<i64>(),
        any::<i64>(),
        any::<u64>(),
    )
        .prop_map(
            |(
                pass_index,
                session_start,
                frame_count,
                source_start,
                project_in,
                project_out,
                media_offset,
            )| {
                JournalSpan {
                    pass_index,
                    session_start,
                    frame_count,
                    source_start,
                    project_in,
                    project_out,
                    media_offset,
                }
            },
        )
}

#[cfg(not(kani))]
fn arb_chunk_record() -> impl Strategy<Value = ChunkRecord> {
    (
        (
            any::<u32>(),
            any::<u64>(),
            any::<i64>(),
            any::<u32>(),
            any::<u32>(),
        ),
        (any::<u64>(), any::<u64>(), any::<u32>(), any::<u64>()),
        prop::collection::vec(arb_journal_span(), 0..=6),
    )
        .prop_map(
            |(
                (chunk_id, first_input_frame, session_start, block_frames, stored_frames),
                (media_offset, media_len, pcm_crc32, digest_fold),
                spans,
            )| {
                ChunkRecord {
                    chunk_id,
                    first_input_frame,
                    session_start,
                    block_frames,
                    stored_frames,
                    media_offset,
                    media_len,
                    pcm_crc32,
                    digest_fold,
                    spans,
                }
            },
        )
}

#[cfg(not(kani))]
fn arb_checkpoint_record() -> impl Strategy<Value = CheckpointRecord> {
    (
        any::<u64>(),
        any::<u64>(),
        any::<u64>(),
        any::<u64>(),
        any::<u32>(),
    )
        .prop_map(
            |(checkpoint_index, media_len, source_frames, digest_fold, chunk_records)| {
                CheckpointRecord {
                    checkpoint_index,
                    media_len,
                    source_frames,
                    digest_fold,
                    chunk_records,
                }
            },
        )
}

#[cfg(not(kani))]
fn arb_finalize_record() -> impl Strategy<Value = FinalizeRecord> {
    (any::<u64>(), any::<u64>(), any::<u64>(), any::<bool>()).prop_map(
        |(media_len, source_frames, digest_fold, partial)| FinalizeRecord {
            media_len,
            source_frames,
            digest_fold,
            outcome: if partial {
                FinalizeOutcome::Partial
            } else {
                FinalizeOutcome::Complete
            },
        },
    )
}

/// All three record kinds, with bounded span vectors.
#[cfg(not(kani))]
fn arb_record_payload() -> impl Strategy<Value = RecordPayload> {
    prop_oneof![
        arb_chunk_record().prop_map(RecordPayload::Chunk),
        arb_checkpoint_record().prop_map(RecordPayload::Checkpoint),
        arb_finalize_record().prop_map(RecordPayload::Finalize),
    ]
}

/// A stream of encoded records with contiguous seq from 0, plus the
/// byte offsets where each record starts.
#[cfg(not(kani))]
fn encode_stream(payloads: &[RecordPayload]) -> (Vec<u8>, Vec<usize>) {
    let mut stream = Vec::new();
    let mut starts = Vec::new();
    for (i, p) in payloads.iter().enumerate() {
        starts.push(stream.len());
        let seq = u64::try_from(i).unwrap_or(u64::MAX);
        stream.extend_from_slice(&encode_record(seq, p).expect("in-cap payload must encode"));
    }
    (stream, starts)
}

#[cfg(not(kani))]
fn arb_state() -> impl Strategy<Value = SessionState> {
    prop::sample::select(vec![
        SessionState::Created,
        SessionState::Open,
        SessionState::Closed,
        SessionState::Finalized,
    ])
}

#[cfg(not(kani))]
proptest! {
    /// For any byte input `replay_journal` terminates without panic,
    /// `stop` stays in the closed `StopReason` set, `prefix_len` never
    /// exceeds the input length, `CleanEnd` holds iff every byte
    /// verified, verified seqs are contiguous from 0, and `last_seq`
    /// mirrors the last verified record. The verified prefix alone
    /// always replays to `CleanEnd` with the same records.
    #[test]
    fn replay_journal_arbitrary_bytes_contract(
        bytes in prop::collection::vec(any::<u8>(), 0..=512),
    ) {
        let out = replay_journal(&bytes);
        prop_assert!(out.prefix_len <= bytes.len());
        prop_assert_eq!(out.stop == StopReason::CleanEnd, out.prefix_len == bytes.len());
        for (i, rec) in out.records.iter().enumerate() {
            prop_assert_eq!(rec.seq, u64::try_from(i).unwrap_or(u64::MAX));
        }
        prop_assert_eq!(out.last_seq, out.records.last().map(|r| r.seq));
        let again = replay_journal(&bytes[..out.prefix_len]);
        prop_assert_eq!(again.stop, StopReason::CleanEnd);
        prop_assert_eq!(again.records, out.records);
    }

    /// `encode_record` emits the documented wire layout: LE magic,
    /// the current version, a kind byte in {1,2,3}, LE seq and
    /// payload_len, the payload verbatim, and a CRC32 over
    /// `frame[2..]` excluding the crc field itself.
    #[test]
    fn encode_record_layout(seq in any::<u64>(), payload in arb_record_payload()) {
        let frame = encode_record(seq, &payload).expect("in-cap payload must encode");
        prop_assert_eq!(&frame[0..2], &MAGIC.to_le_bytes());
        prop_assert_eq!(frame[2], VERSION);
        prop_assert!((1..=3).contains(&frame[3]), "kind byte {} out of set", frame[3]);
        prop_assert_eq!(&frame[4..12], &seq.to_le_bytes());
        let plen = u32::from_le_bytes(frame[12..16].try_into().unwrap_or_default());
        prop_assert_eq!(frame.len(), HEADER_LEN + usize::try_from(plen).unwrap_or(usize::MAX) + 4);
        let stored = u32::from_le_bytes(frame[frame.len() - 4..].try_into().unwrap_or_default());
        prop_assert_eq!(stored, crc32(&frame[2..frame.len() - 4]));
    }

    /// A record carrying seq 0 replays to `CleanEnd` returning the
    /// identical `RecordPayload` — encode/decode is the identity for
    /// all three kinds.
    #[test]
    fn encode_record_seq0_replays(payload in arb_record_payload()) {
        let frame = encode_record(0, &payload).expect("in-cap payload must encode");
        let out = replay_journal(&frame);
        prop_assert_eq!(out.stop, StopReason::CleanEnd);
        prop_assert_eq!(out.records.len(), 1);
        prop_assert_eq!(&out.records[0].payload, &payload);
        prop_assert_eq!(out.last_seq, Some(0));
    }

    /// A single record with a non-zero seq is a `SequenceGap` —
    /// replay only accepts streams that start at seq 0.
    #[test]
    fn encode_record_nonzero_seq_is_gap(
        seq in 1u64..=u64::MAX,
        payload in arb_record_payload(),
    ) {
        let frame = encode_record(seq, &payload).expect("in-cap payload must encode");
        let out = replay_journal(&frame);
        prop_assert_eq!(out.stop, StopReason::SequenceGap);
        prop_assert!(out.records.is_empty());
        prop_assert_eq!(out.prefix_len, 0);
        prop_assert_eq!(out.last_seq, None);
    }

    /// `JournalAppender` owns seq discipline: `next_seq` advances by
    /// one per encoded record, each emitted frame embeds the
    /// running seq, and the concatenated stream replays to `CleanEnd`
    /// with identical payloads in order.
    #[test]
    fn appender_stream_roundtrip_and_seq_discipline(
        payloads in prop::collection::vec(arb_record_payload(), 0..=8),
    ) {
        let mut ap = JournalAppender::new();
        let mut stream = Vec::new();
        for (i, p) in payloads.iter().enumerate() {
            prop_assert_eq!(ap.next_seq(), u64::try_from(i).unwrap_or(u64::MAX));
            let frame = ap.encode_next(p).expect("in-cap payload must encode");
            let embedded = u64::from_le_bytes(frame[4..12].try_into().unwrap_or_default());
            prop_assert_eq!(embedded, u64::try_from(i).unwrap_or(u64::MAX));
            stream.extend_from_slice(&frame);
        }
        prop_assert_eq!(ap.next_seq(), u64::try_from(payloads.len()).unwrap_or(u64::MAX));
        let out = replay_journal(&stream);
        prop_assert_eq!(out.stop, StopReason::CleanEnd);
        prop_assert_eq!(out.prefix_len, stream.len());
        prop_assert_eq!(out.records.len(), payloads.len());
        for (i, rec) in out.records.iter().enumerate() {
            prop_assert_eq!(&rec.payload, &payloads[i]);
        }
        prop_assert_eq!(
            out.last_seq,
            payloads.len().checked_sub(1).map(|i| u64::try_from(i).unwrap_or(u64::MAX)),
        );
    }

    /// `JournalAppender::resumed(n)` keeps appending from n — the
    /// emitted frames embed seq n, n+1, … — but such a stream alone is
    /// not replayable from seq 0: replay stops at the first record
    /// with `SequenceGap`. This pins the current "reopen mid-stream is
    /// not standalone-replayable" contract.
    #[test]
    fn resumed_appender_frames_gap_as_fresh_stream(
        start in 1u64..=u64::MAX,
        payloads in prop::collection::vec(arb_record_payload(), 1..=3),
    ) {
        let mut ap = JournalAppender::resumed(start);
        let mut stream = Vec::new();
        for p in &payloads {
            stream.extend_from_slice(&ap.encode_next(p).expect("in-cap payload must encode"));
        }
        prop_assert_eq!(
            ap.next_seq(),
            start.saturating_add(u64::try_from(payloads.len()).unwrap_or(u64::MAX)),
        );
        let out = replay_journal(&stream);
        prop_assert_eq!(out.stop, StopReason::SequenceGap);
        prop_assert!(out.records.is_empty());
        prop_assert_eq!(out.prefix_len, 0);
    }

    /// Every byte of a record is covered by a direct field check or
    /// the trailing CRC, so a single-byte corruption inside record k
    /// can never be verified as intact: replay must stop exactly at
    /// record k with only the earlier records verified.
    #[test]
    fn single_byte_corruption_never_verifies_past_it(
        payloads in prop::collection::vec(arb_record_payload(), 1..=4),
        rec_pick in any::<prop::sample::Index>(),
        ofs_pick in any::<prop::sample::Index>(),
        xor in 1u8..=255,
    ) {
        let (mut stream, starts) = encode_stream(&payloads);
        let k = rec_pick.index(payloads.len());
        let rec_len = encode_record(0, &payloads[k]).expect("in-cap").len();
        let ofs = ofs_pick.index(rec_len);
        stream[starts[k] + ofs] ^= xor;
        let out = replay_journal(&stream);
        prop_assert_eq!(out.records.len(), k, "corrupted record must not verify");
        prop_assert_eq!(
            out.prefix_len,
            starts[k],
            "prefix must end exactly at the corrupted record",
        );
        prop_assert_ne!(out.stop, StopReason::CleanEnd);
    }

    /// Truncating an encoded stream mid-record yields `TornTail`;
    /// truncating at a record boundary keeps `CleanEnd`. Verified
    /// records are exactly the frames fully inside the kept prefix.
    #[test]
    fn truncation_is_torn_tail_or_boundary_clean(
        payloads in prop::collection::vec(arb_record_payload(), 1..=4),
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
        let out = replay_journal(&stream[..cut]);
        let complete = ends.iter().filter(|&&e| e <= cut).count();
        let expected_prefix = complete.checked_sub(1).map_or(0, |i| ends[i]);
        let on_boundary = cut == stream.len() || starts.contains(&cut);
        prop_assert_eq!(out.records.len(), complete);
        prop_assert_eq!(out.prefix_len, expected_prefix);
        if on_boundary {
            prop_assert_eq!(out.stop, StopReason::CleanEnd);
        } else {
            prop_assert_eq!(out.stop, StopReason::TornTail);
        }
    }

    /// A valid stream followed by bytes that cannot start a frame
    /// stops exactly at the record boundary — trailing garbage is never
    /// absorbed into the verified prefix. Fewer than `HEADER_LEN`
    /// trailing bytes is `TornTail` (the header itself can't be read);
    /// ≥ `HEADER_LEN` with a non-magic first byte is `BadMagic`.
    /// `MAGIC.to_le_bytes()` puts `0x52` on the wire first.
    #[test]
    fn trailing_garbage_stops_at_boundary(
        payloads in prop::collection::vec(arb_record_payload(), 0..=4),
        first in any::<u8>(),
        tail in prop::collection::vec(any::<u8>(), 0..=48),
    ) {
        let (mut stream, _) = encode_stream(&payloads);
        let frames_len = stream.len();
        let first = if first == 0x52 { 0x53 } else { first };
        stream.push(first);
        stream.extend_from_slice(&tail);
        let out = replay_journal(&stream);
        let tail_len = 1 + tail.len();
        let expected = if tail_len < HEADER_LEN {
            StopReason::TornTail
        } else {
            StopReason::BadMagic
        };
        prop_assert_eq!(out.stop, expected);
        prop_assert_eq!(out.records.len(), payloads.len());
        prop_assert_eq!(out.prefix_len, frames_len);
    }

    /// The incremental `Crc32` folding agrees with the one-shot
    /// `crc32` over arbitrary split points.
    #[test]
    fn crc32_incremental_matches_oneshot(
        bytes in prop::collection::vec(any::<u8>(), 0..=256),
        splits in prop::collection::vec(any::<prop::sample::Index>(), 0..=4),
    ) {
        let mut points: Vec<usize> = splits.iter().map(|s| s.index(bytes.len() + 1)).collect();
        points.sort_unstable();
        points.dedup();
        let mut c = Crc32::new();
        let mut pos = 0;
        for &p in &points {
            c.update(&bytes[pos..p]);
            pos = p;
        }
        c.update(&bytes[pos..]);
        prop_assert_eq!(c.finish(), crc32(&bytes));
    }

    /// `digest_fold` chains are deterministic: folding the same value
    /// sequence from zero by raw `digest_fold` and by
    /// `IntegrityDigest::fold` agrees, and `to_hex` renders exactly 16
    /// lowercase hex chars.
    #[test]
    fn digest_fold_chain_is_deterministic(
        values in prop::collection::vec(any::<u64>(), 0..=16),
    ) {
        let raw = values
            .iter()
            .fold(0u64, |acc, &v| digest_fold(acc, v));
        let typed = values
            .iter()
            .fold(IntegrityDigest::ZERO, |acc, &v| acc.fold(v));
        prop_assert_eq!(raw, u64::from(typed));
        // fold again — identical input must fold identically
        let raw2 = values
            .iter()
            .fold(0u64, |acc, &v| digest_fold(acc, v));
        prop_assert_eq!(raw, raw2);
        let hex = typed.to_hex();
        prop_assert_eq!(hex.len(), 16);
        prop_assert!(hex.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit()));
    }

    /// `legal_transition` and `require_transition` agree over the
    /// full 4×4 pair space, and legality holds exactly on the three
    /// forward edges `Created→Open`, `Open→Closed`, `Closed→Finalized`.
    #[test]
    fn session_transition_agrees_with_require(from in arb_state(), to in arb_state()) {
        let legal = legal_transition(from, to);
        prop_assert_eq!(legal, require_transition(from, to).is_ok());
        if !legal {
            prop_assert_eq!(
                require_transition(from, to).unwrap_err(),
                synvelis_project::Error::IllegalTransition(format!("{from:?} -> {to:?}")),
            );
        }
        let forward_edge = matches!(
            (from, to),
            (SessionState::Created, SessionState::Open)
                | (SessionState::Open, SessionState::Closed)
                | (SessionState::Closed, SessionState::Finalized)
        );
        prop_assert_eq!(legal, forward_edge);
    }

    /// The acceptance gates are total functions of the state:
    /// registration only in `Open`, take verification only in
    /// `Open | Closed`.
    #[test]
    fn session_acceptance_gates_are_total(state in arb_state()) {
        prop_assert_eq!(accepts_registration(state), state == SessionState::Open);
        prop_assert_eq!(
            accepts_take_verification(state),
            matches!(state, SessionState::Open | SessionState::Closed),
        );
    }
}

/// 45 byte 未満でも header・payload・CRC が揃った frame は構築できる。
/// ただし最小 valid record は 45 byte なので、CRC が正しい seq0 frame も
/// payload shape が不正であり `BadLength` で止まらなければならない。
/// seq 非零は `SequenceGap`、CRC 不一致は `BadChecksum` が先行する。
#[cfg(not(kani))]
fn manual_frame(kind: u8, seq: u64, payload: &[u8], crc_xor: u32) -> Vec<u8> {
    let mut frame = Vec::with_capacity(HEADER_LEN + payload.len() + 4);
    frame.extend_from_slice(&MAGIC.to_le_bytes());
    frame.push(VERSION);
    frame.push(kind);
    frame.extend_from_slice(&seq.to_le_bytes());
    frame.extend_from_slice(
        &u32::try_from(payload.len())
            .unwrap_or(u32::MAX)
            .to_le_bytes(),
    );
    frame.extend_from_slice(payload);
    let crc = crc32(&frame[2..]) ^ crc_xor;
    frame.extend_from_slice(&crc.to_le_bytes());
    frame
}

#[cfg(not(kani))]
#[test]
fn short_complete_frame_classification_branches() {
    let valid_crc_seq0 = manual_frame(3, 0, &[], 0);
    assert_eq!(valid_crc_seq0.len(), 20);
    let out = replay_journal(&valid_crc_seq0);
    assert_eq!(out.stop, StopReason::BadLength);
    assert_eq!(out.prefix_len, 0);
    assert_eq!(out.records.len(), 0);

    let valid_crc_seq1 = manual_frame(3, 1, &[], 0);
    let out = replay_journal(&valid_crc_seq1);
    assert_eq!(out.stop, StopReason::SequenceGap);
    assert_eq!(out.prefix_len, 0);

    let bad_crc = manual_frame(3, 0, &[], 1);
    let out = replay_journal(&bad_crc);
    assert_eq!(out.stop, StopReason::BadChecksum);
    assert_eq!(out.prefix_len, 0);

    let mut trailing = valid_crc_seq0.clone();
    trailing.extend_from_slice(&[0xAA, 0xBB, 0xCC]);
    let out = replay_journal(&trailing);
    assert_eq!(out.stop, StopReason::BadLength);
    assert_eq!(out.prefix_len, 0);
}

/// A Chunk whose span list pushes the record past `MAX_PAYLOAD` is
/// refused by `encode_record` — the `u16` count field saturates first,
/// but the byte size alone already exceeds the frame cap.
#[cfg(not(kani))]
#[test]
fn chunk_record_over_cap_refused() {
    // 58-byte fixed payload + 48 bytes per span; 30000 spans ⇒
    // ~1.44 MiB > 1 MiB cap.
    let spans = vec![
        JournalSpan {
            pass_index: 0,
            session_start: 0,
            frame_count: 0,
            source_start: 0,
            project_in: 0,
            project_out: 0,
            media_offset: 0,
        };
        30_000
    ];
    let payload = RecordPayload::Chunk(ChunkRecord {
        chunk_id: 0,
        first_input_frame: 0,
        session_start: 0,
        block_frames: 0,
        stored_frames: 0,
        media_offset: 0,
        media_len: 0,
        pcm_crc32: 0,
        digest_fold: 0,
        spans,
    });
    assert!(encode_record(0, &payload).is_none());
}

/// The exact span-count boundary: the largest span list that still
/// fits under `MAX_PAYLOAD` encodes and round-trips; one span more is
/// refused.
#[cfg(not(kani))]
#[test]
fn chunk_record_at_cap_boundary() {
    // fixed fields = 58 bytes; span = 48 bytes.
    // floor((1 MiB - 58) / 48) = 21844 → 58 + 48*21844 = 1_048_570 ≤ cap
    // 21845 → 1_048_618 > cap
    let make = |n: usize| {
        RecordPayload::Chunk(ChunkRecord {
            chunk_id: 0,
            first_input_frame: 0,
            session_start: 0,
            block_frames: 0,
            stored_frames: 0,
            media_offset: 0,
            media_len: 0,
            pcm_crc32: 0,
            digest_fold: 0,
            spans: vec![
                JournalSpan {
                    pass_index: 0,
                    session_start: 0,
                    frame_count: 0,
                    source_start: 0,
                    project_in: 0,
                    project_out: 0,
                    media_offset: 0,
                };
                n
            ],
        })
    };
    let payload = make(21_844);
    let frame = encode_record(0, &payload).expect("at-cap chunk must encode");
    let out = replay_journal(&frame);
    assert_eq!(out.stop, StopReason::CleanEnd);
    assert_eq!(out.records.len(), 1);
    assert_eq!(out.records[0].payload, payload);
    assert!(encode_record(0, &make(21_845)).is_none());
}

/// Bounded proofs of the same contracts, verified exhaustively over
/// symbolic input by Kani (`cargo kani --tests`; run via
/// `mise run test-formal-kani`). Bounds and assumptions:
/// `docs/specs/formal-verification.md`.
#[cfg(kani)]
mod proofs {
    use super::*;
    use synvelis_recording::journal::{MAX_PAYLOAD, ReplayOutcome};

    /// 元の K-RJ-01 と同じ入力長上界。最小 valid frame は 45 byte
    /// （Finalize）なので、≤44 byte では valid record decode 成功に到達せず、
    /// Chunk allocation も発生しない。一方で全 malformed class、zero-length
    /// payload frame、cap 超過 length、CRC/seq 分類には到達できる。
    const STREAM_LEN: usize = 44;

    /// A symbolic backing array. Each shard chooses its own symbolic
    /// logical length and header preconditions; bytes outside the logical
    /// length remain irrelevant to the proof.
    fn any_bytes() -> [u8; STREAM_LEN] {
        kani::any()
    }

    fn payload_len_of(bytes: &[u8; STREAM_LEN]) -> u32 {
        u32::from_le_bytes([bytes[12], bytes[13], bytes[14], bytes[15]])
    }

    fn magic_of(bytes: &[u8; STREAM_LEN]) -> u16 {
        u16::from_le_bytes([bytes[0], bytes[1]])
    }

    fn seq_of(bytes: &[u8; STREAM_LEN]) -> u64 {
        u64::from_le_bytes([
            bytes[4], bytes[5], bytes[6], bytes[7], bytes[8], bytes[9], bytes[10], bytes[11],
        ])
    }

    fn crc_stored_at(bytes: &[u8; STREAM_LEN], pos: usize) -> u32 {
        u32::from_le_bytes([bytes[pos], bytes[pos + 1], bytes[pos + 2], bytes[pos + 3]])
    }

    fn frame_wire_len(payload_len: u32) -> u64 {
        u64::from(HEADER_LEN as u32) + u64::from(payload_len) + 4
    }

    /// 元の K-RJ-01 oracle。各 shard は同じ postcondition を証明し、
    /// 入力 class 別 harness は期待する `StopReason` も固定する。
    /// `STREAM_LEN` は最小 valid frame より 1 byte 小さいため、この
    /// 入力領域で正しい replay が record を返すことはない。
    fn assert_short_replay_contract_at<const LEN: usize>(
        bytes: &[u8; STREAM_LEN],
    ) -> ReplayOutcome {
        let input = &bytes[..LEN];
        let out = replay_journal(input);
        assert!(out.records.is_empty());
        assert!(out.prefix_len == 0);
        assert!(out.last_seq.is_none());
        assert!(out.prefix_len <= LEN);
        assert!((out.stop == StopReason::CleanEnd) == (out.prefix_len == LEN));
        for (i, rec) in out.records.iter().enumerate() {
            assert!(rec.seq == i as u64);
        }
        let again = replay_journal(&input[..out.prefix_len]);
        assert!(again.stop == StopReason::CleanEnd);
        assert!(again.records.is_empty());
        out
    }

    fn correct_magic_version(bytes: &[u8; STREAM_LEN]) {
        kani::assume(magic_of(bytes) == MAGIC);
        kani::assume(bytes[2] == VERSION);
    }

    fn assert_bad_magic_at<const LEN: usize>() {
        let bytes = any_bytes();
        kani::assume(magic_of(&bytes) != MAGIC);
        let out = assert_short_replay_contract_at::<LEN>(&bytes);
        assert!(out.stop == StopReason::BadMagic);
    }

    fn assert_bad_version_at<const LEN: usize>() {
        let bytes = any_bytes();
        kani::assume(magic_of(&bytes) == MAGIC);
        kani::assume(bytes[2] != VERSION);
        let out = assert_short_replay_contract_at::<LEN>(&bytes);
        assert!(out.stop == StopReason::BadVersion);
    }

    fn assert_payload_over_cap_at<const LEN: usize>() {
        let bytes = any_bytes();
        correct_magic_version(&bytes);
        kani::assume(payload_len_of(&bytes) > MAX_PAYLOAD);
        let out = assert_short_replay_contract_at::<LEN>(&bytes);
        assert!(out.stop == StopReason::BadLength);
    }

    /// K-RJ-01 shard: 空入力は prefix 全体が検証済みなので `CleanEnd`。
    #[kani::proof]
    #[kani::unwind(4)]
    fn replay_len00_clean_end_bounded() {
        let bytes = any_bytes();
        let out = assert_short_replay_contract_at::<0>(&bytes);
        assert!(out.stop == StopReason::CleanEnd);
    }

    /// K-RJ-01 shard: header 未満の最長入力は `TornTail`。1..=14 byte は
    /// 同じ header 不到達 class に属し、通常 proptest 側でも任意長を検査する。
    #[kani::proof]
    #[kani::unwind(4)]
    fn replay_len15_torn_header_bounded() {
        let bytes = any_bytes();
        let out = assert_short_replay_contract_at::<15>(&bytes);
        assert!(out.stop == StopReason::TornTail);
    }

    /// K-RJ-01 shard: header 完備直後の wrong magic。trailing byte を持つ
    /// 最大長側も別 shard で固定し、分類が後続 byte に依存しないことを検査する。
    #[kani::proof]
    #[kani::unwind(4)]
    fn replay_len16_bad_magic_bounded() {
        assert_bad_magic_at::<16>();
    }

    #[kani::proof]
    #[kani::unwind(4)]
    fn replay_len44_bad_magic_bounded() {
        assert_bad_magic_at::<44>();
    }

    /// K-RJ-01 shard: correct magic + unsupported version。
    #[kani::proof]
    #[kani::unwind(4)]
    fn replay_len16_bad_version_bounded() {
        assert_bad_version_at::<16>();
    }

    #[kani::proof]
    #[kani::unwind(4)]
    fn replay_len44_bad_version_bounded() {
        assert_bad_version_at::<44>();
    }

    /// K-RJ-01 shard: correct header で payload length が cap 超過。
    #[kani::proof]
    #[kani::unwind(4)]
    fn replay_len16_payload_over_cap_bounded() {
        assert_payload_over_cap_at::<16>();
    }

    #[kani::proof]
    #[kani::unwind(4)]
    fn replay_len44_payload_over_cap_bounded() {
        assert_payload_over_cap_at::<44>();
    }

    /// K-RJ-01 shard: header だけの入力。payload length が cap 内なら
    /// 最小 frame でも 20 byte 必要なので、必ず `TornTail`。
    #[kani::proof]
    #[kani::unwind(4)]
    fn replay_len16_torn_frame_bounded() {
        let bytes = any_bytes();
        correct_magic_version(&bytes);
        kani::assume(payload_len_of(&bytes) <= MAX_PAYLOAD);
        let out = assert_short_replay_contract_at::<16>(&bytes);
        assert!(out.stop == StopReason::TornTail);
    }

    /// K-RJ-01 shard: cap 内でも 24 byte を超える payload は 44 byte
    /// 入力に収まらない。frame 未到達側の大 payload class を固定長で検査する。
    #[kani::proof]
    #[kani::unwind(4)]
    fn replay_len44_torn_wide_payload_bounded() {
        let bytes = any_bytes();
        correct_magic_version(&bytes);
        let payload_len = payload_len_of(&bytes);
        kani::assume(payload_len > 24);
        kani::assume(payload_len <= MAX_PAYLOAD);
        let out = assert_short_replay_contract_at::<44>(&bytes);
        assert!(out.stop == StopReason::TornTail);
    }

    /// K-RJ-01 shard: zero-length payload の incomplete 境界（19 byte）。
    /// 20 byte で complete になる直前の長さを固定する。
    #[kani::proof]
    #[kani::unwind(4)]
    fn replay_len19_torn_payload00_boundary_bounded() {
        let bytes = any_bytes();
        correct_magic_version(&bytes);
        kani::assume(payload_len_of(&bytes) == 0);
        let out = assert_short_replay_contract_at::<19>(&bytes);
        assert!(out.stop == StopReason::TornTail);
    }

    /// K-RJ-01 shard: 44 byte 以下に収まる最大 payload の incomplete 境界
    /// （43 byte）。44 byte で complete になる直前の長さを固定する。
    #[kani::proof]
    #[kani::unwind(4)]
    fn replay_len43_torn_payload24_boundary_bounded() {
        let bytes = any_bytes();
        correct_magic_version(&bytes);
        kani::assume(payload_len_of(&bytes) == 24);
        let out = assert_short_replay_contract_at::<43>(&bytes);
        assert!(out.stop == StopReason::TornTail);
    }

    /// K-RJ-01 exact-length matrix: len 0..=44 を 1 harness ずつに分割し、
    /// 各 harness では byte 内容を完全に任意とする。入力長の union は元の
    /// ≤44 byte 任意入力領域を重複なく覆い、class ごとの入力絞り込みはない。
    #[kani::proof]
    #[kani::unwind(40)]
    fn replay_exact_len00_bounded() {
        let bytes = any_bytes();
        let _out = assert_short_replay_contract_at::<0>(&bytes);
    }

    #[kani::proof]
    #[kani::unwind(40)]
    fn replay_exact_len01_bounded() {
        let bytes = any_bytes();
        let _out = assert_short_replay_contract_at::<1>(&bytes);
    }

    #[kani::proof]
    #[kani::unwind(40)]
    fn replay_exact_len02_bounded() {
        let bytes = any_bytes();
        let _out = assert_short_replay_contract_at::<2>(&bytes);
    }

    #[kani::proof]
    #[kani::unwind(40)]
    fn replay_exact_len03_bounded() {
        let bytes = any_bytes();
        let _out = assert_short_replay_contract_at::<3>(&bytes);
    }

    #[kani::proof]
    #[kani::unwind(40)]
    fn replay_exact_len04_bounded() {
        let bytes = any_bytes();
        let _out = assert_short_replay_contract_at::<4>(&bytes);
    }

    #[kani::proof]
    #[kani::unwind(40)]
    fn replay_exact_len05_bounded() {
        let bytes = any_bytes();
        let _out = assert_short_replay_contract_at::<5>(&bytes);
    }

    #[kani::proof]
    #[kani::unwind(40)]
    fn replay_exact_len06_bounded() {
        let bytes = any_bytes();
        let _out = assert_short_replay_contract_at::<6>(&bytes);
    }

    #[kani::proof]
    #[kani::unwind(40)]
    fn replay_exact_len07_bounded() {
        let bytes = any_bytes();
        let _out = assert_short_replay_contract_at::<7>(&bytes);
    }

    #[kani::proof]
    #[kani::unwind(40)]
    fn replay_exact_len08_bounded() {
        let bytes = any_bytes();
        let _out = assert_short_replay_contract_at::<8>(&bytes);
    }

    #[kani::proof]
    #[kani::unwind(40)]
    fn replay_exact_len09_bounded() {
        let bytes = any_bytes();
        let _out = assert_short_replay_contract_at::<9>(&bytes);
    }

    #[kani::proof]
    #[kani::unwind(40)]
    fn replay_exact_len10_bounded() {
        let bytes = any_bytes();
        let _out = assert_short_replay_contract_at::<10>(&bytes);
    }

    #[kani::proof]
    #[kani::unwind(40)]
    fn replay_exact_len11_bounded() {
        let bytes = any_bytes();
        let _out = assert_short_replay_contract_at::<11>(&bytes);
    }

    #[kani::proof]
    #[kani::unwind(40)]
    fn replay_exact_len12_bounded() {
        let bytes = any_bytes();
        let _out = assert_short_replay_contract_at::<12>(&bytes);
    }

    #[kani::proof]
    #[kani::unwind(40)]
    fn replay_exact_len13_bounded() {
        let bytes = any_bytes();
        let _out = assert_short_replay_contract_at::<13>(&bytes);
    }

    #[kani::proof]
    #[kani::unwind(40)]
    fn replay_exact_len14_bounded() {
        let bytes = any_bytes();
        let _out = assert_short_replay_contract_at::<14>(&bytes);
    }

    #[kani::proof]
    #[kani::unwind(40)]
    fn replay_exact_len15_bounded() {
        let bytes = any_bytes();
        let _out = assert_short_replay_contract_at::<15>(&bytes);
    }

    #[kani::proof]
    #[kani::unwind(40)]
    fn replay_exact_len16_bounded() {
        let bytes = any_bytes();
        let _out = assert_short_replay_contract_at::<16>(&bytes);
    }

    #[kani::proof]
    #[kani::unwind(40)]
    fn replay_exact_len17_bounded() {
        let bytes = any_bytes();
        let _out = assert_short_replay_contract_at::<17>(&bytes);
    }

    #[kani::proof]
    #[kani::unwind(40)]
    fn replay_exact_len18_bounded() {
        let bytes = any_bytes();
        let _out = assert_short_replay_contract_at::<18>(&bytes);
    }

    #[kani::proof]
    #[kani::unwind(40)]
    fn replay_exact_len19_bounded() {
        let bytes = any_bytes();
        let _out = assert_short_replay_contract_at::<19>(&bytes);
    }

    #[kani::proof]
    #[kani::unwind(40)]
    fn replay_exact_len20_bounded() {
        let bytes = any_bytes();
        let _out = assert_short_replay_contract_at::<20>(&bytes);
    }

    #[kani::proof]
    #[kani::unwind(40)]
    fn replay_exact_len21_bounded() {
        let bytes = any_bytes();
        let _out = assert_short_replay_contract_at::<21>(&bytes);
    }

    #[kani::proof]
    #[kani::unwind(40)]
    fn replay_exact_len22_bounded() {
        let bytes = any_bytes();
        let _out = assert_short_replay_contract_at::<22>(&bytes);
    }

    #[kani::proof]
    #[kani::unwind(40)]
    fn replay_exact_len23_bounded() {
        let bytes = any_bytes();
        let _out = assert_short_replay_contract_at::<23>(&bytes);
    }

    #[kani::proof]
    #[kani::unwind(40)]
    fn replay_exact_len24_bounded() {
        let bytes = any_bytes();
        let _out = assert_short_replay_contract_at::<24>(&bytes);
    }

    #[kani::proof]
    #[kani::unwind(40)]
    fn replay_exact_len25_bounded() {
        let bytes = any_bytes();
        let _out = assert_short_replay_contract_at::<25>(&bytes);
    }

    #[kani::proof]
    #[kani::unwind(40)]
    fn replay_exact_len26_bounded() {
        let bytes = any_bytes();
        let _out = assert_short_replay_contract_at::<26>(&bytes);
    }

    #[kani::proof]
    #[kani::unwind(40)]
    fn replay_exact_len27_bounded() {
        let bytes = any_bytes();
        let _out = assert_short_replay_contract_at::<27>(&bytes);
    }

    #[kani::proof]
    #[kani::unwind(40)]
    fn replay_exact_len28_bounded() {
        let bytes = any_bytes();
        let _out = assert_short_replay_contract_at::<28>(&bytes);
    }

    #[kani::proof]
    #[kani::unwind(40)]
    fn replay_exact_len29_bounded() {
        let bytes = any_bytes();
        let _out = assert_short_replay_contract_at::<29>(&bytes);
    }

    #[kani::proof]
    #[kani::unwind(40)]
    fn replay_exact_len30_bounded() {
        let bytes = any_bytes();
        let _out = assert_short_replay_contract_at::<30>(&bytes);
    }

    #[kani::proof]
    #[kani::unwind(40)]
    fn replay_exact_len31_bounded() {
        let bytes = any_bytes();
        let _out = assert_short_replay_contract_at::<31>(&bytes);
    }

    #[kani::proof]
    #[kani::unwind(40)]
    fn replay_exact_len32_bounded() {
        let bytes = any_bytes();
        let _out = assert_short_replay_contract_at::<32>(&bytes);
    }

    #[kani::proof]
    #[kani::unwind(40)]
    fn replay_exact_len33_bounded() {
        let bytes = any_bytes();
        let _out = assert_short_replay_contract_at::<33>(&bytes);
    }

    #[kani::proof]
    #[kani::unwind(40)]
    fn replay_exact_len34_bounded() {
        let bytes = any_bytes();
        let _out = assert_short_replay_contract_at::<34>(&bytes);
    }

    #[kani::proof]
    #[kani::unwind(40)]
    fn replay_exact_len35_bounded() {
        let bytes = any_bytes();
        let _out = assert_short_replay_contract_at::<35>(&bytes);
    }

    #[kani::proof]
    #[kani::unwind(40)]
    fn replay_exact_len36_bounded() {
        let bytes = any_bytes();
        let _out = assert_short_replay_contract_at::<36>(&bytes);
    }

    #[kani::proof]
    #[kani::unwind(40)]
    fn replay_exact_len37_bounded() {
        let bytes = any_bytes();
        let _out = assert_short_replay_contract_at::<37>(&bytes);
    }

    #[kani::proof]
    #[kani::unwind(40)]
    fn replay_exact_len38_bounded() {
        let bytes = any_bytes();
        let _out = assert_short_replay_contract_at::<38>(&bytes);
    }

    #[kani::proof]
    #[kani::unwind(40)]
    fn replay_exact_len39_bounded() {
        let bytes = any_bytes();
        let _out = assert_short_replay_contract_at::<39>(&bytes);
    }

    #[kani::proof]
    #[kani::unwind(40)]
    fn replay_exact_len40_bounded() {
        let bytes = any_bytes();
        let _out = assert_short_replay_contract_at::<40>(&bytes);
    }

    #[kani::proof]
    #[kani::unwind(40)]
    fn replay_exact_len41_bounded() {
        let bytes = any_bytes();
        let _out = assert_short_replay_contract_at::<41>(&bytes);
    }

    #[kani::proof]
    #[kani::unwind(40)]
    fn replay_exact_len42_bounded() {
        let bytes = any_bytes();
        let _out = assert_short_replay_contract_at::<42>(&bytes);
    }

    #[kani::proof]
    #[kani::unwind(40)]
    fn replay_exact_len43_bounded() {
        let bytes = any_bytes();
        let _out = assert_short_replay_contract_at::<43>(&bytes);
    }

    #[kani::proof]
    #[kani::unwind(40)]
    fn replay_exact_len44_bounded() {
        let bytes = any_bytes();
        let _out = assert_short_replay_contract_at::<44>(&bytes);
    }

    /// K-RJ-01 shard: 入力長 44・complete frame・payload 長は 0..=24 の
    /// 全値に symbolic。CRC 結果、kind、seq、payload byte、trailing byte は
    /// 制約しない。valid record はこの領域に存在しないため、結果集合は
    /// `BadChecksum` / `SequenceGap` / `BadLength` に閉じる。
    #[kani::proof]
    #[kani::unwind(40)]
    fn replay_len44_complete_frame_bounded() {
        let bytes = any_bytes();
        correct_magic_version(&bytes);
        let payload_len = payload_len_of(&bytes);
        kani::assume(payload_len <= MAX_PAYLOAD);
        kani::assume(frame_wire_len(payload_len) <= STREAM_LEN as u64);
        let out = assert_short_replay_contract_at::<44>(&bytes);
        assert!(matches!(
            out.stop,
            StopReason::BadChecksum | StopReason::SequenceGap | StopReason::BadLength
        ));
    }

    /// K-RJ-01 shard: zero-length payload の complete frame。CRC が正しく
    /// seq 0でも payload shape が不正なので `BadLength`、seq 非零では
    /// `SequenceGap`、CRC 不一致では `BadChecksum` となる closed set を検査する。
    #[kani::proof]
    #[kani::unwind(24)]
    fn replay_len44_complete_payload00_bounded() {
        let bytes = any_bytes();
        correct_magic_version(&bytes);
        kani::assume(payload_len_of(&bytes) == 0);
        let out = assert_short_replay_contract_at::<44>(&bytes);
        let expected_crc = crc32(&bytes[2..HEADER_LEN]);
        let stored_crc = crc_stored_at(&bytes, HEADER_LEN);
        if expected_crc != stored_crc {
            assert!(out.stop == StopReason::BadChecksum);
        } else if seq_of(&bytes) != 0 {
            assert!(out.stop == StopReason::SequenceGap);
        } else {
            assert!(out.stop == StopReason::BadLength);
        }
    }

    /// K-RJ-01 shard: 44 byte 以下に収まる最大 payload（24 byte）の
    /// complete frame。CRC 入力長が最大の worst-size shard。
    #[kani::proof]
    #[kani::unwind(40)]
    fn replay_len44_complete_payload24_bounded() {
        let bytes = any_bytes();
        correct_magic_version(&bytes);
        kani::assume(payload_len_of(&bytes) == 24);
        let out = assert_short_replay_contract_at::<44>(&bytes);
        assert!(matches!(
            out.stop,
            StopReason::BadChecksum | StopReason::SequenceGap | StopReason::BadLength
        ));
    }

    /// `encode_record` → `replay_journal` is the identity for the two
    /// fixed-size record kinds (Checkpoint, Finalize) over symbolic
    /// fields. The Chunk path (`Vec<JournalSpan>` grow) is excluded —
    /// a symbolic span count forces CBMC through `Vec` allocation on a
    /// symbolic bound; it is covered by the proptest suite and the
    /// concrete cap-boundary tests instead. The two harnesses partition
    /// the original kind choice without dropping either kind.
    fn assert_encode_replay_roundtrip(payload: RecordPayload) {
        let Some(frame) = encode_record(0, &payload) else {
            unreachable!("in-cap payload must encode")
        };
        let out = replay_journal(&frame);
        assert!(out.stop == StopReason::CleanEnd);
        assert!(out.records.len() == 1);
        assert!(out.records[0].seq == 0);
        assert!(out.records[0].payload == payload);
    }

    #[kani::proof]
    #[kani::unwind(64)]
    fn encode_replay_roundtrip_checkpoint_bounded() {
        assert_encode_replay_roundtrip(RecordPayload::Checkpoint(CheckpointRecord {
            checkpoint_index: kani::any(),
            media_len: kani::any(),
            source_frames: kani::any(),
            digest_fold: kani::any(),
            chunk_records: kani::any(),
        }));
    }

    #[kani::proof]
    #[kani::unwind(64)]
    fn encode_replay_roundtrip_finalize_bounded() {
        assert_encode_replay_roundtrip(RecordPayload::Finalize(FinalizeRecord {
            media_len: kani::any(),
            source_frames: kani::any(),
            digest_fold: kani::any(),
            outcome: if kani::any() {
                FinalizeOutcome::Partial
            } else {
                FinalizeOutcome::Complete
            },
        }));
    }

    /// Incremental `Crc32` equals one-shot `crc32` at every split
    /// point of a bounded input.
    #[kani::proof]
    #[kani::unwind(24)]
    fn crc32_split_equivalence_bounded() {
        let bytes: [u8; 16] = kani::any();
        let split: usize = kani::any();
        kani::assume(split <= 16);
        let mut c = Crc32::new();
        c.update(&bytes[..split]);
        c.update(&bytes[split..]);
        assert!(c.finish() == crc32(&bytes));
    }

    /// The session state machine is verified exhaustively: all 16
    /// concrete (from, to) pairs — `legal_transition` agrees with
    /// `require_transition`, legality holds exactly on the three
    /// forward edges, and the acceptance gates hold exactly on their
    /// documented state sets.
    #[kani::proof]
    #[kani::unwind(8)]
    fn session_transitions_exhaustive() {
        let states = [
            SessionState::Created,
            SessionState::Open,
            SessionState::Closed,
            SessionState::Finalized,
        ];
        for &from in &states {
            for &to in &states {
                let legal = legal_transition(from, to);
                assert!(legal == require_transition(from, to).is_ok());
                let forward_edge = matches!(
                    (from, to),
                    (SessionState::Created, SessionState::Open)
                        | (SessionState::Open, SessionState::Closed)
                        | (SessionState::Closed, SessionState::Finalized)
                );
                assert!(legal == forward_edge);
            }
            assert!(accepts_registration(from) == (from == SessionState::Open));
            assert!(
                accepts_take_verification(from)
                    == matches!(from, SessionState::Open | SessionState::Closed)
            );
        }
    }
}
