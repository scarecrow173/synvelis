//! Actual App native SMF original import / inspection / export.
//! Synthetic descriptors and nonzero EOTs, no musical work or device use.
use super::*;

fn ok(rt: &mut UiRuntime, op: &str, params: Value) -> Value {
    call(rt, op, params).unwrap()
}

fn call(rt: &mut UiRuntime, op: &str, params: Value) -> Result<Value, ErrorBody> {
    for event in rt.dispatch_op("smpte-backup-wire", op, params) {
        if let Event::Result {
            id,
            ok,
            data,
            error,
        } = event
            && id == "smpte-backup-wire"
        {
            return if ok {
                Ok(data.unwrap())
            } else {
                Err(error.unwrap())
            };
        }
    }
    panic!("missing {op} result");
}

fn original(format: u16, division: u16) -> Vec<u8> {
    let tracks: &[&[u8]] = if format == 0 {
        &[&[0, 0xff, 1, 1, b'A', 0x81, 0x70, 0xff, 0x2f, 0]]
    } else {
        &[
            &[0, 0xff, 1, 1, b'A', 0x81, 0x70, 0xff, 0x2f, 0],
            &[0, 0xff, 1, 1, b'B', 0x83, 0x60, 0xff, 0x2f, 0],
        ]
    };
    let mut data = b"MThd\0\0\0\x06".to_vec();
    data.extend(format.to_be_bytes());
    data.extend(u16::try_from(tracks.len()).unwrap().to_be_bytes());
    data.extend(division.to_be_bytes());
    for track in tracks {
        data.extend(b"MTrk");
        data.extend(u32::try_from(track.len()).unwrap().to_be_bytes());
        data.extend_from_slice(track);
    }
    data
}

fn import(f: &mut Fixture, format: u16, division: u16) -> (Value, Vec<u8>, PathBuf) {
    let bytes = original(format, division);
    let input = f.root.0.join(format!("input-{division}.mid"));
    fs::write(&input, &bytes).unwrap();
    let receipt = ok(
        &mut f.rt,
        "syn.project.import_smpte_smf",
        json!({
            "path":input,
            "absolute_origin": {"value":-137,"numerator":1,"denominator":1000},
        }),
    );
    assert_eq!(receipt["state"], "registered-original");
    assert_eq!(receipt["format"], format);
    assert_eq!(receipt["division_raw"], division);
    let digest = format!("{:x}", Sha256::digest(&bytes));
    let blob = f.source.join("media/blobs/sha256").join(digest);
    assert_eq!(fs::read(&blob).unwrap(), bytes);
    fs::remove_file(input).unwrap();
    (receipt["import_id"].clone(), bytes, blob)
}

fn save(f: &mut Fixture) {
    ok(&mut f.rt, "syn.project.save", json!({}));
}

#[test]
fn directory_backup_smpte_old_profile_refuses_real_original() {
    let mut f = Fixture::new(false);
    let _ = import(&mut f, 0, 0xe350);
    save(&mut f);
    let base = files(&f.source);
    let dest = f.root.0.join("old-profile-refused");
    let params = f.params(&dest);
    let err = f.backup(params).unwrap_err();
    assert_eq!(err.message, "unsupported-project-profile");
    assert_eq!(err.details.unwrap()["destination_created"], false);
    assert!(!dest.exists());
    assert_eq!(files(&f.source), base);
}
