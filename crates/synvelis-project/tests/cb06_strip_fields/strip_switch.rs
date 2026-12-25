//! #1665: captured `StripFields` content must not silently retain the
//! outgoing branch's scoped additions. Unsupported or unproven removal
//! must remain a rejection, not a false adopted state or `RenderPin`.
use super::*;
use synvelis_project::render_input::RenderInputError;

fn pan_add(strip: StripId) -> ProjectOp {
    ProjectOp::AddParameterTarget {
        name: "Pan".into(),
        owner: ControlOwner::Strip(strip),
        role: ParameterRole::Pan,
        time_scope: AutomationTimeScope::ProjectMusical,
        kind: ValueKind::Continuous,
        mapping: ParamMapping::Linear,
        capability: None,
        base: 0.0,
    }
}

fn render_capture(
    h: &Strip,
    set: VariantSetId,
    branch: BranchId,
) -> Result<synvelis_project::render_input::ResolvedRenderProject, RenderInputError> {
    resolve_render_project(
        h.controller.live(),
        Some(RenderBranchTarget {
            variant_set: set,
            branch,
            store: &h.store,
        }),
    )
}

#[test]
fn strip_switch_does_not_report_adopt_or_render_for_unqualified_processor_removal() {
    let mut c = controller();
    let ids = strip_fixture(&mut c);
    let mut h = Strip::new(c);
    let scope = scope_of(&ids, &[StripField::Inserts]);
    let fork = h.fork(scope.clone());
    let added = insert_mid_chain_processor(&mut h, fork.variant_set, fork.candidate, &ids);
    let _ = h.adopt(fork.variant_set, fork.candidate, &scope);
    let before = h.controller.live().clone();
    let revision = h.controller.live_revision();
    assert!(before.routing.processors.contains_key(&added));

    let preview = render_capture(&h, fork.variant_set, fork.adopted);
    let adopt = h.try_adopt(fork.variant_set, fork.adopted, &scope);
    assert!(
        matches!(preview, Err(RenderInputError::Unsupported { .. }))
            && matches!(adopt, Err(VariantError::Unsupported { .. })),
        "old A must not resolve/apply a processor teardown that this scope cannot authorize (render_ok={}, adopt_ok={})",
        preview.is_ok(),
        adopt.is_ok()
    );
    assert_eq!(h.controller.live(), &before);
    assert_eq!(h.controller.live_revision(), revision);
    assert!(h.controller.undo().unwrap());
    assert!(!h.controller.live().routing.processors.contains_key(&added));
}

#[test]
fn strip_switch_materializes_proven_pan_and_lane_departures_in_render_adopt_and_undo() {
    let mut c = controller();
    let ids = strip_fixture(&mut c);
    let mut h = Strip::new(c);
    let scope = scope_of(&ids, &[StripField::Fader, StripField::Pan]);
    let fork = h.fork(scope.clone());
    let a_pin = h.render_pin(fork.variant_set, fork.adopted);
    h.edit(
        fork.variant_set,
        fork.candidate,
        ProjectOp::SetParameterBase {
            target: ids.param_fader,
            value: 0.5,
        },
    );
    h.edit(fork.variant_set, fork.candidate, pan_add(ids.strip));
    let cand = h.candidate(fork.variant_set, fork.candidate);
    let pan = strip_channel_param(&cand, ids.strip, ParameterRole::Pan);
    h.edit(
        fork.variant_set,
        fork.candidate,
        ProjectOp::AddAutomationLane { target: pan },
    );
    let cand = h.candidate(fork.variant_set, fork.candidate);
    let lane = cand
        .control
        .lanes
        .values()
        .find(|lane| lane.target == pan)
        .unwrap()
        .id;
    let _ = h.adopt(fork.variant_set, fork.candidate, &scope);
    let b = h.controller.live().clone();
    assert!(b.control.targets.contains_key(&pan));
    assert!(b.control.lanes.contains_key(&lane));

    let restored = render_capture(&h, fork.variant_set, fork.adopted).unwrap();
    let pin = restored.branch.unwrap();
    assert!(
        !restored.project.control.targets.contains_key(&pan),
        "captured A must not inherit B's pan target"
    );
    assert!(!restored.project.control.lanes.contains_key(&lane));
    assert_eq!(pin.scope_digest, a_pin.scope_digest);
    assert_eq!(pin.shared_context_digest, a_pin.shared_context_digest);
    assert_eq!(h.controller.live(), &b, "render resolution is read-only");

    let revision = h.controller.live_revision();
    let receipt = h.adopt(fork.variant_set, fork.adopted, &scope);
    assert_eq!(receipt.outcome, AdoptOutcome::Applied);
    assert_eq!(receipt.project.undo_steps, 1);
    assert_eq!(h.controller.live_revision().0, revision.0 + 1);
    let a = h.controller.live().clone();
    assert_eq!(a.variant_sets[&fork.variant_set].adopted, fork.adopted);
    assert!(!a.control.targets.contains_key(&pan));
    assert!(!a.control.lanes.contains_key(&lane));
    assert_eq!(a.control.targets[&ids.param_fader].base, 1.0);
    assert_shared_state_untouched(&a, &b, &ids);
    assert!(h.controller.undo().unwrap());
    assert_eq!(h.controller.live(), &b);
    assert!(h.controller.redo().unwrap());
    assert_eq!(h.controller.live(), &a);

    let revisited = h.adopt(fork.variant_set, fork.candidate, &scope);
    assert_eq!(revisited.project.undo_steps, 1);
    let b_again = h.controller.live();
    assert_eq!(b_again.control.targets[&pan], b.control.targets[&pan]);
    assert_eq!(b_again.control.lanes[&lane], b.control.lanes[&lane]);
    assert_eq!(b_again.control.targets[&ids.param_fader].base, 0.5);
    assert_shared_state_untouched(b_again, &a, &ids);
    let mut saved = InMemoryStore::new();
    h.controller.save(&mut saved).unwrap();
    let mut reopened = controller();
    reopened.load(&saved).unwrap();
    assert_eq!(reopened.live(), h.controller.live());
}

