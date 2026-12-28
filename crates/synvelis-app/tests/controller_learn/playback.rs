//! Actual App cadence + real RF mock subscription + callback clock.
//! Stopped previews, Undo, committed strip PCM and late rolling observations.

use super::*;

#[path = "playback/controller_screen.rs"]
mod controller_screen;
#[path = "playback/feedback.rs"]
mod feedback;
#[path = "playback/future.rs"]
mod future;
#[path = "playback/rolling.rs"]
mod rolling;
#[path = "playback/strip_pcm.rs"]
mod strip_pcm;
use ruviform_audio_core::midi_input::mock::MockPort;
use synvelis_app::controller_input::{
    ControllerDomainBlock, ControllerDomainStatus, ControllerPortChoice,
};
use synvelis_project::{ControllerCcAddress, ControllerMappingId, ControllerMappingSpec};
use synvelis_workspace::{AutomationMode, ControlSession, GestureEnd, WriteArm, WriterState};

struct DomainFixture {
    root: Scratch,
    app: SynvelisApp,
    control: synvelis_app::SessionRoutingControl,
    callback: synvelis_app::SessionRoutingCallback,
    old_choice: ControllerPortChoice,
    pa: MockPort,
    pb: MockPort,
    a: ControllerSourceId,
    b: ControllerSourceId,
    ta: ParameterTargetId,
    tb: ParameterTargetId,
    ma: ControllerMappingId,
    mb: ControllerMappingId,
}

fn mapping(
    c: &mut ProjectController,
    source: ControllerSourceId,
    target: ParameterTargetId,
) -> ControllerMappingId {
    let id = ControllerMappingId::new(c.peek_raw_id());
    apply(
        c,
        ProjectOp::AddControllerMapping {
            spec: ControllerMappingSpec::new(
                source,
                ControllerCcAddress::absolute7(2, 74).unwrap(),
                target,
            ),
        },
    );
    id
}

fn stepped_target(c: &mut ProjectController) -> ParameterTargetId {
    let id = ParameterTargetId::new(c.peek_raw_id());
    apply(
        c,
        ProjectOp::AddParameterTarget {
            name: "discrete".into(),
            owner: ControlOwner::Project,
            role: ParameterRole::Generic,
            time_scope: AutomationTimeScope::ProjectMusical,
            kind: ValueKind::Stepped { steps: 5 },
            mapping: ParamMapping::Linear,
            capability: None,
            base: 0.5,
        },
    );
    id
}

impl DomainFixture {
    fn new(mode: AutomationMode) -> Self {
        Self::with_app(mode, Scratch::new(), app(), stepped_target)
    }

    fn with_bundle(mode: AutomationMode) -> Self {
        let root = Scratch::new();
        let mut app = app();
        app.project_new(root.0.to_str().unwrap(), Some("controller persistence"))
            .unwrap();
        Self::with_app(mode, root, app, stepped_target)
    }

    fn with_app(
        mode: AutomationMode,
        root: Scratch,
        app: SynvelisApp,
        second_target: impl FnOnce(&mut ProjectController) -> ParameterTargetId,
    ) -> Self {
        Self::with_preroll(mode, root, app, second_target, 0)
    }

    fn with_preroll(
        mode: AutomationMode,
        root: Scratch,
        mut app: SynvelisApp,
        second_target: impl FnOnce(&mut ProjectController) -> ParameterTargetId,
        preroll: usize,
    ) -> Self {
        finite_clip(&mut app, &root.0);
        let ta = ParameterTargetId::new(MASTER_FADER_RAW);
        let (a, b, tb, ma, mb) = {
            let c = app.workspace_mut().session_mut().controller_mut();
            apply(
                c,
                ProjectOp::SetParameterBase {
                    target: ta,
                    value: 0.5,
                },
            );
            let tb = second_target(c);
            let a = slot(c, "a");
            let b = slot(c, "b");
            let ma = mapping(c, a, ta);
            let mb = mapping(c, b, tb);
            (a, b, tb, ma, mb)
        };
        for target in [ta, tb] {
            app.workspace_mut()
                .session_mut()
                .control_with(|c, p| c.set_mode(p, target, mode))
                .unwrap();
        }
        let mut split =
            compose_split_routing_engine(&mut app, config(&root.0, 4), Vec::new()).unwrap();
        if preroll != 0 {
            split.callback.process(preroll).unwrap();
        }
        publish_current(&app, split.control.clone());
        assert!(split.control.last_prepare_error().is_none());
        let control = split.control;
        let mut callback = split.callback;
        for _ in 0..4 {
            let _ = control.pump_prefetch();
        }
        callback.process(BLOCK).unwrap();
        let mut backend = MockBackend::new();
        let pa = backend.add_port(info("a", DOMAIN));
        let pb = backend.add_port(info("b", OTHER));
        let choices = app.enumerate_controller_inputs("mock", &backend).unwrap();
        app.attach_controller_input(a, &choices[0], anchor(&app, DOMAIN))
            .unwrap();
        app.attach_controller_input(b, &choices[1], anchor(&app, OTHER))
            .unwrap();
        assert!(pa.is_open() && pb.is_open());
        Self {
            root,
            app,
            control,
            callback,
            old_choice: choices[0].clone(),
            pa,
            pb,
            a,
            b,
            ta,
            tb,
            ma,
            mb,
        }
    }

