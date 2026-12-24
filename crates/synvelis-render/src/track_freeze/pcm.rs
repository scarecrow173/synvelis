//! Freeze-only exact PCM windows. Ordinary export and looping retain their
//! existing preparation policies; no seek padding is admissible here.

use std::collections::BTreeMap;
use std::io::Cursor;
use std::sync::Arc;

use ruviform_audio_core::AudioFormat;
use ruviform_exec::CancellationToken;
use ruviform_media_core::{StreamKind, TimeBase, TimestampProvenance};
use ruviform_media_io::{CodecId, ContainerFormat, DecodeMode, Demuxer, Frame};
use ruviform_media_reader::{SourceFrame, SourceReader};
use synvelis_player::blob::{BlobSnapshotError, read_blob_snapshot};
use synvelis_player::error::ResolveError;
use synvelis_player::lowering::ClipWindow;
use synvelis_project::SourceId;
use synvelis_project::freeze_wav::FREEZE_WAV_MAX_FRAMES;
use synvelis_project::snapshot::ContentDigest;
use synvelis_project::track_freeze::{FREEZE_SOURCE_MAX_BYTES, FREEZE_SOURCE_TOTAL_MAX_BYTES};

use super::FreezeIntent;
use super::artifact::{FreezeStageError, cancellable, source_error};

fn corrupt(detail: &str) -> ResolveError {
    ResolveError::Corrupt {
        detail: detail.into(),
    }
}

fn checkpoint(cancel: &CancellationToken) -> Result<(), ResolveError> {
    if cancel.is_cancelled() {
        Err(ResolveError::Cancelled)
    } else {
        Ok(())
    }
}

/// Decode the full selected interval from the reader the resolver already
/// verified, never an alternate path. Keep packet timestamps visible:
/// a planar pull can concatenate source blocks across a discontinuity.
pub(super) fn exact_window(
    reader: &mut SourceReader<'_>,
    format: AudioFormat,
    window: ClipWindow,
    cancel: &CancellationToken,
) -> Result<Vec<Vec<f32>>, ResolveError> {
    checkpoint(cancel)?;
    if !matches!(format.layout.channels(), 1 | 2)
        || reader.metadata().canonical != format
        || window.source_len == 0
        || window.source_len != window.engine_len
        || window.source_len > FREEZE_WAV_MAX_FRAMES
        || window.source_start.checked_add(window.source_len).is_none()
    {
        return Err(corrupt("invalid exact freeze window or geometry"));
    }

    let rate_base = TimeBase::sample_rate(format.sample_rate.get())
        .map_err(|_| corrupt("invalid freeze rate"))?;
    // Freeze V1 accepts a PCM WAV sample clock, not container ticks that
    // would be rounded by SourceReader before the returned frame is examined.
    if reader.metadata().stream.stream.time_base.get().copied() != Some(rate_base) {
        return Err(corrupt("freeze source is not on an exact PCM sample clock"));
    }
    let want =
        usize::try_from(window.source_len).map_err(|_| corrupt("freeze window too large"))?;
    let channels = usize::try_from(format.layout.channels())
        .map_err(|_| corrupt("freeze channel count invalid"))?;
    let target = SourceFrame(window.source_start);
    let receipt = reader
        .seek_source_frame(target)
        .map_err(|_| corrupt("freeze source seek failed"))?;
    if reader.position() != target || receipt.landed.0 > target.0 {
        return Err(corrupt("freeze source seek landed after exact position"));
    }
    if receipt.landing_provenance == TimestampProvenance::Estimated
        || reader.position_provenance() == TimestampProvenance::Estimated
    {
        return Err(corrupt("freeze source seek had no exact timestamp anchor"));
    }

    let mut collected = vec![Vec::with_capacity(want); channels];
    let mut written = 0usize;
    while written < want {
        checkpoint(cancel)?;
        let Some(Frame::Audio(frame)) = reader
            .next_frame()
            .map_err(|_| corrupt("freeze source decode failed"))?
        else {
            return Err(corrupt("freeze source ended before the pinned interval"));
        };
        let actual_start = frame
            .pts()
            .time
            .convert_exact(rate_base)
            .and_then(|t| u64::try_from(t.value()).ok());
        let expected_start = window.source_start
            + u64::try_from(written).map_err(|_| corrupt("freeze frame cursor overflow"))?;
        if frame.pts().provenance == TimestampProvenance::Estimated
            || actual_start != Some(expected_start)
        {
            return Err(corrupt("freeze source block is discontinuous or estimated"));
        }
        let buffer = frame.buffer();
        if buffer.channels() != channels
            || buffer.sample_rate() != format.sample_rate
            || buffer.frames() == 0
        {
            return Err(corrupt("freeze source buffer shape changed"));
        }
        let take = buffer.frames().min(want - written);
        for (index, output) in collected.iter_mut().enumerate() {
            let input = buffer
                .channel(index)
                .and_then(|plane| plane.get(..take))
                .ok_or_else(|| corrupt("freeze source plane is missing"))?;
            if !input.iter().all(|value| value.is_finite()) {
                return Err(corrupt("freeze source contains non-finite PCM"));
            }
            output.extend_from_slice(input);
        }
        written += take;
    }
    checkpoint(cancel)?;
    Ok(collected)
}

