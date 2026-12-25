//! Exact selected-bus evidence, independent PCM and pre-marker recipe keys.
use super::*;
use synvelis_project::{
    AutomationTimeScope, BeatPoint, LfoShape, ModulationAssignmentId, ParamMapping,
    ParameterTargetId, Polarity, ProcessorBinding, Range, SessionFrame, SourceKind, Transform,
    ValueKind,
    control::bake::{BakePreviewIntent, prepare_bake},
    diff::ObjectKind,
};
use synvelis_render::{
    DenormalMode, NoExternalAssets, NoPluginStates, RecipeBranchPin, RecipeEnvironment,
    RecipeRequest, RecipeResolution, RenderPrecision, RenderRecipeV1, RendererProfile,
    ResolutionProvenance, Validity, evaluate_validity,
    export::bounce::{BounceEvidence, SealedBounceAudio},
    recipe_record, resolve_recipe,
};

fn assign(
    c: &mut ProjectController,
    target: ParameterTargetId,
    kind: SourceKind,
) -> ModulationAssignmentId {
    apply(
        c,
        ProjectOp::AddModulationSource {
            owner: ControlOwner::Project,
            kind,
        },
    );
    let source = *c.live().control.sources.keys().next_back().unwrap();
    apply(
        c,
        ProjectOp::AddModulationAssignment {
            source,
            target,
            depth: 0.25,
            depth_source: None,
            polarity: Polarity::Bipolar,
            transform: Transform::Identity,
            enabled: true,
        },
    );
    *c.live().control.assignments.keys().next_back().unwrap()
}

fn bake(c: &mut ProjectController, target: ParameterTargetId, assignment: ModulationAssignmentId) {
    let intent = BakePreviewIntent {
        project: c.live().project_id,
        revision: c.live_revision(),
        target,
        assignment,
        frames: Range::try_new(SessionFrame::new(5).unwrap(), SessionFrame::new(8).unwrap())
            .unwrap(),
        sample_rate: 48_000,
        max_points: 3,
    };
    let command = prepare_bake(intent, c, || false)
        .unwrap()
        .into_command(c)
        .unwrap();
    c.apply(command).unwrap();
}

fn sealed(
    c: &ProjectController,
    root: &std::path::Path,
    bus: BusId,
    block: u32,
) -> SealedBounceAudio {
    let request = BounceRequest {
        max_block: block,
        ..bounce_request(c, bus)
    };
    seal_bus_bounce(&freeze(c, root), request, &ExportJob::new()).unwrap()
}

#[derive(Clone, Copy)]
enum PanSource {
    Macro,
    Square,
}
impl PanSource {
    fn kind(self) -> SourceKind {
        match self {
            Self::Macro => SourceKind::Macro { value: 1.0 },
            Self::Square => SourceKind::Lfo {
                rate: BeatPoint::new(1, 4096).unwrap(),
                shape: LfoShape::Square,
                bipolar: false,
            },
        }
    }
    fn high(self, frame: usize) -> bool {
        match self {
            Self::Macro => true,
            Self::Square => (frame * 4096) % 24_000 < 12_000,
        }
    }
}

fn expected(pan_source: PanSource, changed_outer_depth: bool) -> Vec<u8> {
    (4..9)
        .flat_map(|frame| {
            let high = (frame * 8192 / 24_000) % 2 == 1;
            let gain = if !high {
                0.5_f32
            } else if changed_outer_depth && !(5..8).contains(&frame) {
                0.625_f32
            } else {
                0.75_f32
            };
            let angle = if pan_source.high(frame) {
                std::f32::consts::FRAC_PI_4
            } else {
                std::f32::consts::FRAC_PI_2 * 0.25
            };
            (0..2).flat_map(move |channel| {
                let pan = if channel == 0 {
                    angle.cos()
                } else {
                    angle.sin()
                };
                (fixture_sample_f32(channel, frame + 3) * (gain * pan)).to_le_bytes()
            })
        })
        .collect()
}

