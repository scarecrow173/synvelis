//! Staging journal: 追記専用の binary framed record。
//!
//! Layout（全て little-endian）:
//! ```text
//! +0   u16  magic = 0x4A52 ("JR")
//! +2   u8   version = 1
//! +3   u8   kind  (1=Chunk, 2=Checkpoint, 3=Finalize)
//! +4   u64  seq   （stream 内で 0 から連番）
//! +12  u32  payload_len
//! +16  [payload_len bytes payload]
//! +..  u32  crc32  （magic を除く header+payload、offset 2..crc-1）
//! ```
//!
//! Replay は header 不完全・magic/version 不整合・長さ不正・crc 不一致・
//! seq 欠番/逆転のいずれかで停止し、それまでを検証可能 prefix として
//! 返す。破損以降の byte は削除・切詰めしない（保護・報告のみ）。

use crate::crc32::{crc32, crc32_small};

/// record magic（"JR"）。
pub const MAGIC: u16 = 0x4A52;
/// 現行 format version。
pub const VERSION: u8 = 1;
/// 固定 header 長（byte）。
pub const HEADER_LEN: usize = 16;
/// payload 上限（chunk record の span 列は有界。これを超える record は
/// 破損として扱う）。
pub const MAX_PAYLOAD: u32 = 1 << 20;

const KIND_CHUNK: u8 = 1;
const KIND_CHECKPOINT: u8 = 2;
const KIND_FINALIZE: u8 = 3;
const CHECKPOINT_PAYLOAD_LEN: usize = 36;
const FINALIZE_PAYLOAD_LEN: usize = 25;
const MIN_VALID_FRAME_WIRE_LEN: usize = HEADER_LEN + FINALIZE_PAYLOAD_LEN + 4;
const MAX_FIXED_FRAME_WIRE_LEN: usize = HEADER_LEN + CHECKPOINT_PAYLOAD_LEN + 4;

/// replay の停止理由。
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum StopReason {
    /// 末尾まで全 record が intact。
    CleanEnd,
    /// header/payload が byte 途中で切れた（torn tail）。
    TornTail,
    /// magic が一致しない。
    BadMagic,
    /// version が未対応。
    BadVersion,
    /// `payload_len` が上限超過または残り不足。
    BadLength,
    /// crc32 不一致。
    BadChecksum,
    /// seq が期待値と一致しない（欠番・逆転・重複）。
    SequenceGap,
}

/// Finalize record の outcome。
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum FinalizeOutcome {
    /// 全 source が frontier に含まれる完全録音。
    Complete,
    /// 途中で失敗した stream の verified prefix。
    Partial,
}

impl FinalizeOutcome {
    fn to_u8(self) -> u8 {
        match self {
            Self::Complete => 0,
            Self::Partial => 1,
        }
    }

    fn from_u8(v: u8) -> Option<Self> {
        match v {
            0 => Some(Self::Complete),
            1 => Some(Self::Partial),
            _ => None,
        }
    }
}

/// journal に記録される 1 保存区間（`CaptureSpan` の永続形）。
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct JournalSpan {
    /// Loop pass 番号。
    pub pass_index: u32,
    /// 区間先頭の session frame。
    pub session_start: i64,
    /// 区間長（frame）。
    pub frame_count: u32,
    /// 区間先頭の source frame。
    pub source_start: i64,
    /// 区間先頭の project tick。
    pub project_in: i64,
    /// 区間終端（exclusive）の project tick。
    pub project_out: i64,
    /// media file 内の byte offset（self-describing）。
    pub media_offset: u64,
}

/// kind=1: 1 chunk の書込み記録。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChunkRecord {
    /// pool スロット番号（診断用）。
    pub chunk_id: u32,
    /// block 先頭の device input frame。
    pub first_input_frame: u64,
    /// block 先頭の session frame。
    pub session_start: i64,
    /// block の frame 数。
    pub block_frames: u32,
    /// 保存 frame 総数（= `sum(spans.frame_count)`）。
    pub stored_frames: u32,
    /// media への書込み byte 範囲。
    pub media_offset: u64,
    /// media への書込み byte 長。
    pub media_len: u64,
    /// 書込み byte 列全体の CRC32。
    pub pcm_crc32: u32,
    /// この record 時点の digest fold 状態。
    pub digest_fold: u64,
    /// 保存区間列。
    pub spans: Vec<JournalSpan>,
}

