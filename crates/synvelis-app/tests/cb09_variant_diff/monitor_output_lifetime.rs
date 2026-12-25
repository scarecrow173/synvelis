//! Prepared source lifetime through the real App composition and monitor ops.

use ruviform_audio_core::{AudioFormat, ChannelLayout, SampleFormat, SampleRate};
use serde_json::json;
use synvelis_app::monitoring::{
    MonitorAuditionSubmissionError, MonitorAuditionTile,
    audition_source::{
        AuditionSourceRefusal, AuditionSourceRequest, PreparedAuditionSource, TrustedAuditionPcm,
        canonical_audition_pcm_sha256,
    },
};
use synvelis_player::{
    MonitorRoute, MonitorRtNodeConfig, MonitorRtSchedule, MonitorRtSegment,
    monitor_rt::output::{MonitorAuditionBasis, MonitorAuditionError, MonitorOutputCallback},
};
use synvelis_project::{
    ClockEpochId, ContentDigest, CounterIdGenerator, ProjectController, ProjectId, ProjectOp,
    variant::{
        AlignmentPolicy, BranchContentRef, CompareSide, ComparisonOrchestrator, ComparisonSession,
        MonitoringPolicy, SessionOptions, SignalAlignment,
        match_audition::{MatchKey, MonitorWindow},
    },
};

use super::{DiffFixture, DirectoryBranchContentStore, SnapshotCancel, apply_op, fixture};

pub(super) const FRAMES: usize = 128;

pub(super) fn configuration() -> MonitorRtNodeConfig {
    MonitorRtNodeConfig {
        format: AudioFormat {
            sample_rate: SampleRate::new(48_000).unwrap(),
            layout: ChannelLayout::Stereo,
            sample_format: SampleFormat::F32,
        },
        max_block_frames: FRAMES,
        ramp_frames: 0,
        control_capacity: 4,
    }
}

pub(super) fn start(f: &mut DiffFixture, clock: ClockEpochId) {
    f.app
        .op_monitoring_session(&json!({
            "action": "start", "transport_start":0, "stop":3840,
            "sample_rate":48000, "clock_epoch":clock.to_tagged(),
        }))
        .unwrap();
    f.app
        .op_monitoring_transport(&json!({"action":"play"}))
        .unwrap();
}

fn setup(f: &mut DiffFixture) -> (ClockEpochId, MonitorOutputCallback) {
    apply_op(
        &mut f.app,
        ProjectOp::RegisterClockEpoch {
            description: "audition source lifetime".into(),
        },
    );
    let project = f.app.workspace().session().project();
    let clock = *project.clock_epochs.keys().next().unwrap();
    let track = *project.tracks.keys().next().unwrap();
    apply_op(&mut f.app, ProjectOp::AddTrackStrip { track_id: track });
    f.app
        .op_monitoring_set(&json!({
            "track": track.to_tagged(), "monitor":"auto", "arm":"on",
            "input_output_ready":true,
        }))
        .unwrap();
    let callback = f
        .app
        .install_monitor_output(clock, configuration())
        .unwrap();
    start(f, clock);
    (clock, callback)
}

struct Material {
    comparison: ComparisonSession,
    project: ProjectId,
    clock: ClockEpochId,
    window: MonitorWindow,
    samples: [Vec<f32>; 2],
}

impl Material {
    fn new(f: &DiffFixture, clock: ClockEpochId) -> Self {
        let store = DirectoryBranchContentStore::new(f.bundle.join("branch-content"));
        let orchestrator = ComparisonOrchestrator::new(4);
        let project = f.app.workspace().session().project();
        let [left, right] = [f.adopted, f.candidate].map(|side| {
            orchestrator
                .pin_branch(project, &store, f.variant_set, side)
                .unwrap()
        });
        let options = SessionOptions {
            alignment: AlignmentPolicy::Aligned,
            monitor: MonitoringPolicy {
                level_match: true,
                ..MonitoringPolicy::default()
            },
            ..SessionOptions::default()
        };
        let comparison = orchestrator
            .open_session(
                project,
                &store,
                left,
                right,
                f.app.workspace().session().revision(),
                &options,
                None,
                &SnapshotCancel::new(),
            )
            .unwrap();
        let a: Vec<_> = (0..96_000)
            .map(|frame| {
                0.125
                    * (std::f32::consts::TAU * f32::from(u8::try_from(frame % 48).unwrap()) / 48.0)
                        .sin()
            })
            .collect();
        let b = a.iter().map(|sample| 0.5 * sample).collect();
        Self {
            comparison,
            project: project.project_id,
            clock,
            window: MonitorWindow {
                start: Some(0),
                frames: 96_000,
                rate: configuration().format.sample_rate,
                layout: ChannelLayout::Stereo,
            },
            samples: [a, b],
        }
    }

