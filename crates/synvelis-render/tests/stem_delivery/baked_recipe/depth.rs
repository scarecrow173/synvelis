//! Selected named bus one-level Project depth, actual sealed PCM/identity.
use super::*;

fn add_driver(c: &mut ProjectController, name: &str) -> ParameterTargetId {
    apply(
        c,
        ProjectOp::AddParameterTarget {
            name: name.into(),
            owner: ControlOwner::Project,
            role: ParameterRole::Generic,
            time_scope: AutomationTimeScope::ProjectMusical,
            kind: ValueKind::Continuous,
            mapping: ParamMapping::Linear,
            capability: None,
            base: 0.25,
        },
    );
    c.live()
        .control
        .targets
        .values()
        .find(|t| t.name == name)
        .unwrap()
        .id
}

fn add_depth(
    c: &mut ProjectController,
    target: ParameterTargetId,
    driver: ParameterTargetId,
) -> ModulationAssignmentId {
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
    *c.live().control.assignments.keys().next_back().unwrap()
}

struct DepthFixture {
    driver: ParameterTargetId,
    input: ModulationAssignmentId,
    receivers: [(ParameterTargetId, ModulationAssignmentId); 2],
}

fn prepare_depth(c: &mut ProjectController, bus: BusId) -> DepthFixture {
    let strip = c.live().routing.buses[&bus].strip;
    apply(
        c,
        ProjectOp::SetStripPan {
            strip_id: strip,
            pan: 0.5,
        },
    );
    let driver = add_driver(c, "named depth");
    let input = assign(
        c,
        driver,
        SourceKind::StepSeq {
            values: vec![0.0, 1.0],
            step: BeatPoint::new(1, 8192).unwrap(),
        },
    );
    let receivers = [ParameterRole::Fader, ParameterRole::Pan].map(|role| {
        let target = c
            .live()
            .control
            .targets
            .values()
            .find(|t| t.owner == ControlOwner::Strip(strip) && t.role == role)
            .unwrap()
            .id;
        (target, add_depth(c, target, driver))
    });
    DepthFixture {
        driver,
        input,
        receivers,
    }
}

fn bake_span(
    c: &mut ProjectController,
    target: ParameterTargetId,
    assignment: ModulationAssignmentId,
    start: i64,
    end: i64,
) {
    let intent = BakePreviewIntent {
        project: c.live().project_id,
        revision: c.live_revision(),
        target,
        assignment,
        frames: Range::try_new(
            SessionFrame::new(start).unwrap(),
            SessionFrame::new(end).unwrap(),
        )
        .unwrap(),
        sample_rate: 48_000,
        max_points: usize::try_from(end - start).unwrap(),
    };
    let command = prepare_bake(intent, c, || false)
        .unwrap()
        .into_command(c)
        .unwrap();
    c.apply(command).unwrap();
}

fn seal_depth(
    c: &ProjectController,
    root: &std::path::Path,
    bus: BusId,
    block: u32,
) -> SealedBounceAudio {
    seal_bus_bounce(
        &freeze(c, root),
        BounceRequest {
            range: FrameInterval::new(4, 10).unwrap(),
            max_block: block,
            ..bounce_request(c, bus)
        },
        &ExportJob::new(),
    )
    .unwrap()
}

#[allow(clippy::cast_possible_truncation)] // Independent exact normalized gain to actual f32 PCM.
fn expected_depth(edited: bool) -> Vec<u8> {
    (4..10)
        .flat_map(|frame| {
            let high = (frame * 8192 / 24_000) % 2 == 1;
            let preserved = (5..8).contains(&frame) || (6..9).contains(&frame);
            let driver = if !high {
                0.25
            } else if edited && !preserved {
                0.375
            } else {
                0.5
            };
            let norm = 0.5 + 0.25 * driver;
            let gain = norm as f32;
            let angle = (norm * std::f64::consts::FRAC_PI_2) as f32;
            (0..2).flat_map(move |ch| {
                let pan = if ch == 0 { angle.cos() } else { angle.sin() };
                (fixture_sample_f32(ch, frame + 3) * (gain * pan)).to_le_bytes()
            })
        })
        .collect()
}