pub(super) struct CapturedSource {
    bytes: Arc<[u8]>,
    pub(super) digest: ContentDigest,
}

impl CapturedSource {
    pub(super) fn reader(
        &self,
        source: SourceId,
    ) -> Result<SourceReader<'static>, FreezeStageError> {
        let failed = |error: ruviform_media_io::Error| {
            source_error(
                source,
                ResolveError::Corrupt {
                    detail: error.to_string(),
                },
            )
        };
        let demuxer = ruviform_io_symphonia::open_demuxer(Cursor::new(Arc::clone(&self.bytes)))
            .map_err(failed)?;
        let [stream] = demuxer.streams() else {
            return Err(FreezeStageError::Integrity);
        };
        if demuxer.container().format != ContainerFormat::Wav
            || stream.stream.kind != StreamKind::Audio
            || stream.codec.codec != CodecId::Pcm
        {
            return Err(source_error(
                source,
                ResolveError::UnsupportedCodec {
                    source_id: source,
                    detail: "freeze V1 needs one PCM WAV stream".into(),
                },
            ));
        }
        let stream = stream.stream.id;
        SourceReader::open(Box::new(demuxer), stream, DecodeMode::Canonical).map_err(failed)
    }
}

pub(super) fn capture_sources(
    intent: &FreezeIntent,
    cancel: &CancellationToken,
) -> Result<BTreeMap<SourceId, CapturedSource>, FreezeStageError> {
    let mut remaining = FREEZE_SOURCE_TOTAL_MAX_BYTES;
    let mut captured = BTreeMap::new();
    for &id in intent.sources.keys() {
        let source = capture(intent, id, remaining.min(FREEZE_SOURCE_MAX_BYTES), cancel)?;
        remaining = remaining
            .checked_sub(source.bytes.len())
            .ok_or(FreezeStageError::Budget)?;
        captured.insert(id, source);
    }
    Ok(captured)
}

pub(super) fn capture_source(
    intent: &FreezeIntent,
    id: SourceId,
    cancel: &CancellationToken,
) -> Result<CapturedSource, FreezeStageError> {
    capture(intent, id, FREEZE_SOURCE_MAX_BYTES, cancel)
}