    fn planes(&self) -> [TrustedAuditionPcm<'_>; 2] {
        std::array::from_fn(|i| {
            let stereo = [self.samples[i].as_slice(); 2];
            TrustedAuditionPcm {
                project: self.project,
                clock: self.clock,
                branch: [&self.comparison.left, &self.comparison.right][i],
                revision: self.comparison.pinned_context.project_revision,
                window: self.window,
                render: ContentDigest::sha256(if i == 0 { b"A" } else { b"B" }),
                pcm_sha256: canonical_audition_pcm_sha256(self.window, stereo).unwrap(),
                stereo,
            }
        })
    }

    fn prepare_on(
        &self,
        f: &DiffFixture,
        clock: ClockEpochId,
    ) -> Result<PreparedAuditionSource, AuditionSourceRefusal> {
        f.app.prepare_monitor_audition_source(
            &AuditionSourceRequest {
                comparison: &self.comparison,
                window: self.window,
                clock,
                alignment: SignalAlignment::Aligned,
                side: CompareSide::Left,
            },
            &self.planes(),
        )
    }

    fn prepare(&self, f: &DiffFixture) -> PreparedAuditionSource {
        self.prepare_on(f, self.clock).unwrap()
    }

    fn selected(
        &self,
        f: &DiffFixture,
        side: CompareSide,
        scope: &MonitorAuditionBasis,
    ) -> PreparedAuditionSource {
        f.app
            .prepare_selected_monitor_audition(
                &AuditionSourceRequest {
                    comparison: &self.comparison,
                    window: self.window,
                    clock: self.clock,
                    alignment: SignalAlignment::Aligned,
                    side,
                },
                &self.planes(),
                scope.permit(),
            )
            .unwrap()
    }

    fn current(&self, prepared: &PreparedAuditionSource) -> bool {
        let sources = self.planes();
        let key = MatchKey::from_session(&self.comparison, self.window).unwrap();
        prepared.matches_preparation(
            &key,
            self.project,
            self.clock,
            configuration().format,
            sources.each_ref().map(|source| source.render),
            sources.each_ref().map(|source| source.pcm_sha256),
        )
    }
}

#[test]
fn prepared_app_audition_expires_on_equal_position_seek_pause_stop_and_rebind() {
    let mut f = fixture();
    let (clock, _) = setup(&mut f);
    let material = Material::new(&f, clock);
    let first = material.prepare(&f);
    assert!(material.current(&first));
    assert!(
        f.app
            .op_monitoring_transport(&json!({"action":"seek"}))
            .is_err()
    );
    // The active binding cannot be overwritten even with the same format.
    assert!(
        f.app
            .install_monitor_output(clock, configuration())
            .is_err()
    );
    let foreign_clock = ClockEpochId::new(clock.raw().checked_add(1).unwrap());
    assert_eq!(
        material.prepare_on(&f, foreign_clock).err(),
        Some(AuditionSourceRefusal::Stale)
    );
    assert_eq!(f.app.op_monitoring_state()["session"]["position"], 0);
    assert!(material.current(&first), "refused actions retire nothing");

    for transport in [
        json!({"action":"seek","position":0}),
        json!({"action":"pause"}),
        json!({"action":"stop"}),
    ] {
        let before = material.prepare(&f);
        assert!(material.current(&before));
        f.app.op_monitoring_transport(&transport).unwrap();
        f.app
            .op_monitoring_transport(&json!({"action":"play"}))
            .unwrap();
        assert!(
            !material.current(&before),
            "rearm may not revive old material"
        );
    }
    assert!(!material.current(&first));

    let before_session_end = material.prepare(&f);
    f.app
        .op_monitoring_session(&json!({"action":"stop"}))
        .unwrap();
    start(&mut f, clock);
    assert!(!material.current(&before_session_end));

    let before_rebind = material.prepare(&f);
    f.app.detach_monitor_output();
    assert!(!material.current(&before_rebind));
    f.app
        .op_monitoring_session(&json!({"action":"stop"}))
        .unwrap();
    f.app
        .install_monitor_output(clock, configuration())
        .unwrap();
    start(&mut f, clock);
    assert!(!material.current(&before_rebind));
    assert!(material.current(&material.prepare(&f)));
    assert_eq!(
        f.app.workspace().session().revision(),
        material.comparison.pinned_context.project_revision
    );
    let bundle = f.bundle.clone();
    drop(f);
    std::fs::remove_dir_all(bundle).unwrap();
}