fn old_depth_recipe(recipe: &RenderRecipeV1) -> RenderRecipeV1 {
    const KINDS: [ObjectKind; 8] = [
        ObjectKind::Processor,
        ObjectKind::PluginInstance,
        ObjectKind::SemanticPort,
        ObjectKind::ParameterTarget,
        ObjectKind::AutomationLane,
        ObjectKind::ModulationSource,
        ObjectKind::ModulationAssignment,
        ObjectKind::SendConfig,
    ];
    let mut old = recipe.clone();
    old.closure
        .edges
        .retain(|edge| edge.detail.get("depth_musical_semantics").is_none());
    old.inputs_digest = ContentDigest::sha256(&serde_json::to_vec(&old.closure).unwrap());
    let nodes: Vec<_> = old
        .closure
        .nodes
        .iter()
        .filter(|node| KINDS.contains(&node.object.kind))
        .collect();
    let qualifiers: Vec<_> = old
        .closure
        .edges
        .iter()
        .filter(|edge| edge.detail.get("strip_musical_semantics").is_some())
        .collect();
    let mut payload = serde_json::json!({"nodes":nodes,"plugin_states":old.closure.plugin_states,"external_pins":old.closure.external_pins});
    if !qualifiers.is_empty() {
        payload["strip_musical_control_qualifiers"] = serde_json::json!(qualifiers);
    }
    old.processor_digest = ContentDigest::sha256(&serde_json::to_vec(&payload).unwrap());
    old
}

fn check_depth_qualifier(c: &ProjectController, a: &SealedBounceAudio, driver: ParameterTargetId) {
    let e = a.evidence();
    let capture = c
        .live()
        .baked_automation
        .get(&driver)
        .map(|region| ContentDigest::sha256(&serde_json::to_vec(region).unwrap()));
    let edges: Vec<_> = e
        .recipe
        .closure
        .edges
        .iter()
        .filter(|edge| edge.detail.get("depth_musical_semantics").is_some())
        .collect();
    assert_eq!(edges.len(), 1);
    assert_eq!(edges[0].to.stable_id, driver.to_tagged());
    assert_eq!(
        edges[0].detail["depth_musical_semantics"],
        "one-level-depth-musical-control-v1"
    );
    assert_eq!(
        edges[0].detail["baked_region_digest"],
        serde_json::json!(capture)
    );
    let old = old_depth_recipe(&e.recipe);
    assert_ne!(old.inputs_digest, e.recipe.inputs_digest);
    assert_ne!(old.processor_digest, e.recipe.processor_digest);
    let record = recipe_record(&old, old.key().unwrap()).unwrap();
    record.verify().unwrap();
    let now = RecipeResolution::Resolved {
        recipe: e.recipe.clone(),
        key: e.recipe_key,
        provenance: Box::new(ResolutionProvenance::default()),
    };
    assert_eq!(evaluate_validity(&record, &now), Validity::Stale);
}

fn check_old_identity(recipe: &RenderRecipeV1) {
    let old = old_depth_recipe(recipe);
    assert_eq!(
        old.canonical_bytes().unwrap(),
        recipe.canonical_bytes().unwrap()
    );
    assert_eq!(old.key().unwrap(), recipe.key().unwrap());
}

