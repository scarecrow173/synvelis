//! #1675: fresh intent and immutable branch resolution must not claim
//! processor order that the existing materializer cannot express.
use super::*;
use synvelis_project::render_input::RenderInputError;

fn render_branch(
    h: &Strip,
    fork: &synvelis_project::variant::ForkReceipt,
) -> Result<synvelis_project::render_input::ResolvedRenderProject, RenderInputError> {
    resolve_render_project(
        h.controller.live(),
        Some(RenderBranchTarget {
            variant_set: fork.variant_set,
            branch: fork.candidate,
            store: &h.store,
        }),
    )
}

#[test]
fn strip_fresh_cas_relative_reorder_refuses_false_candidate_adopt_and_render() {
    let mut c = controller();
    let ids = strip_fixture(&mut c);
    let mut h = Strip::new(c);
    let scope = scope_of(&ids, &[StripField::Inserts]);
    let fork = h.fork(scope.clone());
    let inserted = insert_mid_chain_processor(&mut h, fork.variant_set, fork.candidate, &ids);
    let candidate = h.candidate(fork.variant_set, fork.candidate);
    assert_eq!(
        candidate.routing.chains[&ids.chain].processors,
        vec![ids.fx1, inserted, ids.fx2]
    );
    apply_op(
        &mut h.controller,
        ProjectOp::ReorderProcessor {
            chain_id: ids.chain,
            processor_id: ids.fx2,
            new_index: 0,
        },
    );
    let before = h.controller.live().clone();
    let revision = h.controller.live_revision();
    assert_eq!(
        before.routing.chains[&ids.chain].processors,
        vec![ids.fx2, ids.fx1]
    );

    // Both entry points see current revision/scope, not the old stale
    // intent that the existing regression already protects.
    let rendered = render_branch(&h, &fork);
    let adopted = h.try_adopt(fork.variant_set, fork.candidate, &scope);
    assert!(
        matches!(rendered, Err(RenderInputError::Unsupported { .. }))
            && matches!(adopted, Err(VariantError::Unsupported { .. })),
        "fresh CAS cannot claim the candidate processor order without qualified materialization (render_ok={}, adopt_ok={})",
        rendered.is_ok(),
        adopted.is_ok()
    );
    assert_eq!(h.controller.live(), &before);
    assert_eq!(h.controller.live_revision(), revision);
    assert_eq!(
        h.controller.live().variant_sets[&fork.variant_set].adopted,
        fork.adopted
    );
}

#[test]
fn strip_fresh_cas_same_common_order_preserves_real_addition_and_shared_edit() {
    let mut c = controller();
    let ids = strip_fixture(&mut c);
    let mut h = Strip::new(c);
    let scope = scope_of(&ids, &[StripField::Inserts]);
    let fork = h.fork(scope.clone());
    let inserted = insert_mid_chain_processor(&mut h, fork.variant_set, fork.candidate, &ids);
    let expected = vec![ids.fx1, inserted, ids.fx2];
    let before_pin = h.render_pin(fork.variant_set, fork.candidate);
    // Shared channel field is not part of the Inserts mask.
    apply_op(
        &mut h.controller,
        ProjectOp::SetStripMute {
            strip_id: ids.strip,
            muted: true,
        },
    );
    let live_before = h.controller.live().clone();
    let revision = h.controller.live_revision();
    let preview = render_branch(&h, &fork).unwrap();
    assert_eq!(
        preview.project.routing.chains[&ids.chain].processors,
        expected
    );
    assert_eq!(preview.project.control.targets[&ids.param_mute].base, 1.0);
    let pin = preview.branch.unwrap();
    assert_eq!(pin.scope_digest, before_pin.scope_digest);
    assert_ne!(pin.shared_context_digest, before_pin.shared_context_digest);
    assert_eq!(h.controller.live(), &live_before);

    let receipt = h.adopt(fork.variant_set, fork.candidate, &scope);
    assert_eq!(receipt.outcome, AdoptOutcome::Applied);
    assert_eq!(receipt.project.undo_steps, 1);
    assert_eq!(h.controller.live_revision().0, revision.0 + 1);
    assert_eq!(
        h.controller.live().routing.chains[&ids.chain].processors,
        expected
    );
    assert_eq!(
        h.controller.live().control.targets[&ids.param_mute].base,
        1.0
    );
    assert!(h.controller.undo().unwrap());
    assert_eq!(h.controller.live(), &live_before);
}