/// kind=2: media+journal sync 済みの durable frontier 宣言。
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct CheckpointRecord {
    /// checkpoint 番号（stream 内で連番）。
    pub checkpoint_index: u64,
    /// sync した media byte 長。
    pub media_len: u64,
    /// sync した source frame 総数。
    pub source_frames: u64,
    /// この時点の digest fold 状態。
    pub digest_fold: u64,
    /// この checkpoint までに発行した chunk record 数。
    pub chunk_records: u32,
}

/// kind=3: finalize 実行の記録。
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct FinalizeRecord {
    /// 確定した media byte 長（durable frontier）。
    pub media_len: u64,
    /// 確定した source frame 総数。
    pub source_frames: u64,
    /// 確定した digest fold。
    pub digest_fold: u64,
    /// complete/partial。
    pub outcome: FinalizeOutcome,
}

/// record payload。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RecordPayload {
    /// chunk 書込み。
    Chunk(ChunkRecord),
    /// checkpoint。
    Checkpoint(CheckpointRecord),
    /// finalize。
    Finalize(FinalizeRecord),
}

/// 1 record（header の seq + payload）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JournalRecord {
    /// stream 内連番（0 起点）。
    pub seq: u64,
    /// payload。
    pub payload: RecordPayload,
}

// ---- encode helpers ----

fn put_u16(buf: &mut Vec<u8>, v: u16) {
    buf.extend_from_slice(&v.to_le_bytes());
}
fn put_u32(buf: &mut Vec<u8>, v: u32) {
    buf.extend_from_slice(&v.to_le_bytes());
}
fn put_u64(buf: &mut Vec<u8>, v: u64) {
    buf.extend_from_slice(&v.to_le_bytes());
}
fn put_i64(buf: &mut Vec<u8>, v: i64) {
    buf.extend_from_slice(&v.to_le_bytes());
}

// ---- decode helpers ----

fn read_u16_at(buf: &[u8], pos: usize) -> u16 {
    u16::from_le_bytes([buf[pos], buf[pos + 1]])
}

fn read_u32_at(buf: &[u8], pos: usize) -> u32 {
    u32::from_le_bytes([buf[pos], buf[pos + 1], buf[pos + 2], buf[pos + 3]])
}

fn read_u64_at(buf: &[u8], pos: usize) -> u64 {
    u64::from_le_bytes([
        buf[pos],
        buf[pos + 1],
        buf[pos + 2],
        buf[pos + 3],
        buf[pos + 4],
        buf[pos + 5],
        buf[pos + 6],
        buf[pos + 7],
    ])
}

fn read_i64_at(buf: &[u8], pos: usize) -> i64 {
    read_u64_at(buf, pos).cast_signed()
}

fn write_u16_at(buf: &mut [u8], pos: usize, v: u16) {
    buf[pos..pos + 2].copy_from_slice(&v.to_le_bytes());
}

fn write_u32_at(buf: &mut [u8], pos: usize, v: u32) {
    buf[pos..pos + 4].copy_from_slice(&v.to_le_bytes());
}

fn write_u64_at(buf: &mut [u8], pos: usize, v: u64) {
    buf[pos..pos + 8].copy_from_slice(&v.to_le_bytes());
}

fn write_frame_header_at(buf: &mut [u8], kind: u8, seq: u64, payload_len: u32) {
    write_u16_at(buf, 0, MAGIC);
    buf[2] = VERSION;
    buf[3] = kind;
    write_u64_at(buf, 4, seq);
    write_u32_at(buf, 12, payload_len);
}

fn encode_chunk_payload(c: &ChunkRecord) -> Vec<u8> {
    let mut p = Vec::new();
    put_u32(&mut p, c.chunk_id);
    put_u64(&mut p, c.first_input_frame);
    put_i64(&mut p, c.session_start);
    put_u32(&mut p, c.block_frames);
    put_u32(&mut p, c.stored_frames);
    put_u16(&mut p, u16::try_from(c.spans.len()).unwrap_or(u16::MAX));
    put_u64(&mut p, c.media_offset);
    put_u64(&mut p, c.media_len);
    put_u32(&mut p, c.pcm_crc32);
    put_u64(&mut p, c.digest_fold);
    for s in &c.spans {
        put_u32(&mut p, s.pass_index);
        put_i64(&mut p, s.session_start);
        put_u32(&mut p, s.frame_count);
        put_i64(&mut p, s.source_start);
        put_i64(&mut p, s.project_in);
        put_i64(&mut p, s.project_out);
        put_u64(&mut p, s.media_offset);
    }
    p
}