#[test]
fn named_depth_bake_actual_fader_pan_and_recipe_survive_nested_capture_edit_undo_and_reload() {
    let (root, mut c, bus, blob) = bounce_input("named-depth");
    let original = fs::read(&blob).unwrap();
    check_old_identity(&seal_depth(&c, &root, bus, 2).evidence().recipe);
    let f = prepare_depth(&mut c, bus);
    let before = seal_depth(&c, &root, bus, 2);
    check_pcm(&before, &expected_depth(false));
    check_depth_qualifier(&c, &before, f.driver);
    // A raw, non-named resolution retains the prior closure semantics.
    let RecipeResolution::Resolved { recipe, .. } =
        current_resolution(&c, before.evidence(), "other-renderer")
    else {
        panic!("legacy unbaked resolution must remain resolved")
    };
    check_old_identity(&recipe);
    bake_span(&mut c, f.driver, f.input, 5, 8);
    let driver_baked = seal_depth(&c, &root, bus, 2);
    check_pcm(&driver_baked, &expected_depth(false));
    check_depth_qualifier(&c, &driver_baked, f.driver);
    assert_ne!(
        driver_baked.evidence().recipe_key,
        before.evidence().recipe_key
    );
    for (target, assignment) in f.receivers {
        bake_span(&mut c, target, assignment, 6, 9);
    }
    let baked = c.live().clone();
    let after = seal_depth(&c, &root, bus, 2);
    check_pcm(&after, &expected_depth(false));
    check_depth_qualifier(&c, &after, f.driver);
    assert_eq!(before.wav_bytes(), after.wav_bytes());
    assert_ne!(
        driver_baked.evidence().recipe_key,
        after.evidence().recipe_key
    );
    same_recipe_and_wav(&after, &seal_depth(&c, &root, bus, 2));
    assert_eq!(after.wav_bytes(), seal_depth(&c, &root, bus, 3).wav_bytes());
    apply(
        &mut c,
        ProjectOp::SetModulationAssignment {
            id: f.input,
            depth: Some(0.125),
            enabled: None,
        },
    );
    let edited = seal_depth(&c, &root, bus, 2);
    check_pcm(&edited, &expected_depth(true));
    assert_ne!(edited.wav_bytes(), after.wav_bytes());
    assert_ne!(edited.evidence().recipe_key, after.evidence().recipe_key);
    assert_eq!(c.live().baked_automation, baked.baked_automation);
    assert!(c.undo().unwrap());
    assert_eq!(c.live(), &baked);
    same_recipe_and_wav(&after, &seal_depth(&c, &root, bus, 2));
    for _ in 0..3 {
        assert!(c.undo().unwrap());
    }
    same_recipe_and_wav(&before, &seal_depth(&c, &root, bus, 2));
    for _ in 0..4 {
        assert!(c.redo().unwrap());
    }
    let reopened = super::smooth::save_and_reopen(&mut c, &root);
    same_recipe_and_wav(&edited, &seal_depth(&reopened, &root, bus, 2));
    assert_eq!(fs::read(&blob).unwrap(), original);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn named_depth_bounce_rejects_foreign_or_nested_driver_and_preserves_old_direct_key() {
    let (root, mut c, bus, _) = bounce_input("named-depth-negative");
    // Old direct-only qualifier/payload is untouched by the new depth law.
    prepare_pair(&mut c, bus, PanSource::Macro);
    let direct = sealed(&c, &root, bus, 2);
    check_old_identity(&direct.evidence().recipe);
    let (refusal_root, mut c, bus, _) = bounce_input("named-depth-refusal");
    let fixture = prepare_depth(&mut c, bus);
    bake_span(&mut c, fixture.driver, fixture.input, 5, 8);
    let audio = seal_depth(&c, &refusal_root, bus, 2);
    let evidence = audio.evidence();
    for mode in ["pdc", "branch", "other-renderer"] {
        assert!(matches!(
            current_resolution(&c, evidence, mode),
            RecipeResolution::Unknown { .. }
        ));
    }
    add_depth(
        &mut c,
        ParameterTargetId::new(synvelis_project::MASTER_FADER_RAW),
        fixture.driver,
    );
    assert_unqualified(&c, &refusal_root, bus, evidence);
    assert!(c.undo().unwrap());
    let nested = add_driver(&mut c, "nested depth");
    add_depth(&mut c, fixture.driver, nested);
    assert_unqualified(&c, &refusal_root, bus, evidence);
    assert!(c.undo().unwrap());
    // An unconsumed generic cannot be accepted as an implicit audio port.
    let unused = add_driver(&mut c, "unused depth");
    assign(&mut c, unused, SourceKind::Macro { value: 0.5 });
    assert_unqualified(&c, &refusal_root, bus, evidence);
    fs::remove_dir_all(refusal_root).unwrap();
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn named_depth_bounce_refuses_raw_lane_and_unknown_driver_source_without_other_invalidities() {
    use synvelis_project::{AutomationPoint, AutomationRegion, ConflictPolicy, Interpolation};
    let (root, mut c, bus, _) = bounce_input("named-depth-boundaries");
    let f = prepare_depth(&mut c, bus);
    let a = seal_depth(&c, &root, bus, 2);
    let e = a.evidence();
    apply(&mut c, ProjectOp::AddAutomationLane { target: f.driver });
    let lane = *c.live().control.lanes.keys().last().unwrap();
    apply(
        &mut c,
        ProjectOp::WriteAutomationRegion {
            lane,
            region: AutomationRegion {
                range: Range::try_new(BeatPoint::ZERO, BeatPoint::new(1, 1).unwrap()).unwrap(),
                interpolation: Interpolation::Step,
                points: vec![AutomationPoint {
                    pos: BeatPoint::ZERO,
                    value: 0.5,
                }],
            },
            policy: ConflictPolicy::Reject,
        },
    );
    assert_unqualified(&c, &root, bus, e);
    assert!(c.undo().unwrap());
    assert!(c.undo().unwrap());
    same_recipe_and_wav(&a, &seal_depth(&c, &root, bus, 2));
    apply(
        &mut c,
        ProjectOp::SetModulationAssignment {
            id: f.input,
            depth: None,
            enabled: Some(false),
        },
    );
    assign(
        &mut c,
        f.driver,
        SourceKind::Lfo {
            rate: BeatPoint::new(1, 3000).unwrap(),
            shape: LfoShape::Sine,
            bipolar: false,
        },
    );
    assert_eq!(
        c.live()
            .control
            .assignments
            .values()
            .filter(|link| link.target == f.driver && link.enabled)
            .count(),
        1
    );
    assert_unqualified(&c, &root, bus, e);
    fs::remove_dir_all(root).unwrap();
}
