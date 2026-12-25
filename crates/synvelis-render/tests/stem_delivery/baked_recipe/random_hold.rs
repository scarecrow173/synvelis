//! Named bus source recipe, independent absolute held-cell sealed PCM.
use super::*;
use synvelis_project::{
    Command, ModulationSourceId,
    control::random_hold_recipe::{RandomHoldRecipe, SetRandomHoldRecipe},
};

// Independent V1 fixed seed 0/1, Shared epoch zero cell vectors. The
// seed1 cell1 vector was derived from the integer V1 counter-domain law;
// neither the product evaluator nor the sealed result supplies the oracle.
const CELL_BITS: [[u64; 2]; 2] = [
    [0x3fd4_50b3_9b93_839e, 0x3fd3_56f9_4c0a_ce30],
    [0x3fd1_66bc_de79_72c0, 0x3fa1_e8d6_bee5_8760],
];

fn hold_recipe(seed: u64, rate: u32) -> RandomHoldRecipe {
    RandomHoldRecipe {
        seed,
        hold_frames: 7_u64.try_into().unwrap(),
        frames_per_second: rate.try_into().unwrap(),
    }
}

struct NamedHold {
    hold: ModulationSourceId,
    targets: [(ParameterTargetId, ModulationAssignmentId); 2],
}

fn prepare_hold(c: &mut ProjectController, bus: BusId) -> NamedHold {
    let strip = c.live().routing.buses[&bus].strip;
    apply(
        c,
        ProjectOp::SetStripPan {
            strip_id: strip,
            pan: 0.5,
        },
    );
    apply(
        c,
        ProjectOp::AddModulationSource {
            owner: ControlOwner::Project,
            kind: hold_recipe(0, 48_000).into(),
        },
    );
    let hold = *c.live().control.sources.keys().next_back().unwrap();
    let targets = [ParameterRole::Fader, ParameterRole::Pan].map(|role| {
        let target = c
            .live()
            .control
            .targets
            .values()
            .find(|t| t.owner == ControlOwner::Strip(strip) && t.role == role)
            .unwrap()
            .id;
        apply(
            c,
            ProjectOp::AddModulationAssignment {
                source: hold,
                target,
                depth: 0.25,
                depth_source: None,
                polarity: Polarity::Bipolar,
                transform: Transform::Identity,
                enabled: true,
            },
        );
        (
            target,
            *c.live().control.assignments.keys().next_back().unwrap(),
        )
    });
    NamedHold { hold, targets }
}

fn change_hold(c: &mut ProjectController, source: ModulationSourceId, seed: u64, rate: u32) {
    c.apply(Command {
        expected_revision: c.live_revision(),
        op: SetRandomHoldRecipe {
            source,
            recipe: hold_recipe(seed, rate),
        },
    })
    .unwrap();
}

#[allow(clippy::cast_possible_truncation)] // Independent actual f32 strip-domain conversion.
fn expected_hold(edited: bool) -> Vec<u8> {
    (4..9)
        .flat_map(|frame| {
            let cell = usize::from(frame >= 7);
            let seed = usize::from(edited && !(5..8).contains(&frame));
            let norm = 0.5 + 0.25 * f64::from_bits(CELL_BITS[seed][cell]);
            let gain = norm as f32;
            let angle = (norm * std::f64::consts::FRAC_PI_2) as f32;
            (0..2).flat_map(move |ch| {
                let pan = if ch == 0 { angle.cos() } else { angle.sin() };
                (fixture_sample_f32(ch, frame + 3) * (gain * pan)).to_le_bytes()
            })
        })
        .collect()
}

