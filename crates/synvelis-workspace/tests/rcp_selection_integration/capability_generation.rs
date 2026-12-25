//! The normal Workspace drive must not publish an incoherent selector
//! receipt against a freshly matching environment and graph snapshot.
use super::*;
use synvelis_player::PumpPolicy;
use synvelis_project::RoutingFault;

fn assert_retained_refusal(
    driven: SelectionPlanDrive,
    reconciler: &PlanReconciler,
    generation: u64,
) {
    let SelectionPlanDrive::Failed {
        fault,
        reconcile_receipt,
        ..
    } = driven
    else {
        panic!("different capability evidence must not drive current plan");
    };
    assert_eq!(fault, RoutingFault::PluginCapabilityChanged);
    assert_eq!(reconcile_receipt.last_good_generation, Some(generation));
    assert!(matches!(
        reconcile_receipt.state,
        RoutingActivationState::Blocked {
            fault: RoutingFault::PluginCapabilityChanged,
            ..
        } | RoutingActivationState::Failed {
            fault: RoutingFault::PluginCapabilityChanged,
            ..
        }
    ));
    assert_eq!(reconciler.active().unwrap().generation, generation);
    assert_eq!(reconciler.last_good().unwrap().generation, generation);
    assert_eq!(
        reconciler.delivery_gate(generation),
        DeliveryDecision::Allow
    );
}

#[test]
fn rcp_ex05_wrong_capability_evidence_cannot_drive_current_or_displace_last_good() {
    let (controller, _strip) = build_project(&[("acme.eq", false)]);
    let project = controller.live().clone();
    let revision = controller.live_revision();
    let evidence = evidence_for(&project);
    let environments = environments_for(&project, &BTreeSet::new());
    let resolution = resolve(
        &project,
        revision,
        &evidence,
        &environments,
        &[],
        RENDER_INDEX_GENERATION,
        1,
    );
    let intent = ExecutionIntent::MainPlayback;
    let valid = select(&resolution, &intent);
    assert_eq!(valid.verdict, SelectionVerdict::Exact);
    let mut engine = engine_with_host(&project);
    let mut reconciler = PlanReconciler::new();
    let published = drive(
        &mut engine,
        &mut reconciler,
        &project,
        revision,
        &resolution,
        &valid,
        mode_of(&intent),
    );
    let SelectionPlanDrive::Published { plan, .. } = published else {
        panic!("expected valid initial publication");
    };
    let generation = plan.generation;
    engine.run(1, PumpPolicy::Every(1)).unwrap();
    assert_eq!(engine.rt_status().active_generation, generation);
    reconciler.observe_active(generation, EPOCH);
    assert_eq!(reconciler.last_good().unwrap().generation, generation);
    let engine_before = engine.receipt().cloned();

    // Identical plugin facts, but evaluated in a different environment
    // generation. Current live capability facts remain the original,
    // correctly aligned snapshot; no re-selection is done for this old
    // decision. The Workspace gate, not an accidental host fault, must
    // reject it before asking the engine to prepare.
    let mut wrong_caps = resolution.capabilities.clone();
    wrong_caps.generation = resolution.capabilities.generation.wrapping_add(1);
    let stale = ExecutionSelector::select(
        &resolution.snapshot,
        &intent,
        &wrong_caps,
        &resolution.renders,
    );
    let driven = drive(
        &mut engine,
        &mut reconciler,
        &project,
        revision,
        &resolution,
        &stale,
        mode_of(&intent),
    );
    assert_retained_refusal(driven, &reconciler, generation);
    assert_eq!(engine.receipt().cloned(), engine_before);
    assert_eq!(engine.rt_status().active_generation, generation);
    assert_eq!(controller.live_revision(), revision);
    assert_eq!(controller.live(), &project);
    assert_eq!(stale.verdict, SelectionVerdict::Blocked);
    assert_eq!(stale.receipt.capability_generation, wrong_caps.generation);

    // A newly qualified current receipt must still drive successfully.
    let fresh = drive(
        &mut engine,
        &mut reconciler,
        &project,
        revision,
        &resolution,
        &valid,
        mode_of(&intent),
    );
    assert!(matches!(
        fresh,
        SelectionPlanDrive::Published { .. } | SelectionPlanDrive::Equivalent { .. }
    ));
}
