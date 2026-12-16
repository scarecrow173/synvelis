use super::{Container, Delivery, DeliveryEvidence, DeliveryQuantization};
use crate::{VerifiedOutput, reopen_check};
use ruviform_audio::render::OutputFacts;
use ruviform_audio_core::SampleFormat;
use ruviform_io_file::SealedFile;
use ruviform_io_wav::{BextTiming, Rf64PcmReader, parse_bext_timing};
use ruviform_media_core::Fact;
use ruviform_media_io::{Error, ErrorKind, Result};
use sha2::{Digest, Sha256};
use std::io::{Read, Seek, SeekFrom};

fn invalid() -> Error {
    Error::from_kind(ErrorKind::InvalidData)
}
fn io(e: std::io::Error) -> Error {
    Error::with_source(ErrorKind::Io, e)
}

impl Delivery {
    fn matches_time(&self, time: Fact<BextTiming>) -> bool {
        match (time, self.recipe.broadcast.time_reference) {
            (Fact::Known(observed), Some(expected)) => {
                observed.version == 0 && observed.reference.samples_since_midnight == expected
            }
            (Fact::NotDeclared, None) => true,
            _ => false,
        }
    }

    fn rf64_hash(&self, source: impl Read + Seek, facts: &OutputFacts) -> Result<Sha256> {
        let mut reader = Rf64PcmReader::open(source, 64 * 1024)?;
        let info = *reader.facts();
        if info.start != 0
            || info.riff_size != self.plan.riff_size
            || info.data_size != self.plan.data_bytes
            || info.data_start != self.plan.header_bytes
            || info.sample_count != self.plan.frames
            || info.frames != self.plan.frames
            || info.format.sample_rate != facts.sample_rate
            || info.format.layout.channels() != facts.layout.channels()
            || info.format.sample_format != self.format
            || !self.matches_time(info.bext)
        {
            return Err(invalid());
        }
        let mut hash = Sha256::new();
        while let Some(packet) = reader.read_packet()? {
            hash.update(&packet.data);
        }
        Ok(hash)
    }

    // Only the two permitted classic layouts: fmt16 + [time-only bext] + data.
    // The header is also independently decoded by the regular Symphonia path.
    fn classic_hash(&self, mut source: impl Read + Seek, facts: &OutputFacts) -> Result<Sha256> {
        let mut prefix = [0; 36];
        source.read_exact(&mut prefix).map_err(io)?;
        let read16 = |i: usize| u16::from_le_bytes([prefix[i], prefix[i + 1]]);
        let read32 =
            |i: usize| u32::from_le_bytes([prefix[i], prefix[i + 1], prefix[i + 2], prefix[i + 3]]);
        let width = self.format.bits_per_sample();
        let tag = if self.format == SampleFormat::F32 {
            3
        } else {
            1
        };
        if &prefix[..4] != b"RIFF"
            || u64::from(read32(4)) != self.plan.riff_size
            || &prefix[8..16] != b"WAVEfmt "
            || read32(16) != 16
            || read16(20) != tag
            || u32::from(read16(22)) != facts.layout.channels()
            || read32(24) != facts.sample_rate.get()
            || u32::from(read16(34)) != u32::from(width)
        {
            return Err(invalid());
        }
        if self.recipe.broadcast.time_reference.is_some() {
            let mut bext = [0; 610];
            source.read_exact(&mut bext).map_err(io)?;
            if &bext[..8] != b"bext\x5a\x02\0\0"
                || !self.matches_time(Fact::Known(parse_bext_timing(&bext[8..], 602)?))
            {
                return Err(invalid());
            }
        }
        let mut data = [0; 8];
        source.read_exact(&mut data).map_err(io)?;
        if &data[..4] != b"data"
            || u64::from(u32::from_le_bytes([data[4], data[5], data[6], data[7]]))
                != self.plan.data_bytes
            || source.stream_position().map_err(io)? != self.plan.header_bytes
        {
            return Err(invalid());
        }
        let mut hash = Sha256::new();
        let mut buf = vec![0; 65536];
        let mut left = self.plan.data_bytes;
        while left > 0 {
            let n = usize::try_from(left).unwrap_or(usize::MAX).min(buf.len());
            source.read_exact(&mut buf[..n]).map_err(io)?;
            hash.update(&buf[..n]);
            left -= n as u64;
        }
        Ok(hash)
    }

    pub(crate) fn verify(
        &self,
        sealed: &mut SealedFile,
        facts: &OutputFacts,
    ) -> Result<VerifiedOutput> {
        if facts.frames_emitted != self.plan.frames {
            return Err(invalid());
        }
        let hash = {
            let mut source = sealed
                .open_readback()
                .map_err(|e| Error::with_source(ErrorKind::Io, e))?;
            if source.seek(SeekFrom::End(0)).map_err(io)? != self.plan.file_len {
                return Err(invalid());
            }
            source.rewind().map_err(io)?;
            match self.recipe.broadcast.container {
                Container::Classic => self.classic_hash(source, facts)?,
                Container::Rf64 => self.rf64_hash(source, facts)?,
            }
        };
        if self.recipe.broadcast.container == Container::Classic {
            reopen_check(sealed, facts, None)?;
        }
        let pcm_sha256: [u8; 32] = hash.finalize().into();
        let state = self.state.lock().map_err(|_| invalid())?;
        let expected: [u8; 32] = state.hash.clone().finalize().into();
        if expected != pcm_sha256 {
            return Err(invalid());
        }
        let evidence = DeliveryEvidence {
            recipe: self.recipe,
            layout: self.plan,
            pcm_sha256,
            quantized: (self.recipe.quantization != DeliveryQuantization::None)
                .then_some(state.counts),
        };
        drop(state);
        self.measure(sealed, facts, &evidence)?;
        self.state.lock().map_err(|_| invalid())?.evidence = Some(evidence);
        Ok(VerifiedOutput {
            frames: facts.frames_emitted,
            channels: facts.layout.channels() as usize,
            sample_rate: facts.sample_rate.get(),
            reopened: true,
            pcm_checked: true,
        })
    }
}
