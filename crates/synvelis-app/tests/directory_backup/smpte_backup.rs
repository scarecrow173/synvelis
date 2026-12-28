//! Actual App native SMF original import / inspection / export.
//! Synthetic descriptors and nonzero EOTs, no musical work or device use.
use super::*;
#[path = "smpte_backup/native_save_as.rs"]
mod native_save_as;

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

fn inspect(rt: &mut UiRuntime, import_id: &Value) -> Value {
    ok(
        rt,
        "syn.project.inspect_smpte_smf",
        json!({"import_id":import_id, "frame_rate":48_000}),
    )
}

fn lane(f: &Fixture) -> (synvelis_project::TrackId, synvelis_project::LaneId) {
    let mut service = f.service.borrow_mut();
    let session = service.app_mut().workspace_mut().session_mut();
    session
        .apply(
            ProjectOp::AddTrack {
                name: "Absolute test".to_owned(),
            },
            session.revision(),
        )
        .unwrap();
    let track_id = *session.project().tracks.last_key_value().unwrap().0;
    session
        .apply(ProjectOp::AddLane { track_id }, session.revision())
        .unwrap();
    (track_id, session.project().tracks[&track_id].lane_ids[0])
}

fn assert_copied_authored_contents(destination: &Path, original: &BTreeMap<String, Vec<u8>>) {
    // A native original writer uses the existing cooperation marker.
    // The Backup inventory has always excluded this empty lock file;
    // it is not part of a new bundle's authored state.
    let guard = "media/.synvelis-import-write.guard";
    assert!(original.get(guard).is_none_or(Vec::is_empty));
    let copied = files(destination);
    assert!(!copied.contains_key(guard));
    assert_eq!(
        copied.keys().collect::<Vec<_>>(),
        original
            .keys()
            .filter(|name| name.as_str() != guard)
            .collect::<Vec<_>>()
    );
    for (name, bytes) in &copied {
        assert_eq!(original.get(name), Some(bytes), "{name}");
    }
}

fn assert_exported_original(
    runtime: &mut UiRuntime,
    root: &Path,
    index: usize,
    id: &Value,
    bytes: &[u8],
) {
    let basis = inspect(runtime, id)["basis"].clone();
    let output = root.join(format!("verified-out-{index}.mid"));
    let exported = ok(
        runtime,
        "syn.project.export_smpte_original",
        json!({"basis":basis,"path":output}),
    );
    assert_eq!(exported["state"], "exported-original");
    assert_eq!(&exported["import_id"], id);
    assert_eq!(fs::read(output).unwrap().as_slice(), bytes);
}

#[test]
fn directory_backup_smpte_actual_saved_originals_and_absolute_clip_reopen_exact() {
    let mut f = Fixture::new(false);
    let (first, first_bytes, _) = import(&mut f, 0, 0xe350);
    save(&mut f);
    let (second, second_bytes, _) = import(&mut f, 1, 0xe250);
    let (track, lane_id) = lane(&f);
    let geometry = inspect(&mut f.rt, &second);
    let placed = ok(
        &mut f.rt,
        "syn.project.place_smpte_clip",
        json!({
            "basis":geometry["basis"], "track_id":track, "lane_id":lane_id,
            "absolute_origin":{"value":-1,"numerator":1,"denominator":96_000},
            "frame_rate":48_000,
        }),
    );
    assert_eq!(placed["state"], "placed-absolute");
    save(&mut f);
    let saved_project = f
        .service
        .borrow()
        .app()
        .workspace()
        .session()
        .project()
        .clone();
    assert_eq!(saved_project.smpte_smf_imports.len(), 2);
    assert_eq!(saved_project.smpte_smf_clips.len(), 1);
    rename(f.service.borrow_mut().app_mut(), "unsaved excluded");
    let (live, history): (_, Vec<_>) = {
        let service = f.service.borrow();
        (
            service.app().project_info(),
            service
                .app()
                .workspace()
                .session()
                .controller()
                .history_states()
                .cloned()
                .collect(),
        )
    };
    let current = files(&f.source);
    let backup = f.root.0.join("backed-up");
    let params = f.params(&backup);
    let receipt = f.backup(params.clone()).unwrap();
    assert_eq!(receipt["state"], "verified");
    assert_eq!(receipt["switched"], false);
    assert_eq!(receipt["project_id"], params["project_id"]);
    assert_copied_authored_contents(&backup, &current);
    assert_eq!(files(&f.source), current);
    {
        let service = f.service.borrow();
        assert_eq!(service.app().project_info(), live);
        assert_eq!(
            service
                .app()
                .workspace()
                .session()
                .controller()
                .history_states()
                .cloned()
                .collect::<Vec<_>>(),
            history
        );
    }
    let Fixture {
        rt,
        service,
        root,
        source,
    } = f;
    drop(rt);
    drop(service);
    fs::rename(&source, root.0.join("original-bundle-offline")).unwrap();
    let mut reopened_app = make_app();
    let info = reopened_app.project_open(backup.to_str().unwrap()).unwrap();
    assert_eq!(info["project_id"], params["project_id"]);
    assert_eq!(info["revision"], params["expected_saved_revision"]);
    assert_eq!(reopened_app.workspace().session().project(), &saved_project);
    let reopened = Rc::new(RefCell::new(AppService::new(reopened_app)));
    let mut runtime = UiRuntime::new(DataRegistry::new());
    runtime
        .register_service(SharedService(Rc::clone(&reopened)))
        .unwrap();
    for (index, (id, bytes)) in [(first, first_bytes), (second, second_bytes)]
        .into_iter()
        .enumerate()
    {
        assert_exported_original(&mut runtime, &root.0, index, &id, &bytes);
    }
    assert_eq!(
        reopened.borrow().app().workspace().session().project(),
        &saved_project
    );
}