    fn enqueue_cc(&self, a: Option<u8>, b: Option<u8>) {
        let stamp = self.app.controller_observed_clock().unwrap().0.frame() + 1;
        if let Some(raw) = a {
            self.pa.push(cc(&self.app, DOMAIN, stamp, raw));
        }
        if let Some(raw) = b {
            self.pb.push(cc(&self.app, OTHER, stamp, raw));
        }
    }

    fn tick(&mut self, ms: u64, a: Option<u8>, b: Option<u8>) {
        let before = self.app.controller_observed_clock().unwrap().0;
        self.enqueue_cc(a, b);
        let _ = self.control.pump_prefetch();
        self.callback.process(BLOCK).unwrap();
        let after = self.app.controller_observed_clock().unwrap().0;
        assert_eq!(before.epoch(), after.epoch());
        assert_eq!(after.frame() - before.frame(), BLOCK as u64);
        self.app.set_ui_now(ms);
        self.app.ui_pump();
    }

    fn status(&self, source: ControllerSourceId) -> Option<ControllerDomainStatus> {
        self.app.controller_last_domain_status(source)
    }
    fn reference(&self, target: ParameterTargetId) -> u64 {
        let session = self.app.workspace().session();
        session
            .control()
            .evaluate(session.project(), target, synvelis_project::BeatPoint::ZERO)
            .unwrap()
            .reference
            .to_bits()
    }
    fn base_value(&self, target: ParameterTargetId) -> u64 {
        self.app.workspace().session().project().control.targets[&target]
            .base
            .to_bits()
    }
}

