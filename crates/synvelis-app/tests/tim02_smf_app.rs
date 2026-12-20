//! TIM-02 app-layer SMF integration (synvelis#126 app slice) —
//! headless `syn.*` op evidence for `syn.project.import_smf`,
//! `syn.project.export_smf`, the `midi` section of
//! `syn.app.capabilities`, and the clip→MIDI plan/compile evidence
//! the session engine adapter records.
//!
//! Every case drives the same `syn.*` string dispatch the product
//! host uses: `UiRuntime::dispatch_op` → `Service::call` →
//! `AppService` → `SynvelisApp`. Fixture mutation (project ops) goes
//! through `AppService::app_mut()` on the same composed app — there
//! is no second project model and no test-only op surface.
//!
//! Boundary: this is headless evidence only. Instrument-node
//! delivery of compiled MIDI events is wired through the routing
//! seam (synvelis#623 — `tim02_midi_delivery` covers the staged
//! path); this fixture binds no instrument, so every clip honestly
//! records `Unresolved`. Real OS MIDI backends, GUI, and external
//! oracles stay `NotRun` — fake/mock fixtures here never claim
//! those passes.

use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use serde_json::{Value, json};

use ruviform_media_reader::PrefetchConfig;
use ruviform_ui::ipc::{ErrorBody, Event};
use ruviform_ui::{
    BackendReport, CallOutcome, DataRegistry, OpInfo, Service, ServiceContext, UiRuntime,
};

use synvelis_app::engine::MidiClipDelivery;
use synvelis_app::{AppService, SessionEngineConfig, SessionRoutingEngine, SynvelisApp};
use synvelis_project::{
    BuildBudget, BuildMode, ClipExtent, ClipPlacement, ClipPlayback, MusicalDuration, MusicalTick,
    PlaybackMapping, ProjectOp, SmfFormat, SourceFrame, SourceRange, TimeAnchor, parse_smf,
};

// ---------- shared headless harness (same pattern as tim01) ----------

/// Shares one [`AppService`] between the headless [`UiRuntime`]
/// (real `syn.*` string dispatch) and the test (fixture mutation via
/// `app_mut`).
struct SharedService(Rc<RefCell<AppService>>);

impl Service for SharedService {
    fn ops(&self) -> &'static [OpInfo] {
        self.0.borrow().ops()
    }

    fn call(
        &mut self,
        op: &str,
        params: &Value,
        ctx: &mut ServiceContext<'_>,
    ) -> Result<CallOutcome, ErrorBody> {
        self.0.borrow_mut().call(op, params, ctx)
    }
}

struct Fixture {
    rt: UiRuntime,
    svc: Rc<RefCell<AppService>>,
    engine: SessionRoutingEngine,
    root: PathBuf,
}

fn session_config(media_root: PathBuf) -> SessionEngineConfig {
    SessionEngineConfig {
        media_root,
        engine: synvelis_player::lowering::EngineConfig {
            sample_rate: 48_000,
            channels: 2,
            block_frames: 256,
        },
        prefetch: PrefetchConfig {
            block_frames: 256,
            block_count: 8,
            channels: 2,
            sample_rate: 48_000,
        },
        budget: BuildBudget {
            max_nodes: 4_096,
            max_connections: 16_384,
            max_frames: 512,
        },
        mode: BuildMode::Realtime,
        runtime_instance: synvelis_project::RuntimeInstanceId(1),
        device_clock_epoch: synvelis_project::RuntimeClockEpochRef(1),
        engine_config_generation: 1,
    }
}

fn fixture(name: &str) -> Fixture {
    fixture_with_import_binding(name, false)
}

fn fixture_with_import_binding(name: &str, local: bool) -> Fixture {
    let root = tmp_dir(name);
    let backend = BackendReport::available("webview2", "test-1.0".into());
    let mut app = if local {
        SynvelisApp::new_with_local_bundle_imports(backend)
    } else {
        SynvelisApp::new(backend)
    };
    let engine = SessionRoutingEngine::new(session_config(root.join("media")));
    app.attach_routing_engine(engine.clone());
    let svc = Rc::new(RefCell::new(AppService::new(app)));
    let mut rt = UiRuntime::new(DataRegistry::new());
    rt.register_service(SharedService(svc.clone()))
        .expect("register AppService");
    Fixture {
        rt,
        svc,
        engine,
        root,
    }
}

fn call(rt: &mut UiRuntime, op: &str, params: Value) -> (bool, Option<Value>, Option<ErrorBody>) {
    let events = rt.dispatch_op("test-1", op, params);
    let result = events.iter().find_map(|e| match e {
        Event::Result {
            ok, data, error, ..
        } => Some((*ok, data.clone(), error.clone())),
        _ => None,
    });
    result.expect("every intent yields exactly one result event")
}

fn ok(rt: &mut UiRuntime, op: &str, params: Value) -> Value {
    let (ok, data, error) = call(rt, op, params);
    assert!(ok, "{op} failed: {error:?}");
    data.expect("successful result carries data")
}

fn fail(rt: &mut UiRuntime, op: &str, params: Value) -> Value {
    let (ok, _, error) = call(rt, op, params);
    assert!(!ok, "{op} unexpectedly succeeded");
    serde_json::to_value(error.expect("failure carries an error body"))
        .expect("error body serializes")
}