#[test]
fn directory_backup_checks_embedded_smf_originals_in_saved_history() {
    let mut f = Fixture::new(false);
    let bytes = original(0, 960);
    let path = f.root.0.join("metrical.mid");
    fs::write(&path, &bytes).unwrap();
    let imported = ok(&mut f.rt, "syn.project.import_smf", json!({"path":path}));
    fs::remove_file(path).unwrap();
    save(&mut f);
    let head = fs::read_to_string(f.source.join("HEAD")).unwrap();
    let old = f.source.join("snapshots").join(head.trim());
    let saved = fs::read(&old).unwrap();
    let _ = import(&mut f, 1, 0xe250);
    save(&mut f);
    let dest = f.root.0.join("copy");
    let params = f.params(&dest);
    let mut foreign: Value = serde_json::from_slice(&saved).unwrap();
    let source = imported["source_id"].as_str().unwrap();
    let raw = &mut foreign["project"]["smf_documents"][source]["provenance"]["bytes"];
    assert_eq!(*raw, json!(bytes));
    let mut other = bytes.clone();
    *other.iter_mut().find(|byte| **byte == b'A').unwrap() = b'B';
    synvelis_project::smf::parse_smf(&other).unwrap();
    *raw = json!(other);
    fs::write(&old, serde_json::to_vec(&foreign).unwrap()).unwrap();
    let error = f.backup(params.clone()).unwrap_err();
    assert_eq!(error.message, "invalid-smf-original");
    assert_eq!(error.details.unwrap()["destination_created"], false);
    assert!(!dest.exists());
    let fork = f.root.0.join("fork");
    let job = crate::save_as::begin(&mut f, &fork);
    let failed = crate::save_as::wait_state(&mut f, job, "incomplete");
    assert_eq!(failed["reason"], "invalid-smf-original");
    assert!(!fork.exists());
    fs::write(&old, &saved).unwrap();
    assert_eq!(f.backup(params).unwrap()["state"], "verified");
    assert_eq!(
        fs::read(dest.join("snapshots").join(head.trim())).unwrap(),
        saved
    );
}

#[test]
fn directory_backup_smpte_refuses_missing_corrupt_and_historical_native_mismatch_before_copy() {
    let mut f = Fixture::new(false);
    let (id, bytes, blob) = import(&mut f, 0, 0xe350);
    save(&mut f);
    let older = {
        let service = f.service.borrow();
        let saved = service
            .app()
            .workspace()
            .session()
            .controller()
            .saved()
            .unwrap();
        f.source.join("snapshots").join(&saved.head)
    };
    // Save another actual source so the damaged native metadata belongs
    // only to a historical snapshot, not the current saved mirror.
    let _ = import(&mut f, 1, 0xe250);
    save(&mut f);
    let target = f.root.0.join("refused-backup");
    let params = f.params(&target);
    fs::remove_file(&blob).unwrap();
    let missing_before = files(&f.source);
    let error = f.backup(params.clone()).unwrap_err();
    assert_eq!(error.message, "missing-or-nonregular-file");
    assert_eq!(error.details.unwrap()["destination_created"], false);
    assert!(!target.exists());
    assert_eq!(files(&f.source), missing_before);
    fs::write(&blob, vec![0x55; bytes.len()]).unwrap();
    let corrupt_before = files(&f.source);
    let error = f.backup(params.clone()).unwrap_err();
    assert_eq!(error.message, "invalid-smpte-original");
    assert_eq!(error.details.unwrap()["destination_created"], false);
    assert!(!target.exists());
    assert_eq!(files(&f.source), corrupt_before);
    fs::write(blob, bytes).unwrap();

    let original_snapshot = fs::read(&older).unwrap();
    let mut envelope: Value = serde_json::from_slice(&original_snapshot).unwrap();
    let field = &mut envelope["project"]["smpte_smf_imports"][id.as_str().unwrap()]["division_raw"];
    assert_eq!(*field, 0xe350);
    *field = json!(0xe250);
    fs::write(&older, serde_json::to_vec(&envelope).unwrap()).unwrap();
    let mismatch_before = files(&f.source);
    let error = f.backup(params.clone()).unwrap_err();
    assert_eq!(error.message, "invalid-smpte-original");
    assert_eq!(error.details.unwrap()["destination_created"], false);
    assert!(!target.exists());
    assert_eq!(files(&f.source), mismatch_before);
    fs::write(older, original_snapshot).unwrap();
    let healed = files(&f.source);
    assert_eq!(f.backup(params).unwrap()["state"], "verified");
    assert_eq!(files(&f.source), healed);
}