fn encode_fixed_frame(seq: u64, payload: &RecordPayload) -> Option<Vec<u8>> {
    let mut frame = [0u8; MAX_FIXED_FRAME_WIRE_LEN];
    let (kind, payload_len) = match payload {
        RecordPayload::Checkpoint(c) => {
            write_u64_at(&mut frame, HEADER_LEN, c.checkpoint_index);
            write_u64_at(&mut frame, HEADER_LEN + 8, c.media_len);
            write_u64_at(&mut frame, HEADER_LEN + 16, c.source_frames);
            write_u64_at(&mut frame, HEADER_LEN + 24, c.digest_fold);
            write_u32_at(&mut frame, HEADER_LEN + 32, c.chunk_records);
            (KIND_CHECKPOINT, CHECKPOINT_PAYLOAD_LEN)
        }
        RecordPayload::Finalize(f) => {
            write_u64_at(&mut frame, HEADER_LEN, f.media_len);
            write_u64_at(&mut frame, HEADER_LEN + 8, f.source_frames);
            write_u64_at(&mut frame, HEADER_LEN + 16, f.digest_fold);
            frame[HEADER_LEN + 24] = f.outcome.to_u8();
            (KIND_FINALIZE, FINALIZE_PAYLOAD_LEN)
        }
        RecordPayload::Chunk(_) => return None,
    };
    let payload_len_u32 = u32::try_from(payload_len).ok()?;
    write_frame_header_at(&mut frame, kind, seq, payload_len_u32);
    let crc_input_end = HEADER_LEN + payload_len;
    let crc = crc32(&frame[2..crc_input_end]);
    write_u32_at(&mut frame, crc_input_end, crc);
    Some(frame[..crc_input_end + 4].to_vec())
}

fn encode_chunk_frame(seq: u64, c: &ChunkRecord) -> Option<Vec<u8>> {
    let body = encode_chunk_payload(c);
    let payload_len = u32::try_from(body.len()).ok()?;
    if payload_len > MAX_PAYLOAD {
        return None;
    }
    let mut out = Vec::with_capacity(HEADER_LEN + body.len() + 4);
    let mut header = [0u8; HEADER_LEN];
    write_frame_header_at(&mut header, KIND_CHUNK, seq, payload_len);
    out.extend_from_slice(&header);
    out.extend_from_slice(&body);
    let crc = crc32(&out[2..]);
    out.extend_from_slice(&crc.to_le_bytes());
    Some(out)
}

fn decode_payload(kind: u8, buf: &[u8]) -> Option<RecordPayload> {
    match kind {
        KIND_CHUNK => {
            const FIXED_LEN: usize = 58;
            const SPAN_LEN: usize = 48;
            if buf.len() < FIXED_LEN || !(buf.len() - FIXED_LEN).is_multiple_of(SPAN_LEN) {
                return None;
            }
            let span_count = (buf.len() - FIXED_LEN) / SPAN_LEN;
            if usize::from(read_u16_at(buf, 28)) != span_count {
                return None;
            }
            let chunk_id = read_u32_at(buf, 0);
            let first_input_frame = read_u64_at(buf, 4);
            let session_start = read_i64_at(buf, 12);
            let block_frames = read_u32_at(buf, 20);
            let stored_frames = read_u32_at(buf, 24);
            let media_offset = read_u64_at(buf, 30);
            let media_len = read_u64_at(buf, 38);
            let pcm_crc32 = read_u32_at(buf, 46);
            let digest_fold = read_u64_at(buf, 50);
            let mut spans = Vec::with_capacity(span_count);
            for i in 0..span_count {
                let base = FIXED_LEN + i * SPAN_LEN;
                spans.push(JournalSpan {
                    pass_index: read_u32_at(buf, base),
                    session_start: read_i64_at(buf, base + 4),
                    frame_count: read_u32_at(buf, base + 12),
                    source_start: read_i64_at(buf, base + 16),
                    project_in: read_i64_at(buf, base + 24),
                    project_out: read_i64_at(buf, base + 32),
                    media_offset: read_u64_at(buf, base + 40),
                });
            }
            Some(RecordPayload::Chunk(ChunkRecord {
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
            }))
        }
        KIND_CHECKPOINT => {
            if buf.len() != CHECKPOINT_PAYLOAD_LEN {
                return None;
            }
            Some(RecordPayload::Checkpoint(CheckpointRecord {
                checkpoint_index: read_u64_at(buf, 0),
                media_len: read_u64_at(buf, 8),
                source_frames: read_u64_at(buf, 16),
                digest_fold: read_u64_at(buf, 24),
                chunk_records: read_u32_at(buf, 32),
            }))
        }
        KIND_FINALIZE => {
            if buf.len() != FINALIZE_PAYLOAD_LEN {
                return None;
            }
            Some(RecordPayload::Finalize(FinalizeRecord {
                media_len: read_u64_at(buf, 0),
                source_frames: read_u64_at(buf, 8),
                digest_fold: read_u64_at(buf, 16),
                outcome: FinalizeOutcome::from_u8(buf[24])?,
            }))
        }
        _ => None,
    }
}

