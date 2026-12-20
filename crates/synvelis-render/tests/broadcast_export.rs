//! #1037: real RF64/RIFF fixtures, layout limits, and opt-in allocated exports.
#[cfg(target_os = "linux")]
#[path = "delivery/allocated.rs"]
mod allocated;
mod delivery;
use delivery::Fixture;
use ruviform_audio_core::SampleFormat;
use ruviform_io_wav::Rf64PcmReader;
use std::{fs, io::Cursor};
use synvelis_render::{
    ExportJob, ExportOutcome, ExportStage, OutputHooks,
    delivery::{ApprovedFields, BroadcastOptions, Container, DeliveryRecipe},
    export, export_delivery,
};

const LARGE_TIME_REFERENCE: u64 = 4_294_967_313;

fn recipe(container: Container, time_reference: Option<u64>) -> DeliveryRecipe {
    DeliveryRecipe {
        broadcast: BroadcastOptions {
            container,
            time_reference,
            ..BroadcastOptions::default()
        },
        ..DeliveryRecipe::default()
    }
}

#[test]
fn classic_limit_counts_header_and_rejects_before_staging() {
    let f = Fixture::new("capacity");
    let mut req = f.request("existing.wav");
    req.wire_format = SampleFormat::F32;
    let timed = recipe(Container::Classic, Some(0)).plan(&req).unwrap();
    assert_eq!((timed.header_bytes, timed.max_frames), (654, 536_870_831));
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
    // ruviform#1837 changed the upstream contract: a bext time reference is
    // raw unsigned u64 wire data, not a value validated against one day.
    for time in [17u64, LARGE_TIME_REFERENCE] {
        let rate = 48_000;
        let f = Fixture::at_rate("actual", rate);
        let mut req = f.request(&format!("{rate}-{time}.rf64"));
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
        assert_eq!(&bytes[418..426], &time.to_le_bytes());
        if time == LARGE_TIME_REFERENCE {
            assert_eq!(&bytes[418..426], &[17, 0, 0, 0, 1, 0, 0, 0]);
        }
        assert!(bytes[80..418].iter().all(|b| *b == 0));
        assert_eq!(rf.layout.header_bytes, 690);

        let mut reader = Rf64PcmReader::open(Cursor::new(bytes.clone()), 64 * 1024).unwrap();
        let facts = reader.facts();
        assert_eq!(
            (facts.data_size, facts.sample_count, facts.frames),
            (1920, 480, 480)
        );
        assert_eq!(facts.format.sample_rate.get(), rate);
        assert_eq!(
            facts.bext.get().unwrap().reference.samples_since_midnight,
            time
        );
        let mut payload = Vec::new();
        while let Some(packet) = reader.read_packet().unwrap() {
            payload.extend_from_slice(&packet.data);
        }
        assert_eq!(payload.len(), 1920);
        assert_eq!(payload, bytes[690..]);

        req.destination = f.0.join(format!("{rate}-{time}.wav"));
        let classic = export_delivery(
            &f.1,
            &req,
            recipe(Container::Classic, Some(time)),
            &ExportJob::new(),
        );
        assert!(classic.outcome.is_completed(), "{:?}", classic.outcome);
        let normal = fs::read(&req.destination).unwrap();
        assert_eq!(&normal[..4], b"RIFF");
        assert_eq!(&normal[382..390], &time.to_le_bytes());
        assert_eq!(classic.evidence.unwrap().pcm_sha256, rf.pcm_sha256);
        assert_eq!(&bytes[690..], &normal[654..]);
    }
}

#[test]
fn approved_metadata_is_embedded_and_reread_without_invented_fields() {
    let f = Fixture::new("approved-metadata");
    let req = f.request("approved.rf64");
    let mut recipe = recipe(Container::Rf64, Some(LARGE_TIME_REFERENCE));
    recipe.broadcast.metadata = Some(ApprovedFields {
        description: Some("approved export".to_owned()),
        originator: Some("synvelis".to_owned()),
        originator_reference: Some("job-1037".to_owned()),
        origination_date: Some("2026-12-20".to_owned()),
        origination_time: Some("23:59:58".to_owned()),
        umid: Some(vec![0x42; 64]),
        coding_history: Some("A=PCM,F=48000\r\n".to_owned()),
    });
    let result = export_delivery(&f.1, &req, recipe, &ExportJob::new());
    assert!(result.outcome.is_completed(), "{:?}", result.outcome);
    let evidence = result.evidence.unwrap();
    assert_eq!(evidence.layout.header_bytes, 706);
    let bytes = fs::read(&req.destination).unwrap();
    assert_eq!(&bytes[72..80], b"bext\x69\x02\0\0");
    assert_eq!(&bytes[80..95], b"approved export");
    assert_eq!(&bytes[336..344], b"synvelis");
    assert_eq!(&bytes[368..376], b"job-1037");
    assert_eq!(&bytes[400..410], b"2026-12-20");
    assert_eq!(&bytes[410..418], b"23:59:58");
    assert_eq!(&bytes[418..426], &LARGE_TIME_REFERENCE.to_le_bytes());
    assert_eq!(&bytes[426..428], &1u16.to_le_bytes());
    assert_eq!(&bytes[428..492], &[0x42; 64]);
    assert!(bytes[492..682].iter().all(|b| *b == 0));
    assert_eq!(&bytes[682..697], b"A=PCM,F=48000\r\n");
    assert_eq!(bytes[697], 0);
    assert_eq!(&bytes[698..702], b"data");

    let reader = Rf64PcmReader::open(Cursor::new(bytes), 64 * 1024).unwrap();
    let timing = reader.facts().bext.get().unwrap();
    assert_eq!(timing.version, 1);
    assert_eq!(
        timing.reference.samples_since_midnight,
        LARGE_TIME_REFERENCE
    );
}