fn capture(
    intent: &FreezeIntent,
    id: SourceId,
    cap: usize,
    cancel: &CancellationToken,
) -> Result<CapturedSource, FreezeStageError> {
    cancellable(cancel)?;
    let pin = intent.sources.get(&id).ok_or(FreezeStageError::Integrity)?;
    let (bytes, digest) =
        read_blob_snapshot(&intent.snapshot.media_root, &pin.digest, cap, &|| {
            cancel.is_cancelled()
        })
        .map_err(|error| match error {
            BlobSnapshotError::Budget => FreezeStageError::Budget,
            BlobSnapshotError::Resolve(error) => source_error(id, error),
        })?;
    Ok(CapturedSource {
        bytes: Arc::from(bytes),
        digest,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ruviform_io_symphonia::{SymphoniaDemuxer, open_demuxer};
    use ruviform_media_core::{Fact, MediaTime, StreamId};
    use ruviform_media_io::{BackendInfo, ContainerInfo, Decoder, Packet};
    use synvelis_player::fixture::{fixture_sample_f32, wav_pcm16};

    /// Genuine finite WAV bytes and real demux/decode; only the test file's
    /// observed packet timestamp is moved to exercise the legal late
    /// landing contract. No production adapter fakes a timestamp.
    struct LaterTimestamp(SymphoniaDemuxer, usize, usize);

    impl Demuxer for LaterTimestamp {
        fn container(&self) -> &ContainerInfo {
            self.0.container()
        }

        fn backend_info(&self) -> BackendInfo {
            self.0.backend_info()
        }

        fn streams(&self) -> &[ruviform_media_io::StreamInfo] {
            self.0.streams()
        }

        fn read_packet(&mut self) -> ruviform_media_io::Result<Option<Packet>> {
            let packet = self.0.read_packet()?;
            Ok(packet.map(|mut p| {
                if self.2 >= self.1 {
                    let pts = p.pts.as_mut().expect("real WAV packet needs an anchor");
                    pts.ticks = pts.ticks.checked_add(3).unwrap();
                }
                self.2 += 1;
                p
            }))
        }

        fn seek(&mut self, position: MediaTime) -> ruviform_media_io::Result<()> {
            self.0.seek(position)?;
            self.2 = 0;
            Ok(())
        }

        fn seekable(&self) -> Fact<()> {
            self.0.seekable()
        }

        fn make_decoder(
            &self,
            id: StreamId,
            mode: DecodeMode,
        ) -> ruviform_media_io::Result<Box<dyn Decoder>> {
            Demuxer::make_decoder(&self.0, id, mode)
        }
    }

    #[test]
    fn ordinary_export_counts_late_wav_padding_as_frames_but_freeze_refuses() {
        let demux = open_demuxer(Cursor::new(wav_pcm16(2, 48_000, 16))).unwrap();
        let stream = demux.streams()[0].stream.id;
        let mut reader = SourceReader::open(
            Box::new(LaterTimestamp(demux, 0, 0)),
            stream,
            DecodeMode::Canonical,
        )
        .unwrap();
        let format = reader.metadata().canonical;
        let receipt = reader.seek_source_frame(SourceFrame(0)).unwrap();
        assert_eq!(receipt.landed, SourceFrame(3), "fixture must land late");

        let window = ClipWindow {
            engine_start: 0,
            engine_len: 8,
            source_start: 0,
            source_len: 8,
        };
        let cancel = CancellationToken::new();
        let old =
            crate::prepare::decode_window(&mut reader, format, window, 0..8, &cancel).unwrap();
        assert_eq!(old.frames, 8);
        for (channel, plane) in old.planes[..2].iter().enumerate() {
            assert_eq!(&plane[..3], &[0.0; 3]);
            for (offset, actual) in plane[3..8].iter().enumerate() {
                let expected = fixture_sample_f32(channel, offset);
                assert_eq!(actual.to_bits(), expected.to_bits());
            }
        }
        assert!(matches!(
            exact_window(&mut reader, format, window, &cancel),
            Err(ResolveError::Corrupt { detail }) if detail == "freeze source seek landed after exact position"
        ));
    }

    #[test]
    fn unshifted_wav_reads_exact_nonzero_offset_and_refuses_short_decode() {
        let demux = open_demuxer(Cursor::new(wav_pcm16(2, 48_000, 16))).unwrap();
        let stream = demux.streams()[0].stream.id;
        let mut reader =
            SourceReader::open(Box::new(demux), stream, DecodeMode::Canonical).unwrap();
        let format = reader.metadata().canonical;
        let window = ClipWindow {
            engine_start: 12,
            engine_len: 8,
            source_start: 7,
            source_len: 8,
        };
        let cancel = CancellationToken::new();
        let pcm = exact_window(&mut reader, format, window, &cancel).unwrap();
        for (channel, plane) in pcm.iter().enumerate() {
            assert_eq!(plane.len(), 8);
            for (index, sample) in plane.iter().enumerate() {
                assert_eq!(
                    sample.to_bits(),
                    fixture_sample_f32(channel, index + 7).to_bits()
                );
            }
        }
        let short = ClipWindow {
            engine_len: 12,
            source_len: 12,
            ..window
        };
        assert!(matches!(
            exact_window(&mut reader, format, short, &cancel),
            Err(ResolveError::Corrupt { detail }) if detail == "freeze source ended before the pinned interval"
        ));
    }

    #[test]
    fn exact_decoder_rejects_timestamp_gap_between_real_wav_packets() {
        let bytes = wav_pcm16(2, 48_000, 8_192);
        let mut probe = open_demuxer(Cursor::new(bytes.as_slice().to_vec())).unwrap();
        let first = probe.read_packet().unwrap().unwrap();
        let next = probe.read_packet().unwrap().unwrap();
        let first_frames = first.duration.unwrap();
        assert!(first_frames > 0 && first_frames < 8_192);
        assert_eq!(
            u64::try_from(next.pts.unwrap().ticks).unwrap(),
            first_frames
        );

        let demux = open_demuxer(Cursor::new(bytes)).unwrap();
        let stream = demux.streams()[0].stream.id;
        let mut reader = SourceReader::open(
            Box::new(LaterTimestamp(demux, 1, 0)),
            stream,
            DecodeMode::Canonical,
        )
        .unwrap();
        let format = reader.metadata().canonical;
        let window = ClipWindow {
            engine_start: 0,
            engine_len: first_frames + 1,
            source_start: 0,
            source_len: first_frames + 1,
        };
        assert!(matches!(
            exact_window(&mut reader, format, window, &CancellationToken::new()),
            Err(ResolveError::Corrupt { detail }) if detail == "freeze source block is discontinuous or estimated"
        ));
    }
}
