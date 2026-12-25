//! AUT-F03-B: actual App slot/endpoint/Learn/project transaction and
//! device-boundary clock. RF `MockBackend` and callback-driven finite PCM;
//! not a physical MIDI/Windows/GPUI measurement.

use ruviform_audio_core::midi_input::{
    MidiInputInfo, MidiPortCapabilities, MidiPortOrigin, TimedMidiInput, mock::MockBackend,
};
use ruviform_media_core::{
    ClockAnchor, ClockDomainId, ClockEpochId, EngineFrame, InputStamp, MidiChannel, MidiController,
    MidiEvent, MidiGroup, MidiKind, MidiValue, TimestampProvenance,
};
use ruviform_media_reader::PrefetchConfig;
use ruviform_ui::BackendReport;
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};
use synvelis_app::{
    SessionEngineConfig, SynvelisApp, compose_routing_engine, compose_split_routing_engine,
    controller_input::{
        ControllerAppError, ControllerInputFault, ControllerLearnChoice, ControllerLearnProgress,
        ControllerSlotStatus,
    },
};
use synvelis_player::{
    PumpPolicy,
    fixture::{fixture_sample_f32, write_fixture},
    import::{ImportRequest, import_local},
    lowering::EngineConfig,
};
use synvelis_project::{
    AutomationTimeScope, BuildBudget, BuildMode, ClipExtent, ClipPlacement, ClipPlayback, Command,
    ControlOwner, ControllerSourceId, MASTER_FADER_RAW, MediaDuration, MediaTimeValue,
    ParamMapping, ParameterRole, ParameterTargetId, PlaybackMapping, ProjectController, ProjectOp,
    ProjectRevision, RuntimeClockEpochRef, RuntimeInstanceId, SourceFrame, SourceRange, TimeAnchor,
    ValueKind,
};

const BLOCK: usize = 256;
const DOMAIN: ClockDomainId = ClockDomainId::new(77);
const OTHER: ClockDomainId = ClockDomainId::new(78);
static SEQ: AtomicU64 = AtomicU64::new(0);