#[test]
fn strip_switch_refuses_unknown_live_only_addition_even_with_fresh_scope_cas() {
    let mut c = controller();
    let ids = strip_fixture(&mut c);
    let mut h = Strip::new(c);
    let scope = scope_of(&ids, &[StripField::Fader, StripField::Pan]);
    let fork = h.fork(scope.clone());
    h.edit(
        fork.variant_set,
        fork.candidate,
        ProjectOp::SetParameterBase {
            target: ids.param_fader,
            value: 0.5,
        },
    );
    // Ordinary live edit, not a non-adopted candidate's proven minted
    // lineage. A fresh CAS is not permission to silently drop it.
    apply_op(&mut h.controller, pan_add(ids.strip));
    let before = h.controller.live().clone();
    let revision = h.controller.live_revision();
    let preview = render_capture(&h, fork.variant_set, fork.candidate);
    let adopt = h.try_adopt(fork.variant_set, fork.candidate, &scope);
    assert!(
        matches!(preview, Err(RenderInputError::Unsupported { .. }))
            && matches!(adopt, Err(VariantError::AmbiguousLineage { .. })),
        "a fresh CAS must not license an unknown scoped departure (render_ok={}, adopt_ok={})",
        preview.is_ok(),
        adopt.is_ok()
    );
    assert_eq!(h.controller.live(), &before);
    assert_eq!(h.controller.live_revision(), revision);
}

#[test]
fn strip_switch_rejects_proven_target_departure_with_new_mask_external_reference() {
    let mut c = controller();
    let ids = strip_fixture(&mut c);
    let mut h = Strip::new(c);
    let scope = scope_of(&ids, &[StripField::Pan]);
    let fork = h.fork(scope.clone());
    h.edit(fork.variant_set, fork.candidate, pan_add(ids.strip));
    let cand = h.candidate(fork.variant_set, fork.candidate);
    let pan = strip_channel_param(&cand, ids.strip, ParameterRole::Pan);
    let _ = h.adopt(fork.variant_set, fork.candidate, &scope);

    let foreign_source = live_lfo_source(&mut h.controller, ControlOwner::Strip(ids.key_strip));
    let foreign_target =
        strip_channel_param(h.controller.live(), ids.key_strip, ParameterRole::Fader);
    let external =
        live_assignment_depth(&mut h.controller, foreign_source, foreign_target, Some(pan));
    let before = h.controller.live().clone();
    let revision = h.controller.live_revision();
    let preview = render_capture(&h, fork.variant_set, fork.adopted);
    let adopt = h.try_adopt(fork.variant_set, fork.adopted, &scope);
    assert!(
        preview.is_err() && adopt.is_err(),
        "required external closure cannot be silently kept or deleted (render_ok={}, adopt_ok={})",
        preview.is_ok(),
        adopt.is_ok()
    );
    assert_eq!(h.controller.live(), &before);
    assert_eq!(h.controller.live_revision(), revision);
    assert!(
        h.controller
            .live()
            .control
            .assignments
            .contains_key(&external)
    );
    assert!(h.controller.live().control.targets.contains_key(&pan));
}