fn check_pcm(audio: &SealedBounceAudio, expected: &[u8]) {
    let e = audio.evidence();
    assert_eq!(bounce_wav_data(audio.wav_bytes()), expected);
    assert_eq!(e.pcm_sha256, <[u8; 32]>::from(Sha256::digest(expected)));
    assert_eq!(e.wav_sha256, ContentDigest::sha256(audio.wav_bytes()));
    assert_eq!(e.recipe.key().unwrap(), e.recipe_key);
    assert_eq!(e.recipe.temporal.preroll_frames, 4);
    assert_eq!(e.recipe.temporal.pdc_frames, 0);
}

fn old_semantic_recipe(recipe: &RenderRecipeV1) -> RenderRecipeV1 {
    // Rebuild the actual pre-#1584 canonical payload with the previous
    // resolver algorithm. No product helper or injected fake key.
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
        .retain(|edge| edge.detail.get("strip_musical_semantics").is_none());
    old.inputs_digest = ContentDigest::sha256(&serde_json::to_vec(&old.closure).unwrap());
    let nodes: Vec<_> = old
        .closure
        .nodes
        .iter()
        .filter(|node| KINDS.contains(&node.object.kind))
        .collect();
    let value = serde_json::json!({
        "nodes": nodes, "plugin_states": old.closure.plugin_states,
        "external_pins": old.closure.external_pins,
    });
    old.processor_digest = ContentDigest::sha256(&serde_json::to_vec(&value).unwrap());
    old
}

fn old_key_is_stale(audio: &SealedBounceAudio) {
    let e = audio.evidence();
    let old = old_semantic_recipe(&e.recipe);
    assert_ne!(old.inputs_digest, e.recipe.inputs_digest);
    assert_ne!(old.processor_digest, e.recipe.processor_digest);
    let record = recipe_record(&old, old.key().unwrap()).unwrap();
    record.verify().unwrap();
    let current = RecipeResolution::Resolved {
        recipe: e.recipe.clone(),
        key: e.recipe_key,
        provenance: Box::new(ResolutionProvenance::default()),
    };
    assert_eq!(evaluate_validity(&record, &current), Validity::Stale);
}

fn check_baked_qualifiers(c: &ProjectController, audio: &SealedBounceAudio) {
    let e = audio.evidence();
    for (target, region) in &c.live().baked_automation {
        let digest = ContentDigest::sha256(&serde_json::to_vec(region).unwrap());
        assert!(e.recipe.closure.edges.iter().any(|edge| {
            edge.to.stable_id == target.to_tagged()
                && edge.detail["strip_musical_semantics"] == "strip-musical-control-v1"
                && edge.detail["baked_region_digest"] == serde_json::json!(digest)
        }));
    }
}

fn same_recipe_and_wav(a: &SealedBounceAudio, b: &SealedBounceAudio) {
    assert_eq!(a.evidence().recipe_key, b.evidence().recipe_key);
    assert_eq!(a.wav_bytes(), b.wav_bytes());
}

fn prepare_pair(
    c: &mut ProjectController,
    bus: BusId,
    pan_source: PanSource,
) -> [(ParameterTargetId, ModulationAssignmentId); 2] {
    let strip = c.live().routing.buses[&bus].strip;
    let fader = c
        .live()
        .control
        .targets
        .values()
        .find(|target| {
            target.owner == ControlOwner::Strip(strip) && target.role == ParameterRole::Fader
        })
        .unwrap()
        .id;
    apply(
        c,
        ProjectOp::SetStripPan {
            strip_id: strip,
            pan: 0.25,
        },
    );
    let pan = c
        .live()
        .control
        .targets
        .values()
        .find(|target| {
            target.owner == ControlOwner::Strip(strip) && target.role == ParameterRole::Pan
        })
        .unwrap()
        .id;
    [
        (
            fader,
            assign(
                c,
                fader,
                SourceKind::StepSeq {
                    values: vec![0.0, 1.0],
                    step: BeatPoint::new(1, 8192).unwrap(),
                },
            ),
        ),
        (pan, assign(c, pan, pan_source.kind())),
    ]
}