#[test]
fn named_random_hold_capture_keeps_absolute_cells_sealed_bytes_and_recipe_after_source_edit() {
    let (root, mut c, bus, blob) = bounce_input("named-hold");
    let original = fs::read(&blob).unwrap();
    let initial = sealed(&c, &root, bus, 2);
    let static_recipe = &initial.evidence().recipe;
    assert_eq!(
        old_semantic_recipe(static_recipe)
            .canonical_bytes()
            .unwrap(),
        static_recipe.canonical_bytes().unwrap()
    );
    let fixture = prepare_hold(&mut c, bus);
    let before = sealed(&c, &root, bus, 2);
    check_pcm(&before, &expected_hold(false));
    old_key_is_stale(&before);
    let control = c.live().control.clone();
    for (target, link) in fixture.targets {
        bake(&mut c, target, link);
    }
    let baked = c.live().clone();
    assert_eq!(baked.control, control);
    let after = sealed(&c, &root, bus, 2);
    check_pcm(&after, &expected_hold(false));
    check_baked_qualifiers(&c, &after);
    assert_eq!(after.wav_bytes(), before.wav_bytes());
    assert_ne!(after.evidence().recipe_key, before.evidence().recipe_key);
    same_recipe_and_wav(&after, &sealed(&c, &root, bus, 2));
    assert_eq!(after.wav_bytes(), sealed(&c, &root, bus, 3).wav_bytes());
    change_hold(&mut c, fixture.hold, 1, 48_000);
    let edited = sealed(&c, &root, bus, 2);
    check_pcm(&edited, &expected_hold(true));
    assert_ne!(edited.wav_bytes(), after.wav_bytes());
    assert_ne!(edited.evidence().recipe_key, after.evidence().recipe_key);
    assert_eq!(c.live().control.assignments, control.assignments);
    assert_eq!(c.live().baked_automation, baked.baked_automation);
    assert!(c.undo().unwrap());
    assert_eq!(c.live(), &baked);
    same_recipe_and_wav(&after, &sealed(&c, &root, bus, 2));
    assert!(c.undo().unwrap());
    assert!(c.undo().unwrap());
    same_recipe_and_wav(&before, &sealed(&c, &root, bus, 2));
    for _ in 0..3 {
        assert!(c.redo().unwrap());
    }
    let reopened = super::smooth::save_and_reopen(&mut c, &root);
    same_recipe_and_wav(&edited, &sealed(&reopened, &root, bus, 2));
    assert_eq!(fs::read(&blob).unwrap(), original);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn named_random_hold_refuses_authored_rate_capture_grid_and_unqualified_receiver() {
    let (root, mut c, bus, _) = bounce_input("named-hold-refusal");
    let fixture = prepare_hold(&mut c, bus);
    for (target, link) in fixture.targets {
        bake(&mut c, target, link);
    }
    let accepted = sealed(&c, &root, bus, 2);
    let evidence = accepted.evidence();
    for mode in ["other-rate", "other-renderer", "branch", "pdc"] {
        assert!(matches!(
            current_resolution(&c, evidence, mode),
            RecipeResolution::Unknown { .. }
        ));
    }
    let request = BounceRequest {
        sample_rate: 96_000,
        ..bounce_request(&c, bus)
    };
    assert!(matches!(
        seal_bus_bounce(&freeze(&c, &root), request, &ExportJob::new()),
        Err(StemError::Failed(ExportStage::Preflight, _))
    ));
    // Source rate change is distinct from the request rate mismatch.
    change_hold(&mut c, fixture.hold, 0, 24_000);
    assert_unqualified(&c, &root, bus, evidence);
    assert!(c.undo().unwrap());
    same_recipe_and_wav(&accepted, &sealed(&c, &root, bus, 2));
    let mut changed = c.live().clone();
    changed
        .tempo_map
        .tempo_events
        .iter_mut()
        .find(|point| point.tick == 0)
        .unwrap()
        .bpm_milli = 100_000;
    changed.tempo_map.revision += 1;
    let changed = ProjectController::new(
        changed,
        Box::new(synvelis_project::CounterIdGenerator::new(10_000)),
    );
    assert_unqualified(&changed, &root, bus, evidence);
    assign(
        &mut c,
        fixture.targets[0].0,
        SourceKind::Macro { value: 0.1 },
    );
    assert_unqualified(&c, &root, bus, evidence);
    assert!(c.undo().unwrap());
    let driver = ParameterTargetId::new(synvelis_project::MASTER_FADER_RAW);
    assign(&mut c, driver, hold_recipe(0, 48_000).into());
    assert_unqualified(&c, &root, bus, evidence);
    fs::remove_dir_all(root).unwrap();
}
