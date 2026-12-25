//! #1665: exercise the leak as real stereo PCM through Main + post-fader
//! Send, not only as a branch metadata mismatch.
use super::*;
use synvelis_project::{
    BranchId, RenderBranchTarget, VariantSetId,
    control::{AutomationTimeScope, ParamMapping, ValueKind},
    resolve_render_project,
};

fn edit(
    c: &mut ProjectController,
    adapter: &StripFieldsAdapter,
    store: &mut DirectoryBranchContentStore,
    set: VariantSetId,
    branch: BranchId,
    op: ProjectOp,
) {
    let expected_branch_revision = c.live().variant_sets[&set].branches[&branch]
        .content
        .revision();
    edit_branch_op(
        c,
        adapter,
        store,
        &BranchEditOpIntent {
            variant_set: set,
            branch,
            expected_branch_revision,
            op: BranchEditOp::Project(op),
        },
    )
    .unwrap();
}

fn adopt(
    c: &mut ProjectController,
    adapter: &StripFieldsAdapter,
    store: &mut DirectoryBranchContentStore,
    set: VariantSetId,
    branch: BranchId,
    scope: &VariantScope,
) {
    let before = c.live_revision();
    let intent = AdoptIntent {
        variant_set: set,
        branch,
        expected_project_revision: before,
        expected_branch_revision: c.live().variant_sets[&set].branches[&branch]
            .content
            .revision(),
        expected_scope_digest: scope_digest(c.live(), scope).unwrap(),
        approval: ApplyApproval {
            ticket: "explicit-strip-switch".into(),
        },
    };
    let receipt = adopt_branch_adapted(
        c,
        adapter,
        store,
        &AdoptSources {
            assets: None,
            plugins: None,
            runtime: &NoopRuntimePublish,
        },
        &intent,
    )
    .unwrap();
    assert_eq!(receipt.outcome, AdoptOutcome::Applied);
    assert_eq!(receipt.project.undo_steps, 1);
    assert_eq!(c.live_revision().0, before.0 + 1);
}

fn assert_hard_left_b(pcm: &[Vec<f32>]) {
    assert_eq!(pcm.len(), 2);
    for (channel, plane) in pcm.iter().enumerate() {
        for (frame, value) in plane.iter().enumerate() {
            // A's fader is 0.5 and hard-left pan; Main + Post Send=0.75
            // on its left channel, and exact signal silence on its right.
            // The second Track remains unity + 0.5 on both channels.
            let expected = if frame < CLIP_FRAMES {
                if channel == 0 {
                    fixture_sample_f32(channel, frame) * 0.75
                } else {
                    0.0
                }
            } else if frame < 2 * CLIP_FRAMES {
                fixture_sample_f32(channel, frame - CLIP_FRAMES) * 1.5
            } else {
                0.0
            };
            assert_eq!(*value, expected, "B ch{channel} frame{frame}");
        }
    }
}

fn edit_pan_and_fader(
    c: &mut ProjectController,
    adapter: &StripFieldsAdapter,
    store: &mut DirectoryBranchContentStore,
    set: VariantSetId,
    branch: BranchId,
    strip: StripId,
) {
    let fader = strip_fader_target(c, strip);
    edit(
        c,
        adapter,
        store,
        set,
        branch,
        ProjectOp::SetParameterBase {
            target: fader,
            value: 0.5,
        },
    );
    edit(
        c,
        adapter,
        store,
        set,
        branch,
        ProjectOp::AddParameterTarget {
            name: "Pan".into(),
            owner: ControlOwner::Strip(strip),
            role: ParameterRole::Pan,
            time_scope: AutomationTimeScope::ProjectMusical,
            kind: ValueKind::Continuous,
            mapping: ParamMapping::Linear,
            capability: None,
            base: 0.0,
        },
    );
}

#[test]
fn strip_pan_fader_revisit_restores_original_pcm_in_captured_render_and_adopt() {
    let root = scratch("cb-strip-pan-revisit");
    let mut c = controller();
    let (strip, _) = two_clip_send_fixture(&mut c, &root);
    let media = root.join("media");
    let before = render(&mut c, &media, 1, 4);
    assert_two_clip_golden(&before.pcm, 1.5, 1.5, "baseline");

    let scope = VariantScope::StripFields {
        strip,
        fields: StripDomainMask([StripField::Fader, StripField::Pan].into_iter().collect()),
    };
    let adapter = StripFieldsAdapter::new();
    let mut store = DirectoryBranchContentStore::for_bundle(&root);
    let fork = fork_variant_set(
        &mut c,
        &adapter,
        &mut store,
        &SnapshotResolver::new(),
        scope.clone(),
        &SnapshotCancel::new(),
    )
    .unwrap();
    edit_pan_and_fader(
        &mut c,
        &adapter,
        &mut store,
        fork.variant_set,
        fork.candidate,
        strip,
    );
    assert_eq!(
        render(&mut c, &media, 2, 4).pcm,
        before.pcm,
        "staged candidate is not live"
    );
    adopt(
        &mut c,
        &adapter,
        &mut store,
        fork.variant_set,
        fork.candidate,
        &scope,
    );
    let b = render(&mut c, &media, 3, 4);
    assert_hard_left_b(&b.pcm);
    let live_b = c.live().clone();

    // Captured A is the RCP/preview effective view, not B plus a
    // silently retained Pan target. Render it with the real Player.
    let effective = resolve_render_project(
        c.live(),
        Some(RenderBranchTarget {
            variant_set: fork.variant_set,
            branch: fork.adopted,
            store: &store,
        }),
    )
    .unwrap();
    let mut captured_a =
        ProjectController::new(effective.project, Box::new(CounterIdGenerator::new(1)));
    let a_read = render(&mut captured_a, &media, 4, 4);
    assert_eq!(
        a_read.pcm, before.pcm,
        "captured A must restore both stereo channels"
    );
    assert_eq!(c.live(), &live_b);

    adopt(
        &mut c,
        &adapter,
        &mut store,
        fork.variant_set,
        fork.adopted,
        &scope,
    );
    assert_eq!(
        render(&mut c, &media, 5, 4).pcm,
        before.pcm,
        "actual A adoption matches captured A"
    );
    assert!(c.undo().unwrap());
    assert_eq!(c.live(), &live_b);
    assert_eq!(render(&mut c, &media, 6, 4).pcm, b.pcm);
    assert!(c.redo().unwrap());
    assert_eq!(render(&mut c, &media, 7, 4).pcm, before.pcm);
}
