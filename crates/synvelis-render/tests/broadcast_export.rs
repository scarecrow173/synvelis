//! #1037: real RF64/RIFF fixtures, layout limits, and opt-in allocated exports.
#[cfg(target_os = "linux")]
#[path = "delivery/allocated.rs"]
mod allocated;
mod delivery;
use delivery::Fixture;
use ruviform_audio_core::SampleFormat;
use std::fs;
use synvelis_render::{
    ExportJob, ExportOutcome, ExportStage, OutputHooks,
    delivery::{BroadcastOptions, Container, DeliveryRecipe},
    export, export_delivery,
};

fn recipe(container: Container, time_reference: Option<u64>) -> DeliveryRecipe {
    DeliveryRecipe {
        broadcast: BroadcastOptions {
            container,
            time_reference,
        },
        ..DeliveryRecipe::default()
    }
}

#[test]
fn classic_limit_counts_header_and_rejects_before_staging() {
    let f = Fixture::new("capacity");
    let mut req = f.request("existing.wav");
    req.wire_format = SampleFormat::F32;
    req.range_end = 536_870_907;
    let classic = DeliveryRecipe::default();
    let plan = classic.plan(&req).unwrap();
    assert_eq!((plan.header_bytes, plan.max_frames), (44, 536_870_907));
    req.range_end += 1;
    assert!(classic.plan(&req).is_err());
    assert_eq!(
        recipe(Container::Rf64, None).plan(&req).unwrap().data_bytes,
        4_294_967_264
    );
    fs::write(&req.destination, b"original").unwrap();
    req.replace_existing = true;
    let count = fs::read_dir(&f.0).unwrap().count();
    assert!(matches!(
        export(&f.1, &req, OutputHooks::default(), &ExportJob::new()),
        ExportOutcome::Failed {
            stage: ExportStage::Preflight,
            ..
        }
    ));
    assert_eq!(fs::read(&req.destination).unwrap(), b"original");
    assert_eq!(fs::read_dir(&f.0).unwrap().count(), count);
}

fn u64_at(bytes: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap())
}

#[test]
fn rf64_and_classic_share_exact_pcm_and_prove_reference() {
    for (rate, time) in [(48000, 17u64), (96000, 4_294_967_313)] {
        let f = Fixture::at_rate("actual", rate);
        let mut req = f.request(&format!("{rate}.rf64"));
        req.engine.sample_rate = rate;
        let result = export_delivery(
            &f.1,
            &req,
            recipe(Container::Rf64, Some(time)),
            &ExportJob::new(),
        );
        assert!(result.outcome.is_completed(), "{:?}", result.outcome);
        let rf = result.evidence.unwrap();
        let bytes = fs::read(&req.destination).unwrap();
        assert_eq!(&bytes[..12], b"RF64\xff\xff\xff\xffWAVE");
        assert_eq!(u64_at(&bytes, 20), bytes.len() as u64 - 8);
        assert_eq!(u64_at(&bytes, 28), 1920);
        assert_eq!(u64_at(&bytes, 36), 480);
        assert_eq!(&bytes[72..76], b"bext");
        assert_eq!(u64_at(&bytes, 80 + 338), time);
        assert!(bytes[80..80 + 338].iter().all(|b| *b == 0));
        assert_eq!(rf.layout.header_bytes, 690);
        req.destination = f.0.join(format!("{rate}.wav"));
        let classic = export_delivery(
            &f.1,
            &req,
            recipe(Container::Classic, Some(time)),
            &ExportJob::new(),
        );
        assert!(classic.outcome.is_completed(), "{:?}", classic.outcome);
        let normal = fs::read(&req.destination).unwrap();
        assert_eq!(&normal[..4], b"RIFF");
        assert_eq!(u64_at(&normal, 44 + 338), time);
        assert_eq!(classic.evidence.unwrap().pcm_sha256, rf.pcm_sha256);
        assert_eq!(&bytes[690..], &normal[654..]);
    }
}

#[test]
fn time_since_midnight_has_no_implicit_wrap_or_publication_on_cancel() {
    let f = Fixture::new("cancel");
    let mut req = f.request("prior.wav");
    // The original proposed 48k vector is 24h51m past midnight: this RF
    // writer rejects it. The high word is positively exercised at 96k.
    assert!(
        recipe(Container::Rf64, Some(4_294_967_313))
            .plan(&req)
            .is_err()
    );
    assert!(
        recipe(Container::Rf64, Some(86_400 * 48_000))
            .plan(&req)
            .is_err()
    );
    assert!(
        recipe(Container::Rf64, Some(86_400 * 48_000 - 1))
            .plan(&req)
            .is_ok()
    );
    let job = ExportJob::new();
    job.cancel.cancel();
    fs::write(&req.destination, b"prior").unwrap();
    req.replace_existing = true;
    let count = fs::read_dir(&f.0).unwrap().count();
    let out = export_delivery(&f.1, &req, recipe(Container::Rf64, None), &job);
    assert!(
        matches!(out.outcome, ExportOutcome::Cancelled { .. }),
        "{:?}",
        out.outcome
    );
    assert!(out.evidence.is_none());
    assert_eq!(fs::read(&req.destination).unwrap(), b"prior");
    assert_eq!(fs::read_dir(&f.0).unwrap().count(), count);
    req.tail = None;
    assert!(recipe(Container::Rf64, None).plan(&req).is_err());
}
