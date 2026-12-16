//! Tap encoded wire packets in both modes. The dither path never sends
//! quantized samples back through the stock float → integer encoder.
use super::{Delivery, DeliveryQuantization};
use ruviform_dsp::TpdfS16V1;
use ruviform_io_wav::WavEncoder;
use ruviform_media_core::TickTimestamp;
use ruviform_media_io::{Encoder, Error, ErrorKind, Frame, Packet, PacketFlags, Result};
use sha2::Digest;
use std::collections::VecDeque;

pub(crate) struct WireEncoder {
    wav: WavEncoder,
    delivery: Delivery,
    queue: VecDeque<Packet>,
    cursor: u64,
    index: u64,
    channels: u16,
    rate: u32,
    drained: bool,
}

fn invalid() -> Error {
    Error::from_kind(ErrorKind::InvalidData)
}

impl WireEncoder {
    pub(crate) fn new(wav: WavEncoder, delivery: Delivery, request: &crate::ExportRequest) -> Self {
        Self {
            wav,
            delivery,
            queue: VecDeque::new(),
            cursor: request.range_start,
            index: 0,
            channels: request.engine.channels,
            rate: request.engine.sample_rate,
            drained: false,
        }
    }
}

impl Encoder for WireEncoder {
    fn send_frame(&mut self, frame: Frame) -> Result<()> {
        if self.drained {
            return Err(invalid());
        }
        let DeliveryQuantization::TpdfV1 { seed } = self.delivery.recipe.quantization else {
            return self.wav.send_frame(frame);
        };
        let Frame::Audio(frame) = frame else {
            return Err(invalid());
        };
        let buffer = frame.buffer();
        let n = buffer.frames();
        let channels = usize::from(self.channels);
        if buffer.sample_rate().get() != self.rate
            || buffer.channels() != channels
            || n == 0
            || u64::try_from(frame.pts().time.value()).ok() != Some(self.cursor)
        {
            return Err(invalid());
        }
        let mut input = Vec::with_capacity(n * channels);
        for i in 0..n {
            for ch in 0..channels {
                input.push(buffer.channel(ch).ok_or_else(invalid)?[i]);
            }
        }
        let mut out = vec![0i16; input.len()];
        let counts = TpdfS16V1::new(seed)
            .quantize_into(self.cursor, self.channels, &input, &mut out)
            .map_err(|_| invalid())?;
        let mut state = self.delivery.state.lock().map_err(|_| invalid())?;
        state.counts.saturated = state
            .counts
            .saturated
            .checked_add(counts.saturated)
            .ok_or_else(invalid)?;
        state.counts.input_outside_unit = state
            .counts
            .input_outside_unit
            .checked_add(counts.input_outside_unit)
            .ok_or_else(invalid)?;
        drop(state);
        let data = out.into_iter().flat_map(i16::to_le_bytes).collect();
        self.queue.push_back(Packet {
            stream: self.wav.stream_id(),
            index: self.index,
            pts: Some(TickTimestamp::derived(frame.pts().time.value())),
            dts: None,
            duration: Some(n as u64),
            trim_start: 0,
            trim_end: 0,
            flags: PacketFlags::KEYFRAME,
            data,
        });
        self.index += 1;
        self.cursor = self.cursor.checked_add(n as u64).ok_or_else(invalid)?;
        Ok(())
    }
    fn receive_packet(&mut self) -> Result<Option<Packet>> {
        let packet = match self.delivery.recipe.quantization {
            DeliveryQuantization::None => self.wav.receive_packet()?,
            DeliveryQuantization::TpdfV1 { .. } => self.queue.pop_front(),
        };
        if let Some(packet) = &packet {
            self.delivery
                .state
                .lock()
                .map_err(|_| invalid())?
                .hash
                .update(&packet.data);
        }
        Ok(packet)
    }
    fn drain(&mut self) -> Result<()> {
        self.drained = true;
        if matches!(
            self.delivery.recipe.quantization,
            DeliveryQuantization::None
        ) {
            self.wav.drain()?;
        }
        Ok(())
    }
}
