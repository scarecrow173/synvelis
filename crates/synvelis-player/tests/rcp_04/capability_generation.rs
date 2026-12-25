//! The capability snapshot's actual generation is part of the evidence
//! basis. A mismatched input cannot yield an Exact decision or live plan.
use super::*;

fn assert_incoherent(
    selection: &synvelis_player::rcp::ExecutionSelection,
    expected: u64,
    actual: u64,
) {
    assert_eq!(
        selection.verdict,
        SelectionVerdict::Blocked,
        "different capability generation must not claim Exact"
    );
    assert!(!selection.non_equivalent);
    assert_eq!(selection.receipt.capability_generation, actual);
    assert_eq!(selection.receipt.build_key.capability_generation, expected);
    assert!(selection.receipt.plugin_verdicts.is_empty());
    assert!(selection.receipt.candidate_attempts.is_empty());
    assert_eq!(
        selection.live_regions,
        [] as [synvelis_player::rcp::LiveRegion; 0]
    );
    assert!(selection.substitutions.is_empty());
    assert!(
        selection.unresolved.is_empty(),
        "do not invent an unresolved node"
    );
    assert_eq!(
        selection.skipped,
        [] as [synvelis_player::rcp::SkippedNode; 0]
    );
    assert_eq!(selection.degraded, [] as [RcpNodeId; 0]);
}

#[test]
fn mismatched_capability_generation_blocks_even_previously_live_plugins() {
    let snap = chain_snapshot();
    let intent = ExecutionIntent::MainPlayback;
    let renders = RenderCandidateIndex::default();
    let mut env = caps_all();
    let valid = ExecutionSelector::select(&snap, &intent, &env, &renders);
    assert_eq!(valid.verdict, SelectionVerdict::Exact);
    assert_eq!(
        valid.receipt.capability_generation,
        snap.capability_generation
    );
    assert_ne!(
        valid.live_regions,
        [] as [synvelis_player::rcp::LiveRegion; 0]
    );
    for wrong in [
        snap.capability_generation - 1,
        snap.capability_generation + 1,
    ] {
        env.generation = wrong;
        let stale = ExecutionSelector::select(&snap, &intent, &env, &renders);
        assert_incoherent(&stale, snap.capability_generation, env.generation);
    }
}

#[test]
fn mismatched_capability_generation_cannot_authorize_an_otherwise_valid_cut() {
    let snap = chain_snapshot();
    let mut env = caps(vec![("rev", env_live("rev"))]);
    let candidate = artifact(
        "ckpt-instr",
        &[2],
        vec![out(2, 0, SignalDomain::Audio, 0)],
        BTreeSet::from([pin_in(2, 0)]),
        ArtifactEligibility::EligibleExact,
        ReproducibilityClass::BitExactCertified,
    );
    let renders = index(vec![candidate], &snap);
    let intent = ExecutionIntent::MainPlayback;
    let valid = ExecutionSelector::select(&snap, &intent, &env, &renders);
    assert_eq!(valid.verdict, SelectionVerdict::Exact);
    assert_eq!(valid.substitutions.len(), 1);
    env.generation -= 1;
    let stale = ExecutionSelector::select(&snap, &intent, &env, &renders);
    assert_incoherent(&stale, snap.capability_generation, env.generation);
}
