//! #296: independent headless evidence. A structurally valid WAV need
//! not have the requested PCM; a successful render is not a GUI/RT proof.
use super::{
    ProjectOp, RATE, RecipeResolution, apply, base, controller, media_clip_placement,
    natural_playback, resolve_live, resolved_key,
};
use ruviform_audio::render::OutputFacts;
use ruviform_audio_core::{ChannelLayout, SampleFormat, SampleRate};
use ruviform_io_file::StagedFile;
use sha2::{Digest, Sha256};
use std::{fs, io::Write};
use synvelis_player::{
    EngineConfig,
    fixture::{fixture_sample_f32, wav_pcm16},
    import::{ImportRequest, import_local},
};
use synvelis_project::routing::{PluginRef, ProcessorBinding};
use synvelis_render::{
    ExportJob, ExportOutcome, ExportRequest, ExportStage, Insert, OfflineRenderSupport,
    OutputHooks, RenderSnapshot, TailPolicy, export, reopen_check,
};

#[test]
fn rcp07_rename_is_not_a_new_recipe_but_unknown_state_is_not_exact() {
    let (mut c, fx) = base();
    let key = resolved_key(&resolve_live(c.live()));
    let mut renamed = c.live().clone();
    let track = renamed.lanes[&fx.lane].track_id;
    renamed.tracks.get_mut(&track).unwrap().name = "different display name".into();
    assert_eq!(resolved_key(&resolve_live(&renamed)), key);
    let strip_id = c.live().routing.strip_of_track(track).unwrap().id;
    apply(
        &mut c,
        ProjectOp::InsertProcessor {
            strip_id,
            index: 0,
            name: "test".into(),
            binding: ProcessorBinding::Resolved(PluginRef {
                descriptor: "fixture".into(),
                version: "1.0".into(),
                capability_revision: 1,
            }),
            sidechain_input: false,
        },
    );
    assert!(matches!(
        resolve_live(c.live()),
        RecipeResolution::Unknown { .. }
    ));
}

fn hash(planes: &[Vec<f32>]) -> [u8; 32] {
    let mut digest = Sha256::new();
    for plane in planes {
        for sample in plane {
            digest.update(sample.to_le_bytes());
        }
    }
    digest.finalize().into()
}
fn oracle() -> [u8; 32] {
    let mut planes = vec![vec![0.0; 5]; 2];
    for (channel, plane) in planes.iter_mut().enumerate() {
        plane.extend((0..512).map(|frame| fixture_sample_f32(channel, frame)));
    }
    hash(&planes)
}

fn prepared(root: &std::path::Path) -> (RenderSnapshot, ExportRequest) {
    let mut c = controller();
    let path = root.join("tone.wav");
    fs::write(&path, wav_pcm16(2, RATE, 1024)).unwrap();
    let media_root = root.join("media");
    let src = import_local(
        &mut c,
        &ImportRequest {
            path,
            staging_root: root.join("staging"),
            media_root: media_root.clone(),
            resume: None,
        },
    )
    .unwrap()
    .commit
    .source_id;
    apply(
        &mut c,
        ProjectOp::AddTrack {
            name: "track".into(),
        },
    );
    let track_id = *c.live().tracks.keys().next_back().unwrap();
    apply(&mut c, ProjectOp::AddTrackStrip { track_id });
    apply(&mut c, ProjectOp::AddLane { track_id });
    let lane_id = *c.live().lanes.keys().next_back().unwrap();
    apply(
        &mut c,
        ProjectOp::AddClip {
            lane_id,
            source_id: src,
            placement: media_clip_placement(0, 512),
            playback: natural_playback(0, 512),
        },
    );
    let snapshot = RenderSnapshot::freeze(&c, media_root);
    let request = ExportRequest {
        engine: EngineConfig {
            sample_rate: RATE,
            channels: 2,
            block_frames: 64,
        },
        range_start: 0,
        range_end: 512,
        tail: Some(TailPolicy::Known(4)),
        preroll: 0,
        destination: root.join("render.wav"),
        replace_existing: false,
        wire_format: SampleFormat::F32,
        inserts: vec![Insert::Delay { frames: 2 }, Insert::Delay { frames: 3 }],
        max_block: 64,
        clip_support: OfflineRenderSupport::Verified,
        plugin_state: None,
    };
    (snapshot, request)
}