#[test]
fn prepared_audition_lifetime_retirement_preserves_queued_plain_monitor_pcm() {
    let mut f = fixture();
    let (clock, mut callback) = setup(&mut f);
    let material = Material::new(&f, clock);
    let prepared = material.prepare(&f);
    let frames = u32::try_from(FRAMES).unwrap();
    let route = MonitorRtSchedule::tile(
        0,
        frames,
        &[MonitorRtSegment::new(0, frames, MonitorRoute::Playback)],
        FRAMES,
    )
    .unwrap();
    f.app.queue_monitor_output(clock, 0, route).unwrap();
    f.app
        .op_monitoring_transport(&json!({"action":"pause"}))
        .unwrap();
    assert!(!material.current(&prepared));

    let master = [[0.25_f32; FRAMES], [-0.125_f32; FRAMES]];
    let capture = [[0.75_f32; FRAMES], [-0.5_f32; FRAMES]];
    let mut out = [[0.0_f32; FRAMES]; 2];
    let [left, right] = &mut out;
    callback
        .process(
            &master.each_ref().map(<[f32; FRAMES]>::as_slice),
            &capture.each_ref().map(<[f32; FRAMES]>::as_slice),
            &mut [left, right],
        )
        .unwrap();
    assert_eq!(
        out.map(|plane| plane.map(f32::to_bits)),
        master.map(|plane| plane.map(f32::to_bits))
    );
    assert_eq!(master, [[0.25; FRAMES], [-0.125; FRAMES]]);
    assert_eq!(capture, [[0.75; FRAMES], [-0.5; FRAMES]]);
    let bundle = f.bundle.clone();
    drop(callback);
    drop(f);
    std::fs::remove_dir_all(bundle).unwrap();
}

#[test]
fn preparation_refuses_a_missing_bundle_candidate() {
    check_candidate_payload(None);
}

#[test]
fn preparation_refuses_a_corrupt_bundle_candidate() {
    check_candidate_payload(Some(b"not the pinned candidate"));
}

fn check_candidate_payload(replacement: Option<&[u8]>) {
    let mut f = fixture();
    let (clock, _) = setup(&mut f);
    let material = Material::new(&f, clock);
    assert!(material.current(&material.prepare(&f)));

    let session = f.app.workspace().session();
    let revision = session.revision();
    let project = serde_json::to_vec(session.project()).unwrap();
    let history_count = session.controller().history_states().count();
    let BranchContentRef::Captured { payload_digest, .. } =
        &session.project().variant_sets[&f.variant_set].branches[&f.candidate].content
    else {
        panic!("fixture must reference a captured candidate");
    };
    let path = f
        .bundle
        .join("branch-content")
        .join(synvelis_project::plugin_state::digest_hex(payload_digest));
    let original = std::fs::read(&path).unwrap();
    assert_eq!(ContentDigest::sha256(&original), *payload_digest);
    let monitor = f.app.op_monitoring_state();

    // The later caller still has byte-identical PCM, branch pins, clock,
    // and a real earlier comparison. Only the bundle's authority changed.
    if let Some(replacement) = replacement {
        std::fs::write(&path, replacement).unwrap();
    } else {
        std::fs::remove_file(&path).unwrap();
    }
    assert_eq!(
        material.prepare_on(&f, clock).err(),
        Some(AuditionSourceRefusal::Unavailable)
    );
    if let Some(replacement) = replacement {
        assert_eq!(std::fs::read(&path).unwrap(), replacement);
    } else {
        assert!(
            !path.exists(),
            "preparation must not recreate the candidate"
        );
    }

    std::fs::write(&path, original).unwrap();
    assert!(material.current(&material.prepare(&f)));
    let session = f.app.workspace().session();
    assert_eq!(session.revision(), revision);
    assert_eq!(serde_json::to_vec(session.project()).unwrap(), project);
    assert_eq!(session.controller().history_states().count(), history_count);
    assert_eq!(f.app.op_monitoring_state(), monitor);
    let bundle = f.bundle.clone();
    drop(f);
    std::fs::remove_dir_all(bundle).unwrap();
}