/// `seq`/`payload` から 1 record の byte 列を encode する。
/// `payload_len > MAX_PAYLOAD` なら `None`。
#[must_use]
pub fn encode_record(seq: u64, payload: &RecordPayload) -> Option<Vec<u8>> {
    match payload {
        RecordPayload::Chunk(c) => encode_chunk_frame(seq, c),
        RecordPayload::Checkpoint(_) | RecordPayload::Finalize(_) => {
            encode_fixed_frame(seq, payload)
        }
    }
}

/// replay の結果。
#[derive(Clone, Debug)]
pub struct ReplayOutcome {
    /// 検証可能 prefix の intact record。
    pub records: Vec<JournalRecord>,
    /// 検証可能 prefix の byte 長。
    pub prefix_len: usize,
    /// 停止理由。
    pub stop: StopReason,
    /// 最後の intact record の seq（0 record なら `None`）。
    pub last_seq: Option<u64>,
}

struct FramePrefix<'a> {
    kind: u8,
    seq: u64,
    record_end: usize,
    body: &'a [u8],
    crc_input: &'a [u8],
    crc_stored: u32,
}

fn parse_frame_prefix(bytes: &[u8], pos: usize) -> Result<FramePrefix<'_>, StopReason> {
    let Some(header) = bytes.get(pos..pos.saturating_add(HEADER_LEN)) else {
        return Err(if pos == bytes.len() {
            StopReason::CleanEnd
        } else {
            StopReason::TornTail
        });
    };
    let magic = read_u16_at(header, 0);
    if magic != MAGIC {
        return Err(StopReason::BadMagic);
    }
    let version = header[2];
    if version != VERSION {
        return Err(StopReason::BadVersion);
    }
    let kind = header[3];
    let seq = read_u64_at(header, 4);
    let payload_len = read_u32_at(header, 12);
    if payload_len > MAX_PAYLOAD {
        return Err(StopReason::BadLength);
    }
    let plen = usize::try_from(payload_len).unwrap_or(usize::MAX);
    let Some(record_end) = pos
        .checked_add(HEADER_LEN)
        .and_then(|v| v.checked_add(plen))
        .and_then(|v| v.checked_add(4))
    else {
        return Err(StopReason::BadLength);
    };
    if record_end > bytes.len() {
        return Err(StopReason::TornTail);
    }
    let body = &bytes[pos + HEADER_LEN..pos + HEADER_LEN + plen];
    let crc_field = &bytes[pos + HEADER_LEN + plen..record_end];
    let crc_stored = u32::from_le_bytes([crc_field[0], crc_field[1], crc_field[2], crc_field[3]]);
    let crc_input = &bytes[pos + 2..pos + HEADER_LEN + plen];
    Ok(FramePrefix {
        kind,
        seq,
        record_end,
        body,
        crc_input,
        crc_stored,
    })
}

// 最小 valid frame 未満の入力専用の先頭 frame parser。pos は常に 0 であり、
// complete frame が存在しても payload shape が必ず不正なので、後段の
// `decode_payload` を呼ばずに CRC/seq 分類までの最小情報だけを返す。
struct ShortFramePrefix<'a> {
    seq: u64,
    crc_input: &'a [u8],
    crc_stored: u32,
}