fn tmp_dir(name: &str) -> PathBuf {
    let dir = synvelis_test_support::test_tmp_dir()
        .join(format!("synvelis-tim02app-{}-{name}", std::process::id()));
    if dir.exists() {
        fs::remove_dir_all(&dir).unwrap();
    }
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn apply_project(f: &Fixture, op: ProjectOp) {
    let mut svc = f.svc.borrow_mut();
    let session = svc.app_mut().workspace_mut().session_mut();
    let rev = session.revision();
    session.apply(op, rev).expect("fixture op applies");
}

fn live_project(f: &Fixture) -> synvelis_project::Project {
    f.svc.borrow().app().workspace().session().project().clone()
}

// ---------- SMF wire bytes (deterministic, division == project PPQN) ----------

fn vlq(mut n: u64) -> Vec<u8> {
    let mut out = vec![(n & 0x7F) as u8];
    n >>= 7;
    while n > 0 {
        out.push(((n & 0x7F) as u8) | 0x80);
        n >>= 7;
    }
    out.reverse();
    out
}

fn ev(delta: u64, bytes: &[u8]) -> Vec<u8> {
    let mut v = vlq(delta);
    v.extend_from_slice(bytes);
    v
}

fn note_on(ch: u8, key: u8, vel: u8) -> Vec<u8> {
    vec![0x90 | ch, key, vel]
}

fn note_off(ch: u8, key: u8, vel: u8) -> Vec<u8> {
    vec![0x80 | ch, key, vel]
}

fn cc(ch: u8, num: u8, val: u8) -> Vec<u8> {
    vec![0xB0 | ch, num, val]
}

fn tempo(us_per_quarter: u32) -> Vec<u8> {
    let mut v = vec![0xFF, 0x51, 0x03];
    v.extend_from_slice(&us_per_quarter.to_be_bytes()[1..]);
    v
}

fn eot() -> Vec<u8> {
    vec![0xFF, 0x2F, 0x00]
}

fn mtrk(events: &[Vec<u8>]) -> Vec<u8> {
    let mut body = Vec::new();
    for e in events {
        body.extend_from_slice(e);
    }
    let mut v = b"MTrk".to_vec();
    v.extend_from_slice(&u32::try_from(body.len()).unwrap().to_be_bytes());
    v.extend_from_slice(&body);
    v
}

fn smf_file(format: u16, division: u16, tracks: &[Vec<u8>]) -> Vec<u8> {
    let mut v = b"MThd".to_vec();
    v.extend_from_slice(&6u32.to_be_bytes());
    v.extend_from_slice(&format.to_be_bytes());
    v.extend_from_slice(&u16::try_from(tracks.len()).unwrap().to_be_bytes());
    v.extend_from_slice(&division.to_be_bytes());
    for t in tracks {
        v.extend_from_slice(t);
    }
    v
}

/// Format 0, division 960 (the default project PPQN): two channels'
/// notes plus a CC64 so the export report and the clip→MIDI compile
/// both exercise controller chase.
fn format0_notes() -> Vec<u8> {
    smf_file(
        0,
        960,
        &[mtrk(&[
            ev(0, &tempo(500_000)),
            ev(0, &cc(0, 64, 127)),
            ev(0, &note_on(0, 60, 100)),
            ev(480, &note_off(0, 60, 64)),
            ev(0, &note_on(1, 64, 90)),
            ev(480, &note_off(1, 64, 40)),
            ev(960, &eot()),
        ])],
    )
}

fn write_smf(root: &Path, name: &str, bytes: &[u8]) -> String {
    let path = root.join(name);
    fs::write(&path, bytes).unwrap();
    path.to_string_lossy().to_string()
}

fn import(f: &mut Fixture, path: &str) -> String {
    let res = ok(&mut f.rt, "syn.project.import_smf", json!({ "path": path }));
    res["source_id"].as_str().unwrap().to_string()
}

/// Track + lane holding one MIDI clip on `source` — musical extent
/// and source window both 1920 ticks so the natural 1:1 comp length
/// contract holds exactly (division == project PPQN).
fn add_midi_clip(f: &Fixture, source: &str) {
    apply_project(f, ProjectOp::AddTrack { name: "t".into() });
    let track = *live_project(f).tracks.keys().next_back().unwrap();
    apply_project(f, ProjectOp::AddLane { track_id: track });
    let lane = *live_project(f).tracks[&track].lane_ids.last().unwrap();
    let source_id = synvelis_project::SourceId::from_tagged(source).unwrap();
    apply_project(
        f,
        ProjectOp::AddClip {
            lane_id: lane,
            source_id,
            placement: ClipPlacement {
                anchor: TimeAnchor::Musical(MusicalTick::new(0)),
                extent: ClipExtent::Musical(MusicalDuration::new(1_920).unwrap()),
            },
            playback: ClipPlayback {
                source_region: SourceRange::try_new(
                    SourceFrame::ZERO,
                    SourceFrame::new(1_920).unwrap(),
                )
                .unwrap(),
                mapping: PlaybackMapping::Natural,
            },
        },
    );
}

// ===========================================================================
// syn.project.import_smf
// ===========================================================================

/// Import mints one MIDI source through `ProjectOp::ImportMidiSmf`
/// and the reply carries the source id plus the import summary.
#[test]
fn import_smf_mints_source_and_reports_summary() {
    let mut f = fixture("import");
    let path = write_smf(&f.root, "in.mid", &format0_notes());

    let res = ok(&mut f.rt, "syn.project.import_smf", json!({ "path": path }));
    let source_id = res["source_id"].as_str().unwrap();
    assert!(source_id.starts_with("source-"), "{res}");
    assert_eq!(res["import"]["format"], "format0");
    assert_eq!(res["import"]["division"], 960);
    assert_eq!(res["import"]["tracks"], 1);
    assert_eq!(res["import"]["controllers"], 1);
    assert_eq!(res["notes"], 2);

    let project = live_project(&f);
    assert_eq!(project.midi_sources.len(), 1);
    assert_eq!(project.smf_documents.len(), 1);
}

/// Missing file → `service_error` with the io kind in `details`;
/// malformed bytes → `invalid_params` with `smf_error.kind` —
/// callers branch on structure, never message text.
#[test]
fn import_smf_typed_errors() {
    let mut f = fixture("import-err");
    let missing = f.root.join("nope.mid").to_string_lossy().to_string();
    let err = fail(
        &mut f.rt,
        "syn.project.import_smf",
        json!({ "path": missing }),
    );
    assert_eq!(err["code"], "service_error");
    assert_eq!(err["details"]["io_error"]["action"], "read");
    assert_eq!(err["details"]["io_error"]["kind"], "NotFound");

    let bad = write_smf(&f.root, "bad.mid", b"not a midi file");
    let err = fail(&mut f.rt, "syn.project.import_smf", json!({ "path": bad }));
    assert_eq!(err["code"], "invalid_params");
    assert_eq!(err["details"]["smf_error"]["kind"], "malformed");
    assert!(err["details"]["smf_error"]["offset"].is_number());

    let err = fail(&mut f.rt, "syn.project.import_smf", json!({}));
    assert_eq!(err["code"], "invalid_params");
    assert!(live_project(&f).midi_sources.is_empty());
}

/// Format 2 is a diagnostic-only format, not a DAW import. Both wire
/// time bases must be rejected before an existing Project can change.
#[test]
fn import_smf_format2_is_unsupported_without_project_or_source_mutation() {
    let mut f = fixture("import-format2");
    let supported = write_smf(&f.root, "existing.mid", &format0_notes());
    assert_eq!(
        ok(
            &mut f.rt,
            "syn.project.import_smf",
            json!({ "path": supported })
        )["import"]["format"],
        "format0"
    );
    let project = live_project(&f);
    let revision = f.svc.borrow().app().workspace().session().revision();
    let tracks = [
        mtrk(&[
            ev(0, &tempo(500_000)),
            ev(0, &note_on(0, 60, 100)),
            ev(480, &note_off(0, 60, 64)),
            ev(120, &eot()),
        ]),
        mtrk(&[
            ev(0, &tempo(1_000_000)),
            ev(0, &note_on(0, 64, 90)),
            ev(960, &note_off(0, 64, 64)),
            ev(240, &eot()),
        ]),
    ];
    for (name, division) in [("format2-ppqn.mid", 480), ("format2-smpte.mid", 0xe350)] {
        let bytes = smf_file(2, division, &tracks);
        let path = write_smf(&f.root, name, &bytes);
        let err = fail(
            &mut f.rt,
            "syn.project.import_smf",
            json!({ "path": path, "expected_revision": revision.0 }),
        );
        assert_eq!(err["code"], "invalid_params", "{name}");
        assert_eq!(err["details"]["smf_error"]["kind"], "unsupported", "{name}");
        assert_eq!(live_project(&f), project, "{name}");
        assert_eq!(
            f.svc.borrow().app().workspace().session().revision(),
            revision,
            "{name}"
        );
        assert_eq!(fs::read(f.root.join(name)).unwrap(), bytes, "{name}");
    }
}

/// The shared mutation gate: import rejects while transport is
/// playing and succeeds after stop.
#[test]
fn import_smf_rejects_while_transport_playing() {
    let mut f = fixture("import-gate");
    let path = write_smf(&f.root, "in.mid", &format0_notes());
    ok(&mut f.rt, "syn.transport.set", json!({ "playing": true }));

    let err = fail(&mut f.rt, "syn.project.import_smf", json!({ "path": path }));
    assert_eq!(err["code"], "invalid_params");
    assert!(live_project(&f).midi_sources.is_empty());

    ok(&mut f.rt, "syn.transport.set", json!({ "playing": false }));
    let res = ok(&mut f.rt, "syn.project.import_smf", json!({ "path": path }));
    assert!(res["source_id"].is_string());
}

/// `expected_revision` is a controller CAS — a stale value rejects
/// before any mutation.
#[test]
fn import_smf_rejects_stale_expected_revision() {
    let mut f = fixture("import-cas");
    let path = write_smf(&f.root, "in.mid", &format0_notes());
    let stale = u64::MAX;
    let err = fail(
        &mut f.rt,
        "syn.project.import_smf",
        json!({ "path": path, "expected_revision": stale }),
    );
    assert_eq!(err["code"], "invalid_params");
    assert!(live_project(&f).midi_sources.is_empty());
}

// ===========================================================================
// syn.project.export_smf
// ===========================================================================

/// Export writes the SMF bytes and returns the full conversion
/// report — nothing silently dropped.
#[test]
fn export_smf_writes_file_and_reports_conversion() {
    let mut f = fixture("export");
    let path = write_smf(&f.root, "in.mid", &format0_notes());
    let source_id = import(&mut f, &path);
    let out = f.root.join("out.mid").to_string_lossy().to_string();

    let res = ok(
        &mut f.rt,
        "syn.project.export_smf",
        json!({ "source_id": source_id, "path": out }),
    );
    assert_eq!(res["format"], "format0");
    assert_eq!(res["division"], 960);
    assert!(res["bytes"].as_u64().unwrap() > 0);
    let report = &res["report"];
    assert!(report["event_count"].as_u64().unwrap() > 0);
    assert_eq!(report["exact_count"], report["event_count"]);
    assert_eq!(report["rounded_count"], 0);
    assert_eq!(report["max_error"]["num"], 0);
    assert_eq!(report["unsupported_events"], json!([]));

    // The written bytes re-parse to the same format/division.
    let doc = parse_smf(&fs::read(res["path"].as_str().unwrap()).unwrap()).unwrap();
    assert_eq!(doc.format, SmfFormat::Format0);
    assert_eq!(doc.division, 960);
}

/// Export is read-only on the project — no revision bump, no
/// mutation gate.
#[test]
fn export_smf_is_read_only() {
    let mut f = fixture("export-ro");
    let path = write_smf(&f.root, "in.mid", &format0_notes());
    let source_id = import(&mut f, &path);
    let rev_before = ok(&mut f.rt, "syn.project.info", json!({}))["revision"]
        .as_u64()
        .unwrap();
    let out = f.root.join("out.mid").to_string_lossy().to_string();
    ok(
        &mut f.rt,
        "syn.project.export_smf",
        json!({ "source_id": source_id, "path": out }),
    );
    let rev_after = ok(&mut f.rt, "syn.project.info", json!({}))["revision"]
        .as_u64()
        .unwrap();
    assert_eq!(rev_before, rev_after);
}

/// Typed errors: unknown source → `not_found`; bad `format` →
/// `invalid_params`; missing params → `invalid_params`.
#[test]
fn export_smf_typed_errors() {
    let mut f = fixture("export-err");
    let path = write_smf(&f.root, "in.mid", &format0_notes());
    let source_id = import(&mut f, &path);
    let out = f.root.join("out.mid").to_string_lossy().to_string();

    let err = fail(
        &mut f.rt,
        "syn.project.export_smf",
        json!({ "source_id": "source-00000000000000000000000000000000", "path": out }),
    );
    assert_eq!(err["code"], "invalid_params");
    assert_eq!(err["details"]["smf_error"]["kind"], "not_found");

    let err = fail(
        &mut f.rt,
        "syn.project.export_smf",
        json!({ "source_id": source_id, "path": out, "format": "format2" }),
    );
    assert_eq!(err["code"], "invalid_params");

    for params in [
        json!({ "path": out }),
        json!({ "source_id": source_id }),
        json!({ "source_id": 7, "path": out }),
    ] {
        let err = fail(&mut f.rt, "syn.project.export_smf", params.clone());
        assert_eq!(err["code"], "invalid_params", "{params}");
    }
    assert!(!f.root.join("out.mid").exists());
}

// ===========================================================================
// round trip: import → undo/redo → save/reload → export → re-import
// ===========================================================================

/// `syn.project.undo`/`redo` round-trip the import through the
/// existing controller snapshot path.
#[test]
fn import_smf_undo_redo_round_trip() {
    let mut f = fixture("undo");
    let path = write_smf(&f.root, "in.mid", &format0_notes());
    import(&mut f, &path);
    assert_eq!(live_project(&f).midi_sources.len(), 1);

    ok(&mut f.rt, "syn.project.undo", json!({}));
    assert_eq!(live_project(&f).midi_sources.len(), 0);
    assert_eq!(live_project(&f).smf_documents.len(), 0);

    ok(&mut f.rt, "syn.project.redo", json!({}));
    assert_eq!(live_project(&f).midi_sources.len(), 1);
    assert_eq!(live_project(&f).smf_documents.len(), 1);
}

/// The imported source + its provenance document survive
/// `syn.project.save`/`reload` through the bundle store.
#[test]
fn import_smf_survives_save_reload() {
    let mut f = fixture("save-reload");
    let bundle = f.root.join("proj").to_string_lossy().to_string();
    ok(
        &mut f.rt,
        "syn.project.new",
        json!({ "path": bundle, "name": "smf" }),
    );
    let path = write_smf(&f.root, "in.mid", &format0_notes());
    import(&mut f, &path);
    ok(&mut f.rt, "syn.project.save", json!({}));
    ok(&mut f.rt, "syn.project.reload", json!({}));

    let project = live_project(&f);
    assert_eq!(project.midi_sources.len(), 1);
    assert_eq!(project.smf_documents.len(), 1);
    let source = project.midi_sources.values().next().unwrap();
    assert_eq!(source.notes.len(), 2);
    assert_eq!(source.division.ticks_per_quarter(), 960);
}

/// A converted export must not replace the imported source file.
/// A fresh destination still carries the converted bytes and
/// re-imports as a distinct native source.
#[test]
fn import_export_reimport_round_trip() {
    let mut f = fixture("roundtrip");
    let original = format0_notes();
    let path = write_smf(&f.root, "in.mid", &original);
    let first = import(&mut f, &path);
    let before = live_project(&f);
    let revision = ok(&mut f.rt, "syn.project.info", json!({}))["revision"].clone();

    let err = fail(
        &mut f.rt,
        "syn.project.export_smf",
        json!({ "source_id": first, "path": path, "division": 480 }),
    );
    assert_eq!(err["code"], "service_error");
    assert_eq!(
        err["details"]["io_error"],
        json!({ "action": "write", "path": path, "kind": "AlreadyExists" }),
    );
    assert_eq!(fs::read(&path).unwrap(), original);
    assert_eq!(live_project(&f), before);
    assert_eq!(
        ok(&mut f.rt, "syn.project.info", json!({}))["revision"],
        revision,
    );

    let out = f.root.join("out.mid").to_string_lossy().to_string();
    let reply = ok(
        &mut f.rt,
        "syn.project.export_smf",
        json!({ "source_id": first, "path": out, "division": 480 }),
    );
    let expected = smf_file(
        0,
        480,
        &[mtrk(&[
            ev(0, &tempo(500_000)),
            ev(0, &cc(0, 64, 127)),
            ev(0, &note_on(0, 60, 100)),
            ev(240, &note_off(0, 60, 64)),
            ev(0, &note_on(1, 64, 90)),
            ev(240, &note_off(1, 64, 40)),
            ev(480, &eot()),
        ])],
    );
    assert_eq!(fs::read(&out).unwrap(), expected);
    assert_eq!(reply["bytes"], expected.len());
    assert_eq!(reply["report"]["rounded_count"], 0);
    assert_eq!(reply["report"]["max_error"], json!({ "num": 0, "den": 1 }));
    assert_eq!(fs::read(&path).unwrap(), original);
    assert_eq!(live_project(&f), before);
    let second = import(&mut f, &out);
    assert_ne!(first, second);

    let project = live_project(&f);
    assert_eq!(project.midi_sources.len(), 2);
    let second_id = synvelis_project::SourceId::from_tagged(&second).unwrap();
    let source = &project.midi_sources[&second_id];
    assert_eq!(source.division.ticks_per_quarter(), 480);
    assert_eq!(source.notes.len(), 2);
}

// ===========================================================================
// syn.app.capabilities — midi section
// ===========================================================================

/// The `midi` section reports the op surface `available`, the OS
/// backend split honestly (Windows implemented / real-port `NotRun`,
/// macOS+Linux unsupported), and the deferred formats listed.
#[test]
fn capabilities_reports_midi_section() {
    let mut f = fixture("caps");
    let caps = ok(&mut f.rt, "syn.app.capabilities", json!({}));
    let midi = &caps["midi"];
    assert_eq!(midi["smf"]["state"], "available");
    assert_eq!(midi["smf"]["formats"], json!(["format0", "format1"]));
    assert_eq!(midi["smf"]["division"], "ppqn 1..=32767");
    assert_eq!(
        midi["smf"]["ops"],
        json!(["syn.project.import_smf", "syn.project.export_smf"])
    );
    assert_eq!(midi["backend"]["windows"]["state"], "implemented");
    assert_eq!(midi["backend"]["windows"]["backend"], "winmm");
    assert_eq!(midi["backend"]["windows"]["real_port"], "not_run");
    assert_eq!(midi["backend"]["macos"]["state"], "unsupported");
    assert_eq!(midi["backend"]["linux"]["state"], "unsupported");
    let unsupported = midi["unsupported"].as_array().unwrap();
    for feature in ["smpte_division", "smf_format2", "midi2"] {
        assert!(
            unsupported
                .iter()
                .any(|u| u["feature"] == feature && u["state"] == "unsupported"),
            "missing unsupported entry for {feature}"
        );
    }
    let format2 = unsupported
        .iter()
        .find(|entry| entry["feature"] == "smf_format2")
        .expect("the DAW reports Format 2 explicitly");
    assert_eq!(
        format2["reason"],
        "not supported for DAW import, placement, or playback; native preview is read-only"
    );
}

// ===========================================================================
// clip→MIDI plan/compile/delivery evidence
// ===========================================================================

/// A MIDI-source clip plans through `plan_midi_clips` and compiles
/// to engine-frame wire events — recorded as adapter evidence on
/// every revision build. This fixture binds no instrument (no
/// processor, no host), so the delivery record stays honestly
/// `Unresolved`; staged delivery is `tim02_midi_delivery`'s gate.
#[test]
fn midi_clip_compiles_to_engine_frame_evidence() {
    let mut f = fixture("midi-clip");
    let path = write_smf(&f.root, "in.mid", &format0_notes());
    let source_id = import(&mut f, &path);
    add_midi_clip(&f, &source_id);

    let evidence = f.engine.midi_clip_evidence();
    assert_eq!(evidence.len(), 1, "{evidence:?}");
    let entry = &evidence[0];
    assert_eq!(entry.error, None);
    assert_ne!(entry.events.len(), 0);
    assert_eq!(entry.delivery, MidiClipDelivery::Unresolved);
    // Note on/off pairs land in engine frames in non-decreasing order.
    let frames: Vec<i64> = entry.events.iter().map(|(frame, _)| *frame).collect();
    let mut sorted = frames.clone();
    sorted.sort_unstable();
    assert_eq!(frames, sorted);
}

/// A muted MIDI clip produces no evidence entry — the plan pass
/// reports it as an explicit skip, never a silent play.
#[test]
fn muted_midi_clip_produces_no_evidence() {
    let mut f = fixture("midi-muted");
    let path = write_smf(&f.root, "in.mid", &format0_notes());
    let source_id = import(&mut f, &path);
    add_midi_clip(&f, &source_id);
    let clip_id = *live_project(&f).clips.keys().next().unwrap();
    apply_project(
        &f,
        ProjectOp::SetClipMuted {
            clip_id,
            muted: true,
        },
    );

    let evidence = f.engine.midi_clip_evidence();
    assert!(evidence.is_empty(), "{evidence:?}");
}

/// `sys.capabilities` lists both SMF ops — the op surface is
/// discoverable, matching the service's registered `OpInfo`s.
#[test]
fn sys_capabilities_lists_smf_ops() {
    let mut f = fixture("ops");
    let caps = ok(&mut f.rt, "sys.capabilities", json!({}));
    let ops = serde_json::to_string(&caps).expect("caps serializes");
    assert!(ops.contains("syn.project.import_smf"), "{ops}");
    assert!(ops.contains("syn.project.export_smf"), "{ops}");
    assert!(ops.contains("syn.project.inspect_smpte_smf"), "{ops}");
    assert!(ops.contains("syn.project.relocate_smpte_smf"), "{ops}");
    assert!(ops.contains("syn.project.export_smpte_original"), "{ops}");
}

fn smpte_wire(format: u16, division: u16) -> Vec<u8> {
    let first = mtrk(&[
        ev(0, &tempo(500_000)),
        ev(0, &note_on(0, 60, 100)),
        ev(2390, &note_off(0, 60, 64)),
        ev(10, &eot()),
    ]);
    let second = mtrk(&[
        ev(0, &tempo(1_000_000)),
        ev(0, &note_on(0, 62, 90)),
        ev(480, &note_off(0, 62, 64)),
        ev(20, &eot()),
    ]);
    let tracks = if format == 0 {
        vec![first]
    } else {
        vec![first, second]
    };
    smf_file(format, division, &tracks)
}

fn smpte_params(path: &str) -> Value {
    json!({
        "path": path,
        "absolute_origin": { "value": -137, "numerator": 1, "denominator": 1000 },
    })
}

fn smpte_blob_path(bundle: &Path, source_bytes: &[u8]) -> PathBuf {
    let digest = synvelis_project::ContentDigest::sha256(source_bytes).to_string();
    bundle
        .join("media/blobs/sha256")
        .join(digest.strip_prefix("sha256:").unwrap())
}

#[test]
fn import_smpte_original_undo_save_and_reopen_preserve_exact_file_without_playable_source() {
    let mut f = fixture_with_import_binding("smpte-original", true);
    let bundle = f.root.join("opened-bundle");
    ok(
        &mut f.rt,
        "syn.project.new",
        json!({ "path": bundle, "name": "SMPTE" }),
    );
    let original = smpte_wire(1, 0xe350);
    let source_file = write_smf(&f.root, "in.mid", &original);
    let receipt = ok(
        &mut f.rt,
        "syn.project.import_smpte_smf",
        smpte_params(&source_file),
    );
    assert_eq!(receipt["format"], 1);
    assert_eq!(receipt["division_raw"], 0xe350);
    assert_eq!(receipt["state"], "registered-original");
    assert_eq!(receipt["materialization"], "created");
    assert_eq!(receipt["saved"], false);
    assert_eq!(receipt["playable"], false);
    let authored = live_project(&f);
    let (id, source) = authored.smpte_smf_imports.first_key_value().unwrap();
    assert_eq!(receipt["import_id"], id.to_tagged());
    assert_eq!(source.native_end().value(), 2400);
    assert_eq!(source.absolute_origin().value(), -137);
    let blob = smpte_blob_path(&bundle, &original);
    assert_eq!(fs::read(&blob).unwrap(), original);
    assert_eq!(fs::read(&source_file).unwrap(), original);
    assert!(authored.sources.is_empty());
    assert!(authored.midi_sources.is_empty());
    assert!(authored.clips.is_empty());

    assert_eq!(ok(&mut f.rt, "syn.project.undo", json!({}))["undone"], true);
    assert!(live_project(&f).smpte_smf_imports.is_empty());
    assert!(live_project(&f).assets.is_empty());
    assert_eq!(fs::read(&blob).unwrap(), original);
    assert_eq!(ok(&mut f.rt, "syn.project.redo", json!({}))["redone"], true);
    assert_eq!(
        live_project(&f).smpte_smf_imports,
        authored.smpte_smf_imports
    );

    let repeated = ok(
        &mut f.rt,
        "syn.project.import_smpte_smf",
        smpte_params(&source_file),
    );
    assert_eq!(repeated["materialization"], "reused");
    assert_eq!(repeated["asset_id"], receipt["asset_id"]);
    assert_ne!(repeated["import_id"], receipt["import_id"]);
    assert_eq!(live_project(&f).assets.len(), 1);

    fs::remove_file(source_file).unwrap();
    ok(&mut f.rt, "syn.project.save", json!({}));
    let saved = live_project(&f);
    let mut reopened = fixture_with_import_binding("smpte-original-reopened", true);
    ok(
        &mut reopened.rt,
        "syn.project.open",
        json!({ "path": bundle }),
    );
    assert_eq!(
        live_project(&reopened).smpte_smf_imports,
        saved.smpte_smf_imports
    );
    assert_eq!(live_project(&reopened).assets, saved.assets);
    assert_eq!(source.verify_original(&fs::read(blob).unwrap()), Ok(()));
}

#[test]
fn import_smpte_rejects_format2_and_corrupt_readback_without_project_write() {
    let mut f = fixture_with_import_binding("smpte-refused", true);
    let bundle = f.root.join("bundle");
    ok(
        &mut f.rt,
        "syn.project.new",
        json!({ "path": bundle, "name": "SMF" }),
    );
    let before = live_project(&f);
    let revision = f.svc.borrow().app().workspace().session().revision();

    for (name, division) in [("two-ppqn.mid", 480), ("two-smpte.mid", 0xe350)] {
        let original = smpte_wire(2, division);
        let input = write_smf(&f.root, name, &original);
        let err = fail(
            &mut f.rt,
            "syn.project.import_smpte_smf",
            smpte_params(&input),
        );
        assert_eq!(err["details"]["smf_error"]["kind"], "unsupported", "{name}");
        assert!(!smpte_blob_path(&bundle, &original).exists(), "{name}");
    }

    let original = smpte_wire(0, 0xe350);
    let input = write_smf(&f.root, "smpte.mid", &original);
    let blob = smpte_blob_path(&bundle, &original);
    #[cfg(unix)]
    {
        let link = f.root.join("link.mid");
        std::os::unix::fs::symlink(&input, &link).unwrap();
        let refused = fail(
            &mut f.rt,
            "syn.project.import_smpte_smf",
            smpte_params(link.to_str().unwrap()),
        );
        assert_eq!(refused["code"], "invalid_params");
        assert!(!blob.exists());
    }

    let mut stale = smpte_params(&input);
    stale["expected_revision"] = json!(revision.0 + 1);
    let err = fail(&mut f.rt, "syn.project.import_smpte_smf", stale);
    assert_eq!(err["details"]["smf_error"]["kind"], "project_basis");
    assert!(!blob.exists());
    fs::create_dir_all(blob.parent().unwrap()).unwrap();
    let corrupt = vec![0x55; original.len()];
    fs::write(&blob, &corrupt).unwrap();
    let err = fail(
        &mut f.rt,
        "syn.project.import_smpte_smf",
        smpte_params(&input),
    );
    assert_eq!(err["code"], "service_error");
    assert_eq!(
        fs::read(blob).unwrap(),
        corrupt,
        "never replace the existing object"
    );
    assert_eq!(fs::read(input).unwrap(), original);
    assert_eq!(live_project(&f), before);
    assert_eq!(
        f.svc.borrow().app().workspace().session().revision(),
        revision
    );
}

fn inspect_smpte(f: &mut Fixture, import_id: &Value) -> Value {
    ok(
        &mut f.rt,
        "syn.project.inspect_smpte_smf",
        json!({ "import_id": import_id, "frame_rate": 48_000 }),
    )
}

fn relocate_smpte_request(basis: &Value, value: i64, denominator: u32) -> Value {
    json!({
        "basis": basis,
        "absolute_origin": { "value": value, "numerator": 1, "denominator": denominator },
        "frame_rate": 48_000,
    })
}

fn relocate_smpte(f: &mut Fixture, basis: &Value, value: i64, denominator: u32) -> Value {
    ok(
        &mut f.rt,
        "syn.project.relocate_smpte_smf",
        relocate_smpte_request(basis, value, denominator),
    )
}

fn assert_half_frame_at(position: &Value, floor: i64) {
    assert_eq!(position["frame"], floor, "{position}");
    let num = position["fraction_numerator"].as_u64().unwrap();
    let den = position["fraction_denominator"].as_u64().unwrap();
    assert!(
        den > 0 && u128::from(num) * 2 == u128::from(den),
        "{position}"
    );
}

fn selected_smpte_fixture(name: &str) -> (Fixture, PathBuf) {
    let mut f = fixture_with_import_binding(name, true);
    let bundle = f.root.join("bundle");
    ok(
        &mut f.rt,
        "syn.project.new",
        json!({ "path": bundle, "name": "SMPTE" }),
    );
    (f, bundle)
}

#[test]
fn smpte_signed_fractional_endpoints_are_exact_on_all_native_rates() {
    let (mut f, _) = selected_smpte_fixture("smpte-placement-rate");
    // 2400 native ticks at 80 ticks per timecode frame = 30 timecode frames,
    // independently of each track's tempo meta events.
    let clocks = [
        (0, 0xe850, 60_000), // 24 fps
        (1, 0xe750, 57_600), // 25 fps
        (0, 0xe350, 48_048), // 30 * 1001 / 30000 seconds
        (1, 0xe250, 48_000), // 30 fps
    ];
    for (format, division, length) in clocks {
        let bytes = smpte_wire(format, division);
        let path = write_smf(&f.root, &format!("{division}.mid"), &bytes);
        let original = ok(
            &mut f.rt,
            "syn.project.import_smpte_smf",
            smpte_params(&path),
        );
        let id = &original["import_id"];
        let inspected = inspect_smpte(&mut f, id);
        assert_eq!(inspected["changed"], false);
        assert_eq!(inspected["arrangement_clip"], false);
        assert_eq!(inspected["playable"], false);
        assert_eq!(
            inspected["basis"]["source"]["original_digest"],
            original["original_digest"]
        );
        let moved = relocate_smpte(&mut f, &inspected["basis"], -1, 96_000);
        assert_eq!(moved["changed"], true);
        assert_half_frame_at(&moved["frame_span"]["start"], -1);
        assert_half_frame_at(&moved["frame_span"]["end"], length - 1);
        assert_eq!(inspect_smpte(&mut f, id)["frame_span"], moved["frame_span"]);
        assert_eq!(fs::read(path).unwrap(), bytes);
    }
    let project = live_project(&f);
    assert_eq!(project.smpte_smf_imports.len(), 4);
    assert!(project.clips.is_empty() && project.midi_sources.is_empty());
}

#[test]
fn smpte_origin_edit_is_one_undo_tempo_invariant_and_reopens_without_input_file() {
    let (mut f, bundle) = selected_smpte_fixture("smpte-relocate-save");
    let original = smpte_wire(1, 0xe350);
    let input = write_smf(&f.root, "clip.mid", &original);
    let imported = ok(
        &mut f.rt,
        "syn.project.import_smpte_smf",
        smpte_params(&input),
    );
    let id = &imported["import_id"];
    let baseline = live_project(&f);
    let before = inspect_smpte(&mut f, id);
    let moved = relocate_smpte(&mut f, &before["basis"], 3, 96_000);
    assert_half_frame_at(&moved["frame_span"]["start"], 1);
    assert_half_frame_at(&moved["frame_span"]["end"], 48_049);
    let no_change = relocate_smpte(&mut f, &moved["basis"], 3, 96_000);
    assert_eq!(no_change["changed"], false);
    assert_eq!(no_change["basis"], moved["basis"]);
    let equivalent = relocate_smpte(&mut f, &moved["basis"], 6, 192_000);
    assert_eq!(
        equivalent, no_change,
        "equal rational origin must keep the retained base"
    );
    assert_eq!(ok(&mut f.rt, "syn.project.undo", json!({}))["undone"], true);
    assert_eq!(
        inspect_smpte(&mut f, id)["frame_span"],
        before["frame_span"]
    );
    assert_eq!(live_project(&f), baseline);
    assert_eq!(ok(&mut f.rt, "syn.project.redo", json!({}))["redone"], true);
    assert_eq!(inspect_smpte(&mut f, id)["frame_span"], moved["frame_span"]);
    assert_eq!(live_project(&f).assets, baseline.assets);
    apply_project(
        &f,
        ProjectOp::AddTempoEvent {
            tick: 1,
            bpm_milli: 37_000,
        },
    );
    assert_ne!(live_project(&f).tempo_map, baseline.tempo_map);
    assert_eq!(inspect_smpte(&mut f, id)["frame_span"], moved["frame_span"]);
    assert_eq!(fs::read(&input).unwrap(), original);
    fs::remove_file(input).unwrap();

    ok(&mut f.rt, "syn.project.save", json!({}));
    let mut reopened = fixture_with_import_binding("smpte-relocate-reopen", true);
    ok(
        &mut reopened.rt,
        "syn.project.open",
        json!({ "path": bundle }),
    );
    let reopened_geometry = inspect_smpte(&mut reopened, id);
    assert_eq!(reopened_geometry["frame_span"], moved["frame_span"]);
    assert_eq!(
        reopened_geometry["basis"]["source"]["absolute_origin"],
        moved["basis"]["source"]["absolute_origin"]
    );
    assert_eq!(
        fs::read(smpte_blob_path(&bundle, &original)).unwrap(),
        original
    );
}

#[test]
fn smpte_relocation_fails_closed_on_foreign_stale_corrupt_and_unrepresentable_input() {
    let (mut f, bundle) = selected_smpte_fixture("smpte-relocate-refusal");
    let original = smpte_wire(0, 0xe350);
    let input = write_smf(&f.root, "clip.mid", &original);
    let imported = ok(
        &mut f.rt,
        "syn.project.import_smpte_smf",
        smpte_params(&input),
    );
    let id = &imported["import_id"];
    let initial = inspect_smpte(&mut f, id)["basis"].clone();
    let before = live_project(&f);
    let mut foreign = initial.clone();
    foreign["source"]["project_id"] = json!(synvelis_project::ProjectId::new(u128::MAX));
    let mut stale = initial.clone();
    stale["source"]["revision"] = json!(initial["source"]["revision"].as_u64().unwrap() - 1);
    let mut changed_original = initial.clone();
    changed_original["source"]["original_digest"] =
        json!(synvelis_project::ContentDigest::sha256(b"other original"));
    for basis in [&foreign, &stale, &changed_original] {
        let err = fail(
            &mut f.rt,
            "syn.project.relocate_smpte_smf",
            relocate_smpte_request(basis, 1, 1),
        );
        assert_eq!(
            err["details"]["smf_error"]["kind"], "project_basis",
            "{err}"
        );
    }
    let overflow = fail(
        &mut f.rt,
        "syn.project.relocate_smpte_smf",
        relocate_smpte_request(&initial, i64::MAX, 1),
    );
    assert_eq!(overflow["details"]["smf_error"]["kind"], "frame_grid");
    assert_eq!(inspect_smpte(&mut f, id)["basis"], initial);

    let blob = smpte_blob_path(&bundle, &original);
    let corrupt = vec![0x42; original.len()];
    fs::write(&blob, &corrupt).unwrap();
    for (op, params) in [
        (
            "syn.project.inspect_smpte_smf",
            json!({ "import_id": id, "frame_rate": 48_000 }),
        ),
        (
            "syn.project.relocate_smpte_smf",
            relocate_smpte_request(&initial, 1, 1),
        ),
    ] {
        assert_eq!(fail(&mut f.rt, op, params)["code"], "service_error");
    }
    assert_eq!(fs::read(blob).unwrap(), corrupt);
    assert_eq!(fs::read(input).unwrap(), original);
    assert_eq!(live_project(&f), before);
    assert_eq!(
        f.svc.borrow().app().workspace().session().revision().0,
        initial["source"]["revision"].as_u64().unwrap()
    );
}

#[test]
fn smpte_edit_basis_is_retired_even_when_reloaded_project_bytes_are_identical() {
    let (mut f, _) = selected_smpte_fixture("smpte-identical-reload");
    let input = write_smf(&f.root, "clip.mid", &smpte_wire(0, 0xe350));
    let imported = ok(
        &mut f.rt,
        "syn.project.import_smpte_smf",
        smpte_params(&input),
    );
    let id = &imported["import_id"];
    ok(&mut f.rt, "syn.project.save", json!({}));
    let old_basis = inspect_smpte(&mut f, id)["basis"].clone();

    ok(&mut f.rt, "syn.project.reload", json!({}));
    let before = live_project(&f);
    let stale = fail(
        &mut f.rt,
        "syn.project.relocate_smpte_smf",
        relocate_smpte_request(&old_basis, 2, 1),
    );
    assert_eq!(stale["details"]["smf_error"]["kind"], "project_basis");
    assert_eq!(live_project(&f), before);
    let current_basis = inspect_smpte(&mut f, id)["basis"].clone();
    assert_eq!(old_basis["source"], current_basis["source"]);
    assert_ne!(old_basis["owner_epoch"], current_basis["owner_epoch"]);
    assert_eq!(
        relocate_smpte(&mut f, &current_basis, 2, 1)["changed"],
        true
    );
}

#[test]
fn smpte_original_export_round_trips_native_bytes_and_requires_a_new_project_origin() {
    let (mut f, bundle) = selected_smpte_fixture("smpte-export-roundtrip");
    let op = "syn.project.export_smpte_original";
    for (format, division) in [(0, 0xe850), (1, 0xe750), (0, 0xe350), (1, 0xe250)] {
        let original = smpte_wire(format, division);
        let input = write_smf(&f.root, &format!("input-{division}.mid"), &original);
        let imported = ok(
            &mut f.rt,
            "syn.project.import_smpte_smf",
            smpte_params(&input),
        );
        let import_id = &imported["import_id"];
        fs::remove_file(input).unwrap();
        let inspection = inspect_smpte(&mut f, import_id);
        let before = live_project(&f);
        let revision = f.svc.borrow().app().workspace().session().revision();
        let output = f.root.join(format!("out-{division}.mid"));
        let exported = ok(
            &mut f.rt,
            op,
            json!({ "basis": inspection["basis"], "path": output }),
        );
        assert_eq!(exported["import_id"], *import_id);
        assert_eq!(exported["format"], format);
        assert_eq!(exported["division_raw"], division);
        assert_eq!(exported["bytes"], original.len());
        assert_eq!(exported["state"], "exported-original");
        assert_eq!(exported["absolute_origin_embedded"], false);
        assert_eq!(exported["original_digest"], imported["original_digest"]);
        assert_eq!(fs::read(&output).unwrap(), original);
        assert_eq!(
            fs::read(smpte_blob_path(&bundle, &original)).unwrap(),
            original
        );
        assert_eq!(live_project(&f), before);
        assert_eq!(
            f.svc.borrow().app().workspace().session().revision(),
            revision
        );

        // An export is just the raw SMF. Re-import requires an explicit
        // timeline origin; it does not silently reuse the first Project's.
        let (mut reopened, dest) = selected_smpte_fixture(&format!("smpte-reimport-{division}"));
        let reimported = ok(
            &mut reopened.rt,
            "syn.project.import_smpte_smf",
            json!({ "path": output, "absolute_origin": { "value": -1, "numerator": 1, "denominator": 96_000 } }),
        );
        assert_eq!(reimported["format"], format);
        assert_eq!(reimported["division_raw"], division);
        assert_eq!(reimported["original_digest"], imported["original_digest"]);
        let reinspection = inspect_smpte(&mut reopened, &reimported["import_id"]);
        assert_eq!(reinspection["native_end"], inspection["native_end"]);
        assert_half_frame_at(&reinspection["frame_span"]["start"], -1);
        assert_ne!(
            reinspection["frame_span"]["start"],
            inspection["frame_span"]["start"]
        );
        assert_eq!(
            fs::read(smpte_blob_path(&dest, &original)).unwrap(),
            original
        );
    }
}

#[test]
fn smpte_original_export_never_overwrites_and_refuses_retired_or_corrupt_originals() {
    let (mut f, bundle) = selected_smpte_fixture("smpte-export-refusal");
    let original = smpte_wire(1, 0xe350);
    let source_file = write_smf(&f.root, "input.mid", &original);
    let imported = ok(
        &mut f.rt,
        "syn.project.import_smpte_smf",
        smpte_params(&source_file),
    );
    let id = &imported["import_id"];
    let op = "syn.project.export_smpte_original";
    ok(&mut f.rt, "syn.project.save", json!({}));
    let prior = inspect_smpte(&mut f, id)["basis"].clone();
    ok(&mut f.rt, "syn.project.reload", json!({}));
    let inspection = inspect_smpte(&mut f, id);
    assert_eq!(inspection["basis"]["source"], prior["source"]);
    let before = live_project(&f);
    let revision = f.svc.borrow().app().workspace().session().revision();

    let target = f.root.join("output.mid");
    let err = fail(&mut f.rt, op, json!({ "basis": prior, "path": target }));
    assert_eq!(err["details"]["smf_error"]["kind"], "project_basis");
    assert!(!target.exists());

    fs::write(&target, b"do not replace").unwrap();
    let err = fail(
        &mut f.rt,
        op,
        json!({ "basis": inspection["basis"], "path": target }),
    );
    assert_eq!(err["details"]["io_error"]["kind"], "AlreadyExists");
    assert_eq!(fs::read(&target).unwrap(), b"do not replace");

    let blob = smpte_blob_path(&bundle, &original);
    let corrupt = vec![0x2b; original.len()];
    fs::write(&blob, &corrupt).unwrap();
    let absent = f.root.join("invalid.mid");
    let err = fail(
        &mut f.rt,
        op,
        json!({ "basis": inspection["basis"], "path": absent }),
    );
    assert_eq!(err["code"], "service_error");
    assert!(!absent.exists());
    assert_eq!(fs::read(blob).unwrap(), corrupt);
    assert_eq!(fs::read(source_file).unwrap(), original);
    assert_eq!(live_project(&f), before);
    assert_eq!(
        f.svc.borrow().app().workspace().session().revision(),
        revision
    );
}

fn attach_smpte_test_lane(f: &Fixture) -> (synvelis_project::TrackId, synvelis_project::LaneId) {
    apply_project(
        f,
        ProjectOp::AddTrack {
            name: "Clock lane".to_owned(),
        },
    );
    let track_id = *live_project(f).tracks.last_key_value().unwrap().0;
    apply_project(f, ProjectOp::AddLane { track_id });
    (track_id, live_project(f).tracks[&track_id].lane_ids[0])
}

fn smpte_place_request(
    basis: &Value,
    track_id: synvelis_project::TrackId,
    lane_id: synvelis_project::LaneId,
) -> Value {
    json!({
        "basis": basis,
        "track_id": track_id,
        "lane_id": lane_id,
        "absolute_origin": { "value": -1, "numerator": 1, "denominator": 96_000 },
        "frame_rate": 48_000,
    })
}

#[test]
fn place_native_smpte_clip_on_the_real_lane_undo_redo_tempo_and_reopen() {
    let (mut f, bundle) = selected_smpte_fixture("smpte-real-lane");
    let (track, lane) = attach_smpte_test_lane(&f);
    let original = smpte_wire(1, 0xe350);
    let input = write_smf(&f.root, "native.mid", &original);
    let imported = ok(
        &mut f.rt,
        "syn.project.import_smpte_smf",
        smpte_params(&input),
    );
    let before = live_project(&f);
    let source_id = &imported["import_id"];
    let basis = inspect_smpte(&mut f, source_id)["basis"].clone();
    let placed = ok(
        &mut f.rt,
        "syn.project.place_smpte_clip",
        smpte_place_request(&basis, track, lane),
    );
    assert_eq!(placed["state"], "placed-absolute");
    assert_eq!(placed["playable"], false);
    assert_half_frame_at(&placed["frame_span"]["start"], -1);
    assert_half_frame_at(&placed["frame_span"]["end"], 48_047);
    let project = live_project(&f);
    let id = *project.smpte_smf_clips.first_key_value().unwrap().0;
    assert_eq!(placed["clip_id"], id.to_tagged());
    assert_eq!(project.lanes[&lane].clip_ids, vec![id]);
    assert_eq!(project.smpte_smf_imports, before.smpte_smf_imports);
    assert!(project.clips.is_empty() && project.midi_sources.is_empty());
    let engine = session_config(f.root.join("unused-media")).engine;
    let (legacy_midi, _) = synvelis_player::lowering::plan_midi_clips(&project, &engine);
    let (audio, skipped) = synvelis_player::lowering::plan_playbacks(&project, &|_| None, &engine);
    assert!(legacy_midi.is_empty() && audio.is_empty());
    assert_eq!(
        skipped,
        vec![synvelis_player::lowering::SkippedPlayback::UnsupportedSmpteSmf { clip_id: id }],
    );
    let rows = f.svc.borrow().app().arrangement_rows();
    let [row] = rows.as_slice() else {
        panic!("one existing arrangement row: {rows:?}")
    };
    assert_eq!(row.clip, id.to_tagged());
    assert_eq!(row.source, source_id.as_str().unwrap());
    assert!((row.start_seconds.unwrap() + 1.0 / 96_000.0).abs() < 1e-12);
    assert!((row.end_seconds.unwrap() - (1.001 - 1.0 / 96_000.0)).abs() < 1e-12);

    assert_eq!(ok(&mut f.rt, "syn.project.undo", json!({}))["undone"], true);
    assert_eq!(live_project(&f), before);
    assert_eq!(ok(&mut f.rt, "syn.project.redo", json!({}))["redone"], true);
    assert_eq!(live_project(&f), project);
    apply_project(
        &f,
        ProjectOp::AddTempoEvent {
            tick: 1,
            bpm_milli: 37_000,
        },
    );
    assert_eq!(f.svc.borrow().app().arrangement_rows(), rows);
    fs::remove_file(input).unwrap();
    ok(&mut f.rt, "syn.project.save", json!({}));

    let mut opened = fixture_with_import_binding("smpte-real-lane-reopen", true);
    ok(
        &mut opened.rt,
        "syn.project.open",
        json!({ "path": bundle }),
    );
    assert_eq!(
        live_project(&opened).smpte_smf_clips,
        project.smpte_smf_clips
    );
    assert_eq!(live_project(&opened).lanes[&lane].clip_ids, vec![id]);
    assert_eq!(opened.svc.borrow().app().arrangement_rows(), rows);
    assert_eq!(
        fs::read(smpte_blob_path(&bundle, &original)).unwrap(),
        original
    );
}

#[test]
fn smpte_lane_conflicts_fail_closed_and_remove_preserves_the_original() {
    let (mut f, _) = selected_smpte_fixture("smpte-real-lane-conflict");
    let (track, lane) = attach_smpte_test_lane(&f);
    let (other_track, _) = attach_smpte_test_lane(&f);
    let input = write_smf(&f.root, "native.mid", &smpte_wire(0, 0xe350));
    let imported = ok(
        &mut f.rt,
        "syn.project.import_smpte_smf",
        smpte_params(&input),
    );
    let source_id = &imported["import_id"];
    let prior = live_project(&f);
    let basis = inspect_smpte(&mut f, source_id)["basis"].clone();
    let place_op = "syn.project.place_smpte_clip";
    let wrong_owner = fail(
        &mut f.rt,
        place_op,
        smpte_place_request(&basis, other_track, lane),
    );
    assert_eq!(wrong_owner["details"]["smf_error"]["kind"], "project_basis");
    assert_eq!(live_project(&f), prior);

    let placed = ok(
        &mut f.rt,
        place_op,
        smpte_place_request(&basis, track, lane),
    );
    let next = live_project(&f);
    let stale = fail(
        &mut f.rt,
        place_op,
        smpte_place_request(&basis, track, lane),
    );
    assert_eq!(stale["details"]["smf_error"]["kind"], "project_basis");
    let fresh = inspect_smpte(&mut f, source_id)["basis"].clone();
    let duplicate = fail(
        &mut f.rt,
        place_op,
        smpte_place_request(&fresh, track, lane),
    );
    assert_eq!(duplicate["details"]["smf_error"]["kind"], "project_basis");
    {
        let mut svc = f.svc.borrow_mut();
        let session = svc.app_mut().workspace_mut().session_mut();
        let revision = session.revision();
        assert!(
            session
                .apply(ProjectOp::RemoveLane { lane_id: lane }, revision)
                .is_err()
        );
        assert_eq!(session.revision(), revision);
    }
    assert_eq!(live_project(&f), next);

    let removed = ok(
        &mut f.rt,
        "syn.project.remove_smpte_clip",
        json!({ "basis": fresh, "clip_id": placed["clip_id"] }),
    );
    assert_eq!(removed["state"], "removed");
    assert_eq!(
        live_project(&f).lanes[&lane].clip_ids,
        Vec::<synvelis_project::ClipId>::new()
    );
    assert!(live_project(&f).smpte_smf_clips.is_empty());
    assert_eq!(live_project(&f).smpte_smf_imports, prior.smpte_smf_imports);
    assert_eq!(ok(&mut f.rt, "syn.project.undo", json!({}))["undone"], true);
    assert_eq!(live_project(&f), next);
}

#[path = "tim02_smf_app/smf_velocity.rs"]
mod smf_velocity;