struct Scratch(PathBuf);
impl Scratch {
    fn new() -> Self {
        loop {
            let root = synvelis_test_support::test_tmp_dir().join(format!(
                "syn-controller-app-{}-{}",
                std::process::id(),
                SEQ.fetch_add(1, Ordering::Relaxed)
            ));
            match fs::create_dir(&root) {
                Ok(()) => return Self(root),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(e) => panic!("allocate test fixture: {e}"),
            }
        }
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn app() -> SynvelisApp {
    SynvelisApp::new(BackendReport::available(
        "gpui",
        "controller-headless".into(),
    ))
}

fn config(root: &Path, epoch: u64) -> SessionEngineConfig {
    SessionEngineConfig {
        media_root: root.join("media"),
        engine: EngineConfig {
            sample_rate: 48_000,
            channels: 2,
            block_frames: BLOCK,
        },
        prefetch: PrefetchConfig {
            block_frames: BLOCK,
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
        runtime_instance: RuntimeInstanceId(epoch),
        device_clock_epoch: RuntimeClockEpochRef(epoch),
        engine_config_generation: epoch,
    }
}

// The composition attaches before the first revision. Start the real
// current Project through the same EnginePort bootstrap used by loaded
// production projects, without manufacturing a Project edit/clock.
fn publish_current(app: &SynvelisApp, mut engine: impl synvelis_workspace::EnginePort) {
    let session = app.workspace().session();
    engine.on_project_revision_for_owner(
        session.project(),
        session.revision(),
        &session.controller().baseline_identity(),
    );
}

fn apply(c: &mut ProjectController, op: ProjectOp) {
    c.apply(Command {
        expected_revision: c.live_revision(),
        op,
    })
    .unwrap();
}
fn slot(c: &mut ProjectController, name: &str) -> ControllerSourceId {
    let id = ControllerSourceId::new(c.peek_raw_id());
    apply(c, ProjectOp::AddControllerSource { name: name.into() });
    id
}
fn target(c: &mut ProjectController) -> ParameterTargetId {
    let id = ParameterTargetId::new(c.peek_raw_id());
    apply(
        c,
        ProjectOp::AddParameterTarget {
            name: "another parameter".into(),
            owner: ControlOwner::Project,
            role: ParameterRole::Generic,
            time_scope: AutomationTimeScope::ProjectMusical,
            kind: ValueKind::Continuous,
            mapping: ParamMapping::Linear,
            capability: None,
            base: 0.5,
        },
    );
    id
}

fn finite_clip(app: &mut SynvelisApp, root: &Path) {
    let wav = root.join("deterministic.wav");
    let frames = 4 * BLOCK;
    write_fixture(&wav, 2, 48_000, frames).unwrap();
    let c = app.workspace_mut().session_mut().controller_mut();
    let source = import_local(
        c,
        &ImportRequest {
            path: wav,
            staging_root: root.join("staging"),
            media_root: root.join("media"),
            resume: None,
        },
    )
    .unwrap()
    .commit
    .source_id;
    apply(
        c,
        ProjectOp::AddTrack {
            name: "finite PCM".into(),
        },
    );
    let track = *c.live().tracks.keys().next_back().unwrap();
    apply(c, ProjectOp::AddTrackStrip { track_id: track });
    apply(c, ProjectOp::AddLane { track_id: track });
    let lane = c.live().tracks[&track].lane_ids[0];
    apply(
        c,
        ProjectOp::AddClip {
            lane_id: lane,
            source_id: source,
            placement: ClipPlacement {
                anchor: TimeAnchor::Absolute(MediaTimeValue::new(0, 1, 48_000).unwrap()),
                extent: ClipExtent::Absolute(
                    MediaDuration::new(i64::try_from(frames).unwrap(), 1, 48_000).unwrap(),
                ),
            },
            playback: ClipPlayback {
                source_region: SourceRange::try_new(
                    SourceFrame::new(0).unwrap(),
                    SourceFrame::new(i64::try_from(frames).unwrap()).unwrap(),
                )
                .unwrap(),
                mapping: PlaybackMapping::Natural,
            },
        },
    );
}

#[test]
fn both_actual_callback_paths_expose_reserved_device_timeline_for_finite_pcm() {
    let root = Scratch::new();
    let mut legacy = app();
    finite_clip(&mut legacy, &root.0);
    let engine = compose_routing_engine(&mut legacy, config(&root.0, 4), Vec::new());
    assert!(legacy.controller_observed_clock().is_none());
    publish_current(&legacy, engine.clone());
    assert!(engine.last_prepare_error().is_none());
    let report = engine.run(2, PumpPolicy::Every(1)).unwrap();
    assert_eq!(report.frames, (2 * BLOCK) as u64);
    for (channel, plane) in report.pcm.iter().enumerate() {
        assert_eq!(plane.len(), 2 * BLOCK);
        for (frame, &actual) in plane.iter().enumerate() {
            assert_eq!(
                actual.to_bits(),
                fixture_sample_f32(channel, frame).to_bits()
            );
        }
    }
    assert_eq!(
        legacy.controller_observed_clock().unwrap().0,
        EngineFrame::new(ClockEpochId::new(4), (2 * BLOCK) as u64)
    );
    assert_eq!(engine.non_finite_stats().affected_blocks, 0);
    assert_eq!(engine.non_finite_stats().affected_samples, 0);

    let root = Scratch::new();
    let mut split_app = app();
    finite_clip(&mut split_app, &root.0);
    let split =
        compose_split_routing_engine(&mut split_app, config(&root.0, 9), Vec::new()).unwrap();
    publish_current(&split_app, split.control.clone());
    let control = split.control;
    assert!(control.last_prepare_error().is_none());
    let mut callback = split.callback;
    let device = control.device_input().unwrap();
    for _ in 0..4 {
        let _ = control.pump_prefetch();
    }
    assert!(split_app.controller_observed_clock().is_none());
    callback.process(0).unwrap();
    assert!(split_app.controller_observed_clock().is_none());
    for block in 0..2 {
        callback.process(BLOCK).unwrap();
        let pcm = callback.rt().output_reader(device).unwrap();
        for ch in 0..2 {
            for (offset, &sample) in pcm.data.channel(ch).unwrap()[..BLOCK].iter().enumerate() {
                assert_eq!(
                    sample.to_bits(),
                    fixture_sample_f32(ch, block * BLOCK + offset).to_bits()
                );
            }
        }
        assert_eq!(
            split_app.controller_observed_clock().unwrap().0,
            EngineFrame::new(ClockEpochId::new(9), ((block + 1) * BLOCK) as u64)
        );
    }
    assert_eq!(control.non_finite_stats().affected_blocks, 0);
    assert_eq!(control.non_finite_stats().affected_samples, 0);
    let witness = split_app.controller_observed_clock();
    split_app.ui_pump(); // no physical callback and hence no invented advance
    assert_eq!(split_app.controller_observed_clock(), witness);
}

fn info(id: &str, domain: ClockDomainId) -> MidiInputInfo {
    MidiInputInfo::new(
        id.into(),
        "identical label".into(),
        MidiPortOrigin::External,
        MidiPortCapabilities::stamped(false, domain),
    )
}

fn anchor(app: &SynvelisApp, domain: ClockDomainId) -> ClockAnchor {
    let (now, base) = app.controller_observed_clock().unwrap();
    ClockAnchor {
        domain,
        stamp_ticks: 0,
        stamp_base: base,
        frame: EngineFrame::new(now.epoch(), 0),
        calibration: TimestampProvenance::Carried,
    }
}

fn cc(app: &SynvelisApp, domain: ClockDomainId, ticks: u64, value: u8) -> TimedMidiInput {
    let (_, base) = app.controller_observed_clock().unwrap();
    TimedMidiInput {
        stamp: InputStamp {
            ticks,
            base,
            domain,
            provenance: TimestampProvenance::Carried,
        },
        event: MidiEvent {
            group: MidiGroup::ZERO,
            channel: MidiChannel::new(2).unwrap(),
            kind: MidiKind::ControlChange {
                controller: MidiController::new(74).unwrap(),
                value: MidiValue::from_u7(value),
            },
        },
    }
}

fn revision(app: &SynvelisApp) -> ProjectRevision {
    app.workspace().session().revision()
}

fn create_reviewed_mapping(
    app: &mut SynvelisApp,
    callback: &mut synvelis_app::SessionRoutingCallback,
    device: synvelis_player::PortId,
    a: ControllerSourceId,
    master: ParameterTargetId,
    pa: &ruviform_audio_core::midi_input::mock::MockPort,
    pb: &ruviform_audio_core::midi_input::mock::MockPort,
) -> synvelis_project::ControllerMapping {
    let before = app.workspace().session().project().clone();
    let rev = revision(app);
    app.set_ui_now(0);
    pa.push(cc(app, DOMAIN, BLOCK as u64 - 1, 1));
    let learn = app.begin_controller_learn(a, master).unwrap();
    pa.push(cc(app, DOMAIN, BLOCK as u64 + 1, 64));
    pb.push(cc(app, OTHER, BLOCK as u64 + 1, 99));
    app.set_ui_now(1);
    app.ui_pump(); // no callback progress: pending input must not be read
    assert_eq!(pa.pending_len(), 1);
    assert_eq!(
        app.controller_learn_progress(),
        ControllerLearnProgress::Armed(learn)
    );
    callback.process(BLOCK).unwrap();
    app.ui_pump();
    assert_eq!(
        app.controller_learn_progress(),
        ControllerLearnProgress::Candidate(learn)
    );
    let review = app.review_controller_learn(learn).unwrap();
    assert_eq!(review.source(), a);
    assert_eq!(review.target(), master);
    assert_eq!(review.revision(), rev);
    assert_eq!(
        (
            review.address().channel(),
            review.address().controller(),
            review.value()
        ),
        (2, 74, 64)
    );
    assert!(review.conflict().is_none());
    assert_eq!(review.stamp().domain, DOMAIN);
    assert_eq!(review.stamp().ticks, BLOCK as u64 + 1);
    assert_eq!(review.frame().frame(), BLOCK as u64 + 1);
    assert_eq!(revision(app), rev);
    assert_eq!(app.workspace().session().project(), &before);
    assert_eq!(app.controller_last_read(a).unwrap().not_routed, 0);
    // The selected CC was observed while the actual product master
    // emitted the next block. Learn must not alter even runtime-only
    // fader values before an explicit authored mapping confirmation.
    {
        let pcm = callback.rt().output_reader(device).unwrap();
        for ch in 0..2 {
            for (offset, &sample) in pcm.data.channel(ch).unwrap()[..BLOCK].iter().enumerate() {
                assert_eq!(
                    sample.to_bits(),
                    fixture_sample_f32(ch, BLOCK + offset).to_bits()
                );
            }
        }
    }
    let applied = app
        .confirm_controller_learn(&review, ControllerLearnChoice::Create)
        .unwrap();
    assert_eq!(applied.revision.0, rev.0 + 1);
    let original = app
        .workspace()
        .session()
        .project()
        .control
        .controller_mappings[&applied.mapping]
        .clone();
    assert_eq!(
        app.workspace().session().project().control.targets,
        before.control.targets
    );
    assert!(
        app.confirm_controller_learn(&review, ControllerLearnChoice::Create)
            .is_err()
    );
    assert_eq!(revision(app), applied.revision);
    assert!(app.workspace_mut().session_mut().undo().unwrap());
    assert_eq!(
        app.workspace()
            .session()
            .project()
            .control
            .controller_mappings,
        BTreeMap::new()
    );
    assert!(app.workspace_mut().session_mut().redo().unwrap());
    assert_eq!(
        app.workspace()
            .session()
            .project()
            .control
            .controller_mappings[&applied.mapping],
        original
    );
    original
}

#[test]
fn explicit_app_learn_commits_one_mapping_and_conflict_replace_preserves_identity() {
    let root = Scratch::new();
    let mut app = app();
    finite_clip(&mut app, &root.0);
    let (a, b, other) = {
        let c = app.workspace_mut().session_mut().controller_mut();
        (slot(c, "a"), slot(c, "b"), target(c))
    };
    let master = ParameterTargetId::new(MASTER_FADER_RAW);
    let split = compose_split_routing_engine(&mut app, config(&root.0, 4), Vec::new()).unwrap();
    publish_current(&app, split.control.clone());
    assert!(split.control.last_prepare_error().is_none());
    for _ in 0..4 {
        let _ = split.control.pump_prefetch();
    }
    let device = split.control.device_input().unwrap();
    let mut callback = split.callback;
    callback.process(BLOCK).unwrap();
    let mut backend = MockBackend::new();
    let pa = backend.add_port(info("a", DOMAIN));
    let pb = backend.add_port(info("b", OTHER));
    let choices = app.enumerate_controller_inputs("mock", &backend).unwrap();
    app.attach_controller_input(a, &choices[0], anchor(&app, DOMAIN))
        .unwrap();
    assert!(matches!(
        app.attach_controller_input(b, &choices[0], anchor(&app, DOMAIN)),
        Err(ControllerAppError::Input(
            ControllerInputFault::DuplicateEndpoint
        ))
    ));
    assert!(!pb.is_open());
    assert!(matches!(
        app.controller_slot_status(a),
        ControllerSlotStatus::Connected { .. }
    ));
    let original = create_reviewed_mapping(&mut app, &mut callback, device, a, master, &pa, &pb);

    callback.process(BLOCK).unwrap();
    let now = app.controller_observed_clock().unwrap().0.frame();
    app.set_ui_now(2);
    let learn = app.begin_controller_learn(a, other).unwrap();
    pa.push(cc(&app, DOMAIN, now + 1, 80));
    callback.process(BLOCK).unwrap();
    app.ui_pump();
    let review = app.review_controller_learn(learn).unwrap();
    assert_eq!(review.conflict(), Some(&original));
    let rev = revision(&app);
    assert_eq!(
        app.confirm_controller_learn(&review, ControllerLearnChoice::Create),
        Err(ControllerAppError::ReplaceRequired)
    );
    assert_eq!(revision(&app), rev);
    let applied = app
        .confirm_controller_learn(&review, ControllerLearnChoice::Replace(original.clone()))
        .unwrap();
    assert_eq!(applied.mapping, original.id);
    assert_eq!(applied.revision.0, rev.0 + 1);
    assert_eq!(
        app.workspace()
            .session()
            .project()
            .control
            .controller_mappings[&original.id]
            .target,
        other
    );
    assert!(app.workspace_mut().session_mut().undo().unwrap());
    assert_eq!(
        app.workspace()
            .session()
            .project()
            .control
            .controller_mappings[&original.id],
        original
    );
    assert!(app.revoke_controller_input(a));
    assert!(pa.is_closed());
    assert_eq!(app.controller_slot_status(a), ControllerSlotStatus::Unbound);
    // Revoking runtime I/O is not an implicit unlearn.
    assert_eq!(
        app.workspace()
            .session()
            .project()
            .control
            .controller_mappings[&original.id],
        original
    );
}

#[test]
fn real_app_stale_candidate_timeout_and_clock_replacement_leave_project_unchanged() {
    let root = Scratch::new();
    let mut app = app();
    finite_clip(&mut app, &root.0);
    let a = slot(app.workspace_mut().session_mut().controller_mut(), "slot");
    let master = ParameterTargetId::new(MASTER_FADER_RAW);
    let split = compose_split_routing_engine(&mut app, config(&root.0, 4), Vec::new()).unwrap();
    publish_current(&app, split.control.clone());
    assert!(split.control.last_prepare_error().is_none());
    for _ in 0..4 {
        let _ = split.control.pump_prefetch();
    }
    let mut callback = split.callback;
    callback.process(BLOCK).unwrap();
    let mut backend = MockBackend::new();
    let port = backend.add_port(info("a", DOMAIN));
    let choices = app.enumerate_controller_inputs("mock", &backend).unwrap();
    app.attach_controller_input(a, &choices[0], anchor(&app, DOMAIN))
        .unwrap();

    app.set_ui_now(10);
    let learn = app.begin_controller_learn(a, master).unwrap();
    port.push(cc(&app, DOMAIN, BLOCK as u64 + 1, 5));
    callback.process(BLOCK).unwrap();
    app.ui_pump();
    let review = app.review_controller_learn(learn).unwrap();
    let rev = revision(&app);
    app.workspace_mut()
        .session_mut()
        .apply(
            ProjectOp::SetProjectName {
                name: "ordinary edit".into(),
            },
            rev,
        )
        .unwrap();
    assert!(app.workspace_mut().session_mut().undo().unwrap());
    assert!(revision(&app).0 > rev.0);
    let after_edit = app.workspace().session().project().clone();
    assert!(
        app.confirm_controller_learn(&review, ControllerLearnChoice::Create)
            .is_err()
    );
    assert_eq!(app.workspace().session().project(), &after_edit);

    callback.process(BLOCK).unwrap();
    let now = app.controller_observed_clock().unwrap().0.frame();
    app.set_ui_now(20);
    let timeout = app.begin_controller_learn(a, master).unwrap();
    port.push(cc(&app, DOMAIN, now + 1, 6));
    // No subsequent audio callback; deadline still expires exactly.
    app.set_ui_now(15_020);
    app.ui_pump();
    assert_eq!(
        app.controller_learn_progress(),
        ControllerLearnProgress::Blocked(timeout, ControllerInputFault::TimedOut)
    );
    assert_eq!(app.workspace().session().project(), &after_edit);
    drop(callback);
    let split = compose_split_routing_engine(&mut app, config(&root.0, 5), Vec::new()).unwrap();
    publish_current(&app, split.control.clone());
    assert!(split.control.last_prepare_error().is_none());
    assert!(port.is_closed());
    assert!(app.controller_observed_clock().is_none());
    assert_eq!(app.controller_slot_status(a), ControllerSlotStatus::Unbound);
    assert!(app.review_controller_learn(learn).is_err());
    let mut callback = split.callback;
    callback.process(BLOCK).unwrap();
    assert_eq!(
        app.controller_observed_clock().unwrap().0,
        EngineFrame::new(ClockEpochId::new(5), BLOCK as u64)
    );
    assert_eq!(app.workspace().session().project(), &after_edit);
}

#[test]
fn app_readonly_target_and_removed_target_never_become_authored_mapping() {
    use ruviform_plugin_core::ParamFlags;
    use synvelis_project::TargetCapability;
    let root = Scratch::new();
    let mut app = app();
    let (slot_id, writable, readonly) = {
        let c = app.workspace_mut().session_mut().controller_mut();
        let slot_id = slot(c, "slot");
        let writable = target(c);
        let readonly = ParameterTargetId::new(c.peek_raw_id());
        apply(
            c,
            ProjectOp::AddParameterTarget {
                name: "read-only".into(),
                owner: ControlOwner::Project,
                role: ParameterRole::Generic,
                time_scope: AutomationTimeScope::ProjectMusical,
                kind: ValueKind::Continuous,
                mapping: ParamMapping::Linear,
                capability: Some(TargetCapability {
                    param_id: 1,
                    flags_bits: ParamFlags::READONLY.bits(),
                    min_value: 0.0,
                    max_value: 1.0,
                    default_value: 0.0,
                }),
                base: 0.0,
            },
        );
        (slot_id, writable, readonly)
    };
    let split = compose_split_routing_engine(&mut app, config(&root.0, 4), Vec::new()).unwrap();
    publish_current(&app, split.control.clone());
    assert!(split.control.last_prepare_error().is_none());
    let mut callback = split.callback;
    callback.process(BLOCK).unwrap();
    let mut backend = MockBackend::new();
    let port = backend.add_port(info("a", DOMAIN));
    let choices = app.enumerate_controller_inputs("mock", &backend).unwrap();
    app.attach_controller_input(slot_id, &choices[0], anchor(&app, DOMAIN))
        .unwrap();
    let revision_before = revision(&app);
    assert_eq!(
        app.begin_controller_learn(slot_id, readonly),
        Err(ControllerAppError::ReadOnlyTarget)
    );
    assert_eq!(revision(&app), revision_before);
    let learn = app.begin_controller_learn(slot_id, writable).unwrap();
    port.push(cc(&app, DOMAIN, BLOCK as u64 + 1, 1));
    callback.process(BLOCK).unwrap();
    app.ui_pump();
    let review = app.review_controller_learn(learn).unwrap();
    app.workspace_mut()
        .session_mut()
        .apply(
            ProjectOp::RemoveParameterTarget { target: writable },
            revision_before,
        )
        .unwrap();
    let after = app.workspace().session().project().clone();
    assert!(
        app.confirm_controller_learn(&review, ControllerLearnChoice::Create)
            .is_err()
    );
    assert_eq!(app.workspace().session().project(), &after);
    assert_eq!(after.control.controller_mappings, BTreeMap::new());
}

#[test]
fn app_project_replacement_releases_current_grant_and_old_review() {
    let root = Scratch::new();
    let mut app = app();
    let slot_id = slot(app.workspace_mut().session_mut().controller_mut(), "slot");
    let master = ParameterTargetId::new(MASTER_FADER_RAW);
    let split = compose_split_routing_engine(&mut app, config(&root.0, 4), Vec::new()).unwrap();
    publish_current(&app, split.control.clone());
    assert!(split.control.last_prepare_error().is_none());
    let mut callback = split.callback;
    callback.process(BLOCK).unwrap();
    let mut backend = MockBackend::new();
    let port = backend.add_port(info("a", DOMAIN));
    let choices = app.enumerate_controller_inputs("mock", &backend).unwrap();
    app.attach_controller_input(slot_id, &choices[0], anchor(&app, DOMAIN))
        .unwrap();
    let learn = app.begin_controller_learn(slot_id, master).unwrap();
    port.push(cc(&app, DOMAIN, BLOCK as u64 + 1, 1));
    callback.process(BLOCK).unwrap();
    app.ui_pump();
    let review = app.review_controller_learn(learn).unwrap();
    drop(callback);
    let project = root.0.join("replacement");
    app.project_new(project.to_str().unwrap(), Some("new project"))
        .unwrap();
    assert!(port.is_closed());
    assert_eq!(
        app.controller_learn_progress(),
        ControllerLearnProgress::Idle
    );
    assert!(app.controller_observed_clock().is_none());
    assert_eq!(
        app.controller_slot_status(slot_id),
        ControllerSlotStatus::Unknown
    );
    let fresh = app.workspace().session().project().clone();
    assert!(
        app.confirm_controller_learn(&review, ControllerLearnChoice::Create)
            .is_err()
    );
    assert_eq!(app.workspace().session().project(), &fresh);
}

#[test]
fn actual_app_cancel_expiry_and_reenumeration_do_not_reuse_permission_or_sample() {
    let root = Scratch::new();
    let mut app = app();
    let slot_id = slot(app.workspace_mut().session_mut().controller_mut(), "slot");
    let master = ParameterTargetId::new(MASTER_FADER_RAW);
    let split = compose_split_routing_engine(&mut app, config(&root.0, 4), Vec::new()).unwrap();
    publish_current(&app, split.control.clone());
    assert!(split.control.last_prepare_error().is_none());
    let mut callback = split.callback;
    callback.process(BLOCK).unwrap();
    let mut first = MockBackend::new();
    let old = first.add_port(info("a", DOMAIN));
    let chosen = app.enumerate_controller_inputs("mock", &first).unwrap();
    app.attach_controller_input(slot_id, &chosen[0], anchor(&app, DOMAIN))
        .unwrap();
    let before = app.workspace().session().project().clone();
    let rev = revision(&app);
    app.set_ui_now(0);
    let learn = app.begin_controller_learn(slot_id, master).unwrap();
    old.push(cc(&app, DOMAIN, BLOCK as u64 + 1, 9));
    callback.process(BLOCK).unwrap();
    app.set_ui_now(1);
    app.ui_pump();
    let review = app.review_controller_learn(learn).unwrap();
    app.cancel_controller_learn(learn).unwrap();
    assert_eq!(
        app.controller_learn_progress(),
        ControllerLearnProgress::Cancelled(learn)
    );
    assert!(
        app.confirm_controller_learn(&review, ControllerLearnChoice::Create)
            .is_err()
    );
    assert_eq!(revision(&app), rev);

    let deadline = app.begin_controller_learn(slot_id, master).unwrap();
    app.set_ui_now(15_001);
    assert_eq!(
        app.cancel_controller_learn(deadline),
        Err(ControllerAppError::Input(ControllerInputFault::TimedOut))
    );
    assert_eq!(
        app.controller_learn_progress(),
        ControllerLearnProgress::Blocked(deadline, ControllerInputFault::TimedOut)
    );

    let mut second = MockBackend::new();
    let fresh = second.add_port(info("a", OTHER));
    let current = app.enumerate_controller_inputs("mock", &second).unwrap();
    assert!(old.is_closed());
    assert!(!fresh.is_open());
    assert!(matches!(
        app.controller_slot_status(slot_id),
        ControllerSlotStatus::Blocked(ControllerInputFault::StaleGrant)
    ));
    let anchor_new = anchor(&app, OTHER);
    assert_eq!(
        app.attach_controller_input(slot_id, &chosen[0], anchor_new),
        Err(ControllerAppError::Input(
            ControllerInputFault::StaleSelection
        ))
    );
    app.attach_controller_input(slot_id, &current[0], anchor_new)
        .unwrap();
    assert!(fresh.is_open());
    let now = app.controller_observed_clock().unwrap().0.frame();
    let fresh_learn = app.begin_controller_learn(slot_id, master).unwrap();
    // Stale old subscription cannot provide a new candidate, even when
    // the display label and port id match the newly selected endpoint.
    old.push(cc(&app, DOMAIN, now + 1, 11));
    callback.process(BLOCK).unwrap();
    app.ui_pump();
    assert_eq!(
        app.controller_learn_progress(),
        ControllerLearnProgress::Armed(fresh_learn)
    );
    let now = app.controller_observed_clock().unwrap().0.frame();
    fresh.push(cc(&app, OTHER, now + 1, 22));
    callback.process(BLOCK).unwrap();
    app.ui_pump();
    let fresh_review = app.review_controller_learn(fresh_learn).unwrap();
    assert_eq!(fresh_review.value(), 22);
    assert_eq!(revision(&app), rev);
    assert_eq!(app.workspace().session().project(), &before);
    assert!(app.revoke_controller_input(slot_id));
    assert!(fresh.is_closed());
    assert!(
        app.confirm_controller_learn(&fresh_review, ControllerLearnChoice::Create)
            .is_err()
    );
    assert_eq!(revision(&app), rev);
}

#[path = "controller_learn/playback.rs"]
mod playback;