fn parse_short_frame_prefix(bytes: &[u8]) -> Result<ShortFramePrefix<'_>, StopReason> {
    if bytes.is_empty() {
        return Err(StopReason::CleanEnd);
    }
    if bytes.len() < HEADER_LEN {
        return Err(StopReason::TornTail);
    }
    if read_u16_at(bytes, 0) != MAGIC {
        return Err(StopReason::BadMagic);
    }
    if bytes[2] != VERSION {
        return Err(StopReason::BadVersion);
    }
    let seq = read_u64_at(bytes, 4);
    let payload_len = read_u32_at(bytes, 12);
    if payload_len > MAX_PAYLOAD {
        return Err(StopReason::BadLength);
    }
    let required_len = HEADER_LEN as u64 + u64::from(payload_len) + 4;
    if required_len > bytes.len() as u64 {
        return Err(StopReason::TornTail);
    }
    let plen = usize::try_from(payload_len).unwrap_or(usize::MAX);
    let record_end = HEADER_LEN + plen + 4;
    let crc_field = &bytes[HEADER_LEN + plen..record_end];
    Ok(ShortFramePrefix {
        seq,
        crc_input: &bytes[2..HEADER_LEN + plen],
        crc_stored: u32::from_le_bytes([crc_field[0], crc_field[1], crc_field[2], crc_field[3]]),
    })
}

fn replay_short_journal(bytes: &[u8]) -> ReplayOutcome {
    let stop = match parse_short_frame_prefix(bytes) {
        Err(stop) => stop,
        Ok(frame) => {
            if crc32_small(frame.crc_input) != frame.crc_stored {
                StopReason::BadChecksum
            } else if frame.seq != 0 {
                StopReason::SequenceGap
            } else {
                StopReason::BadLength
            }
        }
    };
    ReplayOutcome {
        last_seq: None,
        records: Vec::new(),
        prefix_len: 0,
        stop,
    }
}

fn replay_general_journal(bytes: &[u8]) -> ReplayOutcome {
    let mut pos = 0usize;
    let mut next_seq = 0u64;
    let mut records = Vec::new();
    let max_start_attempts = bytes.len() / MIN_VALID_FRAME_WIRE_LEN + 1;
    let stop = 'replay: {
        for _ in 0..max_start_attempts {
            let frame = match parse_frame_prefix(bytes, pos) {
                Ok(frame) => frame,
                Err(stop) => break 'replay stop,
            };
            if crc32(frame.crc_input) != frame.crc_stored {
                break 'replay StopReason::BadChecksum;
            }
            if frame.seq != next_seq {
                break 'replay StopReason::SequenceGap;
            }
            let Some(payload) = decode_payload(frame.kind, frame.body) else {
                break 'replay StopReason::BadLength;
            };
            records.push(JournalRecord {
                seq: frame.seq,
                payload,
            });
            next_seq = next_seq.saturating_add(1);
            pos = frame.record_end;
        }
        unreachable!("replay start-attempt cap must include the terminal classification")
    };
    ReplayOutcome {
        last_seq: records.last().map(|r| r.seq),
        records,
        prefix_len: pos,
        stop,
    }
}

/// `bytes` を先頭から replay し、最初の破損点で停止する。
/// `expected_first_seq` は通常 0（reopen 後の途中再開は将来拡張）。
#[must_use]
pub fn replay_journal(bytes: &[u8]) -> ReplayOutcome {
    if bytes.len() < MIN_VALID_FRAME_WIRE_LEN {
        replay_short_journal(bytes)
    } else {
        replay_general_journal(bytes)
    }
}

/// journal への追記器（seq 採番を管理）。
pub struct JournalAppender {
    next_seq: u64,
}

impl JournalAppender {
    /// seq 0 から開始。
    #[must_use]
    pub fn new() -> Self {
        Self { next_seq: 0 }
    }

    /// `next_seq` から再開（reopen 後の追記用）。
    #[must_use]
    pub fn resumed(next_seq: u64) -> Self {
        Self { next_seq }
    }

    /// 次に発行される seq。
    #[must_use]
    pub fn next_seq(&self) -> u64 {
        self.next_seq
    }

