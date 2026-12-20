//! TIM-02: exercise PPQN and SMF together through the real headless app ops.
//! Direct project ops only arrange the clip fixture, not the behavior under test.

use std::cell::RefCell;
use std::fs;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

use ruviform_ui::ipc::{ErrorBody, Event};
use ruviform_ui::{
    BackendReport, CallOutcome, DataRegistry, OpInfo, Service, ServiceContext, UiRuntime,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use synvelis_app::{AppService, SynvelisApp};
use synvelis_project::{
    ClipExtent, ClipId, ClipPlacement, ClipPlayback, MidiSource, MusicalDuration, MusicalTick,
    PlaybackMapping, Project, ProjectOp, SmfDocument, SmfEventKind, SourceFrame, SourceId,
    SourceRange, TimeAnchor, parse_smf,
};

// Format 1, three tracks, division 480. At tick 240 on channel 0, pedal
// down precedes note-on; their order is significant even at the same tick.
const INPUT: &[u8] = b"MThd\x00\x00\x00\x06\x00\x01\x00\x03\x01\xe0\
    MTrk\x00\x00\x00\x13\
    \x00\xff\x51\x03\x07\xa1\x20\x87\x40\xff\x51\x03\x06\x1a\x80\x00\xff\x2f\x00\
    MTrk\x00\x00\x00\x17\
    \x81\x70\xb0\x40\x7f\x00\x90\x3c\x64\x81\x70\xb0\x40\x00\
    \x81\x70\x80\x3c\x40\x00\xff\x2f\x00\
    MTrk\x00\x00\x00\x11\
    \x00\xb1\x40\x40\x78\x91\x40\x5a\x82\x68\x81\x40\x28\x00\xff\x2f\x00";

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
    service: Rc<RefCell<AppService>>,
    root: PathBuf,
}

impl Fixture {
    fn new(label: &str) -> Self {
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        let root = synvelis_test_support::test_tmp_dir().join(format!(
            "syn-tim02-cross-{label}-{}-{}",
            std::process::id(),
            nonce.as_nanos()
        ));
        fs::create_dir(&root).unwrap();
        let app = SynvelisApp::new(BackendReport::available("headless", "test".into()));
        let service = Rc::new(RefCell::new(AppService::new(app)));
        let mut rt = UiRuntime::new(DataRegistry::new());
        rt.register_service(SharedService(service.clone())).unwrap();
        let mut fixture = Self { rt, service, root };
        fixture.ok(
            "syn.project.new",
            json!({"path": fixture.root.join("project"), "name": label}),
        );
        fixture
    }

    fn call(&mut self, op: &str, params: Value) -> Result<Value, ErrorBody> {
        self.rt
            .dispatch_op("tim02-cross", op, params)
            .into_iter()
            .find_map(|event| match event {
                Event::Result {
                    ok, data, error, ..
                } => Some(if ok {
                    Ok(data.expect("successful reply data"))
                } else {
                    Err(error.expect("failed reply error"))
                }),
                _ => None,
            })
            .unwrap_or_else(|| panic!("{op} returned no result"))
    }

    fn ok(&mut self, op: &str, params: Value) -> Value {
        self.call(op, params)
            .unwrap_or_else(|err| panic!("{op} failed: {err:?}"))
    }

    fn info(&mut self) -> Value {
        self.ok("syn.project.info", json!({}))
    }

    fn project(&self) -> Project {
        self.service
            .borrow()
            .app()
            .workspace()
            .session()
            .project()
            .clone()
    }

    fn arrange_clip(&self, source_id: SourceId, anchor: i64) -> ClipId {
        let mut service = self.service.borrow_mut();
        let session = service.app_mut().workspace_mut().session_mut();
        session
            .apply(
                ProjectOp::AddTrack {
                    name: "MIDI".into(),
                },
                session.revision(),
            )
            .unwrap();
        let track_id = *session.project().tracks.keys().next().unwrap();
        session
            .apply(ProjectOp::AddLane { track_id }, session.revision())
            .unwrap();
        let lane_id = *session.project().tracks[&track_id].lane_ids.last().unwrap();
        session
            .apply(
                ProjectOp::AddClip {
                    lane_id,
                    source_id,
                    placement: placement(anchor, 1_920),
                    playback: ClipPlayback {
                        source_region: SourceRange::try_new(
                            SourceFrame::ZERO,
                            SourceFrame::new(960).unwrap(),
                        )
                        .unwrap(),
                        mapping: PlaybackMapping::Natural,
                    },
                },
                session.revision(),
            )
            .unwrap();
        *session.project().clips.keys().next().unwrap()
    }

