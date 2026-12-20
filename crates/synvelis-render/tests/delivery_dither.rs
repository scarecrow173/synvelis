//! #1039: actual sealed S16 export, absolute output coordinate and recipe key.
mod delivery;
use delivery::Fixture;
use ruviform_audio_core::SampleFormat;
use std::fs;
use synvelis_project::snapshot::ContentDigest;
use synvelis_render::{
    ExportJob, ExportOutcome, ExportStage, RecipeKey,
    delivery::{ApprovedFields, DeliveryQuantization, DeliveryRecipe},
    export_delivery,
};

fn recipe(seed: u64) -> DeliveryRecipe {
    DeliveryRecipe {
        quantization: DeliveryQuantization::TpdfV1 { seed },
        ..DeliveryRecipe::default()
    }
}

#[test]
fn silence_is_seeded_once_with_absolute_position() {
    let f = Fixture::new("dither");
    let mut req = f.request("a.wav");
    req.range_end = 65536;
    let first = export_delivery(&f.1, &req, recipe(0), &ExportJob::new());
    assert!(first.outcome.is_completed(), "{:?}", first.outcome);
    let evidence = first.evidence.unwrap();
    let stats = evidence.quantized.unwrap();
    assert_eq!((stats.saturated, stats.input_outside_unit), (0, 0));
    let bytes = fs::read(&req.destination).unwrap();
    let samples: Vec<_> = bytes[44..]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|s| i16::from_le_bytes([s[0], s[1]]))
        .collect();
    assert_eq!(samples.len(), 131_072);
    assert_eq!(
        &samples[..16],
        &[0, 1, 0, 0, 0, 0, -1, 0, 0, 0, 0, 0, -1, -1, 0, 0]
    );
    assert_eq!(
        [-1, 0, 1].map(|v| samples.iter().filter(|s| **s == v).count()),
        [16287, 98447, 16338]
    );
    assert_eq!(
        samples
            .as_chunks::<2>()
            .0
            .iter()
            .filter(|s| s[0] != s[1])
            .count(),
        26523
    );
    req.max_block = 2048;
    req.destination = f.0.join("b.wav");
    let second = export_delivery(&f.1, &req, recipe(0), &ExportJob::new());
    assert_eq!(second.evidence.unwrap().pcm_sha256, evidence.pcm_sha256);
    assert_eq!(fs::read(&req.destination).unwrap(), bytes);
    req.destination = f.0.join("plain.wav");
    let plain = export_delivery(&f.1, &req, DeliveryRecipe::default(), &ExportJob::new());
    assert_eq!(plain.evidence.unwrap().quantized, None);
    assert!(
        fs::read(&req.destination).unwrap()[44..]
            .iter()
            .all(|v| *v == 0)
    );
    req.destination = f.0.join("window.wav");
    req.range_start = 101;
    req.preroll = 55;
    req.range_end = 500;
    let window = export_delivery(&f.1, &req, recipe(0), &ExportJob::new());
    assert!(window.outcome.is_completed(), "{:?}", window.outcome);
    assert_eq!(
        &fs::read(&req.destination).unwrap()[44..],
        &bytes[44 + 101 * 4..44 + 500 * 4]
    );
}

#[test]
fn explicit_recipe_identity_and_float_guard() {
    let processing = RecipeKey(ContentDigest::sha256(b"processing"));
    assert_ne!(recipe(0).key(processing), recipe(1).key(processing));
    assert_ne!(
        recipe(0).key(processing),
        DeliveryRecipe::default().key(processing)
    );
    let mut timed = DeliveryRecipe::default();
    timed.broadcast.time_reference = Some(7);
    let mut approved = timed.clone();
    approved.broadcast.metadata = Some(ApprovedFields {
        originator: Some("synvelis".to_owned()),
        ..ApprovedFields::default()
    });
    assert_ne!(timed.key(processing), approved.key(processing));
    let mut renamed = approved.clone();
    renamed.broadcast.metadata.as_mut().unwrap().originator = Some("other".to_owned());
    assert_ne!(approved.key(processing), renamed.key(processing));
    let f = Fixture::new("guard");
    let mut req = f.request("float.wav");
    req.wire_format = SampleFormat::F32;
    let result = export_delivery(&f.1, &req, recipe(1), &ExportJob::new());
    assert!(matches!(
        result.outcome,
        ExportOutcome::Failed {
            stage: ExportStage::Preflight,
            ..
        }
    ));
    assert!(!req.destination.exists());
    assert!(result.evidence.is_none());
}