#[test]
fn actual_app_two_stopped_off_groups_get_separate_undo_and_same_owner_pickup() {
    let mut f = DomainFixture::new(AutomationMode::Off);
    let before = f.app.workspace().session().project().clone();
    let rev = revision(&f.app);
    let history = f
        .app
        .workspace()
        .session()
        .controller()
        .history_states()
        .count();
    f.tick(0, Some(0), Some(0));
    assert_eq!(f.status(f.a), Some(ControllerDomainStatus::PickupWaiting));
    assert_eq!(f.status(f.b), Some(ControllerDomainStatus::PickupWaiting));
    assert_eq!(f.reference(f.ta), 0.5_f64.to_bits());
    f.tick(1, Some(127), Some(95));
    assert_eq!(
        f.status(f.a),
        Some(ControllerDomainStatus::Previewed {
            mapping: f.ma,
            value: 1.0
        })
    );
    assert_eq!(
        f.status(f.b),
        Some(ControllerDomainStatus::Previewed {
            mapping: f.mb,
            value: 0.75
        })
    );
    assert_eq!(f.reference(f.ta), 1.0_f64.to_bits());
    assert_eq!(f.reference(f.tb), 0.75_f64.to_bits());
    assert_eq!(revision(&f.app), rev);
    assert_eq!(f.app.controller_last_read(f.a).unwrap().not_routed, 1);
    f.tick(2, Some(127), None);
    assert_eq!(
        f.status(f.a),
        Some(ControllerDomainStatus::MatchedReference)
    );
    f.tick(250, None, None);
    assert_eq!(revision(&f.app), rev);
    assert_eq!(f.app.workspace().session().project(), &before);
    f.tick(251, None, None);
    assert_eq!(
        f.status(f.b),
        Some(ControllerDomainStatus::Ended {
            mapping: f.mb,
            end: GestureEnd::BaseEdit { value: 0.75 }
        })
    );
    assert_eq!(f.base_value(f.tb), 0.75_f64.to_bits());
    assert_eq!(f.base_value(f.ta), 0.5_f64.to_bits());
    // B's exact isolated base edit did not cancel A's existing preview.
    assert_eq!(f.reference(f.ta), 1.0_f64.to_bits());
    assert_eq!(
        f.app.workspace().session().control().writer_state(f.ta),
        WriterState::Gesture
    );
    f.tick(252, None, None);
    assert_eq!(
        f.status(f.a),
        Some(ControllerDomainStatus::Ended {
            mapping: f.ma,
            end: GestureEnd::BaseEdit { value: 1.0 }
        })
    );
    assert_eq!(f.base_value(f.ta), 1.0_f64.to_bits());
    assert_eq!(
        f.app
            .workspace()
            .session()
            .controller()
            .history_states()
            .count(),
        history + 2
    );
    let medium = 64.0_f64 / 127.0;
    f.tick(253, Some(64), None);
    assert_eq!(
        f.status(f.a),
        Some(ControllerDomainStatus::Previewed {
            mapping: f.ma,
            value: medium
        })
    );
    assert!(f.app.revoke_controller_input(f.a));
    assert_eq!(f.reference(f.ta), 1.0_f64.to_bits());
    f.tick(503, None, None);
    assert_eq!(revision(&f.app).0, rev.0 + 2);
    assert!(f.app.workspace_mut().session_mut().undo().unwrap());
    assert_eq!(f.base_value(f.ta), 0.5_f64.to_bits());
    assert_eq!(f.base_value(f.tb), 0.75_f64.to_bits());
    assert!(f.app.workspace_mut().session_mut().undo().unwrap());
    assert_eq!(f.app.workspace().session().project(), &before);
}

#[test]
fn actual_app_read_revoke_reselect_and_learn_reserve_only_its_exact_source() {
    let mut f = DomainFixture::new(AutomationMode::Read);
    let before = f.app.workspace().session().project().clone();
    let rev = revision(&f.app);
    f.tick(0, Some(0), Some(0));
    f.tick(1, Some(127), Some(95));
    assert_eq!(f.reference(f.ta), 1.0_f64.to_bits());
    assert_eq!(f.reference(f.tb), 0.75_f64.to_bits());
    assert!(f.app.revoke_controller_input(f.a));
    assert!(f.pa.is_closed() && f.pb.is_open());
    assert_eq!(f.reference(f.ta), 0.5_f64.to_bits());
    assert_eq!(f.reference(f.tb), 0.75_f64.to_bits());
    // A fresh grant cannot inherit prior physical/pickup state.
    // RF mock ports are one-shot handles, like the actual port contract.
    // Enumerating the same backend also explicitly retires its grants.
    // A newly enumerated independent backend gives this source a fresh
    // actual handle without retiring B's already qualified subscription.
    let old_port = f.pa.clone();
    let mut renewed = MockBackend::new();
    f.pa = renewed.add_port(info("a", DOMAIN));
    let choices = f
        .app
        .enumerate_controller_inputs("mock-reselected", &renewed)
        .unwrap();
    f.app
        .attach_controller_input(f.a, &choices[0], anchor(&f.app, DOMAIN))
        .unwrap();
    assert!(old_port.is_closed() && f.pa.is_open() && f.pb.is_open());
    f.tick(2, Some(127), None);
    assert_eq!(f.status(f.a), Some(ControllerDomainStatus::PickupWaiting));
    f.tick(3, Some(0), None);
    assert_eq!(f.reference(f.ta), 0.0_f64.to_bits());
    f.app.set_ui_now(4);
    let learn = f.app.begin_controller_learn(f.a, f.ta).unwrap();
    assert_eq!(f.reference(f.ta), 0.5_f64.to_bits());
    assert_eq!(f.reference(f.tb), 0.75_f64.to_bits());
    f.tick(5, Some(127), None);
    assert_eq!(
        f.app.controller_learn_progress(),
        ControllerLearnProgress::Candidate(learn)
    );
    assert_eq!(f.app.controller_last_read(f.a).unwrap().not_routed, 0);
    assert_eq!(f.reference(f.ta), 0.5_f64.to_bits());
    f.app.cancel_controller_learn(learn).unwrap();
    f.tick(250, None, None);
    assert_eq!(f.reference(f.tb), 0.75_f64.to_bits());
    f.tick(251, None, None);
    assert_eq!(
        f.status(f.b),
        Some(ControllerDomainStatus::Ended {
            mapping: f.mb,
            end: GestureEnd::Returned
        })
    );
    assert_eq!(f.reference(f.tb), 0.5_f64.to_bits());
    assert_eq!(revision(&f.app), rev);
    assert_eq!(f.app.workspace().session().project(), &before);
}

