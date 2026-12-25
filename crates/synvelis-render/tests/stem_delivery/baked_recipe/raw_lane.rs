//! Actual named raw Reference lane and separately captured result.
use super::*;
use synvelis_project::{
    AutomationLaneId, AutomationPoint, AutomationRegion, ConflictPolicy, Interpolation,
};

fn write_lane(
    c: &mut ProjectController,
    lane: AutomationLaneId,
    interpolation: Interpolation,
    edited: bool,
    policy: ConflictPolicy,
) {
    let values = if edited { [0.125, 0.5] } else { [0.25, 0.75] };
    apply(
        c,
        ProjectOp::WriteAutomationRegion {
            lane,
            region: AutomationRegion {
                range: Range::try_new(
                    BeatPoint::new(3, 24_000).unwrap(),
                    BeatPoint::new(9, 24_000).unwrap(),
                )
                .unwrap(),
                interpolation,
                points: [3, 7]
                    .into_iter()
                    .zip(values)
                    .map(|(frame, value)| AutomationPoint {
                        pos: BeatPoint::new(frame, 24_000).unwrap(),
                        value,
                    })
                    .collect(),
            },
            policy,
        },
    );
}

fn new_lane(
    c: &mut ProjectController,
    target: ParameterTargetId,
    interpolation: Interpolation,
) -> AutomationLaneId {
    apply(c, ProjectOp::AddAutomationLane { target });
    let lane = *c.live().control.lanes.keys().next_back().unwrap();
    write_lane(c, lane, interpolation, false, ConflictPolicy::Reject);
    lane
}

fn prepare_lanes(
    c: &mut ProjectController,
    bus: BusId,
) -> [(ParameterTargetId, AutomationLaneId, Interpolation); 2] {
    let strip = c.live().routing.buses[&bus].strip;
    apply(
        c,
        ProjectOp::SetStripPan {
            strip_id: strip,
            pan: 0.5,
        },
    );
    [
        (ParameterRole::Fader, Interpolation::Linear),
        (ParameterRole::Pan, Interpolation::Step),
    ]
    .map(|(role, interpolation)| {
        let target = c
            .live()
            .control
            .targets
            .values()
            .find(|t| t.owner == ControlOwner::Strip(strip) && t.role == role)
            .unwrap()
            .id;
        (target, new_lane(c, target, interpolation), interpolation)
    })
}

#[allow(clippy::cast_possible_truncation)] // Independent integer-frame lane oracle in actual f32 strip gain domain.
fn expected_lanes(pan_source: Option<PanSource>, edited: bool) -> Vec<u8> {
    (4..9)
        .flat_map(|frame| {
            let use_edit = edited && !(5..8).contains(&frame);
            let [low, high] = if use_edit { [0.125, 0.5] } else { [0.25, 0.75] };
            let fader_ref = if frame < 7 {
                low + (high - low) * f64::from(u32::try_from(frame - 3).unwrap()) / 4.0
            } else if use_edit {
                // The prior value at the exclusive Replace end is a
                // real resume anchor for the last new Linear segment.
                high + (0.75 - high) * f64::from(u32::try_from(frame - 7).unwrap()) / 2.0
            } else {
                high
            };
            let pan_ref = if frame < 7 { low } else { high };
            // Existing fader Step source and direct Pan Macro/Square assignment.
            let fader_high = pan_source.is_some() && (frame * 8192 / 24_000) % 2 == 1;
            let pan_high = pan_source.is_some_and(|source| source.high(frame));
            let fader = (fader_ref + if fader_high { 0.25 } else { 0.0 }) as f32;
            let angle = ((pan_ref + if pan_high { 0.25 } else { 0.0 })
                * std::f64::consts::FRAC_PI_2) as f32;
            (0..2).flat_map(move |ch| {
                let pan = if ch == 0 { angle.cos() } else { angle.sin() };
                (fixture_sample_f32(ch, frame + 3) * (fader * pan)).to_le_bytes()
            })
        })
        .collect()
}

fn lane_digests(audio: &SealedBounceAudio, lanes: [AutomationLaneId; 2]) -> [ContentDigest; 2] {
    lanes.map(|id| {
        let closure = &audio.evidence().recipe.closure;
        let node = closure.nodes.iter().find(|node| node.object.kind == ObjectKind::AutomationLane && node.object.stable_id == id.to_tagged()).unwrap();
        assert!(closure.edges.iter().any(|edge| edge.from == node.object && edge.to.kind == ObjectKind::ParameterTarget));
        node.digest
    })
}