#[test]
fn app_selected_audition_queues_then_copies_the_exact_matched_tile() {
    let mut f = fixture();
    let (clock, mut callback) = setup(&mut f);
    let mut material = Material::new(&f, clock);
    material.comparison.monitor.blind = true;
    let passive = material.prepare(&f);
    let tile = MonitorAuditionTile {
        sequence: 0,
        start: 257,
        frames: FRAMES,
    };
    assert!(matches!(
        f.app.submit_monitor_audition(&passive, tile),
        Err(MonitorAuditionSubmissionError::Inactive)
    ));

    let snapshot = |f: &DiffFixture| {
        let session = f.app.workspace().session();
        (
            session.revision(),
            serde_json::to_vec(session.project()).unwrap(),
            session.controller().history_states().count(),
        )
    };
    let before = snapshot(&f);
    let original = material.samples.clone();
    let mut outputs = Vec::new();
    for (sequence, side) in [CompareSide::Left, CompareSide::Right]
        .into_iter()
        .enumerate()
    {
        let selection = MonitorAuditionBasis::default();
        let source = material.selected(&f, side, &selection);
        let tile = MonitorAuditionTile {
            sequence: u64::try_from(sequence).unwrap(),
            ..tile
        };
        assert!(matches!(
            f.app.submit_monitor_audition(
                &source,
                MonitorAuditionTile {
                    start: 96_000,
                    ..tile
                },
            ),
            Err(MonitorAuditionSubmissionError::OutsideWindow)
        ));
        let block = f.app.submit_monitor_audition(&source, tile).unwrap();
        assert!(block.receipt().is_none());
        let mut pcm = [[0.0_f32; FRAMES]; 2];
        let [left, right] = &mut pcm;
        let receipt = callback
            .process_audition(&block, &mut [left, right])
            .unwrap();
        assert_eq!(receipt.sequence, tile.sequence);
        assert_eq!(receipt.frames, FRAMES);
        assert_eq!(block.receipt(), Some(receipt));
        assert_eq!(
            pcm[0].map(f32::to_bits).as_slice(),
            source.monitor_planes()[0][257..257 + FRAMES]
                .iter()
                .copied()
                .map(f32::to_bits)
                .collect::<Vec<_>>(),
        );
        assert_eq!(pcm[0], pcm[1]);
        outputs.push(pcm[0]);
    }
    assert!(outputs[0].iter().any(|sample| *sample != 0.0));
    assert!(
        outputs[0]
            .iter()
            .zip(outputs[1])
            .all(|(left, right)| (left - right).abs() < 1e-6)
    );
    assert_eq!(snapshot(&f), before);
    assert_eq!(material.samples, original);
    let bundle = f.bundle.clone();
    drop(f);
    std::fs::remove_dir_all(bundle).unwrap();
}

#[test]
fn app_pending_audition_is_silent_when_authoring_retires_its_revision() {
    let mut f = fixture();
    let (clock, mut callback) = setup(&mut f);
    let material = Material::new(&f, clock);
    let selection = MonitorAuditionBasis::default();
    let source = material.selected(&f, CompareSide::Left, &selection);
    let tile = MonitorAuditionTile {
        sequence: 0,
        start: 257,
        frames: FRAMES,
    };
    let block = f.app.submit_monitor_audition(&source, tile).unwrap();
    apply_op(
        &mut f.app,
        ProjectOp::AddTrack {
            name: "edit".into(),
        },
    );
    assert!(matches!(
        f.app.submit_monitor_audition(&source, tile),
        Err(MonitorAuditionSubmissionError::Inactive)
    ));
    let mut pcm = [[1.0_f32; FRAMES]; 2];
    let [left, right] = &mut pcm;
    assert!(matches!(
        callback.process_audition(&block, &mut [left, right]),
        Err(MonitorAuditionError::Expired)
    ));
    assert_eq!(pcm, [[0.0; FRAMES]; 2]);
    assert!(block.receipt().is_none());
    let bundle = f.bundle.clone();
    drop(f);
    std::fs::remove_dir_all(bundle).unwrap();
}

#[test]
fn app_pending_audition_rejects_same_revision_controller_ownership_transfer() {
    let mut f = fixture();
    let (clock, mut callback) = setup(&mut f);
    let material = Material::new(&f, clock);
    let selection = MonitorAuditionBasis::default();
    let source = material.selected(&f, CompareSide::Left, &selection);
    let tile = MonitorAuditionTile {
        sequence: 0,
        start: 257,
        frames: FRAMES,
    };
    let block = f.app.submit_monitor_audition(&source, tile).unwrap();
    let session = f.app.workspace_mut().session_mut();
    let revision = session.revision();
    let replacement = ProjectController::new_at_revision(
        session.project().clone(),
        revision,
        Box::new(CounterIdGenerator::new(1)),
    );
    let old = std::mem::replace(session.controller_mut(), replacement);
    assert_eq!(old.live_revision(), f.app.workspace().session().revision());
    assert!(matches!(
        f.app.submit_monitor_audition(&source, tile),
        Err(MonitorAuditionSubmissionError::Inactive)
    ));
    let mut pcm = [[1.0_f32; FRAMES]; 2];
    let [left, right] = &mut pcm;
    assert!(matches!(
        callback.process_audition(&block, &mut [left, right]),
        Err(MonitorAuditionError::Expired)
    ));
    assert_eq!(pcm, [[0.0; FRAMES]; 2]);
    assert!(block.receipt().is_none());
    drop(old);
    let bundle = f.bundle.clone();
    drop(f);
    std::fs::remove_dir_all(bundle).unwrap();
}

