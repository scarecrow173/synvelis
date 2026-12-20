use super::{ApprovedFields, Container, Delivery, DeliveryEvidence, DeliveryQuantization};
use crate::{VerifiedOutput, reopen_check};
use ruviform_audio::render::OutputFacts;
use ruviform_audio_core::SampleFormat;
use ruviform_io_file::SealedFile;
use ruviform_io_wav::{BextTiming, Rf64PcmReader};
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

fn write_fixed(slot: &mut [u8], value: Option<&str>) {
    if let Some(value) = value {
        slot[..value.len()].copy_from_slice(value.as_bytes());
    }
}

// Sealed delivery permits exactly the approved field set and no other bytes.
// This independent wire oracle checks the complete chunk rather than trusting
// the writer-side metadata object. Imported BWF may carry other fields, but
// this sealed product output must not.
fn approved_bext_chunk(time_reference: u64, fields: Option<&ApprovedFields>) -> Result<Vec<u8>> {
    let mut body = vec![0; 602];
    if let Some(fields) = fields {
        write_fixed(&mut body[..256], fields.description.as_deref());
        write_fixed(&mut body[256..288], fields.originator.as_deref());
        write_fixed(&mut body[288..320], fields.originator_reference.as_deref());
        write_fixed(&mut body[320..330], fields.origination_date.as_deref());
        write_fixed(&mut body[330..338], fields.origination_time.as_deref());
        if let Some(umid) = &fields.umid {
            body[348..412].copy_from_slice(umid);
        }
        if let Some(history) = &fields.coding_history {
            body.extend_from_slice(history.as_bytes());
        }
    }
    body[338..346].copy_from_slice(&time_reference.to_le_bytes());
    let version = u16::from(fields.is_some_and(|fields| fields.umid.is_some()));
    body[346..348].copy_from_slice(&version.to_le_bytes());
    let len = u32::try_from(body.len()).map_err(|_| invalid())?;
    let mut expected = Vec::with_capacity(8 + body.len() + (body.len() & 1));
    expected.extend_from_slice(b"bext");
    expected.extend_from_slice(&len.to_le_bytes());
    expected.extend_from_slice(&body);
    if body.len() & 1 == 1 {
        expected.push(0);
    }
    Ok(expected)
}

fn read_approved_bext(mut source: impl Read, expected: &[u8]) -> Result<()> {
    let mut actual = vec![0; expected.len()];
    source.read_exact(&mut actual).map_err(io)?;
    if actual != expected {
        return Err(invalid());
    }
    Ok(())
}

impl Delivery {
    fn expected_bext(&self) -> Result<Option<Vec<u8>>> {
        match (
            self.recipe.broadcast.time_reference,
            self.recipe.broadcast.metadata.as_ref(),
        ) {
            (Some(reference), fields) => Ok(Some(approved_bext_chunk(reference, fields)?)),
            (None, None) => Ok(None),
            (None, Some(_)) => Err(invalid()),
        }
    }

    fn matches_time(&self, time: Fact<BextTiming>) -> bool {
        match (time, self.recipe.broadcast.time_reference) {
            (Fact::Known(observed), Some(expected)) => {
                let version = u16::from(
                    self.recipe
                        .broadcast
                        .metadata
                        .as_ref()
                        .is_some_and(|fields| fields.umid.is_some()),
                );
                observed.version == version && observed.reference.samples_since_midnight == expected
            }
            (Fact::NotDeclared, None) => true,
            _ => false,
        }
    }

    fn rf64_hash(&self, mut source: impl Read + Seek, facts: &OutputFacts) -> Result<Sha256> {
        if let Some(expected) = self.expected_bext()? {
            let bytes = u64::try_from(expected.len()).map_err(|_| invalid())?;
            let bext = self
                .plan
                .header_bytes
                .checked_sub(bytes.checked_add(8).ok_or_else(invalid)?)
                .ok_or_else(invalid)?;
            source.seek(SeekFrom::Start(bext)).map_err(io)?;
            read_approved_bext(&mut source, &expected)?;
            source.rewind().map_err(io)?;
        }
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
        if let Some(expected) = self.expected_bext()? {
            read_approved_bext(&mut source, &expected)?;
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
            recipe: self.recipe.clone(),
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