fn actual_baked_named_bus(pan_source: PanSource) {
    let (root, mut c, bus, blob) = bounce_input("baked-bus");
    let original_bytes = fs::read(&blob).unwrap();
    let static_audio = sealed(&c, &root, bus, 2);
    let e = static_audio.evidence();
    let old_static = old_semantic_recipe(&e.recipe);
    assert_eq!(
        old_static.canonical_bytes().unwrap(),
        e.recipe.canonical_bytes().unwrap()
    );
    assert_eq!(old_static.key().unwrap(), e.recipe_key);
    let targets = prepare_pair(&mut c, bus, pan_source);
    let before = sealed(&c, &root, bus, 2);
    let oracle = expected(pan_source, false);
    check_pcm(&before, &oracle);
    old_key_is_stale(&before);
    for (target, assignment) in targets {
        bake(&mut c, target, assignment);
    }
    let project = c.live().clone();
    let after = sealed(&c, &root, bus, 2);
    check_pcm(&after, &oracle);
    check_baked_qualifiers(&c, &after);
    assert_eq!(before.wav_bytes(), after.wav_bytes());
    assert_ne!(before.evidence().recipe_key, after.evidence().recipe_key);
    let split = sealed(&c, &root, bus, 3);
    assert_eq!(split.wav_bytes(), after.wav_bytes());
    assert_ne!(split.evidence().recipe_key, after.evidence().recipe_key);
    same_recipe_and_wav(&after, &sealed(&c, &root, bus, 2));

    // Changing the original depth must only change output outside the
    // captured region. The key is conservatively different nevertheless.
    apply(
        &mut c,
        ProjectOp::SetModulationAssignment {
            id: targets[0].1,
            depth: Some(0.125),
            enabled: Some(true),
        },
    );
    let edited = sealed(&c, &root, bus, 2);
    check_pcm(&edited, &expected(pan_source, true));
    assert_ne!(edited.evidence().recipe_key, after.evidence().recipe_key);
    assert_ne!(edited.wav_bytes(), after.wav_bytes());
    assert!(c.undo().unwrap());
    assert_eq!(c.live(), &project);
    assert!(c.undo().unwrap());
    assert!(c.undo().unwrap());
    same_recipe_and_wav(&before, &sealed(&c, &root, bus, 2));
    assert!(c.redo().unwrap());
    assert!(c.redo().unwrap());
    assert_eq!(c.live(), &project);
    same_recipe_and_wav(&after, &sealed(&c, &root, bus, 2));

    let bundle = root.join("saved");
    let mut store = synvelis_project::DirectoryBundleStore::create(&bundle).unwrap();
    c.save(&mut store).unwrap();
    drop(store);
    let store = synvelis_project::DirectoryBundleStore::open_existing(bundle).unwrap();
    let mut reopened = controller();
    reopened.load(&store).unwrap();
    assert_eq!(reopened.live(), &project);
    same_recipe_and_wav(&after, &sealed(&reopened, &root, bus, 2));
    assert_eq!(fs::read(&blob).unwrap(), original_bytes);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn detached_bus_bake_step_macro_and_square_keeps_pcm_and_new_recipe_identity() {
    actual_baked_named_bus(PanSource::Macro);
    actual_baked_named_bus(PanSource::Square);
}

fn profile() -> RendererProfile {
    let mut bytes = b"synvelis/offline-post-fader-bounce/v1\0".to_vec();
    bytes.extend_from_slice(&2_u32.to_le_bytes());
    RendererProfile {
        renderer_id: "synvelis-offline-post-fader-bounce".into(),
        renderer_version: env!("CARGO_PKG_VERSION").into(),
        compatibility_profile: ContentDigest::sha256(&bytes),
        precision: RenderPrecision::F32,
        backend: "ruviform-render-taps-sequential".into(),
        seed: 0,
        denormal_mode: DenormalMode::Preserve,
    }
}

fn current_resolution(c: &ProjectController, e: &BounceEvidence, mode: &str) -> RecipeResolution {
    let mut renderer = profile();
    let mut temporal = e.recipe.temporal.clone();
    let mut branch = None;
    match mode {
        "valid" => {}
        "other-renderer" => renderer.renderer_id = "other-renderer".into(),
        "pdc" => temporal.pdc_frames = 3,
        "other-rate" => temporal.sample_rate_hz = 96_000,
        "branch" => {
            branch = Some(RecipeBranchPin {
                scope_digest: ContentDigest::sha256(b"scope"),
                shared_context_digest: ContentDigest::sha256(b"context"),
            });
        }
        _ => panic!("unknown test mode"),
    }
    resolve_recipe(&RecipeRequest {
        project: c.live(),
        boundary: e.recipe.target.boundary.clone(),
        temporal,
        renderer,
        output: e.recipe.output_contract.clone(),
        environment: &RecipeEnvironment {
            plugin_states: &NoPluginStates,
            external_assets: &NoExternalAssets,
        },
        branch,
        provenance: ResolutionProvenance::default(),
        project_schema_version: synvelis_project::SCHEMA_VERSION,
        render_input_schema_version: synvelis_project::RENDER_INPUT_SCHEMA_VERSION,
    })
}

fn assert_unqualified(
    c: &ProjectController,
    root: &std::path::Path,
    bus: BusId,
    e: &BounceEvidence,
) {
    let before = c.live().clone();
    let revision = c.live_revision();
    assert!(matches!(
        seal_bus_bounce(&freeze(c, root), bounce_request(c, bus), &ExportJob::new()),
        Err(StemError::Failed(ExportStage::Preflight, _))
    ));
    assert!(matches!(
        current_resolution(c, e, "valid"),
        RecipeResolution::Unknown { .. } | RecipeResolution::Unsupported { .. }
    ));
    assert_eq!(c.live_revision(), revision);
    assert_eq!(c.live(), &before);
}

#[test]
fn named_bounce_bake_gate_matches_actual_preflight_and_rejects_unqualified_recipe() {
    let (root, mut c, bus, _) = bounce_input("baked-bus-refuse");
    let targets = prepare_pair(&mut c, bus, PanSource::Macro);
    bake(&mut c, targets[0].0, targets[0].1);
    let audio = sealed(&c, &root, bus, 2);
    let e = audio.evidence();
    assert!(matches!(current_resolution(&c, e, "valid"),
        RecipeResolution::Resolved { key, .. } if key == e.recipe_key));
    for mode in ["other-renderer", "pdc", "branch"] {
        assert!(matches!(
            current_resolution(&c, e, mode),
            RecipeResolution::Unknown { .. }
        ));
    }

    assign(
        &mut c,
        targets[1].0,
        SourceKind::Lfo {
            rate: BeatPoint::new(1, 4096).unwrap(),
            shape: LfoShape::Sine,
            bipolar: false,
        },
    );
    assert_unqualified(&c, &root, bus, e);
    assert!(c.undo().unwrap());
    let master = ParameterTargetId::new(synvelis_project::MASTER_FADER_RAW);
    assign(&mut c, master, SourceKind::Macro { value: 0.25 });
    assert_unqualified(&c, &root, bus, e);
    assert!(c.undo().unwrap());

    apply(
        &mut c,
        ProjectOp::AddParameterTarget {
            name: "unqualified generic".into(),
            owner: ControlOwner::Project,
            role: ParameterRole::Generic,
            time_scope: AutomationTimeScope::ProjectMusical,
            kind: ValueKind::Continuous,
            mapping: ParamMapping::Linear,
            capability: None,
            base: 0.25,
        },
    );
    let target = c
        .live()
        .control
        .targets
        .values()
        .find(|t| t.name == "unqualified generic")
        .unwrap()
        .id;
    assign(&mut c, target, SourceKind::Macro { value: 0.25 });
    assert_unqualified(&c, &root, bus, e);
    assert!(c.undo().unwrap());

    let strip_id = c.live().routing.buses[&bus].strip;
    apply(
        &mut c,
        ProjectOp::InsertProcessor {
            strip_id,
            index: 0,
            name: "unqualified processor".into(),
            binding: ProcessorBinding::Unresolved {
                descriptor: "unqualified".into(),
            },
            sidechain_input: false,
        },
    );
    assert_unqualified(&c, &root, bus, e);
    fs::remove_dir_all(root).unwrap();
}

#[path = "baked_recipe/smooth.rs"]
mod smooth;

#[path = "baked_recipe/depth.rs"]
mod depth;

#[path = "baked_recipe/random_hold.rs"]
mod random_hold;

#[path = "baked_recipe/raw_lane.rs"]
mod raw_lane;
