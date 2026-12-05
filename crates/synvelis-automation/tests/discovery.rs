//! Production discovery-composition tests (synvelis#274 needs-fix round 1).
//!
//! These tests exercise the automation-owned assembly through its public
//! API. They do not rebuild gateway wiring in the test.

use synvelis_automation::{
    capture_discovery_script_model, capture_run_artifacts, compose_discovery_gateway,
};

#[test]
fn discovery_capture_derives_registry_script_truth_from_live_gateway() {
    let (gateway, _clock) = compose_discovery_gateway().expect("discovery gateway composes");
    let (registry, script) = capture_run_artifacts(&gateway).expect("live capture succeeds");

    assert!(
        !registry.capabilities.is_empty(),
        "fixed engine assembly must register capabilities"
    );
    assert!(
        script
            .snapshot
            .capabilities
            .iter()
            .any(|capability| capability.id.as_str() == "synvelis.context.query"),
        "live script snapshot must come from the fixed gateway registry"
    );
    assert_eq!(script.surface.entries.len(), script.model.entries.len());
    assert_eq!(script.bindings.model_digest, script.model.model_digest);
    assert_eq!(
        script.bindings.entries.len(),
        script
            .model
            .entries
            .iter()
            .filter(|entry| entry.is_invocable())
            .count(),
        "bindings must cover exactly the public invocable model entries"
    );
}

#[test]
fn narrow_model_capture_uses_the_same_deterministic_truth() {
    let (gateway, _clock) = compose_discovery_gateway().expect("discovery gateway composes");
    let (_registry, script) = capture_run_artifacts(&gateway).expect("live capture succeeds");
    let model = capture_discovery_script_model().expect("narrow capture succeeds");

    assert_eq!(model.model_digest, script.model.model_digest);
    assert_eq!(model.entries, script.model.entries);
    assert!(
        model
            .entries
            .iter()
            .any(synvelis_script::ScriptApiEntry::is_invocable),
        "live public API model must not be empty"
    );
}
