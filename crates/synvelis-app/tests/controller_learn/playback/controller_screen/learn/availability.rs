//! Begin availability is a read-side projection of current App facts.
//! The shell-controlled test clock is not native or device time.
use super::*;
use ruviform_plugin_core::ParamFlags;
use synvelis_project::TargetCapability;

fn choose(f: &mut Mounted, source: ControllerSourceId, target: ParameterTargetId) {
    f.choose("controller.learn.sources", &source.to_tagged());
    f.choose("controller.learn.targets", &target.to_tagged());
}

fn unavailable(f: &mut Mounted, reason: &str) {
    let spec = f.current();
    assert!(label(&spec, "controller.learn.unavailable").contains(reason));
    assert!(component(&spec.root, "controller.learn.begin").is_none());
    let revision = f.map_revision();
    let before = f.map_rows();
    assert!(
        f.host
            .invoke(
                f.host.generation(),
                &ComponentKey("controller.learn.begin".into()),
            )
            .is_err()
    );
    assert!(
        !f.host
            .drain_events_with_origin()
            .into_iter()
            .any(|queued| matches!(queued.into_parts().0, ViewEvent::Intent { .. }))
    );
    assert_eq!(f.map_revision(), revision);
    assert_eq!(f.map_rows(), before);
}

fn add_readonly(f: &mut DomainFixture) -> ParameterTargetId {
    let session = f.app.workspace_mut().session_mut();
    let c = session.controller_mut();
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
    session.notify_committed_change();
    readonly
}

#[test]
fn mounted_begin_distinguishes_unbound_readonly_and_currently_available() {
    let mut domain = DomainFixture::new(AutomationMode::Off);
    let readonly = add_readonly(&mut domain);
    let _ = domain.control.pump_prefetch();
    domain.callback.process(BLOCK).unwrap();
    assert!(domain.app.controller_observed_clock().is_some());
    assert!(domain.app.revoke_controller_input(domain.a));
    assert_eq!(
        domain.app.controller_slot_status(domain.a),
        ControllerSlotStatus::Unbound
    );
    let mut f = Mounted::new(domain);
    let before = f.map_rows();
    let rev = f.map_revision();
    unavailable(&mut f, "Select a source slot.");
    let (a, b, tb) = (f.a, f.b, f.tb);
    choose(&mut f, a, tb);
    unavailable(&mut f, "Selected source has no open input handle.");
    choose(&mut f, b, readonly);
    unavailable(&mut f, "Selected parameter is read-only.");
    choose(&mut f, b, tb);
    assert!(component(&f.current().root, "controller.learn.begin").is_some());
    assert_eq!(f.map_revision(), rev);
    assert_eq!(f.map_rows(), before);
}

#[test]
fn mounted_begin_reports_unobserved_clock_without_guessing_a_permission_denial() {
    let mut domain = DomainFixture::new(AutomationMode::Off);
    let new = compose_split_routing_engine(&mut domain.app, config(&domain.root.0, 7), Vec::new())
        .unwrap();
    domain.control = new.control;
    domain.callback = new.callback;
    assert!(domain.app.controller_observed_clock().is_none());
    let mut f = Mounted::new(domain);
    let (a, tb) = (f.a, f.tb);
    choose(&mut f, a, tb);
    unavailable(&mut f, "No observed device clock.");
    assert!(!label(&f.current(), "controller.learn.unavailable").contains("permission denied"));
}

#[test]
fn mounted_begin_refuses_other_active_learn_and_does_not_cancel_it() {
    let mut domain = DomainFixture::new(AutomationMode::Off);
    let id = domain
        .app
        .begin_controller_learn(domain.a, domain.ta)
        .unwrap();
    let mut f = Mounted::new(domain);
    let (b, tb) = (f.b, f.tb);
    choose(&mut f, b, tb);
    unavailable(&mut f, "Another Learn is active");
    let spec = f.current();
    assert!(
        label(&spec, "controller.map.learn")
            .contains(&format!("{:?}", ControllerLearnProgress::Armed(id)))
    );
    assert!(component(&spec.root, "controller.learn.cancel").is_none());
}

#[test]
fn mounted_candidate_timeout_is_actual_app_terminal_observation_without_edit() {
    let mut f = Mounted::with_tick(
        DomainFixture::new(AutomationMode::Off),
        Duration::from_millis(1_000),
    );
    let rev = f.map_revision();
    let original = f.map_rows();
    f.begin(f.a, f.tb);
    f.instrument(0, f.a);
    assert!(label(&f.current(), "controller.learn.review").contains("MIDI1 Ch 3 CC 74"));
    // App's actual 15-second Learn deadline, advanced via the normal
    // shell Tick cadence, not by manipulating the review or its result.
    for _ in 0..14 {
        f.dispatch(DriverEvent::Tick);
    }
    f.refresh();
    let expired = f.current();
    assert!(label(&expired, "controller.map.learn").contains("TimedOut"));
    assert!(label(&expired, "controller.learn.notice").contains("TimedOut"));
    assert!(component(&expired.root, "controller.learn.review").is_none());
    assert!(component(&expired.root, "controller.learn.replace").is_none());
    assert!(component(&expired.root, "controller.learn.confirm").is_none());
    assert_eq!(f.map_revision(), rev);
    assert_eq!(f.map_rows(), original);
}