fn check_lane_case(pan_source: PanSource) {
    let (root, mut c, bus, blob) = bounce_input("named-reference-lanes");
    let original = fs::read(&blob).unwrap();
    let initial = sealed(&c, &root, bus, 2);
    let static_recipe = &initial.evidence().recipe;
    assert_eq!(
        old_semantic_recipe(static_recipe)
            .canonical_bytes()
            .unwrap(),
        static_recipe.canonical_bytes().unwrap()
    );
    let authored = prepare_lanes(&mut c, bus);
    let lane_ids = authored.map(|(_, lane, _)| lane);
    let lane_only = sealed(&c, &root, bus, 2);
    check_pcm(&lane_only, &expected_lanes(None, false));
    let original_digests = lane_digests(&lane_only, lane_ids);
    let assignments = prepare_pair(&mut c, bus, pan_source);
    let before = sealed(&c, &root, bus, 2);
    check_pcm(&before, &expected_lanes(Some(pan_source), false));
    assert_eq!(lane_digests(&before, lane_ids), original_digests);
    old_key_is_stale(&before);
    let before_control = c.live().control.clone();
    for (target, link) in assignments {
        bake(&mut c, target, link);
    }
    let baked = c.live().clone();
    assert_eq!(baked.control, before_control);
    let after = sealed(&c, &root, bus, 2);
    check_pcm(&after, &expected_lanes(Some(pan_source), false));
    check_baked_qualifiers(&c, &after);
    assert_eq!(lane_digests(&after, lane_ids), original_digests);
    assert_eq!(after.wav_bytes(), before.wav_bytes());
    assert_ne!(after.evidence().recipe_key, before.evidence().recipe_key);
    same_recipe_and_wav(&after, &sealed(&c, &root, bus, 2));
    assert_eq!(after.wav_bytes(), sealed(&c, &root, bus, 3).wav_bytes());
    for (_, lane, interpolation) in authored {
        write_lane(&mut c, lane, interpolation, true, ConflictPolicy::Replace);
    }
    let edited = sealed(&c, &root, bus, 2);
    check_pcm(&edited, &expected_lanes(Some(pan_source), true));
    let updated_digests = lane_digests(&edited, lane_ids);
    for (old, new) in original_digests.into_iter().zip(updated_digests) {
        assert_ne!(new, old);
    }
    assert_ne!(edited.evidence().recipe_key, after.evidence().recipe_key);
    assert_ne!(edited.wav_bytes(), after.wav_bytes());
    assert_eq!(c.live().baked_automation, baked.baked_automation);
    assert_eq!(c.live().control.sources, before_control.sources);
    assert_eq!(c.live().control.assignments, before_control.assignments);
    assert!(c.undo().unwrap());
    assert!(c.undo().unwrap());
    assert_eq!(c.live(), &baked);
    same_recipe_and_wav(&after, &sealed(&c, &root, bus, 2));
    assert!(c.undo().unwrap());
    assert!(c.undo().unwrap());
    same_recipe_and_wav(&before, &sealed(&c, &root, bus, 2));
    for _ in 0..4 {
        assert!(c.redo().unwrap());
    }
    let reopened = super::smooth::save_and_reopen(&mut c, &root);
    same_recipe_and_wav(&edited, &sealed(&reopened, &root, bus, 2));
    assert_eq!(fs::read(&blob).unwrap(), original);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn named_raw_reference_linear_step_bake_preserves_lane_digest_and_actual_sealed_pcm_after_replace()
{
    check_lane_case(PanSource::Macro);
    check_lane_case(PanSource::Square);
}

fn add_generic_depth(c: &mut ProjectController, target: ParameterTargetId) {
    apply(
        c,
        ProjectOp::AddParameterTarget {
            name: "raw-lane-depth".into(),
            owner: ControlOwner::Project,
            role: ParameterRole::Generic,
            time_scope: AutomationTimeScope::ProjectMusical,
            kind: ValueKind::Continuous,
            mapping: ParamMapping::Linear,
            capability: None,
            base: 0.25,
        },
    );
    let driver = c
        .live()
        .control
        .targets
        .values()
        .find(|t| t.name == "raw-lane-depth")
        .unwrap()
        .id;
    apply(
        c,
        ProjectOp::AddModulationSource {
            owner: ControlOwner::Project,
            kind: SourceKind::Macro { value: 1.0 },
        },
    );
    let source = *c.live().control.sources.keys().next_back().unwrap();
    apply(
        c,
        ProjectOp::AddModulationAssignment {
            source,
            target,
            depth: 0.25,
            depth_source: Some(driver),
            polarity: Polarity::Bipolar,
            transform: Transform::Identity,
            enabled: true,
        },
    );
}

#[test]
fn named_raw_reference_refuses_foreign_lane_generic_depth_and_unqualified_direct_source() {
    let (root, mut c, bus, _) = bounce_input("named-reference-lane-refusal");
    let authored = prepare_lanes(&mut c, bus);
    let target = authored[0].0;
    let accepted = sealed(&c, &root, bus, 2);
    let proof = accepted.evidence();
    for mode in ["pdc", "branch"] {
        assert!(matches!(
            current_resolution(&c, proof, mode),
            RecipeResolution::Unknown { .. }
        ));
    }
    // An unbaked raw lane was already resolvable by the generic RCP
    // path. Named-only qualification must not newly deny that recipe.
    assert!(matches!(
        current_resolution(&c, proof, "other-renderer"),
        RecipeResolution::Resolved { .. }
    ));
    add_generic_depth(&mut c, target);
    assert_unqualified(&c, &root, bus, proof);
    assert!(c.undo().unwrap());
    assign(
        &mut c,
        target,
        SourceKind::Lfo {
            rate: BeatPoint::new(1, 3000).unwrap(),
            shape: LfoShape::Sine,
            bipolar: false,
        },
    );
    assert_unqualified(&c, &root, bus, proof);
    assert!(c.undo().unwrap());
    assign(
        &mut c,
        target,
        SourceKind::RandomHoldV1 {
            seed: 0,
            hold_frames: 7_u64.try_into().unwrap(),
            frames_per_second: 48_000_u32.try_into().unwrap(),
        },
    );
    assert_unqualified(&c, &root, bus, proof);
    assert!(c.undo().unwrap());
    new_lane(
        &mut c,
        ParameterTargetId::new(synvelis_project::MASTER_FADER_RAW),
        Interpolation::Step,
    );
    assert_unqualified(&c, &root, bus, proof);
    fs::remove_dir_all(root).unwrap();
}