    fn import(&mut self, filename: &str, len: usize) -> SourceId {
        let path = self.root.join(filename);
        let revision = self.info()["revision"].as_u64().unwrap();
        let reply = self.ok(
            "syn.project.import_smf",
            json!({"path": path, "expected_revision": revision}),
        );
        let source = SourceId::from_tagged(reply["source_id"].as_str().unwrap()).unwrap();
        assert_eq!(
            reply["import"],
            json!({
                "format": "format1", "division": 480, "tracks": 3, "controllers": 3, "bytes": len
            })
        );
        assert_eq!(reply["notes"], 2);
        assert_eq!(reply["path"], json!(path));
        assert_eq!(reply["revision"], revision + 1);
        assert_eq!(reply["revision"], self.info()["revision"]);
        source
    }

    fn export(&mut self, source: SourceId, filename: &str, explicit: bool) -> (Vec<u8>, Value) {
        let path = self.root.join(filename);
        let mut params = json!({"source_id": source.to_tagged(), "path": path});
        if explicit {
            params["division"] = json!(480);
            params["format"] = json!("format1");
        }
        let info = self.info();
        let reply = self.ok("syn.project.export_smf", params);
        let bytes = fs::read(&path).unwrap();
        assert_eq!(reply["source_id"], source.to_tagged());
        assert_eq!(reply["path"], json!(path));
        assert_eq!(reply["format"], "format1");
        assert_eq!(reply["division"], 480);
        assert_eq!(reply["bytes"], bytes.len());
        let report = &reply["report"];
        assert_eq!(report["event_count"], 12);
        assert_eq!(report["exact_count"], report["event_count"]);
        assert_eq!(report["rounded_count"], 0);
        assert_eq!(report["max_error"], json!({"num": 0, "den": 1}));
        assert_eq!(report["unsupported_events"], json!([]));
        assert_eq!(self.info(), info, "export must not mutate the project");
        (bytes, report.clone())
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn placement(anchor: i64, extent: i64) -> ClipPlacement {
    ClipPlacement {
        anchor: TimeAnchor::Musical(MusicalTick::new(anchor)),
        extent: ClipExtent::Musical(MusicalDuration::new(extent).unwrap()),
    }
}

fn note_tuples(source: &MidiSource) -> Vec<(u8, u8, i64, i64)> {
    let mut notes: Vec<_> = source
        .notes
        .values()
        .map(|n| (n.key, n.velocity, n.start.value(), n.len.value()))
        .collect();
    notes.sort_unstable();
    notes
}

fn assert_native(project: &Project, baseline: &Project) {
    assert_eq!(project.smf_documents, baseline.smf_documents);
    assert_eq!(project.midi_sources, baseline.midi_sources);
}

fn assert_fixture_provenance(doc: &SmfDocument) {
    let count = |predicate: fn(&SmfEventKind) -> bool| {
        doc.tracks
            .iter()
            .flat_map(|t| &t.events)
            .filter(|e| predicate(&e.kind))
            .count()
    };
    assert_eq!(count(|k| matches!(k, SmfEventKind::Tempo { .. })), 2);
    assert_eq!(
        count(|k| matches!(k, SmfEventKind::Cc { controller: 64, .. })),
        3
    );
}

#[test]
fn exact_ppqn_preserves_source_across_app_round_trip() {
    verify_chain("exact", 3_840, 480, placement(1_920, 960), false);
}

#[test]
fn exact_reject_then_floor_preserves_source_across_app_round_trip() {
    // 37 * 1000/960 = 38 + 13/24, so floor differs from both ceil and nearest.
    verify_chain("floor", 37, 1_000, placement(38, 2_000), true);
}

fn verify_chain(label: &str, anchor: i64, new_ppqn: u32, expected: ClipPlacement, reject: bool) {
    let mut f = Fixture::new(label);
    assert_eq!(f.info()["ppqn"], 960);
    fs::write(f.root.join("input.mid"), INPUT).unwrap();
    let source = f.import("input.mid", INPUT.len());
    let clip = f.arrange_clip(source, anchor);
    let before = f.project();
    assert_eq!(before.clips[&clip].placement, placement(anchor, 1_920));
    let doc = parse_smf(INPUT).unwrap();
    assert_eq!(before.smf_documents[&source], doc);
    assert_eq!(
        before.midi_sources[&source].division.ticks_per_quarter(),
        480
    );
    let notes = note_tuples(&before.midi_sources[&source]);
    assert_eq!(notes, [(60, 100, 240, 480), (64, 90, 120, 360)]);
    assert_fixture_provenance(&doc);
    let golden = f.export(source, "before.mid", true);
    assert_native(&f.project(), &before);

    let info = f.info();
    let mut params = json!({"old_ppqn": 960, "new_ppqn": new_ppqn, "policy": "exact",
        "expected_revision": info["revision"]});
    let rejection = if reject {
        let err = f.call("syn.project.set_ppqn", params.clone()).unwrap_err();
        let err = serde_json::to_value(err).unwrap();
        assert_eq!(err["code"], "invalid_params");
        assert!(
            err["details"].is_null(),
            "PPQN rejection carries no typed details"
        );
        assert_eq!(f.info(), info);
        assert_eq!(f.project(), before, "exact rejection must be atomic");
        params["policy"] = json!("round");
        params["rounding"] = json!("floor");
        Some(err["code"].clone())
    } else {
        None
    };
    let reply = f.ok("syn.project.set_ppqn", params);
    assert_eq!(reply["ppqn"], new_ppqn);
    assert_eq!(reply["revision"], info["revision"].as_u64().unwrap() + 1);
    assert_eq!(f.info(), reply);
    let after = f.project();
    assert_eq!(after.ppqn.0, new_ppqn);
    assert_eq!(after.clips[&clip].placement, expected);
    assert_eq!(after.clips[&clip].playback, before.clips[&clip].playback);
    assert_native(&after, &before);
    assert_eq!(f.export(source, "changed.mid", true), golden);
    assert_native(&f.project(), &before);

    f.ok("syn.project.save", json!({}));
    assert_native(&f.project(), &before);
    // An unsaved grid change makes a no-op reload fail the saved-state checks.
    f.ok(
        "syn.project.set_ppqn",
        json!({"old_ppqn": new_ppqn, "new_ppqn": 960, "policy": "round", "rounding": "floor"}),
    );
    assert_eq!(f.info()["ppqn"], 960);
    f.ok("syn.project.reload", json!({}));
    assert_eq!(f.info()["ppqn"], new_ppqn);
    let reloaded = f.project();
    assert_eq!(reloaded.clips[&clip], after.clips[&clip]);
    assert_native(&reloaded, &before);
    assert_eq!(f.export(source, "explicit.mid", true), golden);
    assert_native(&f.project(), &before);
    let (bytes, report) = f.export(source, "default.mid", false);
    assert_eq!((&bytes, &report), (&golden.0, &golden.1));
    assert_native(&f.project(), &before);
    assert_eq!(
        parse_smf(&bytes).unwrap(),
        doc,
        "track and event order must survive"
    );

    let second = f.import("explicit.mid", bytes.len());
    assert_ne!(source, second);
    let end = f.project();
    assert_eq!(end.smf_documents.len(), 2);
    assert_eq!(end.midi_sources.len(), 2);
    assert_eq!(end.smf_documents[&source], doc);
    assert_eq!(end.smf_documents[&second], doc);
    assert_eq!(end.midi_sources[&source], before.midi_sources[&source]);
    assert_eq!(end.midi_sources[&second].division.ticks_per_quarter(), 480);
    assert_eq!(note_tuples(&end.midi_sources[&second]), notes);

    eprintln!(
        "{label}: reject={rejection:?} source={source} reimport={second} bytes={} sha256={:x} report={report}",
        bytes.len(),
        Sha256::digest(&bytes),
    );
}