    /// `payload` を encode して返し、seq を進める。
    /// `payload_len > MAX_PAYLOAD` なら `None`（seq は進めない）。
    pub fn encode_next(&mut self, payload: &RecordPayload) -> Option<Vec<u8>> {
        let bytes = encode_record(self.next_seq, payload)?;
        self.next_seq = self.next_seq.saturating_add(1);
        Some(bytes)
    }
}

impl Default for JournalAppender {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chunk_record() -> RecordPayload {
        RecordPayload::Chunk(ChunkRecord {
            chunk_id: 3,
            first_input_frame: 1024,
            session_start: 96,
            block_frames: 48,
            stored_frames: 32,
            media_offset: 512,
            media_len: 256,
            pcm_crc32: 0xDEAD_BEEF,
            digest_fold: 0x1234_5678,
            spans: vec![
                JournalSpan {
                    pass_index: 0,
                    session_start: 96,
                    frame_count: 16,
                    source_start: 64,
                    project_in: 0,
                    project_out: 5120,
                    media_offset: 512,
                },
                JournalSpan {
                    pass_index: 1,
                    session_start: 112,
                    frame_count: 16,
                    source_start: 80,
                    project_in: 0,
                    project_out: 5120,
                    media_offset: 640,
                },
            ],
        })
    }

    #[test]
    fn roundtrip_all_kinds() {
        let mut ap = JournalAppender::new();
        let payloads = [
            chunk_record(),
            RecordPayload::Checkpoint(CheckpointRecord {
                checkpoint_index: 0,
                media_len: 256,
                source_frames: 32,
                digest_fold: 0x1234_5678,
                chunk_records: 1,
            }),
            RecordPayload::Finalize(FinalizeRecord {
                media_len: 256,
                source_frames: 32,
                digest_fold: 0x1234_5678,
                outcome: FinalizeOutcome::Partial,
            }),
        ];
        let mut file = Vec::new();
        for p in &payloads {
            file.extend_from_slice(&ap.encode_next(p).unwrap());
        }
        let out = replay_journal(&file);
        assert_eq!(out.stop, StopReason::CleanEnd);
        assert_eq!(out.records.len(), 3);
        assert_eq!(out.prefix_len, file.len());
        for (i, r) in out.records.iter().enumerate() {
            assert_eq!(r.seq, u64::try_from(i).unwrap());
            assert_eq!(&r.payload, &payloads[i]);
        }
    }

    #[test]
    fn torn_tail_detected() {
        let mut ap = JournalAppender::new();
        let mut file = ap.encode_next(&chunk_record()).unwrap();
        let partial = ap.encode_next(&chunk_record()).unwrap();
        let keep = partial.len() - 7;
        file.extend_from_slice(&partial[..keep]);
        let out = replay_journal(&file);
        assert_eq!(out.stop, StopReason::TornTail);
        assert_eq!(out.records.len(), 1);
    }

    #[test]
    fn bad_checksum_detected() {
        let mut ap = JournalAppender::new();
        let mut file = ap.encode_next(&chunk_record()).unwrap();
        let good = ap.encode_next(&chunk_record()).unwrap();
        file.extend_from_slice(&good);
        // 2 record 目の payload を反転。
        let pos = file.len() - good.len() + HEADER_LEN + 4;
        file[pos] ^= 0xFF;
        let out = replay_journal(&file);
        assert_eq!(out.stop, StopReason::BadChecksum);
        assert_eq!(out.records.len(), 1);
    }

    #[test]
    fn seq_gap_detected() {
        let mut file = encode_record(0, &chunk_record()).unwrap();
        file.extend_from_slice(&encode_record(2, &chunk_record()).unwrap());
        let out = replay_journal(&file);
        assert_eq!(out.stop, StopReason::SequenceGap);
        assert_eq!(out.records.len(), 1);
    }

    #[test]
    fn bad_magic_detected() {
        let mut file = encode_record(0, &chunk_record()).unwrap();
        file[0] = 0xFF;
        let out = replay_journal(&file);
        assert_eq!(out.stop, StopReason::BadMagic);
        assert_eq!(out.records.len(), 0);
    }

    #[test]
    fn empty_is_clean() {
        let out = replay_journal(&[]);
        assert_eq!(out.stop, StopReason::CleanEnd);
        assert_eq!(out.records.len(), 0);
    }
}