#[test]
fn a_cancelled_ui_touch_resets_only_its_pickup_even_between_pumps() {
    for poll_while_busy in [false, true] {
        let mut f = DomainFixture::new(AutomationMode::Off);
        let rev = revision(&f.app);
        let at = synvelis_project::BeatPoint::ZERO;
        f.tick(1, Some(0), Some(0));
        assert_eq!(f.status(f.a), Some(ControllerDomainStatus::PickupWaiting));
        f.app
            .workspace_mut()
            .session_mut()
            .control_with(|control, project| {
                control.gesture_begin(project, f.ta, at, rev).unwrap();
                control.gesture_update(f.ta, at, 0.25).unwrap();
            });
        if poll_while_busy {
            f.tick(2, None, None);
            assert_eq!(f.reference(f.ta), 0.25_f64.to_bits());
            assert_eq!(
                f.status(f.a),
                Some(ControllerDomainStatus::Blocked(ControllerDomainBlock::Busy))
            );
        }
        f.app
            .workspace_mut()
            .session_mut()
            .control_mut()
            .gesture_cancel(f.ta)
            .unwrap();
        f.tick(3, Some(127), Some(127));
        assert_eq!(f.status(f.a), Some(ControllerDomainStatus::PickupWaiting));
        assert_eq!(f.reference(f.ta), 0.5_f64.to_bits());
        assert_eq!(f.reference(f.tb), 1.0_f64.to_bits());
        assert_eq!(revision(&f.app), rev);
        f.tick(253, None, None);
        assert_eq!(revision(&f.app).0, rev.0 + 1);
        assert_eq!(f.base_value(f.ta), 0.5_f64.to_bits());
        assert_eq!(f.base_value(f.tb), 1.0_f64.to_bits());
    }
}

#[test]
fn a_second_controller_cannot_reuse_a_crossing_after_the_first_writer_disappears() {
    for mode in [AutomationMode::Off, AutomationMode::Read] {
        let mut f = DomainFixture::with_app(mode, Scratch::new(), app(), |_| {
            ParameterTargetId::new(MASTER_FADER_RAW)
        });
        let rev = revision(&f.app);
        f.tick(0, Some(0), Some(0));
        f.tick(1, Some(127), None);
        assert_eq!(f.reference(f.ta), 1.0_f64.to_bits());
        if mode == AutomationMode::Off {
            assert!(f.app.revoke_controller_input(f.a));
        }
        // No poll saw the first writer while it was active. Read returns
        // at the exact idle boundary, before the second port is processed.
        f.tick(251, None, Some(127));
        assert_eq!(
            f.status(f.b),
            Some(ControllerDomainStatus::PickupWaiting),
            "{mode:?}"
        );
        assert_eq!(f.reference(f.tb), 0.5_f64.to_bits());
        assert_eq!(revision(&f.app), rev);
        f.tick(252, None, Some(0));
        assert_eq!(f.reference(f.tb), 0.0_f64.to_bits());
    }
}

#[test]
fn arm_changes_reset_one_pickup_and_record_enable_changes_reset_both() {
    for record_changed in [false, true] {
        let mut f = DomainFixture::new(AutomationMode::Off);
        let before = f.app.workspace().session().project().clone();
        f.tick(1, Some(0), Some(0));
        f.app
            .workspace_mut()
            .session_mut()
            .control_with(|control, project| {
                control.set_arm(project, f.ta, WriteArm::Armed).unwrap();
                control.set_arm(project, f.ta, WriteArm::Disarmed).unwrap();
                // No-op settings on the other target must preserve its crossing.
                control.set_arm(project, f.tb, WriteArm::Disarmed).unwrap();
                control
                    .set_mode(project, f.tb, AutomationMode::Off)
                    .unwrap();
                control.set_record_enabled(record_changed);
                control.set_record_enabled(false);
            });
        f.tick(2, Some(127), Some(127));
        assert_eq!(f.status(f.a), Some(ControllerDomainStatus::PickupWaiting));
        assert_eq!(f.reference(f.ta), 0.5_f64.to_bits());
        if record_changed {
            assert_eq!(f.status(f.b), Some(ControllerDomainStatus::PickupWaiting));
        } else {
            assert_eq!(f.reference(f.tb), 1.0_f64.to_bits());
        }
        assert_eq!(f.app.workspace().session().project(), &before);
    }
}