#[test]
fn blank_metadata_fields_encode_as_absent() {
    let f = Fixture::new("blank-metadata");
    let req = f.request("blank.rf64");
    let mut recipe = recipe(Container::Rf64, Some(17));
    recipe.broadcast.metadata = Some(ApprovedFields {
        description: Some(String::new()),
        originator: Some(String::new()),
        originator_reference: Some(String::new()),
        coding_history: Some(String::new()),
        ..ApprovedFields::default()
    });
    let result = export_delivery(&f.1, &req, recipe, &ExportJob::new());
    assert!(result.outcome.is_completed(), "{:?}", result.outcome);
    assert_eq!(result.evidence.unwrap().layout.header_bytes, 690);
    let bytes = fs::read(&req.destination).unwrap();
    assert_eq!(&bytes[72..80], b"bext\x5a\x02\0\0");
    assert!(bytes[80..418].iter().all(|b| *b == 0));
    assert_eq!(&bytes[418..426], &17u64.to_le_bytes());
    assert!(bytes[426..682].iter().all(|b| *b == 0));
    assert_eq!(&bytes[682..686], b"data");
}

#[test]
fn unapproved_unknown_and_implicit_metadata_is_rejected_before_staging() {
    let f = Fixture::new("metadata-reject");
    let mut req = f.request("metadata.wav");
    let invalid = [
        ApprovedFields {
            description: Some("x".repeat(257)),
            ..ApprovedFields::default()
        },
        ApprovedFields {
            originator: Some("bad\0id".to_owned()),
            ..ApprovedFields::default()
        },
        ApprovedFields {
            origination_date: Some("2026-02-29".to_owned()),
            ..ApprovedFields::default()
        },
        ApprovedFields {
            origination_time: Some("24:00:00".to_owned()),
            ..ApprovedFields::default()
        },
        ApprovedFields {
            umid: Some(vec![0x42; 63]),
            ..ApprovedFields::default()
        },
        ApprovedFields {
            coding_history: Some("non-ascii-é".to_owned()),
            ..ApprovedFields::default()
        },
    ];
    for metadata in invalid {
        let mut recipe = recipe(Container::Rf64, Some(0));
        recipe.broadcast.metadata = Some(metadata);
        assert!(recipe.plan(&req).is_err());
    }
    let mut implicit = recipe(Container::Rf64, None);
    implicit.broadcast.metadata = Some(ApprovedFields {
        originator: Some("synvelis".to_owned()),
        ..ApprovedFields::default()
    });
    assert!(implicit.plan(&req).is_err());

    let error = serde_json::from_str::<BroadcastOptions>(
        r#"{"container":"rf64","time_reference":0,"metadata":{"mystery":"x"}}"#,
    )
    .unwrap_err();
    assert!(error.to_string().contains("unknown field"), "{error}");

    let mut recipe = recipe(Container::Rf64, Some(0));
    recipe.broadcast.metadata = Some(ApprovedFields {
        description: Some("non-ascii-é".to_owned()),
        ..ApprovedFields::default()
    });
    fs::write(&req.destination, b"original").unwrap();
    req.replace_existing = true;
    let count = fs::read_dir(&f.0).unwrap().count();
    let result = export_delivery(&f.1, &req, recipe, &ExportJob::new());
    assert!(matches!(
        result.outcome,
        ExportOutcome::Failed {
            stage: ExportStage::Preflight,
            ..
        }
    ));
    assert!(result.evidence.is_none());
    assert_eq!(fs::read(&req.destination).unwrap(), b"original");
    assert_eq!(fs::read_dir(&f.0).unwrap().count(), count);
}

#[test]
fn raw_time_reference_has_no_day_wrap_or_publication_on_cancel() {
    let f = Fixture::new("cancel");
    let mut req = f.request("prior.wav");
    // ruviform#1837: the complete unsigned u64 range is valid wire data;
    // interpretation within a day is a caller concern, not writer validation.
    for time in [
        LARGE_TIME_REFERENCE,
        86_400 * 48_000,
        86_400 * 48_000 - 1,
        u64::MAX,
    ] {
        assert!(recipe(Container::Rf64, Some(time)).plan(&req).is_ok());
    }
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
