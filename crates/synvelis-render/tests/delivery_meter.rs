//! #1059 sealed-wire QC, never a monitor measurement or auto gain.
mod delivery;
use delivery::Fixture;
use sha2::{Digest, Sha256};
use std::fs;
use synvelis_render::{
    ExportJob, ExportOutcome, ExportStage, TailPolicy,
    delivery::{DeliveryQc, DeliveryQuantization, DeliveryRecipe, QcMode, QcState},
    export_delivery_qc,
};

fn policy(mode: QcMode) -> DeliveryQc {
    DeliveryQc {
        integrated_target_lufs: -18.,
        peak_limit_dbtp: -1.,
        tolerance_lu: 0.2,
        mode,
    }
}

#[test]
fn advice_has_separate_requested_permitted_and_unmet_gain() {
    let p = policy(QcMode::Report);
    let (verdict, gain) = p.assess(-24., -3.).unwrap();
    assert_eq!(verdict, QcState::Fail);
    assert!(gain.target_limited);
    assert_eq!(
        (gain.requested_db, gain.maximum_db, gain.suggested_db),
        (6., 2., 2.)
    );
    assert!(p.assess(f64::NEG_INFINITY, -3.).is_none());
    assert!(p.assess(-18., f64::NAN).is_none());
}

#[test]
fn below_gate_short_or_unsupported_never_fabricate_a_pass() {
    for (frames, rate, state) in [
        (480, 48000, QcState::TooShort),
        (48000, 48000, QcState::BelowGate),
        (44100, 44100, QcState::Unsupported),
    ] {
        let f = Fixture::at_rate("quiet", rate);
        let mut req = f.request("report.wav");
        req.engine.sample_rate = rate;
        req.range_end = frames;
        let r = export_delivery_qc(
            &f.1,
            &req,
            DeliveryRecipe::default(),
            policy(QcMode::Report),
            &ExportJob::new(),
        );
        assert!(r.outcome.is_completed(), "{:?}", r.outcome);
        let measurement = r.measurement.unwrap();
        assert_eq!(measurement.state, state);
        assert_eq!(measurement.integrated_lufs, None);
        assert_eq!(measurement.advice, None);
        req.destination = f.0.join("existing.wav");
        fs::write(&req.destination, b"before").unwrap();
        req.replace_existing = true;
        let r = export_delivery_qc(
            &f.1,
            &req,
            DeliveryRecipe::default(),
            policy(QcMode::RequirePass),
            &ExportJob::new(),
        );
        assert!(
            matches!(
                r.outcome,
                ExportOutcome::Failed {
                    stage: ExportStage::Verify,
                    ..
                }
            ),
            "{:?}",
            r.outcome
        );
        assert_eq!(r.measurement.unwrap().state, state);
        assert!(r.evidence.is_none());
        assert_eq!(fs::read(&req.destination).unwrap(), b"before");
    }
}

#[test]
fn metering_on_dithered_final_samples_is_partition_invariant_with_tail() {
    let f = Fixture::with_source("tone", 48000, |bytes| {
        for (i, pair) in (0..).zip(bytes.as_chunks_mut::<4>().0) {
            let phase = f64::from(i % 48) * std::f64::consts::TAU / 48.;
            #[allow(clippy::cast_possible_truncation)] // bounded +/-4096 fixture
            let s = (phase.sin() * 4096.).round() as i16;
            pair[..2].copy_from_slice(&s.to_le_bytes());
            pair[2..].copy_from_slice(&s.to_le_bytes());
        }
    });
    let mut req = f.request("257.wav");
    req.range_end = 48000;
    req.tail = Some(TailPolicy::Known(23));
    let recipe = DeliveryRecipe {
        quantization: DeliveryQuantization::TpdfV1 { seed: 7 },
        ..DeliveryRecipe::default()
    };
    let run = |r: &synvelis_render::ExportRequest, p| {
        export_delivery_qc(&f.1, r, recipe.clone(), p, &ExportJob::new())
    };
    let p = policy(QcMode::RequirePass);
    let first = run(&req, p);
    assert!(
        first.outcome.is_completed(),
        "{:?} {:?}",
        first.outcome,
        first.measurement
    );
    let m = first.measurement.unwrap();
    assert_eq!(m.state, QcState::Pass);
    assert_eq!((m.start, m.end, m.valid_blocks), (0, 48023, 7));
    assert!((m.integrated_lufs.unwrap() + 18.055).abs() < 0.1);
    assert!((m.peak_dbtp.unwrap() + 18.06).abs() < 0.25);
    assert_eq!(m.pcm_sha256, first.evidence.unwrap().pcm_sha256);
    let bytes = fs::read(&req.destination).unwrap();
    assert_eq!(m.pcm_sha256.as_slice(), &Sha256::digest(&bytes[44..])[..]);
    req.max_block = 48023;
    req.destination = f.0.join("whole.wav");
    let second = run(&req, p);
    assert_eq!(second.measurement.unwrap(), m);
    assert_eq!(fs::read(&req.destination).unwrap(), bytes);
    req.replace_existing = true;
    let failed = run(
        &req,
        DeliveryQc {
            integrated_target_lufs: -8.,
            ..p
        },
    );
    assert_eq!(failed.measurement.unwrap().state, QcState::Fail);
    assert!(failed.evidence.is_none());
    assert_eq!(fs::read(&req.destination).unwrap(), bytes);
}

#[test]
fn invalid_qc_never_stages_a_file() {
    let f = Fixture::new("invalid-qc");
    let req = f.request("invalid.wav");
    let r = export_delivery_qc(
        &f.1,
        &req,
        DeliveryRecipe::default(),
        DeliveryQc {
            tolerance_lu: -1.,
            ..policy(QcMode::Report)
        },
        &ExportJob::new(),
    );
    assert!(matches!(
        r.outcome,
        ExportOutcome::Failed {
            stage: ExportStage::Preflight,
            ..
        }
    ));
    assert!(!req.destination.exists());
    assert!(r.measurement.is_none());
}