#[test]
fn actual_app_ui_owner_rolling_and_disabled_mapping_do_not_write() {
    let mut f = DomainFixture::new(AutomationMode::Off);
    let rev = revision(&f.app);
    let at = synvelis_project::BeatPoint::ZERO;
    f.app
        .workspace_mut()
        .session_mut()
        .control_with(|c, p| c.gesture_begin(p, f.ta, at, rev))
        .unwrap();
    f.app
        .workspace_mut()
        .session_mut()
        .control_mut()
        .gesture_update(f.ta, at, 0.75)
        .unwrap();
    f.tick(0, Some(0), None);
    assert_eq!(
        f.status(f.a),
        Some(ControllerDomainStatus::Blocked(ControllerDomainBlock::Busy))
    );
    assert_eq!(f.reference(f.ta), 0.75_f64.to_bits());
    f.app
        .workspace_mut()
        .session_mut()
        .control_mut()
        .gesture_cancel(f.ta)
        .unwrap();
    f.app
        .workspace_mut()
        .session_mut()
        .control_with(ControlSession::transport_play);
    f.tick(1, Some(127), None);
    assert_eq!(
        f.status(f.a),
        Some(ControllerDomainStatus::Blocked(
            ControllerDomainBlock::RollingClockUnproven
        ))
    );
    assert_eq!(f.reference(f.ta), 0.5_f64.to_bits());
    assert_eq!(revision(&f.app), rev);
    f.app
        .workspace_mut()
        .session_mut()
        .control_with(ControlSession::transport_stop);
    let old = f
        .app
        .workspace()
        .session()
        .project()
        .control
        .controller_mappings[&f.ma]
        .clone();
    let mut spec = old.spec();
    spec.enabled = false;
    f.app
        .workspace_mut()
        .session_mut()
        .apply(
            ProjectOp::ReplaceControllerMapping {
                mapping_id: f.ma,
                expected: old,
                spec,
            },
            rev,
        )
        .unwrap();
    let before = f.app.workspace().session().project().clone();
    f.tick(2, Some(127), None);
    assert_eq!(
        f.status(f.a),
        Some(ControllerDomainStatus::Blocked(
            ControllerDomainBlock::Disabled
        ))
    );
    assert_eq!(f.reference(f.ta), 0.5_f64.to_bits());
    assert_eq!(f.app.workspace().session().project(), &before);
}

#[test]
fn replacing_the_active_graph_at_the_same_revision_requires_fresh_pickup() {
    let mut f = DomainFixture::new(AutomationMode::Off);
    let rev = revision(&f.app);
    f.tick(0, Some(0), Some(0));
    f.tick(1, None, Some(127));
    assert_eq!(f.reference(f.tb), 1.0_f64.to_bits());
    let old = f.control.rt_status().active_generation;
    publish_current(&f.app, f.control.clone());
    assert_eq!(f.control.rt_status().active_generation, old);
    let planned = f.control.control_generation().unwrap();
    assert_ne!(planned, old);
    f.tick(2, Some(127), None);
    assert_eq!(f.control.rt_status().active_generation, planned);
    assert_eq!(f.status(f.a), Some(ControllerDomainStatus::PickupWaiting));
    assert_eq!(f.reference(f.ta), 0.5_f64.to_bits());
    assert_eq!(f.reference(f.tb), 0.5_f64.to_bits());
    f.tick(252, None, None);
    assert_eq!(revision(&f.app), rev);
    assert!(f.pa.is_open() && f.pb.is_open());
}

