use super::*;
use synvelis_render::export::bounce::SealedBounceAudio;
use synvelis_render::{
    DenormalMode, NoExternalAssets, NoPluginStates, RecipeEnvironment, RecipeRecord, RecipeRequest,
    RecipeResolution, RenderPrecision, RenderRecipeV1, RendererProfile, ResolutionProvenance,
    Validity, evaluate_validity, recipe_record, resolve_recipe,
};

#[path = "solo_recipe/safe_relay.rs"]
mod safe_relay;

#[test]
fn named_bus_recipe_includes_outside_solo_audibility() {
    let (root, mut controller, bus, _) = bounce_input("bounce-outside-solo");
    let (solo_target, unrelated_fader) = {
        let unrelated = controller
            .live()
            .tracks
            .values()
            .find(|track| track.name == "track-17")
            .unwrap();
        let strip = controller
            .live()
            .routing
            .strip_of_track(unrelated.id)
            .unwrap()
            .id;
        let target = |role| {
            controller
                .live()
                .control
                .targets
                .values()
                .find(|target| target.owner == ControlOwner::Strip(strip) && target.role == role)
                .unwrap()
                .id
        };
        (target(ParameterRole::Solo), target(ParameterRole::Fader))
    };
    assert_eq!(
        controller.live().control.targets[&solo_target]
            .base
            .to_bits(),
        0.0_f64.to_bits()
    );
    let render = |controller: &ProjectController| {
        seal_bus_bounce(
            &freeze(controller, &root),
            bounce_request(controller, bus),
            &ExportJob::new(),
        )
        .unwrap()
    };
    let original = render(&controller);
    let expected = (4..9)
        .flat_map(|frame| {
            (0..2).flat_map(move |channel| {
                (fixture_sample_f32(channel, frame + 3) * 0.5).to_le_bytes()
            })
        })
        .collect::<Vec<_>>();
    assert_eq!(bounce_wav_data(original.wav_bytes()), expected);
    assert!(expected.iter().any(|byte| *byte != 0));

    apply(
        &mut controller,
        ProjectOp::SetParameterBase {
            target: solo_target,
            value: 1.0,
        },
    );
    let soloed = render(&controller);
    assert_eq!(
        bounce_wav_data(soloed.wav_bytes()),
        vec![0; expected.len()],
        "unrelated Solo must silence the named input in actual offline PCM"
    );
    assert_ne!(
        original.evidence().recipe_key,
        soloed.evidence().recipe_key,
        "different actual named bus PCM must not share one recipe key"
    );

    assert_legacy_key_retired(&original, &soloed);

    apply(
        &mut controller,
        ProjectOp::SetParameterBase {
            target: solo_target,
            value: 0.0,
        },
    );
    // A value edit on the unrelated track that cannot change the
    // selected bus's edge gate must not churn the new recipe identity.
    apply(
        &mut controller,
        ProjectOp::SetParameterBase {
            target: unrelated_fader,
            value: 0.25,
        },
    );
    let restored = render(&controller);
    assert_eq!(restored.wav_bytes(), original.wav_bytes());
    assert_eq!(
        restored.evidence().recipe_key,
        original.evidence().recipe_key
    );
    fs::remove_dir_all(root).unwrap();
}

fn assert_legacy_key_retired(original: &SealedBounceAudio, soloed: &SealedBounceAudio) {
    // The former closure shape is ambiguous for these actual WAVs.
    // Both new states must miss that key; its historical record still
    // verifies without being accepted for either fresh resolution.
    let (old_audible, audible_edges) = legacy_record(&original.evidence().recipe);
    let (old_soloed, soloed_edges) = legacy_record(&soloed.evidence().recipe);
    assert!(audible_edges > 0);
    assert_eq!(audible_edges, soloed_edges);
    assert_eq!(old_audible.key, old_soloed.key);
    old_audible.verify().unwrap();
    for current in [original, soloed] {
        let evidence = current.evidence();
        let resolution = RecipeResolution::Resolved {
            recipe: evidence.recipe.clone(),
            key: evidence.recipe_key,
            provenance: Box::new(ResolutionProvenance::default()),
        };
        assert_ne!(evidence.recipe_key, old_audible.key);
        assert_eq!(
            evaluate_validity(&old_audible, &resolution),
            Validity::Stale
        );
    }
}

fn legacy_record(recipe: &RenderRecipeV1) -> (RecipeRecord, usize) {
    let mut legacy = recipe.clone();
    let mut removed = 0;
    for edge in &mut legacy.closure.edges {
        if let Some(value) = edge
            .detail
            .as_object_mut()
            .and_then(|detail| detail.remove("route_audible_v1"))
        {
            assert!(value.is_boolean());
            removed += 1;
        }
    }
    legacy.inputs_digest = ContentDigest::sha256(&serde_json::to_vec(&legacy.closure).unwrap());
    let key = legacy.key().unwrap();
    (recipe_record(&legacy, key).unwrap(), removed)
}

#[test]
fn generic_and_empty_named_recipes_keep_the_unqualified_shape() {
    let (root, mut controller, bus, _) = bounce_input("bounce-empty-and-generic");
    let snapshot = freeze(&controller, &root);
    let connected = seal_bus_bounce(
        &snapshot,
        bounce_request(&controller, bus),
        &ExportJob::new(),
    )
    .unwrap();
    let named = &connected.evidence().recipe;
    let generic = resolve_recipe(&RecipeRequest {
        project: controller.live(),
        boundary: named.target.boundary.clone(),
        temporal: named.temporal.clone(),
        renderer: RendererProfile {
            renderer_id: "generic-reference".into(),
            renderer_version: "1".into(),
            compatibility_profile: ContentDigest::sha256(b"generic-reference"),
            precision: RenderPrecision::F32,
            backend: "headless".into(),
            seed: 0,
            denormal_mode: DenormalMode::Preserve,
        },
        output: named.output_contract.clone(),
        environment: &RecipeEnvironment {
            plugin_states: &NoPluginStates,
            external_assets: &NoExternalAssets,
        },
        branch: None,
        provenance: ResolutionProvenance::default(),
        project_schema_version: synvelis_project::SCHEMA_VERSION,
        render_input_schema_version: synvelis_project::RENDER_INPUT_SCHEMA_VERSION,
    });
    let RecipeResolution::Resolved { recipe, key, .. } = generic else {
        panic!("existing generic recipe must still resolve");
    };
    let (legacy, qualifiers) = legacy_record(&recipe);
    assert_eq!(qualifiers, 0);
    assert_eq!(legacy.key, key);

    let strip = controller.live().routing.buses[&bus].strip;
    let port = bounce_port(&controller, strip, PortDirection::Input);
    let connection_id = controller
        .live()
        .routing
        .connections
        .values()
        .find(|connection| connection.destination == port)
        .unwrap()
        .id;
    apply(
        &mut controller,
        ProjectOp::RemoveConnection { connection_id },
    );
    let empty = seal_bus_bounce(
        &freeze(&controller, &root),
        bounce_request(&controller, bus),
        &ExportJob::new(),
    )
    .unwrap();
    assert_eq!(bounce_wav_data(empty.wav_bytes()), vec![0; 5 * 2 * 4]);
    let (legacy, qualifiers) = legacy_record(&empty.evidence().recipe);
    assert_eq!(qualifiers, 0);
    assert_eq!(legacy.key, empty.evidence().recipe_key);
    fs::remove_dir_all(root).unwrap();
}
