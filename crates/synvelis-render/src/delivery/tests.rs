use super::*;
use crate::{OfflineRenderSupport, TailPolicy};
use ruviform_audio::render::OutputFacts;
use ruviform_audio_core::{AudioBuffer, BufferSpec};
use ruviform_io_file::StagedFile;
use ruviform_io_wav::{WavMuxer, make_encoder};
use ruviform_media_core::{MediaTime, MediaTimestamp};
use ruviform_media_io::{AudioFrame, Encoder, Frame, Muxer};
use std::io::{Seek, SeekFrom, Write};
use synvelis_player::lowering::EngineConfig;

fn profile() -> (ExportRequest, Delivery, WireEncoder, WavOutputSpec) {
    let request = ExportRequest {
        engine: EngineConfig {
            sample_rate: 48000,
            channels: 2,
            block_frames: 3,
        },
        range_start: 0,
        range_end: 3,
        tail: Some(TailPolicy::None),
        preroll: 0,
        destination: std::env::temp_dir()
            .join(format!("sv-delivery-readback-{}.wav", std::process::id())),
        replace_existing: false,
        wire_format: SampleFormat::S16,
        inserts: vec![],
        max_block: 3,
        clip_support: OfflineRenderSupport::Verified,
        plugin_state: None,
    };
    let recipe = DeliveryRecipe {
        broadcast: BroadcastOptions {
            container: Container::Rf64,
            time_reference: Some(7),
        },
        quantization: DeliveryQuantization::TpdfV1 { seed: 0 },
    };
    let delivery = Delivery::new(recipe, &request).unwrap();
    let spec = WavOutputSpec {
        sample_rate: SampleRate::new(48000).unwrap(),
        layout: ChannelLayout::Stereo,
        sample_format: SampleFormat::S16,
    };
    let enc = WireEncoder::new(
        make_encoder(&spec.stream_info()).unwrap(),
        delivery.clone(),
        &request,
    );
    (request, delivery, enc, spec)
}

fn audio(samples: &[f32]) -> Frame {
    let rate = SampleRate::new(48000).unwrap();
    let buffer = AudioBuffer::from_interleaved(
        samples,
        BufferSpec {
            layout: ChannelLayout::Stereo,
            sample_rate: rate,
            frames: samples.len() / 2,
        },
    )
    .unwrap();
    Frame::Audio(AudioFrame::new(
        buffer,
        MediaTimestamp::derived(MediaTime::new(0, rate.time_base())),
    ))
}

#[test]
fn tpdf_rejects_nonfinite_without_advancing_and_saturates_exactly_once() {
    let (_, d, mut enc, _) = profile();
    for v in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        assert!(enc.send_frame(audio(&[v, 0.])).is_err());
        assert!(enc.receive_packet().unwrap().is_none());
    }
    enc.send_frame(audio(&[-1., 1., 32767. / 32768., 0., 2., -2.]))
        .unwrap();
    let packet = enc.receive_packet().unwrap().unwrap();
    let actual: Vec<_> = packet
        .data
        .as_chunks::<2>()
        .0
        .iter()
        .copied()
        .map(i16::from_le_bytes)
        .collect();
    assert_eq!(actual, [-32768, 32767, 32767, 0, 32767, -32768]);
    let counts = d.state.lock().unwrap().counts;
    assert_eq!(counts.input_outside_unit, 2);
    assert_eq!(counts.saturated, 3);
    assert!(
        enc.send_frame(audio(&[0., 0.])).is_err(),
        "repeated absolute offset"
    );
    enc.drain().unwrap();
    assert!(enc.receive_packet().unwrap().is_none());
    assert!(enc.send_frame(audio(&[0., 0.])).is_err());
}

#[test]
fn sealed_rf64_mismatch_never_produces_evidence() {
    for pos in [28u64, 36, 418, 690] {
        let (req, d, mut encoder, spec) = profile();
        let mut stage = StagedFile::create(&req.destination).unwrap();
        {
            let mut mux = WavMuxer::with_options(
                &mut stage,
                &[spec.stream_info()],
                d.recipe.broadcast.options(),
            )
            .unwrap();
            encoder.send_frame(audio(&[0.; 6])).unwrap();
            encoder.drain().unwrap();
            mux.write_packet(encoder.receive_packet().unwrap().unwrap())
                .unwrap();
            mux.finalize().unwrap();
        }
        stage.seek(SeekFrom::Start(pos)).unwrap();
        stage.write_all(&[0x7f]).unwrap();
        let mut sealed = stage.seal();
        let facts = OutputFacts {
            sample_rate: spec.sample_rate,
            layout: spec.layout,
            frames_emitted: 3,
            range_start: 0,
            range_end_with_tail: 3,
        };
        assert!(d.verify(&mut sealed, &facts).is_err(), "mutated {pos}");
        assert!(d.evidence().is_none());
        sealed.abort().unwrap();
        assert!(!req.destination.exists());
    }
}