#[test]
fn selected_preparation_freshness_expires_with_selection_owner() {
    let mut f = fixture();
    let (clock, mut callback) = setup(&mut f);
    let material = Material::new(&f, clock);
    let original = material.samples.clone();
    let authored = |f: &DiffFixture| {
        let session = f.app.workspace().session();
        (
            session.revision(),
            serde_json::to_vec(session.project()).unwrap(),
            session.controller().history_states().count(),
        )
    };
    let before = authored(&f);
    let passive = material.prepare(&f);
    assert!(material.current(&passive));
    let selection = MonitorAuditionBasis::default();
    let source = material.selected(&f, CompareSide::Left, &selection);
    assert!(material.current(&source));
    let tile = MonitorAuditionTile {
        sequence: 0,
        start: 257,
        frames: FRAMES,
    };
    let pending = f.app.submit_monitor_audition(&source, tile).unwrap();
    assert!(pending.receipt().is_none());

    // Retire only the selection owner. Project, rolling output, clock,
    // branch pins, format and the original material remain identical.
    drop(selection);
    let retired_still_reported_current = material.current(&source);
    assert!(
        material.current(&passive),
        "unselected material is independent of selection"
    );
    assert!(matches!(
        f.app.submit_monitor_audition(&source, tile),
        Err(MonitorAuditionSubmissionError::Inactive)
    ));
    let mut rejected = [[1.0_f32; FRAMES]; 2];
    let [left, right] = &mut rejected;
    assert!(matches!(
        callback.process_audition(&pending, &mut [left, right]),
        Err(MonitorAuditionError::Expired)
    ));
    assert_eq!(rejected, [[0.0; FRAMES]; 2]);
    assert!(pending.receipt().is_none());

    // The existing callback contract drains a retired pending packet
    // on an ordinary callback; it must not return the raw monitor inputs.
    let master = [[0.25_f32; FRAMES], [-0.125_f32; FRAMES]];
    let capture = [[0.75_f32; FRAMES], [-0.5_f32; FRAMES]];
    let mut drained = [[1.0_f32; FRAMES]; 2];
    let [left, right] = &mut drained;
    callback
        .process(
            &master.each_ref().map(<[f32; FRAMES]>::as_slice),
            &capture.each_ref().map(<[f32; FRAMES]>::as_slice),
            &mut [left, right],
        )
        .unwrap();
    assert_eq!(drained, [[0.0; FRAMES]; 2]);
    assert!(pending.receipt().is_none());

    // A new explicit selection can queue and actually copy its
    // matched PCM; it must not make an old preparation fresh again.
    let new_selection = MonitorAuditionBasis::default();
    let fresh = material.selected(&f, CompareSide::Right, &new_selection);
    assert!(material.current(&fresh));
    let retired_revived = material.current(&source);
    let block = f
        .app
        .submit_monitor_audition(
            &fresh,
            MonitorAuditionTile {
                sequence: 1,
                ..tile
            },
        )
        .unwrap();
    let mut accepted = [[0.0_f32; FRAMES]; 2];
    let [left, right] = &mut accepted;
    let receipt = callback
        .process_audition(&block, &mut [left, right])
        .unwrap();
    assert_eq!(receipt.sequence, 1);
    assert_eq!(receipt.frames, FRAMES);
    assert_eq!(block.receipt(), Some(receipt));
    for (actual, expected) in accepted.iter().zip(fresh.monitor_planes()) {
        assert_eq!(
            actual.map(f32::to_bits).as_slice(),
            expected[257..257 + FRAMES]
                .iter()
                .copied()
                .map(f32::to_bits)
                .collect::<Vec<_>>()
        );
    }
    assert!(accepted[0].iter().any(|sample| *sample != 0.0));
    assert_eq!(authored(&f), before);
    assert_eq!(material.samples, original);
    let bundle = f.bundle.clone();
    drop(f);
    std::fs::remove_dir_all(bundle).unwrap();
    assert_eq!(
        (retired_still_reported_current, retired_revived),
        (false, false),
        "freshness must not advertise a retired selected audition as current"
    );
}