#[test]
fn a_superseded_off_plan_does_not_authorize_the_replacement_generation() {
    let mut f = DomainFixture::new(AutomationMode::Off);
    f.tick(0, Some(0), Some(0));
    f.tick(1, Some(127), Some(127));
    f.tick(2, None, Some(95));
    let old = f.control.rt_status().active_generation;
    f.tick(251, None, None);
    let committed = f.app.workspace().session().project().clone();
    let expected = f.control.control_generation().unwrap();
    assert_ne!(old, expected);
    assert_eq!(f.reference(f.tb), 0.75_f64.to_bits());
    publish_current(&f.app, f.control.clone());
    let replacement = f.control.control_generation().unwrap();
    assert_ne!(expected, replacement);
    f.tick(252, None, None);
    assert_eq!(f.control.rt_status().active_generation, replacement);
    assert_eq!(f.app.workspace().session().project(), &committed);
    assert_eq!(f.reference(f.tb), 0.5_f64.to_bits());
    assert_eq!(f.base_value(f.ta), 1.0_f64.to_bits());
}

#[test]
fn an_off_commit_without_publication_cannot_adopt_an_older_pending_plan() {
    let mut f = DomainFixture::new(AutomationMode::Off);
    f.tick(0, Some(0), Some(0));
    f.tick(1, Some(127), Some(127));
    f.tick(2, None, Some(95));
    let rev = revision(&f.app);
    let active = f.control.rt_status().active_generation;
    publish_current(&f.app, f.control.clone());
    let older_plan = f.control.control_generation().unwrap();
    assert_ne!(active, older_plan);
    // Leave the physical callback attached, but deliver the edit to a
    // different port. Its revision cannot have published the older plan.
    f.app
        .workspace_mut()
        .session_mut()
        .set_engine(Box::new(synvelis_workspace::EngineStub::default()));
    f.app.set_ui_now(251);
    f.app.ui_pump();
    assert_eq!(revision(&f.app).0, rev.0 + 1);
    assert_eq!(f.base_value(f.ta), 1.0_f64.to_bits());
    assert_eq!(f.reference(f.tb), 0.75_f64.to_bits());
    assert_eq!(f.control.rt_status().active_generation, active);
    f.tick(252, None, None);
    assert_eq!(f.control.rt_status().active_generation, older_plan);
    assert_eq!(revision(&f.app).0, rev.0 + 1);
    assert_eq!(f.base_value(f.tb), 0.5_f64.to_bits());
}

#[test]
fn actual_app_engine_replacement_retires_active_previews_without_off_commit() {
    let mut f = DomainFixture::new(AutomationMode::Off);
    let before = f.app.workspace().session().project().clone();
    let rev = revision(&f.app);
    f.tick(0, Some(0), Some(0));
    f.tick(1, Some(127), Some(95));
    assert_eq!(f.reference(f.ta), 1.0_f64.to_bits());
    assert_eq!(f.reference(f.tb), 0.75_f64.to_bits());
    let old_clock = anchor(&f.app, DOMAIN);
    // Keep the actual previous selection. Re-enumeration itself
    // retires that backend, which would bypass the engine-swap oracle.
    assert!(f.pa.is_open() && f.pb.is_open());
    drop(f.callback);
    let split = compose_split_routing_engine(&mut f.app, config(&f.root.0, 5), Vec::new()).unwrap();
    publish_current(&f.app, split.control.clone());
    let mut callback = split.callback;
    let _ = split.control.pump_prefetch();
    callback.process(BLOCK).unwrap();
    assert!(f.pa.is_closed() && f.pb.is_closed());
    assert_eq!(
        f.app.controller_slot_status(f.a),
        ControllerSlotStatus::Unbound
    );
    assert_eq!(
        f.app.controller_slot_status(f.b),
        ControllerSlotStatus::Unbound
    );
    assert_eq!(f.app.controller_last_domain_status(f.a), None);
    assert_eq!(f.app.controller_last_domain_status(f.b), None);
    let at = synvelis_project::BeatPoint::ZERO;
    let session = f.app.workspace().session();
    assert_eq!(
        session
            .control()
            .evaluate(session.project(), f.ta, at)
            .unwrap()
            .reference
            .to_bits(),
        0.5_f64.to_bits()
    );
    assert_eq!(
        session
            .control()
            .evaluate(session.project(), f.tb, at)
            .unwrap()
            .reference
            .to_bits(),
        0.5_f64.to_bits()
    );
    assert!(
        f.app
            .attach_controller_input(f.a, &f.old_choice, old_clock)
            .is_err()
    );
    f.app.set_ui_now(251);
    f.app.ui_pump();
    assert_eq!(revision(&f.app), rev);
    assert_eq!(f.app.workspace().session().project(), &before);
}