fn source_recipe(snapshot: &RenderSnapshot) -> super::RecipeKey {
    // Legacy import addresses are short checksums, not proof of a recipe.
    // Validate the actual stored bytes before supplying a full SHA-256 pin.
    assert!(matches!(
        resolve_live(&snapshot.project),
        RecipeResolution::Unknown { .. }
    ));
    let project = &snapshot.project;
    let source = project.sources.values().next().unwrap();
    let bytes = fs::read(synvelis_player::import::blob_path(
        &snapshot.media_root,
        &source.content_digest,
    ))
    .unwrap();
    assert_eq!(bytes, wav_pcm16(2, RATE, 1024));
    let mut pins = synvelis_render::StaticExternalAssets::default();
    pins.0.insert(
        source.asset_id,
        synvelis_render::ExternalPin::Pinned {
            digest: super::ContentDigest::sha256(&bytes),
        },
    );
    let mut domain = super::temporal();
    domain.interval = super::FrameInterval::new(0, 512).unwrap();
    domain.tail_frames = 5;
    domain.lookahead_frames = 0;
    domain.pdc_frames = 0;
    resolved_key(&super::resolve_with(project, &pins, domain))
}

#[test]
fn rcp07_tail_shape_and_pcm_have_separate_verdicts() {
    let root = synvelis_test_support::test_tmp_dir().join(format!(
        "sv-gate-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&root).unwrap();
    let (snapshot, mut request) = prepared(&root);
    let rejected = export(
        &snapshot,
        &request,
        OutputHooks::default(),
        &ExportJob::new(),
    );
    assert!(matches!(
        rejected,
        ExportOutcome::Failed {
            stage: ExportStage::Preflight,
            ..
        }
    ));
    assert!(!request.destination.exists());
    request.tail = Some(TailPolicy::Known(5));
    let expected = oracle();
    let hooks = OutputHooks {
        expect_pcm: Some(Box::new(move |pcm| hash(pcm) == expected)),
        ..OutputHooks::default()
    };
    let result = export(&snapshot, &request, hooks, &ExportJob::new());
    let ExportOutcome::Completed { receipt } = result else {
        panic!("expected completed: {result:?}")
    };
    assert_eq!(receipt.render.frames_emitted, 517);
    let original = fs::read(&request.destination).unwrap();
    let key = source_recipe(&snapshot);
    let facts = OutputFacts {
        sample_rate: SampleRate::new(RATE).unwrap(),
        layout: ChannelLayout::Stereo,
        frames_emitted: 517,
        range_start: 0,
        range_end_with_tail: 517,
    };
    // Edit the last float's least significant byte, not any header field.
    let data = original.windows(4).position(|w| w == b"data").unwrap() + 8;
    let mut flipped = original.clone();
    flipped[data + 517 * 8 - 4] ^= 1;
    let short = &original[..data + 516 * 8];
    for (case, bytes, shape, equal) in [
        ("clean", original.as_slice(), true, true),
        ("last_sample", flipped.as_slice(), true, false),
        ("short", short, false, false),
    ] {
        let mut stage = StagedFile::create(root.join("never.wav")).unwrap();
        stage.write_all(bytes).unwrap();
        let mut sealed = stage.seal();
        let structure = reopen_check(&mut sealed, &facts, None);
        assert_eq!(structure.is_ok(), shape, "{case}");
        if let Ok(plain) = structure {
            assert!(!plain.pcm_checked);
        }
        let observed = std::sync::Mutex::new(None);
        let cmp = |planes: &[Vec<f32>]| {
            let digest = hash(planes);
            *observed.lock().unwrap() = Some(digest);
            digest == expected
        };
        let checked = reopen_check(&mut sealed, &facts, Some(&cmp));
        assert_eq!(checked.is_ok(), equal, "{case}");
        let actual = observed.into_inner().unwrap();
        assert_eq!(actual.is_some(), shape);
        assert_eq!(actual == Some(expected), equal);
        let row = serde_json::json!({"case":case,"source_recipe":key,"insert_delay_frames":[2,3],"artifact_sha256":format!("{:x}",Sha256::digest(bytes)),
            "expected_pcm_sha256":expected,"observed_pcm_sha256":actual,"window":[0,517],"platform":std::env::consts::OS,
            "quality":"f32","shape":shape,"pcm":equal,"abi":"NotRun","rt":"NotRun","native_gui":"NotRun"});
        println!("{row}");
    }
    assert!(!root.join("never.wav").exists());
    assert_eq!(fs::read(&request.destination).unwrap(), original);
    fs::remove_dir_all(&root).unwrap();
}
