//! Same-grid smooth named bounce, independent integer phase and sealed bytes.
use super::*;

fn prepare_smooth_pair(
    c: &mut ProjectController,
    bus: BusId,
) -> [(ParameterTargetId, ModulationAssignmentId); 2] {
    let strip = c.live().routing.buses[&bus].strip;
    apply(
        c,
        ProjectOp::SetStripPan {
            strip_id: strip,
            pan: 0.5,
        },
    );
    [
        (ParameterRole::Fader, LfoShape::Sine, false),
        (ParameterRole::Pan, LfoShape::Triangle, true),
    ]
    .map(|(role, shape, bipolar)| {
        let id = c
            .live()
            .control
            .targets
            .values()
            .find(|target| target.owner == ControlOwner::Strip(strip) && target.role == role)
            .unwrap()
            .id;
        let assignment = assign(
            c,
            id,
            SourceKind::Lfo {
                rate: BeatPoint::new(1, 3000).unwrap(),
                shape,
                bipolar,
            },
        );
        (id, assignment)
    })
}

#[allow(clippy::cast_possible_truncation)] // Explicit independent f32 strip-domain bytes.
fn smooth_pcm(edited: bool) -> Vec<u8> {
    (4..9)
        .flat_map(|frame| {
            // Default 120 BPM at 48k gives exactly eight frames per period.
            let phase = f64::from(u32::try_from(frame % 8).unwrap()) / 8.0;
            let depth = if edited && !(5..8).contains(&frame) {
                0.125
            } else {
                0.25
            };
            let sine = (std::f64::consts::TAU * phase).sin().midpoint(1.0);
            let triangle = 4.0 * (phase - (phase + 0.5).floor()).abs() - 1.0;
            let gain = (0.5 + depth * sine) as f32;
            let angle = ((0.5 + depth * triangle) * std::f64::consts::FRAC_PI_2) as f32;
            (0..2).flat_map(move |ch| {
                let pan = if ch == 0 { angle.cos() } else { angle.sin() };
                (fixture_sample_f32(ch, frame + 3) * (gain * pan)).to_le_bytes()
            })
        })
        .collect()
}

pub(super) fn save_and_reopen(
    c: &mut ProjectController,
    root: &std::path::Path,
) -> ProjectController {
    let bundle = root.join("smooth-saved");
    let mut store = synvelis_project::DirectoryBundleStore::create(&bundle).unwrap();
    c.save(&mut store).unwrap();
    drop(store);
    let store = synvelis_project::DirectoryBundleStore::open_existing(bundle).unwrap();
    let mut reopened = controller();
    reopened.load(&store).unwrap();
    assert_eq!(reopened.live(), c.live());
    reopened
}

#[test]
fn named_smooth_bounce_has_exact_capture_pcm_and_recipe_through_edit_undo_and_reopen() {
    let (root, mut c, bus, blob) = bounce_input("smooth-bus");
    let original = fs::read(&blob).unwrap();
    let static_audio = sealed(&c, &root, bus, 2);
    let static_recipe = &static_audio.evidence().recipe;
    assert_eq!(
        old_semantic_recipe(static_recipe)
            .canonical_bytes()
            .unwrap(),
        static_recipe.canonical_bytes().unwrap()
    );
    let targets = prepare_smooth_pair(&mut c, bus);
    let before = sealed(&c, &root, bus, 2);
    check_pcm(&before, &smooth_pcm(false));
    old_key_is_stale(&before);
    let original_control = c.live().control.clone();
    for (target, assignment) in targets {
        bake(&mut c, target, assignment);
    }
    let baked = c.live().clone();
    assert_eq!(baked.control, original_control);
    let after = sealed(&c, &root, bus, 2);
    check_pcm(&after, &smooth_pcm(false));
    check_baked_qualifiers(&c, &after);
    assert_eq!(before.wav_bytes(), after.wav_bytes());
    assert_ne!(before.evidence().recipe_key, after.evidence().recipe_key);
    same_recipe_and_wav(&after, &sealed(&c, &root, bus, 2));
    let split = sealed(&c, &root, bus, 3);
    assert_eq!(after.wav_bytes(), split.wav_bytes());
    for (_, id) in targets {
        apply(
            &mut c,
            ProjectOp::SetModulationAssignment {
                id,
                depth: Some(0.125),
                enabled: None,
            },
        );
    }
    let edited = sealed(&c, &root, bus, 2);
    check_pcm(&edited, &smooth_pcm(true));
    assert_ne!(edited.wav_bytes(), after.wav_bytes());
    assert_ne!(edited.evidence().recipe_key, after.evidence().recipe_key);
    assert_eq!(c.live().baked_automation, baked.baked_automation);
    let reopened = save_and_reopen(&mut c, &root);
    same_recipe_and_wav(&edited, &sealed(&reopened, &root, bus, 2));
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
    same_recipe_and_wav(&edited, &sealed(&c, &root, bus, 2));
    assert_eq!(fs::read(&blob).unwrap(), original);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn named_smooth_bounce_refuses_changed_capture_grid_and_other_execution_modes() {
    let (root, mut c, bus, _) = bounce_input("smooth-bus-grid");
    let targets = prepare_smooth_pair(&mut c, bus);
    for (target, assignment) in targets {
        bake(&mut c, target, assignment);
    }
    let original = sealed(&c, &root, bus, 2);
    let e = original.evidence();
    assert!(
        matches!(current_resolution(&c, e, "valid"), RecipeResolution::Resolved { key, .. } if key == e.recipe_key)
    );
    for mode in ["pdc", "branch", "other-renderer", "other-rate"] {
        assert!(matches!(
            current_resolution(&c, e, mode),
            RecipeResolution::Unknown { .. }
        ));
    }
    let req = BounceRequest {
        sample_rate: 96_000,
        ..bounce_request(&c, bus)
    };
    assert!(matches!(
        seal_bus_bounce(&freeze(&c, &root), req, &ExportJob::new()),
        Err(StemError::Failed(ExportStage::Preflight, _))
    ));
    // A tempo event beyond every captured point changes the global revision,
    // not the matched captured grid. A valid project reloaded with a changed
    // initial tempo changes the captured point positions and must refuse.
    apply(
        &mut c,
        ProjectOp::AddTempoEvent {
            tick: 1,
            bpm_milli: 90_000,
        },
    );
    let same_grid = sealed(&c, &root, bus, 2);
    assert_eq!(same_grid.wav_bytes(), original.wav_bytes());
    assert_ne!(same_grid.evidence().recipe_key, e.recipe_key);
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
    assert_unqualified(&changed, &root, bus, e);
    // A second enabled assignment must never be silently discarded.
    assign(&mut c, targets[0].0, SourceKind::Macro { value: 0.1 });
    assert_unqualified(&c, &root, bus, e);
    fs::remove_dir_all(root).unwrap();
}
